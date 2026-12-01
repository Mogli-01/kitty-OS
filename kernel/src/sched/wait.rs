//! Wait queues: block a thread until a condition holds (Phase 5, GUI-PREP;
//! docs/DECISIONS.md D-046). The basis for IPC channels, blocking reads
//! from drivers and input events.
//!
//! ```text
//!  waiter:   queue.wait_until(|| data_ready())     // sleeps, no CPU used
//!  waker:    publish data; queue.wake_one()        // from a thread or an IRQ
//! ```
//!
//! **No lost wake-ups, on any number of CPUs** (Phase 9c). The waiter
//! **registers first**, then checks the condition, then blocks:
//! - a waker that takes the queue lock *before* the registration published
//!   its data before that, and the waiter's own lock of the queue orders
//!   that data before its check: it sees the condition true;
//! - a waker that comes *after* the registration finds the waiter in the
//!   queue. If the waiter has not blocked yet (it runs on another CPU),
//!   the scheduler keeps the wake-up (`wake_pending`) and the block
//!   returns at once.
//!
//! Checking first and registering after (as on one CPU) would lose a
//! wake-up that lands in between, which the Phase 9c self-test caught.
//! The condition is always re-checked after waking, so a spurious wake-up
//! is harmless.
//!
//! Safe Rust only (this file adds no `unsafe`).

use alloc::collections::VecDeque;

use super::ThreadId;
use crate::arch::x86_64::cpu;
use crate::sync::{IrqSpinLock, preempt};

/// Blocks the current thread until `ready()`, woken by **any** of
/// `queues` (Phase 13, `object_wait`). Same rules and the same
/// register-then-check order as [`WaitQueue::wait_until`], on every queue:
/// a wake-up from any of them is never lost. On return the thread is on
/// none of them; a `wake_one` it absorbed without needing it is passed on.
pub fn wait_any(queues: &[&WaitQueue], mut ready: impl FnMut() -> bool) {
    assert!(
        cpu::interrupts_enabled() && preempt::enabled(),
        "wait_any: needs interrupts enabled and no lock held"
    );
    let leave = |me| {
        for queue in queues {
            if !queue.remove(me) {
                queue.wake_one();
            }
        }
    };
    loop {
        cpu::disable_interrupts();
        let me = super::current();
        for queue in queues {
            let mut waiters = queue.waiters.lock();
            if !waiters.contains(&me) {
                waiters.push_back(me);
            }
        }
        if ready() {
            leave(me);
            cpu::enable_interrupts();
            return;
        }
        if super::block_current() {
            cpu::enable_interrupts();
        } else {
            for queue in queues {
                queue.remove(me);
            }
            cpu::enable_interrupts_and_halt();
        }
    }
}

/// A queue of threads waiting for something.
pub struct WaitQueue {
    waiters: IrqSpinLock<VecDeque<ThreadId>>,
}

impl Default for WaitQueue {
    fn default() -> Self {
        Self::new()
    }
}

impl WaitQueue {
    /// An empty queue (usable in a `static`).
    pub const fn new() -> Self {
        Self {
            waiters: IrqSpinLock::new(VecDeque::new()),
        }
    }

    /// Blocks the current thread until `ready()` returns true. `ready` must
    /// be cheap and must not block or take a plain `SpinLock`; it may read
    /// atomics or take short `IrqSpinLock`s.
    ///
    /// Must be called from thread context with interrupts **enabled** and no
    /// lock held — never from an interrupt handler. Violations panic on
    /// entry, every time (not only when the condition happens to be false).
    /// Always returns with interrupts enabled.
    pub fn wait_until(&self, mut ready: impl FnMut() -> bool) {
        assert!(
            cpu::interrupts_enabled() && preempt::enabled(),
            "WaitQueue::wait_until: needs interrupts enabled and no lock held"
        );
        loop {
            cpu::disable_interrupts();
            let me = super::current();
            {
                let mut q = self.waiters.lock();
                if !q.contains(&me) {
                    q.push_back(me);
                }
            }
            // Only now look: see the module comment for why this order.
            if ready() {
                if !self.remove(me) {
                    // A `wake_one` already took us off the queue, but we did
                    // not need it: pass it on, or another waiter could
                    // sleep through a condition that holds.
                    self.wake_one();
                }
                cpu::enable_interrupts();
                return;
            }
            if super::block_current() {
                // Woken. The switch does not carry RFLAGS, so interrupts are
                // still off here: turn them back on (we required them on).
                cpu::enable_interrupts();
            } else {
                // Only before the idle thread exists: nobody else can run.
                // Sleep until an interrupt (it may make `ready` true).
                self.remove(me);
                cpu::enable_interrupts_and_halt();
            }
        }
    }

