//! Kernel threads and a preemptive round-robin scheduler (Phase 5,
//! docs/DECISIONS.md D-044/D-045).
//!
//! - Every thread has its own [`KernelStack`] (guard page below it) and is
//!   described, while not running, only by its saved stack pointer.
//! - [`yield_now`] gives the CPU to the next ready thread (cooperative).
//! - [`tick`] is called by the timer interrupt: it only *requests* a
//!   reschedule. The switch happens at the end of interrupt dispatch, after
//!   the EOI, and never while a plain `SpinLock` is held (`sync::preempt`).
//! - Threads that return from their entry function die; their stacks are
//!   freed by the next scheduling decision, outside the scheduler lock.
//!
//! Several CPUs (Phase 9c, D-071): one shared ready queue under one lock,
//! and per CPU its current thread, its idle thread and its "need
//! reschedule" flag. The lock is released before the stack switch, so the
//! thread being left is in state `Switching` until its registers are
//! saved: no other CPU can pick it up (or free it) while this CPU still
//! runs on its stack. [`finish_switch`], run by the next thread right
//! after the switch, puts it back in the queue, marks it blocked, or reaps
//! it. Threads may be pinned to a CPU (the boot thread to CPU 0, every
//! idle thread to its own CPU).
//!
//! Waiting: [`wait::WaitQueue`] blocks a thread until another thread or an
//! interrupt handler wakes it (no busy waiting).
//!
//! User threads (Phase 6b, D-060): a thread may belong to a process. On
//! every switch the scheduler loads the next thread's address space (CR3:
//! its process's, or the kernel's for kernel threads), points `TSS.RSP0`
//! at the top of its kernel stack (where traps from ring 3 land), and
//! saves/restores user FPU/SSE state so no process sees another's
//! registers.
//!
//! `unsafe` is allowed here (D-044): switching stacks and turning the entry
//! address back into a function pointer cannot be done in safe Rust.

use alloc::boxed::Box;
use alloc::collections::{BTreeMap, VecDeque};
use alloc::sync::Arc;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering};

#[cfg(feature = "selftest-sched-priority")]
pub mod priority_test;
pub mod smp_test;
pub mod wait;

pub use wait::WaitQueue;

use crate::arch::x86_64::gdt::MAX_CPUS;
use crate::arch::x86_64::usermode::{self, FpuState};
use crate::arch::x86_64::{context, cpu, gdt, smp};
use crate::mm::paging::{MapError, USER_END, USER_MIN};
use crate::mm::stack::KernelStack;
use crate::proc::Process;
use crate::sync::{IrqSpinLock, preempt};

/// Identifier of a kernel thread. 0 is the boot thread; a dedicated idle
/// thread is created by [`init`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ThreadId(pub u64);

/// CPU time per dispatch. Both classes share the same FIFO order.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Priority {
    Normal,
    High,
}

