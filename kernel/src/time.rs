//! Monotonic time from the scheduler tick (issue #87, D-062).
//!
//! The timer driver that drives the scheduler (PIT or local APIC, Codex)
//! says once how fast it ticks with [`set_tick_rate`]; from then on
//! [`monotonic_ms`] is `ticks * 1000 / rate`. Resolution is one tick
//! (10 ms at 100 Hz), enough for animations and timeouts. Before a timer is
//! running there is no time: `None`, never a made-up value.
//!
//! Later (calibrated TSC) this gets nanosecond resolution behind the same
//! functions.

use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::sched;
use crate::sched::wait::WaitQueue;

static TICK_HZ: AtomicU32 = AtomicU32::new(0);
/// Tick count when the rate was registered: time 0.
static ORIGIN: AtomicU64 = AtomicU64::new(0);
/// Threads with a deadline (`object_wait` with a timeout).
static TIMERS: WaitQueue = WaitQueue::new();
/// The nearest deadline (ms) among them: the tick wakes nobody before it
/// (security review of D-078: no work in the interrupt for far deadlines).
static NEXT_DEADLINE: AtomicU64 = AtomicU64::new(u64::MAX);

/// The queue woken on every scheduler tick (for deadlines).
pub fn timer_queue() -> &'static WaitQueue {
    &TIMERS
}

/// Records a deadline (ms) a thread on [`timer_queue`] waits for. Call it
/// **after** registering on the queue (the waiter's condition does): a tick
/// that resets the deadline then still finds the thread in the queue.
pub fn arm(deadline_ms: u64) {
    NEXT_DEADLINE.fetch_min(deadline_ms, Ordering::AcqRel);
}

/// Called by `sched::tick` (interrupt context). Once the nearest deadline
/// has passed, wakes the threads that were waiting then (bounded work);
/// those not done yet re-arm their own deadline.
pub(crate) fn on_tick() {
    let Some(now) = monotonic_ms() else {
        return;
    };
    if now >= NEXT_DEADLINE.load(Ordering::Acquire) {
        NEXT_DEADLINE.store(u64::MAX, Ordering::Release);
        TIMERS.wake_snapshot();
    }
}

/// Length of one tick in ms, rounded up (deadlines never end early).
pub fn tick_ms() -> Option<u64> {
    tick_rate().map(|hz| 1000u64.div_ceil(u64::from(hz)))
}

/// Nanoseconds since the scheduler timer started (resolution: one tick),
/// or `None` without one. What `clock_now` returns to user space.
pub fn monotonic_ns() -> Option<u64> {
    monotonic_ms().map(|ms| ms.saturating_mul(1_000_000))
}

/// Called **only by the driver that calls `sched::tick`**, once its timer
/// runs at `hz` (1..=10_000; other values are ignored). The first call
/// wins: a later switch to another timer must keep the same rate.
pub fn set_tick_rate(hz: u32) {
    if (1..=10_000).contains(&hz)
        && TICK_HZ
            .compare_exchange(0, hz, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
    {
        ORIGIN.store(sched::ticks(), Ordering::Release);
    }
}

/// Ticks per second, if a timer has registered.
pub fn tick_rate() -> Option<u32> {
    match TICK_HZ.load(Ordering::Acquire) {
        0 => None,
        hz => Some(hz),
    }
}

/// Milliseconds since the scheduler timer started, or `None` without one.
pub fn monotonic_ms() -> Option<u64> {
    let hz = u64::from(tick_rate()?);
    let ticks = sched::ticks().saturating_sub(ORIGIN.load(Ordering::Acquire));
    Some(ticks.saturating_mul(1000) / hz)
}

/// Lets other threads run until `ms` milliseconds have passed. Returns
/// `false` at once if there is no timer (callers must not loop forever on
/// it), or if called with interrupts disabled or a spinlock held (it would
/// re-enable interrupts inside someone's critical section).
pub fn sleep_ms(ms: u64) -> bool {
    if !crate::arch::x86_64::cpu::interrupts_enabled() || !crate::sync::preempt::enabled() {
        return false;
    }
    let Some(start) = monotonic_ms() else {
        return false;
    };
    let deadline = start.saturating_add(ms);
    while monotonic_ms().is_some_and(|now| now < deadline) {
        sched::yield_now();
        crate::arch::x86_64::cpu::enable_interrupts_and_halt();
    }
    true
}