    /// Takes `id` off the queue; returns whether it was there.
    fn remove(&self, id: ThreadId) -> bool {
        let mut q = self.waiters.lock();
        let before = q.len();
        q.retain(|&w| w != id);
        q.len() != before
    }

    /// Wakes the longest-waiting thread. Returns whether a thread was woken.
    /// Usable from interrupt handlers (no allocation: `pop_front` keeps the
    /// buffer, and the scheduler reserved room in its ready queue).
    pub fn wake_one(&self) -> bool {
        loop {
            let Some(id) = self.waiters.lock().pop_front() else {
                return false;
            };
            // Skip stale entries (threads that already stopped waiting).
            if super::wake(id) {
                return true;
            }
        }
    }

    /// Wakes the threads that were waiting **when the call started**, at
    /// most. Threads that register meanwhile (woken ones re-arming on
    /// another CPU) wait for the next call, so the work is bounded: used
    /// from the timer interrupt (D-078).
    pub fn wake_snapshot(&self) -> usize {
        let mut left = self.waiters.lock().len();
        let mut woken = 0;
        while left > 0 {
            left -= 1;
            let next = self.waiters.lock().pop_front();
            let Some(id) = next else {
                break;
            };
            if super::wake(id) {
                woken += 1;
            }
        }
        woken
    }

    /// Wakes every waiting thread. Returns how many were woken. Usable from
    /// interrupt handlers: entries are popped one at a time, so the queue
    /// keeps its buffer (nothing is freed or allocated here), and the queue
    /// lock is released before each `wake` (lock order: queue, then SCHED,
    /// never nested).
    pub fn wake_all(&self) -> usize {
        let mut woken = 0;
        loop {
            // Its own statement, so the queue lock is really released
            // before `wake` (a `while let` would keep the guard through the
            // body and nest queue -> SCHED; found by the
            // `significant_drop_in_scrutinee` lint in 12b).
            let next = self.waiters.lock().pop_front();
            let Some(id) = next else {
                return woken;
            };
            if super::wake(id) {
                woken += 1;
            }
        }
    }

    /// Number of threads registered on the queue.
    pub fn len(&self) -> usize {
        self.waiters.lock().len()
    }

    /// Whether no thread is registered.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Boot self-test: a consumer blocks on a queue (and really is Blocked,
/// not spinning), a producer publishes and wakes it, the consumer sees the
/// value and exits. Returns whether everything happened in that order.
pub fn selftest() -> bool {
    use core::sync::atomic::{AtomicU64, Ordering};
    static QUEUE: WaitQueue = WaitQueue::new();
    static VALUE: AtomicU64 = AtomicU64::new(0);
    static SEEN: AtomicU64 = AtomicU64::new(0);
    static IF_AFTER_WAKE: AtomicU64 = AtomicU64::new(0);
    fn consumer() {
        QUEUE.wait_until(|| VALUE.load(Ordering::Acquire) != 0);
        // A woken thread must have interrupts enabled again (review bug).
        IF_AFTER_WAKE.store(u64::from(cpu::interrupts_enabled()), Ordering::Release);
        SEEN.store(VALUE.load(Ordering::Acquire), Ordering::Release);
    }

    let Ok(id) = super::spawn("waiter", consumer) else {
        return false;
    };
    // Let the consumer run until it blocks.
    for _ in 0..10 {
        super::yield_now();
    }
    let blocked = super::is_blocked(id) && QUEUE.len() == 1;
    // While blocked it must not be scheduled: yields do not wake it.
    for _ in 0..10 {
        super::yield_now();
    }
    let still_blocked = super::is_blocked(id) && SEEN.load(Ordering::Acquire) == 0;

    VALUE.store(0x006b_6974_7479, Ordering::Release); // "kitty"
    let woke = QUEUE.wake_one();
    let mut spins = 0;
    while SEEN.load(Ordering::Acquire) == 0 && spins < 1000 {
        super::yield_now();
        spins += 1;
    }
    super::yield_now(); // reap the consumer
    blocked
        && still_blocked
        && woke
        && IF_AFTER_WAKE.load(Ordering::Acquire) == 1
        && cpu::interrupts_enabled()
        && SEEN.load(Ordering::Acquire) == 0x006b_6974_7479
        && QUEUE.is_empty()
        && !QUEUE.wake_one()
}