impl Priority {
    const fn ticks(self) -> u8 {
        match self {
            Self::Normal => 1,
            Self::High => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Running,
    Ready,
    /// Waiting on a `WaitQueue`; not in the ready queue until woken.
    Blocked,
    /// Created but never started (`spawn_user_parked`); only `unpark`
    /// makes it ready, `wake` does not touch it.
    Parked,
    /// Its CPU is switching away from it: the registers are not saved
    /// yet, so nobody may run it. [`finish_switch`] decides what it
    /// becomes (Phase 9c).
    Switching,
}

/// What happens to the current thread when `schedule` switches away.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Leave {
    /// Back to the end of the ready queue (yield, preemption).
    Requeue,
    /// Blocked until `wake` (wait queues).
    Block,
    /// Exits; its stack is freed later.
    Die,
}

struct Thread {
    priority: Priority,
    name: &'static str,
    state: State,
    /// Saved RSP while not running. In an `UnsafeCell`: while the thread
    /// is `Switching`, its CPU writes it through a raw pointer outside the
    /// lock, while other CPUs may hold `&Thread` (e.g. `wake`).
    rsp: UnsafeCell<u64>,
    /// `None` for the boot thread, which runs on the static main stack.
    /// Owned so that dropping the thread frees the stack.
    stack: Option<KernelStack>,
    /// Top of the kernel stack (`TSS.RSP0` while this thread runs); 0 for
    /// the boot thread.
    kstack_top: u64,
    /// User side, for threads that run a process.
    user: Option<UserThread>,
    /// Only this CPU may run it (`None`: any CPU).
    pinned: Option<usize>,
    /// A `wake` arrived while it was not blocked yet (still running, or
    /// switching away to block): its next block returns at once (Phase 9c,
    /// no lost wake-ups across CPUs). Atomic so `wake` sets it through a
    /// shared reference, never `&mut` to a thread being switched away from.
    wake_pending: AtomicBool,
}

impl Drop for UserThread {
    fn drop(&mut self) {
        // Runs when the thread is reaped (or a parked one discarded): its
        // CR3 is not loaded any more, so the address space can go.
        self.process.thread_reaped();
    }
}

/// What a user thread has on top of a kernel thread.
struct UserThread {
    /// Keeps the process (and its address space) alive while the thread
    /// exists, even after it died and until it is reaped.
    process: Arc<Process>,
    /// CR3 value while the thread runs.
    root: u64,
    /// Saved FPU/SSE registers while the thread is not running. In an
    /// `UnsafeCell` for the same reason as `Thread::rsp`.
    fpu: Box<UnsafeCell<FpuState>>,
    /// First user instruction and stack pointer.
    entry: (u64, u64),
}

struct Scheduler {
    /// Boxed so a thread's `rsp` field never moves while a raw pointer to
    /// it is used by the switch.
    threads: BTreeMap<ThreadId, Box<Thread>>,
    /// Ready threads, shared by every CPU (only `Ready` threads are here).
    ready: VecDeque<ThreadId>,
    next_id: u64,
    /// Per CPU: the running thread (`None`: the CPU does not schedule).
    current: [Option<ThreadId>; MAX_CPUS],
    /// Per CPU: its idle thread, never in `ready`, never blocks or exits;
    /// chosen when the current thread blocks or exits and nothing else is
    /// ready for this CPU.
    idle: [Option<ThreadId>; MAX_CPUS],
    /// Per CPU: the thread it just switched away from and why, for
    /// [`finish_switch`].
    prev: [Option<(ThreadId, Leave)>; MAX_CPUS],
    /// Per CPU: RSP0 while a thread without its own stack (boot or idle of
    /// an AP) runs: the bottom of a stack, right above its guard page.
    no_user_rsp0: [u64; MAX_CPUS],
}

static SCHED: IrqSpinLock<Option<Scheduler>> = IrqSpinLock::new(None);
static NEED_RESCHED: [AtomicBool; MAX_CPUS] = [const { AtomicBool::new(false) }; MAX_CPUS];
/// Ticks left in the running thread's quantum, per CPU (its priority sets
/// it at every switch). Only that CPU changes its own, with interrupts
/// disabled.
static TICKS_LEFT: [AtomicU8; MAX_CPUS] =
    [const { AtomicU8::new(Priority::Normal.ticks()) }; MAX_CPUS];
static SWITCHES: AtomicU64 = AtomicU64::new(0);
static TICKS: AtomicU64 = AtomicU64::new(0);
/// The kernel's page tables (CR3 for kernel threads), recorded by `init`.
static KERNEL_ROOT: AtomicU64 = AtomicU64::new(0);
/// CPUs that run threads (bit per index; bit 0 from `init`).
static SCHEDULING: AtomicU32 = AtomicU32::new(0);
/// CPUs sleeping in their idle loop, to wake when work arrives.
static IDLE: AtomicU32 = AtomicU32::new(0);
/// Per CPU: switches to a user thread (to show user code ran on an AP).
static USER_RUNS: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];

/// Errors from [`spawn`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SpawnError {
    /// [`init`] has not run.
    NotInitialised,
    /// No memory for the stack or the thread.
    OutOfMemory,
    /// A user entry point or stack outside the user half.
    BadUserAddress,
}

impl From<MapError> for SpawnError {
    fn from(_: MapError) -> Self {
        SpawnError::OutOfMemory
    }
}

/// Turns the code currently running (the boot thread) into thread 0.
pub fn init() {
    let mut guard = SCHED.lock();
    if guard.is_some() {
        return;
    }
    KERNEL_ROOT.store(cpu::read_cr3(), Ordering::Release);
    let mut threads = BTreeMap::new();
    threads.insert(
        ThreadId(0),
        Box::new(Thread {
            name: "boot",
            priority: Priority::Normal,
            state: State::Running,
            rsp: UnsafeCell::new(0),
            stack: None,
            kstack_top: 0,
            user: None,
            // The boot thread sets up per-CPU state (MSRs, CR4, the
            // interrupt controller) of the boot CPU: it must stay there.
            pinned: Some(0),
            wake_pending: AtomicBool::new(false),
        }),
    );
    let mut current = [None; MAX_CPUS];
    current[0] = Some(ThreadId(0));
    *guard = Some(Scheduler {
        threads,
        ready: VecDeque::new(),
        next_id: 1,
        current,
        idle: [None; MAX_CPUS],
        prev: [None; MAX_CPUS],
        no_user_rsp0: [0; MAX_CPUS],
    });
    drop(guard);
    SCHEDULING.fetch_or(1, Ordering::AcqRel);

    // The idle thread. Created like any thread, then taken out of the
    // ready queue: `schedule` only picks it when nothing else can run.
    if let Ok(id) = spawn("idle", idle_loop) {
        let mut guard = SCHED.lock();
        if let Some(s) = guard.as_mut() {
            s.ready.retain(|&t| t != id);
            s.idle[0] = Some(id);
            if let Some(t) = s.threads.get_mut(&id) {
                t.pinned = Some(0);
                if let Some(stack) = t.stack.as_ref() {
                    s.no_user_rsp0[0] = stack.bottom();
                }
            }
        }
    }
}

