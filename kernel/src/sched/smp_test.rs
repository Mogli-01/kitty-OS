//! Boot self-tests of scheduling on several CPUs (Phase 9c). Safe Rust.
//!
//! - **Preemption everywhere:** more busy threads than CPUs, each spinning
//!   until told to stop without ever yielding. They can only all start if
//!   every CPU preempts its busy thread: the boot CPU by its timer, the
//!   APs by the tick it passes on (`VECTOR_RESCHED`). Only with a timer:
//!   without one nothing preempts, and the busy threads would keep every
//!   CPU (the boot thread, pinned to CPU 0, included) forever.
//! - **Wake-ups across CPUs:** two threads hand a counter back and forth
//!   through two wait queues. One lost wake-up stops the hand-off.

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use super::{IDLE, SCHED, WaitQueue, spawn, switches, ticks, yield_now};
use crate::arch::x86_64::{cpu, gdt::MAX_CPUS, smp, tlb};
use crate::console::debug_print;

/// What [`run`] measured.
#[derive(Clone, Copy, Debug)]
pub struct SmpSchedReport {
    /// CPUs that ran at least one test thread.
    pub cpus_used: u32,
    /// Busy threads that started (all of them, if the test passed); 0 if
    /// the preemption test was skipped (no timer).
    pub busy_threads: u32,
    /// Hand-offs done in the wake-up test.
    pub handoffs: u64,
}

const HANDOFFS: u64 = 2000;
/// Limits for runs with a scheduler timer, plus a TSC fallback when the
/// timer is absent or guest time stops progressing.
const TIMEOUT_MS: u64 = 5_000;
const TIMED_WATCHDOG_CYCLES: u64 = 40_000_000_000;
const UNTIMED_WATCHDOG_CYCLES: u64 = 20_000_000_000;

static STOP: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicU32 = AtomicU32::new(0);
static EXITED: AtomicU32 = AtomicU32::new(0);
static RAN_ON: AtomicU32 = AtomicU32::new(0);

fn note_cpu() {
    RAN_ON.fetch_or(1 << smp::this_cpu(), Ordering::Relaxed);
}

fn busy() {
    STARTED.fetch_add(1, Ordering::AcqRel);
    // No `spin_loop()` (PAUSE) here: under QEMU 8.2's TCG every PAUSE
    // leaves the CPU loop and retakes QEMU's global lock, so several CPUs
    // spinning on it starve a halted CPU (and the timer) of that lock for
    // seconds; a TLB shootdown then waited over 14e9 cycles in CI. These
    // threads only exist to hold a CPU; plain loads do that.
    while !STOP.load(Ordering::Acquire) {
        note_cpu();
    }
    EXITED.fetch_add(1, Ordering::AcqRel);
}

static TURN: AtomicU64 = AtomicU64::new(0);
static QUEUES: [WaitQueue; 2] = [WaitQueue::new(), WaitQueue::new()];
static PLAYERS_DONE: AtomicU32 = AtomicU32::new(0);

fn player(side: u64) {
    loop {
        let index = side as usize;
        QUEUES[index].wait_until(|| {
            let t = TURN.load(Ordering::Acquire);
            t >= HANDOFFS || t % 2 == side
        });
        note_cpu();
        let t = TURN.load(Ordering::Acquire);
        if t >= HANDOFFS {
            break;
        }
        TURN.store(t + 1, Ordering::Release);
        QUEUES[1 - index].wake_all();
    }
    QUEUES[1 - side as usize].wake_all();
    PLAYERS_DONE.fetch_add(1, Ordering::AcqRel);
}

fn even() {
    player(0);
}

fn odd() {
    player(1);
}

/// Waits (yielding) until `done` or the timeout. Thread context only.
fn wait_for(timer: bool, mut done: impl FnMut() -> bool) -> bool {
    let deadline = if timer {
        crate::time::monotonic_ms().map(|now| now.saturating_add(TIMEOUT_MS))
    } else {
        None
    };
    let watchdog = if deadline.is_some() {
        TIMED_WATCHDOG_CYCLES
    } else {
        UNTIMED_WATCHDOG_CYCLES
    };
    let start = cpu::rdtsc();
    while !done() {
        if cpu::rdtsc().wrapping_sub(start) >= watchdog
            || deadline.is_some_and(|deadline| {
                crate::time::monotonic_ms().is_some_and(|now| now >= deadline)
            })
        {
            // A worker can finish after the condition check, including
            // while this CPU is descheduled. Confirm its state at the
            // deadline before reporting that progress stopped.
            return done();
        }
        yield_now();
        if deadline.is_some() && !done() {
            // Let the virtual timer and other CPUs run even when the host
            // cannot give all vCPUs time at once. The periodic interrupt
            // wakes this thread to check the condition again.
            cpu::enable_interrupts_and_halt();
        }
    }
    true
}

