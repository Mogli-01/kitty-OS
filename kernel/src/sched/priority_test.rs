//! Verify quantum expiry through the scheduler's normal tick and switch paths.

use core::sync::atomic::{AtomicBool, Ordering};

use super::{Priority, TICKS_LEFT, current, preempt_if_requested, spawn, spawn_with_priority};
use super::{switches, thread_count, tick, yield_now};
use crate::arch::x86_64::cpu;

static HIGH_READY: AtomicBool = AtomicBool::new(false);
static NORMAL_RAN: AtomicBool = AtomicBool::new(false);
static PASSED: AtomicBool = AtomicBool::new(false);

fn normal() {
    while !HIGH_READY.load(Ordering::Relaxed) {
        yield_now();
    }
    NORMAL_RAN.store(true, Ordering::Relaxed);
}

fn high() {
    // Acquire a fresh dispatch, then keep hardware ticks out of the two
    // controlled steps. If a timer tick already arrived, take another turn.
    for _ in 0..32 {
        cpu::disable_interrupts();
        if TICKS_LEFT.load(Ordering::Relaxed) == Priority::High.ticks() {
            let id = current();
            let before = switches();
            HIGH_READY.store(true, Ordering::Relaxed);
            tick();
            preempt_if_requested();
            let kept_cpu = switches() == before && current() == id;
            tick();
            preempt_if_requested();
            let normal_ran = NORMAL_RAN.load(Ordering::Relaxed);
            PASSED.store(
                kept_cpu && switches() > before && normal_ran,
                Ordering::Relaxed,
            );
            cpu::enable_interrupts();
            return;
        }
        cpu::enable_interrupts();
        yield_now();
    }
    // Let the other test thread exit so the caller can report the failure.
    HIGH_READY.store(true, Ordering::Relaxed);
}

pub fn run() -> bool {
    let baseline = thread_count();
    cpu::disable_interrupts();
    let started = spawn_with_priority("test-priority-high", high, Priority::High)
        .and_then(|_| spawn("test-priority-normal", normal));
    cpu::enable_interrupts();
    if started.is_err() {
        return false;
    }
    for _ in 0..1024 {
        yield_now();
        if thread_count() == baseline {
            return PASSED.load(Ordering::Relaxed);
        }
    }
    false
}