/// Turns the code an AP is running (its start-up context, on a kernel
/// stack whose guard page is right below `stack_bottom`) into that CPU's
/// idle thread and starts scheduling there. Called once per AP by `smp`,
/// after [`start_aps_scheduling`] (Phase 9c). Never returns on success;
/// returns (with interrupts off) if the AP could not be registered, so it
/// goes on serving IPIs (it is still a TLB shootdown target).
pub fn run_ap(index: usize, stack_bottom: u64) {
    cpu::disable_interrupts();
    let registered = {
        let mut guard = SCHED.lock();
        match guard.as_mut() {
            Some(s) if index != 0 && index < MAX_CPUS && s.current[index].is_none() => {
                let total = s.threads.len() + 1;
                let room = s.ready.try_reserve(total.saturating_sub(s.ready.len()));
                let id = ThreadId(s.next_id);
                room.is_ok() && {
                    s.next_id += 1;
                    s.threads.insert(
                        id,
                        Box::new(Thread {
                            name: "idle-ap",
                            priority: Priority::Normal,
                            state: State::Running,
                            rsp: UnsafeCell::new(0),
                            stack: None,
                            kstack_top: 0,
                            user: None,
                            pinned: Some(index),
                            wake_pending: AtomicBool::new(false),
                        }),
                    );
                    s.current[index] = Some(id);
                    s.idle[index] = Some(id);
                    s.no_user_rsp0[index] = stack_bottom;
                    true
                }
            }
            _ => false,
        }
    };
    if !registered {
        return;
    }
    // SAFETY: interrupts are off; this is the AP's own idle stack, whose
    // guard page turns a stray trap from ring 3 into a double fault.
    unsafe { gdt::set_kernel_stack(stack_bottom) };
    SCHEDULING.fetch_or(1 << index, Ordering::AcqRel);
    cpu::enable_interrupts();
    idle_loop();
    cpu::halt_forever();
}

/// Whether a ready thread may run on CPU `me`.
fn runnable_on(s: &Scheduler, id: ThreadId, me: usize) -> bool {
    s.threads
        .get(&id)
        .is_some_and(|t| t.pinned.is_none_or(|p| p == me))
}

/// Takes the first ready thread CPU `me` may run.
fn pick(s: &mut Scheduler, me: usize) -> Option<ThreadId> {
    let pos =
        (0..s.ready.len()).find(|&i| s.ready.get(i).is_some_and(|&id| runnable_on(s, id, me)))?;
    s.ready.remove(pos)
}

/// Queues `id` as ready and wakes the idle CPUs that could run it.
fn make_ready(s: &mut Scheduler, id: ThreadId) {
    if let Some(t) = s.threads.get_mut(&id) {
        t.state = State::Ready;
        let pinned = t.pinned;
        s.ready.push_back(id);
        let me = smp::this_cpu();
        let mut idle = IDLE.load(Ordering::Acquire) & !(1u32 << me);
        if let Some(p) = pinned {
            idle &= 1u32.checked_shl(p as u32).unwrap_or(0);
        }
        if idle != 0 {
            smp::kick(idle);
        }
    }
}

/// Body of the idle thread: run whatever becomes ready, otherwise sleep
/// until the next interrupt. The ready check and `sti; hlt` happen with
/// interrupts off, so a wake-up from an IRQ cannot slip in between and
/// leave the CPU asleep with work pending.
fn idle_loop() {
    loop {
        cpu::disable_interrupts();
        let me = smp::this_cpu();
        let bit = 1u32 << me;
        // Say we are idle *before* looking: work queued after the look
        // then sends us a kick, which ends the `hlt` below.
        IDLE.fetch_or(bit, Ordering::AcqRel);
        let work = SCHED
            .lock()
            .as_ref()
            .is_some_and(|s| s.ready.iter().any(|&id| runnable_on(s, id, me)));
        if work {
            IDLE.fetch_and(!bit, Ordering::AcqRel);
            cpu::enable_interrupts();
            yield_now();
        } else {
            cpu::enable_interrupts_and_halt();
            IDLE.fetch_and(!bit, Ordering::AcqRel);
        }
    }
}

/// Creates a kernel thread that runs `entry` and is queued as ready.
/// When `entry` returns, the thread exits.
pub fn spawn(name: &'static str, entry: fn()) -> Result<ThreadId, SpawnError> {
    spawn_with_priority(name, entry, Priority::Normal)
}

/// Creates a kernel thread with an explicit timer quantum.
pub fn spawn_with_priority(
    name: &'static str,
    entry: fn(),
    priority: Priority,
) -> Result<ThreadId, SpawnError> {
    spawn_inner(name, entry, None, true, priority)
}