/// Captures the scheduler without waiting for its lock. Print after dropping
/// the guard so a slow serial port cannot hold up the other CPUs.
fn timeout(cause: &'static str, expected_workers: u32) -> &'static str {
    let pending = tlb::pending_request();
    let mut running = [None; MAX_CPUS];
    let queues = SCHED.try_lock().and_then(|guard| {
        let scheduler = guard.as_ref()?;
        for (cpu, slot) in running.iter_mut().enumerate() {
            if let Some(id) = scheduler.current[cpu]
                && let Some(thread) = scheduler.threads.get(&id)
            {
                *slot = Some((thread.name, thread.state, scheduler.prev[cpu].is_some()));
            }
        }
        Some((scheduler.ready.len(), scheduler.threads.len()))
    });
    debug_print(format_args!(
        "[sched] SMP timeout: started={}/{} exited={} turn={} players_done={} ticks={} switches={} idle={:#x} pending_tlb={:?}\n",
        STARTED.load(Ordering::Acquire),
        expected_workers,
        EXITED.load(Ordering::Acquire),
        TURN.load(Ordering::Acquire),
        PLAYERS_DONE.load(Ordering::Acquire),
        ticks(),
        switches(),
        IDLE.load(Ordering::Acquire),
        pending,
    ));
    if let Some((ready, threads)) = queues {
        debug_print(format_args!(
            "[sched] SMP timeout: {ready} ready, {threads} threads\n"
        ));
        for (cpu, thread) in running.into_iter().enumerate() {
            if let Some((name, state, switching)) = thread {
                debug_print(format_args!(
                    "[sched] SMP timeout: CPU {cpu} {name} {state:?} previous_switch_pending={switching}\n"
                ));
            }
        }
    } else {
        debug_print(format_args!(
            "[sched] SMP timeout: scheduler state unavailable\n"
        ));
    }
    cause
}

/// Runs both tests with `cpus` CPUs scheduling (the preemption test only
/// if `timer`). Thread context, interrupts on, from the boot thread.
pub fn run(cpus: u32, timer: bool) -> Result<SmpSchedReport, &'static str> {
    let busy_threads = if timer { (2 * cpus).max(2) } else { 0 };
    for _ in 0..busy_threads {
        spawn("smp-busy", busy).map_err(|_| "could not spawn a busy thread")?;
    }
    let t0 = cpu::rdtsc();
    let all_started = wait_for(timer, || STARTED.load(Ordering::Acquire) >= busy_threads);
    let t1 = cpu::rdtsc();
    STOP.store(true, Ordering::Release);
    let all_exited =
        all_started && wait_for(timer, || EXITED.load(Ordering::Acquire) >= busy_threads);
    let t2 = cpu::rdtsc();
    // Measurement (serial only): how far each phase is from the timeout.
    let (shootdowns, waited, longest) = tlb::wait_stats();
    debug_print(format_args!(
        "[sched] SMP busy phase: start {} cycles, exit {} cycles; TLB: {} shootdowns, initiators waited {} cycles, longest {}\n",
        t1.wrapping_sub(t0),
        t2.wrapping_sub(t1),
        shootdowns,
        waited,
        longest
    ));
    if !all_started {
        return Err(timeout(
            "busy threads did not all start (a CPU was not preempted)",
            busy_threads,
        ));
    }
    if !all_exited {
        return Err(timeout("busy threads did not all exit", busy_threads));
    }

    spawn("smp-even", even).map_err(|_| "could not spawn a player")?;
    spawn("smp-odd", odd).map_err(|_| "could not spawn a player")?;
    if !wait_for(timer, || PLAYERS_DONE.load(Ordering::Acquire) >= 2) {
        return Err(timeout(
            "the cross-CPU hand-off stopped (lost wake-up)",
            busy_threads,
        ));
    }
    let handoffs = TURN.load(Ordering::Acquire);
    if handoffs != HANDOFFS {
        return Err("the hand-off counter is wrong");
    }
    let cpus_used = RAN_ON.load(Ordering::Acquire).count_ones();
    if cpus > 1 && cpus_used < 2 {
        return Err("test threads never ran on a second CPU");
    }
    Ok(SmpSchedReport {
        cpus_used,
        busy_threads,
        handoffs,
    })
}
