//! Preemption guard (Phase 5).
//!
//! Preempting a thread while it holds a plain `SpinLock` would be a
//! deadlock on one CPU: the next thread could spin forever on that lock
//! while its owner is not running. Every held `SpinLock` increments this
//! counter, and the scheduler only preempts when it is zero. (An
//! `IrqSpinLock` disables interrupts, so the timer cannot preempt its
//! holder in the first place.)
//!
//! One counter per CPU (Phase 9c): a lock held on one CPU says nothing
//! about another. A holder never changes CPU: it cannot be preempted (that
//! is the point), and a cooperative switch with a lock held panics.

use core::sync::atomic::{AtomicU32, Ordering};

use crate::arch::x86_64::gdt::MAX_CPUS;
use crate::arch::x86_64::{cpu, smp};

static HELD: [AtomicU32; MAX_CPUS] = [const { AtomicU32::new(0) }; MAX_CPUS];

/// Runs `f` on this CPU's counter with interrupts off, so the CPU index
/// and the access are about the same CPU: with interrupts on, a
/// preemption between them could move the thread and touch another CPU's
/// counter (security review of 9c).
fn with_mine<R>(f: impl FnOnce(&AtomicU32) -> R) -> R {
    let were_enabled = cpu::interrupts_enabled();
    cpu::disable_interrupts();
    let r = f(HELD.get(smp::this_cpu()).unwrap_or(&HELD[0]));
    if were_enabled {
        cpu::enable_interrupts();
    }
    r
}

pub(super) fn acquire() {
    with_mine(|c| c.fetch_add(1, Ordering::Acquire));
}

pub(super) fn release() {
    with_mine(|c| c.fetch_sub(1, Ordering::Release));
}

/// Whether the current context may be preempted (no plain spinlock held
/// on this CPU).
pub fn enabled() -> bool {
    with_mine(|c| c.load(Ordering::Acquire) == 0)
}