/// Whether `rip`/`rsp` may start a user thread. Both must lie strictly
/// inside the user half, `[USER_MIN, USER_END)`: `iretq` to a
/// non-canonical RIP faults in ring 0 with the user GS base loaded (the
/// frame's CS is still the kernel's), and `USER_END` itself is the first
/// non-canonical address, so it is refused for RSP too. RSP must also be
/// above `USER_MIN` and 16-byte aligned. Refused here so the contract of
/// `enter_user` holds for every caller (security review, #91).
fn valid_user_entry(rip: u64, rsp: u64) -> bool {
    let user_half = USER_MIN..USER_END;
    user_half.contains(&rip) && user_half.contains(&rsp) && rsp > USER_MIN && rsp.is_multiple_of(16)
}

/// Boot check of `valid_user_entry` at its limits (no ring-3 entry).
pub fn user_entry_selftest() -> bool {
    let ok_rip = USER_MIN;
    let top = USER_END - 16;
    valid_user_entry(ok_rip, top)
        && valid_user_entry(USER_END - 1, top)
        && !valid_user_entry(ok_rip, USER_END) // exclusive upper limit
        && !valid_user_entry(USER_END, top)
        && !valid_user_entry(USER_MIN - 1, top)
        && !valid_user_entry(ok_rip, USER_MIN) // empty stack at the bottom
        && !valid_user_entry(ok_rip, top + 8) // misaligned
        && !valid_user_entry(ok_rip, !0xF) // kernel half
}

/// Creates a thread of `process` that starts running user code at `rip`
/// with stack `rsp` (both user-half addresses), and queues it as ready.
pub fn spawn_user(
    name: &'static str,
    process: Arc<Process>,
    rip: u64,
    rsp: u64,
) -> Result<ThreadId, SpawnError> {
    spawn_user_with(name, process, rip, rsp, true)
}

/// Like [`spawn_user`] but the thread is **parked**: it exists (stack,
/// FPU state, everything allocated) but does not run until [`unpark`].
/// `process_spawn` uses this to make spawning all-or-nothing: the only
/// step that can fail (allocation) happens before any handle moves, and a
/// parked thread that is never started is removed with [`discard_parked`].
pub fn spawn_user_parked(
    name: &'static str,
    process: Arc<Process>,
    rip: u64,
    rsp: u64,
) -> Result<ThreadId, SpawnError> {
    spawn_user_with(name, process, rip, rsp, false)
}

/// Lets a parked thread run. Returns whether it was parked.
pub fn unpark(id: ThreadId) -> bool {
    let mut guard = SCHED.lock();
    let Some(s) = guard.as_mut() else {
        return false;
    };
    if s.threads.get(&id).is_some_and(|t| t.state == State::Parked) {
        make_ready(s, id);
        true
    } else {
        false
    }
}

/// Removes a parked thread that never ran (its stack and process
/// reference are freed). Returns whether it was parked.
pub fn discard_parked(id: ThreadId) -> bool {
    let thread = {
        let mut guard = SCHED.lock();
        let Some(s) = guard.as_mut() else {
            return false;
        };
        if !s.threads.get(&id).is_some_and(|t| t.state == State::Parked) {
            return false;
        }
        s.threads.remove(&id)
    };
    // Dropped outside the scheduler lock (frees stack frames and maybe a
    // whole address space).
    drop(thread);
    true
}

fn spawn_user_with(
    name: &'static str,
    process: Arc<Process>,
    rip: u64,
    rsp: u64,
    run: bool,
) -> Result<ThreadId, SpawnError> {
    if !valid_user_entry(rip, rsp) {
        return Err(SpawnError::BadUserAddress);
    }
    let user = UserThread {
        root: process.root(),
        process,
        fpu: Box::new(UnsafeCell::new(FpuState::initial())),
        entry: (rip, rsp),
    };
    spawn_inner(name, user_thread_main, Some(user), run, Priority::Normal)
}

/// Kernel-side start of every user thread: leave for ring 3.
fn user_thread_main() {
    let entry = with_current(|t| t.user.as_ref().map(|u| u.entry)).flatten();
    let Some((rip, rsp)) = entry else {
        return;
    };
    cpu::disable_interrupts();
    // SAFETY: we are a user thread that `schedule` just switched to, so CR3
    // is our process's address space and TSS.RSP0 the top of our kernel
    // stack. `spawn_user` checked that `rip` is in the user half and `rsp`
    // a 16-aligned user-half stack top. Nothing on this kernel stack is
    // used again.
    unsafe { usermode::enter_user(rip, rsp) }
}

fn spawn_inner(
    name: &'static str,
    entry: fn(),
    user: Option<UserThread>,
    run: bool,
    priority: Priority,
) -> Result<ThreadId, SpawnError> {
    let frame = context::initial_frame(entry as *const () as usize as u64);
    let stack = KernelStack::new(&frame)?;
    let rsp = stack.top() - (context::INITIAL_FRAME_WORDS as u64) * 8;
    let thread = Box::new(Thread {
        name,
        priority,
        state: State::Parked,
        rsp: UnsafeCell::new(rsp),
        kstack_top: stack.top(),
        stack: Some(stack),
        user,
        pinned: None,
        wake_pending: AtomicBool::new(false),
    });
    let mut guard = SCHED.lock();
    let s = guard.as_mut().ok_or(SpawnError::NotInitialised)?;
    // Reserve, here in thread context, room in the ready queue for every
    // thread (each can be in it at most once). Then `wake` and the
    // preemption path, which run in interrupt handlers, never allocate
    // (review of #39/#40).
    let total = s.threads.len() + 1;
    if s.ready
        .try_reserve(total.saturating_sub(s.ready.len()))
        .is_err()
    {
        return Err(SpawnError::OutOfMemory);
    }
    let id = ThreadId(s.next_id);
    s.next_id += 1;
    s.threads.insert(id, thread);
    if run {
        make_ready(s, id);
    }
    Ok(id)
}

/// Gives the CPU to the next ready thread, if any.
pub fn yield_now() {
    schedule(Leave::Requeue);
}

/// Called by the timer interrupt handler (Codex's timer driver): requests a
/// reschedule at the end of the interrupt once the current quantum expires.
/// Called only on the scheduler CPU with interrupts disabled.
pub fn tick() {
    TICKS.fetch_add(1, Ordering::Relaxed);
    // Deadlines (`object_wait`) are checked by their own threads.
    crate::time::on_tick();
    let me = smp::this_cpu();
    use_tick(me);
    // Only the boot CPU has a timer: it passes the tick on to every other
    // CPU that runs threads, so a busy thread there is preempted too.
    // Idle CPUs need no preemption tick: work for them sends its own kick.
    let others = SCHEDULING.load(Ordering::Acquire) & !IDLE.load(Ordering::Acquire) & !(1u32 << me);
    if others != 0 {
        smp::kick(others);
    }
}

/// The reschedule IPI handler (Phase 9c): acknowledge first (the
/// in-service bit would hold back the next one while we run another
/// thread), then switch if allowed, like after a timer interrupt.
///
/// For a CPU running a thread it is the boot CPU's tick passed on, so it
/// counts against the quantum. For an idle CPU it means "work was queued":
/// always switch.
pub(crate) fn on_resched_ipi() {
    crate::arch::x86_64::ipi::eoi();
    let me = smp::this_cpu();
    if IDLE.load(Ordering::Acquire) & (1u32 << me) != 0 {
        if let Some(flag) = NEED_RESCHED.get(me) {
            flag.store(true, Ordering::Release);
        }
    } else {
        use_tick(me);
    }
    preempt_if_requested();
}

/// One tick of CPU `me`'s quantum; requests a switch when it runs out.
/// Interrupts disabled (a timer or IPI handler, or a test with IF = 0).
fn use_tick(me: usize) {
    let (Some(left), Some(flag)) = (TICKS_LEFT.get(me), NEED_RESCHED.get(me)) else {
        return;
    };
    let remaining = left.load(Ordering::Relaxed).saturating_sub(1);
    left.store(remaining, Ordering::Relaxed);
    if remaining == 0 {
        flag.store(true, Ordering::Release);
    }
}

/// This CPU's remaining quantum (for the priority self-test). Interrupts
/// disabled, so the answer is about the CPU the caller is on.
#[cfg(feature = "selftest-sched-priority")]
fn ticks_left_here() -> u8 {
    TICKS_LEFT
        .get(smp::this_cpu())
        .map_or(0, |t| t.load(Ordering::Relaxed))
}

/// Lets every AP that serves IPIs join the scheduler: each turns its
/// start-up context into its idle thread and starts taking ready threads.
/// Returns how many CPUs run threads afterwards (waits up to ~1 s).
pub fn start_aps_scheduling() -> usize {
    smp::release_aps_to_scheduler();
    let wanted = smp::ipi_targets().count_ones();
    let start = cpu::rdtsc();
    while SCHEDULING.load(Ordering::Acquire).count_ones() < wanted
        && cpu::rdtsc().wrapping_sub(start) < 5_000_000_000
    {
        crate::arch::x86_64::tlb::poll();
        core::hint::spin_loop();
    }
    SCHEDULING.load(Ordering::Acquire).count_ones() as usize
}

/// CPUs that run threads, as a bitmask by index.
pub fn scheduling_cpus() -> u32 {
    SCHEDULING.load(Ordering::Acquire)
}

/// Switches to a user thread so far, per CPU.
pub fn user_runs(cpu_index: usize) -> u64 {
    USER_RUNS
        .get(cpu_index)
        .map_or(0, |c| c.load(Ordering::Relaxed))
}

/// Runs `f` on the current CPU's running thread, under the scheduler lock.
///
/// The CPU index is read **after** taking the lock, which turns interrupts
/// off: read before, a preemption in between could move this thread to
/// another CPU and hand it that CPU's thread (another process's handles;
/// security review of 9c). The same holds for every `this_cpu()` in code
/// that can migrate.
fn with_current<R>(f: impl FnOnce(&Thread) -> R) -> Option<R> {
    let guard = SCHED.lock();
    let me = smp::this_cpu();
    guard
        .as_ref()
        .and_then(|s| {
            s.current
                .get(me)
                .copied()
                .flatten()
                .and_then(|id| s.threads.get(&id))
        })
        .map(|t| f(t))
}

/// Number of timer ticks so far (0 if no timer drives the scheduler).
pub fn ticks() -> u64 {
    TICKS.load(Ordering::Relaxed)
}

/// The process the running thread belongs to, if it is a user thread.
/// Lock-free apart from the scheduler lock; no allocation (safe in IRQ).
pub fn current_process() -> Option<Arc<Process>> {
    with_current(|t| t.user.as_ref().map(|u| Arc::clone(&u.process))).flatten()
}

/// Called by the interrupt core after the handler and the EOI, with
/// interrupts disabled. Switches if a reschedule was requested and no plain
/// spinlock is held (otherwise the request stays pending).
pub(crate) fn preempt_if_requested() {
    let Some(flag) = NEED_RESCHED.get(smp::this_cpu()) else {
        return;
    };
    if preempt::enabled() && flag.swap(false, Ordering::AcqRel) {
        schedule(Leave::Requeue);
    }
}

/// Number of context switches so far.
pub fn switches() -> u64 {
    SWITCHES.load(Ordering::Relaxed)
}

/// Identifier of the running thread.
pub fn current() -> ThreadId {
    // Index read under the lock (interrupts off): see `with_current`.
    let guard = SCHED.lock();
    let me = smp::this_cpu();
    guard
        .as_ref()
        .and_then(|s| s.current.get(me).copied().flatten())
        .unwrap_or(ThreadId(0))
}

/// Whether thread `id` is currently blocked (for tests and diagnostics).
pub fn is_blocked(id: ThreadId) -> bool {
    SCHED
        .lock()
        .as_ref()
        .and_then(|s| s.threads.get(&id))
        .is_some_and(|t| t.state == State::Blocked)
}

/// Number of threads that exist (running, ready or not yet reaped),
/// including the idle thread.
pub fn thread_count() -> usize {
    SCHED.lock().as_ref().map_or(0, |s| s.threads.len())
}

/// First Rust code of every new thread, called by the assembly trampoline
/// with the entry function placed by `spawn` (in RDI, as the C ABI passes a
/// pointer-sized argument; `fn()` is a non-null function pointer).
// `fn()` is a plain, non-null code pointer: the assembly only moves it
// (r12 -> rdi) and it is only *called* from Rust, with the Rust ABI.
#[allow(improper_ctypes_definitions)]
pub extern "C" fn thread_start(entry: fn()) -> ! {
    // A new thread starts inside `schedule`'s critical section, with
    // interrupts disabled: first settle the thread this CPU left, then
    // it is a normal running thread.
    finish_switch();
    cpu::enable_interrupts();
    entry();
    exit()
}

/// Ends the current thread. Its stack is freed later, by another thread.
///
/// Panics if no other thread is ready (the boot/idle thread must never
/// exit): stopping silently with interrupts off would hide the bug.
pub fn exit() -> ! {
    schedule(Leave::Die);
    panic!("sched: the last runnable thread exited");
}

/// Blocks the current thread until [`wake`] is called for it. Returns
/// `false` without blocking if no other thread is ready to run (the caller
/// should then idle with interrupts on and retry: see `WaitQueue`).
///
/// Must be called with interrupts disabled, right after registering the
/// thread on a wait queue. A wake-up from another CPU between the
/// registration and the switch is not lost: `wake` marks the thread
/// (`wake_pending`) and this returns `true` without blocking (Phase 9c).
pub(crate) fn block_current() -> bool {
    schedule(Leave::Block)
}

/// Makes a blocked thread ready again. Returns whether it was blocked
/// (waking a running, ready or dead thread does nothing). Safe to call from
/// interrupt handlers.
pub(crate) fn wake(id: ThreadId) -> bool {
    let mut guard = SCHED.lock();
    let Some(s) = guard.as_mut() else {
        return false;
    };
    match s.threads.get(&id).map(|t| t.state) {
        Some(State::Blocked) => {
            make_ready(s, id);
            true
        }
        // Not blocked *yet*: it registered on a wait queue and is about to
        // block, on its own CPU, after our waker published the data. Keep
        // the wake-up so its block returns at once (Phase 9c). Through a
        // shared reference: a `Switching` thread's CPU may be writing its
        // registers right now.
        Some(State::Running | State::Switching) => {
            if let Some(t) = s.threads.get(&id) {
                t.wake_pending.store(true, Ordering::Release);
            }
            true
        }
        _ => false,
    }
}

/// Picks the next thread and switches to it; `how` says what happens to the
/// current one. Returns whether a switch happened (`false` when nothing
/// else is ready), or, for a block with a wake-up already pending, `true`
/// without switching (the caller re-checks its condition).
fn schedule(how: Leave) -> bool {
    // A cooperative switch with a lock held would carry that lock (and the
    // "no preemption" state) into another thread: forbid it. The
    // preemption path already checks this before calling us.
    let were_enabled = cpu::interrupts_enabled();
    // Interrupts stay off from here until the switch is complete. Because
    // they are already off when the lock is taken, dropping the guard below
    // does not re-enable them. Off *before* the check and the CPU index, so
    // both are about this CPU (no migration in between).
    cpu::disable_interrupts();
    assert!(
        preempt::enabled(),
        "sched: context switch while holding a spinlock"
    );
    let me = smp::this_cpu();

    let (save, resume, next_env, save_fpu) = {
        let mut guard = SCHED.lock();
        let Some(s) = guard.as_mut() else {
            drop(guard);
            restore(were_enabled);
            return false;
        };
        let Some(cur) = s.current.get(me).copied().flatten() else {
            drop(guard);
            restore(were_enabled);
            return false;
        };
        if s.idle[me] == Some(cur) {
            // The idle thread only ever yields; it must not block or exit.
            assert!(
                how == Leave::Requeue,
                "sched: idle thread tried to block/exit"
            );
        }
        if how == Leave::Block
            && let Some(t) = s.threads.get(&cur)
            && t.wake_pending.swap(false, Ordering::AcqRel)
        {
            // Woken before it could block: do not sleep.
            drop(guard);
            restore(were_enabled);
            return true;
        }
        // Blocking or exiting with nothing ready falls back to the idle
        // thread; a plain yield with nothing ready just keeps running.
        let fallback = if how == Leave::Requeue {
            None
        } else {
            s.idle[me]
        };
        let Some(next) = pick(s, me).or(fallback) else {
            // Keep running: start a new quantum if this one ran out.
            if let Some(left) = TICKS_LEFT.get(me)
                && left.load(Ordering::Relaxed) == 0
                && let Some(thread) = s.threads.get(&cur)
            {
                left.store(thread.priority.ticks(), Ordering::Relaxed);
            }
            drop(guard);
            restore(were_enabled);
            return false;
        };
        s.current[me] = Some(next);
        s.prev[me] = Some((cur, how));
        if s.idle[me] == Some(cur) {
            // The idle thread can be switched away from inside an
            // interrupt handler, before its own loop clears the bit.
            IDLE.fetch_and(!(1u32 << me), Ordering::AcqRel);
        }

        // The thread we leave stays in the table, marked `Switching`, until
        // `finish_switch` (on the next thread) settles it: until then its
        // registers are not saved and no other CPU may take it.
        let (save, save_fpu) = match s.threads.get_mut(&cur) {
            Some(t) => {
                t.state = State::Switching;
                let fpu = match (how, t.user.as_ref()) {
                    (Leave::Requeue | Leave::Block, Some(u)) => u.fpu.get(),
                    _ => core::ptr::null_mut(),
                };
                (t.rsp.get(), fpu)
            }
            None => (core::ptr::null_mut(), core::ptr::null_mut()),
        };
        let mut next_env = SwitchEnv {
            priority: Priority::Normal,
            kstack_top: s.no_user_rsp0[me],
            root: KERNEL_ROOT.load(Ordering::Acquire),
            fpu: core::ptr::null(),
        };
        let resume = match s.threads.get_mut(&next) {
            Some(t) => {
                t.state = State::Running;
                next_env.priority = t.priority;
                if t.kstack_top != 0 {
                    next_env.kstack_top = t.kstack_top;
                }
                if let Some(u) = t.user.as_ref() {
                    next_env.root = u.root;
                    next_env.fpu = u.fpu.get().cast_const();
                }
                // SAFETY: `next` was `Ready` (or this CPU's idle, not
                // running): nobody writes its saved RSP now (only its own
                // switch away does, and it is not running), and we hold the
                // scheduler lock.
                unsafe { *t.rsp.get() }
            }
            None => 0,
        };
        (save, resume, next_env, save_fpu)
    };

    if save.is_null() || resume == 0 {
        // Inconsistent bookkeeping is a kernel bug; refuse to jump anywhere.
        panic!("sched: corrupted thread table");
    }
    if let (Some(left), Some(flag)) = (TICKS_LEFT.get(me), NEED_RESCHED.get(me)) {
        left.store(next_env.priority.ticks(), Ordering::Relaxed);
        flag.store(false, Ordering::Relaxed);
    }
    SWITCHES.fetch_add(1, Ordering::Relaxed);

    if !save_fpu.is_null() {
        // SAFETY: `save_fpu` points into the boxed `UserThread` of the
        // current thread, which stays in the thread table (state
        // `Switching`: nobody else runs, frees or reaps it until
        // `finish_switch`, which only runs after this switch).
        usermode::fpu_save(unsafe { &mut *save_fpu });
    }
    // SAFETY: interrupts are off; the value is the next thread's own
    // kernel stack top, or (a thread with no stack of its own, which never
    // enters ring 3) the bottom of this CPU's idle stack, whose guard page
    // turns a stray trap from ring 3 into a double fault instead of a
    // write to reused memory. It goes into this CPU's TSS.
    unsafe { gdt::set_kernel_stack(next_env.kstack_top) };
    if next_env.root != 0 && cpu::read_cr3() != next_env.root {
        // Record it first: an address space is only freed when no CPU has
        // it loaded (`smp::root_in_use`).
        smp::note_root(next_env.root);
        // SAFETY: the root is either the kernel's page tables or a live
        // process's (kept alive by the next thread's `Arc<Process>`), and
        // every address space shares the kernel half, so the code, this
        // stack and every kernel object stay mapped across the switch.
        // Loading another root also drops every non-global TLB entry of the
        // previous one: a CPU only caches the space it has loaded.
        unsafe { cpu::write_cr3(next_env.root) };
    }
    if !next_env.fpu.is_null() {
        if let Some(c) = USER_RUNS.get(me) {
            c.fetch_add(1, Ordering::Relaxed);
        }
        // A user thread runs next: no data selector set by another process
        // may survive into it (covert channel; security review).
        usermode::reset_user_selectors();
        // SAFETY: points into the boxed `UserThread` of the next thread,
        // which cannot be freed before it runs (it is `Running` on us).
        usermode::fpu_restore(unsafe { &*next_env.fpu });
    }

    // SAFETY: interrupts are disabled. `save` points into the live boxed
    // `Thread` we are leaving, which stays in the table (`Switching`)
    // until `finish_switch` runs on the next thread, after this switch has
    // stored the RSP. `resume` is the saved RSP of a thread suspended by
    // `switch` (its `finish_switch` already ran, so it is complete) or a
    // fresh stack built by `spawn`; that thread is `Running` for this CPU
    // only, so no other CPU resumes it.
    unsafe { context::switch(save, resume) };

    // Resumed: some CPU switched back to us. Settle the thread it left.
    finish_switch();
    restore(were_enabled);
    true
}

/// Run by a thread right after it was switched to (end of [`schedule`], or
/// [`thread_start`] for a new one), with interrupts off: the thread this
/// CPU left has its registers saved now, so it can be queued again,
/// blocked, or freed (a dying thread's stack is no longer in use).
fn finish_switch() {
    let me = smp::this_cpu();
    let reap = {
        let mut guard = SCHED.lock();
        let Some(s) = guard.as_mut() else {
            return;
        };
        let Some((prev, how)) = s.prev.get_mut(me).and_then(Option::take) else {
            return;
        };
        match how {
            Leave::Die => s.threads.remove(&prev),
            Leave::Requeue => {
                if s.idle[me] == Some(prev) {
                    if let Some(t) = s.threads.get_mut(&prev) {
                        t.state = State::Ready;
                    }
                } else {
                    make_ready(s, prev);
                }
                None
            }
            Leave::Block => {
                let pending = s
                    .threads
                    .get(&prev)
                    .is_some_and(|t| t.wake_pending.swap(false, Ordering::AcqRel));
                if pending {
                    make_ready(s, prev);
                } else if let Some(t) = s.threads.get_mut(&prev) {
                    t.state = State::Blocked;
                }
                None
            }
        }
    };
    // Outside the lock: freeing a stack unmaps it (TLB shootdown), and the
    // last thread of a process frees its address space.
    drop(reap);
}

/// What the next thread needs from the CPU besides its stack.
struct SwitchEnv {
    priority: Priority,
    kstack_top: u64,
    root: u64,
    fpu: *const FpuState,
}

fn restore(were_enabled: bool) {
    if were_enabled {
        cpu::enable_interrupts();
    }
}

/// Boot self-test of cooperative scheduling: two threads ping-pong with
/// `yield_now` and exit; the boot thread waits for them. Returns the
/// average cost of one switch in TSC cycles, or `None` on failure.
pub fn selftest() -> Option<u64> {
    static ROUNDS_DONE: AtomicU64 = AtomicU64::new(0);
    static EXITED: AtomicU64 = AtomicU64::new(0);
    const ROUNDS: u64 = 1000;
    fn worker() {
        for _ in 0..ROUNDS {
            ROUNDS_DONE.fetch_add(1, Ordering::Relaxed);
            yield_now();
        }
        EXITED.fetch_add(1, Ordering::Release);
    }

    let threads_before = thread_count();
    let switches_before = switches();
    let start = cpu::rdtsc();
    spawn("selftest-a", worker).ok()?;
    spawn("selftest-b", worker).ok()?;
    let mut spins = 0u64;
    while EXITED.load(Ordering::Acquire) < 2 && spins < 10_000_000 {
        yield_now();
        spins += 1;
    }
    let cycles = cpu::rdtsc().saturating_sub(start);
    let switched = switches().saturating_sub(switches_before);
    // One more round so the dead threads are reaped.
    yield_now();
    yield_now();
    let ok = EXITED.load(Ordering::Acquire) == 2
        && ROUNDS_DONE.load(Ordering::Relaxed) == 2 * ROUNDS
        && thread_count() == threads_before
        && current() == ThreadId(0)
        && switched >= 2 * ROUNDS;
    ok.then(|| cycles / switched.max(1))
}

/// Name of the running thread (for logs).
pub fn current_name() -> &'static str {
    with_current(|t| t.name).unwrap_or("?")
}
