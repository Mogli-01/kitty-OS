//! Phase 9b: TLB shootdown.
//!
//! Each CPU caches translations in its own TLB, and `invlpg` only clears
//! the local one. When the kernel removes a mapping it must make every
//! other CPU forget it **before** the frame is reused; otherwise a CPU
//! could keep writing to a frame that now belongs to someone else (a
//! use-after-free done by the hardware).
//!
//! Protocol (one request at a time):
//! 1. take `BUSY` (while waiting for it, serve requests from others);
//! 2. publish the address and the target mask, then a new **generation**
//!    number (Release), and send each target a [`VECTOR_TLB`] IPI;
//! 3. wait until every target's `ACK[cpu]` reached that generation, with
//!    a timeout that panics: going on with a stale TLB somewhere would be
//!    a memory-safety bug;
//! 4. release `BUSY`.
//!
//! Acks are per CPU and numbered (monotonic `fetch_max`), not bits in a
//! shared mask: a nested `poll` that finished request *n* can never
//! acknowledge request *n + 1* by mistake (security review of 9b).
//!
//! A target flushes in the IPI handler **or** in [`poll`], which every
//! spinlock calls while it spins. That breaks the classic deadlock: the
//! initiator often holds an `IrqSpinLock` (the kernel address space) while
//! it waits, and a target spinning on that same lock with interrupts off
//! would never take the IPI.

use core::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

use super::gdt::MAX_CPUS;

use super::ipi::{self, VECTOR_TLB};
use super::{cpu, smp};

/// "Flush everything" instead of one page.
const FULL_FLUSH: u64 = u64::MAX;
/// A few seconds at any realistic TSC rate.
const TIMEOUT_CYCLES: u64 = 20_000_000_000;

static BUSY: AtomicBool = AtomicBool::new(false);
static ADDRESS: AtomicU64 = AtomicU64::new(0);
/// CPUs that must flush the current request (bit per index).
static TARGETS: AtomicU32 = AtomicU32::new(0);
/// Number of the current request (0: none yet).
static GENERATION: AtomicU64 = AtomicU64::new(0);
/// TSC at publication, used by the boot self-test's timeout report.
static PUBLISHED_AT: AtomicU64 = AtomicU64::new(0);
/// `ACK[i]`: newest request CPU `i` has flushed for.
static ACK: [AtomicU64; MAX_CPUS] = [const { AtomicU64::new(0) }; MAX_CPUS];
static SHOOTDOWNS: AtomicU64 = AtomicU64::new(0);

/// Makes every other CPU drop its TLB entry for the page at `virt` (the
/// caller already cleared the entry and flushed its own TLB). Returns at
/// once on a single CPU.
pub fn shootdown_page(virt: u64) {
    shootdown(virt & !0xFFF);
}

/// Like [`shootdown_page`] for the whole TLB (non-global entries; global
/// ones are dropped too, see `flush`).
pub fn shootdown_all() {
    shootdown(FULL_FLUSH);
}

fn shootdown(address: u64) {
    if cfg!(feature = "selftest-tlb-stale") {
        return; // test only: prove the TLB self-test catches a missing flush
    }
    // Interrupts off for the whole request, and before the CPU index (no
    // migration: this CPU must not be among the targets). Also, an
    // interrupt handler on this CPU that unmaps something (a dead thread's
    // stack) would otherwise spin on `BUSY`, held by the code it
    // interrupted, forever.
    let were_enabled = cpu::interrupts_enabled();
    cpu::disable_interrupts();
    let me = smp::this_cpu();
    let targets = smp::ipi_targets() & !(1u32 << me);
    if targets == 0 {
        if were_enabled {
            cpu::enable_interrupts();
        }
        return;
    }
    while BUSY
        .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        poll_here();
        core::hint::spin_loop();
    }
    ADDRESS.store(address, Ordering::Relaxed);
    TARGETS.store(targets, Ordering::Relaxed);
    PUBLISHED_AT.store(cpu::rdtsc(), Ordering::Relaxed);
    // Release: a target that sees this generation also sees the address
    // and targets above (and the cleared PTE before them).
    let generation = GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    for cpu_index in 0..MAX_CPUS {
        if targets & (1 << cpu_index) != 0 {
            ipi::send(cpu_index, VECTOR_TLB);
        }
    }
    let start = cpu::rdtsc();
    let acked = || {
        (0..MAX_CPUS)
            .filter(|i| targets & (1 << i) != 0)
            .all(|i| ACK[i].load(Ordering::Acquire) >= generation)
    };
    while !acked() {
        if cpu::rdtsc().wrapping_sub(start) > TIMEOUT_CYCLES {
            panic!("TLB shootdown timed out (a CPU did not answer)");
        }
        core::hint::spin_loop();
    }
    SHOOTDOWNS.fetch_add(1, Ordering::Relaxed);
    BUSY.store(false, Ordering::Release);
    if were_enabled {
        cpu::enable_interrupts();
    }
}

/// Serves a pending request for this CPU, if any. Cheap (two atomic loads
/// when there is nothing to do), lock-free, safe in any context: called
/// from the IPI handler and from every spinlock's wait loop. Runs with
/// interrupts off, so it cannot be interrupted by itself (or, later,
/// migrated to another CPU) between reading the request and acking it.
pub fn poll() {
    if GENERATION.load(Ordering::Acquire) == 0 {
        return;
    }
    // Interrupts off *before* reading the CPU index: with them on, a
    // preemption could move this thread to another CPU between the read
    // and the ack, and ack (without flushing) for the CPU it left.
    let were_enabled = cpu::interrupts_enabled();
    cpu::disable_interrupts();
    poll_here();
    if were_enabled {
        cpu::enable_interrupts();
    }
}

/// [`poll`] with interrupts already off.
fn poll_here() {
    let generation = GENERATION.load(Ordering::Acquire);
    let me = smp::this_cpu();
    let Some(ack) = ACK.get(me) else {
        return;
    };
    if ack.load(Ordering::Relaxed) >= generation {
        return;
    }
    // Read after the generation (Acquire): for a request that targets us
    // these are its values, since it cannot finish (and be replaced)
    // without our ack. For one that does not, a newer request may already
    // have replaced them; flushing an extra address is harmless.
    if TARGETS.load(Ordering::Relaxed) & (1 << me) != 0 {
        flush(ADDRESS.load(Ordering::Relaxed));
    }
    ack.fetch_max(generation, Ordering::Release);
}

fn flush(address: u64) {
    if address == FULL_FLUSH {
        cpu::flush_tlb_all();
    } else {
        cpu::invlpg(address);
    }
}

/// The [`VECTOR_TLB`] handler.
pub(super) fn on_ipi() {
    poll_here();
    ipi::eoi();
}

/// Shootdowns completed so far (for the boot report).
pub fn count() -> u64 {
    SHOOTDOWNS.load(Ordering::Relaxed)
}

/// Generation, CPUs still owing an acknowledgement, and age in TSC cycles.
/// A request that completes or is replaced during the sample may be omitted.
pub(crate) fn pending_request() -> Option<(u64, u32, u64)> {
    let generation = GENERATION.load(Ordering::Acquire);
    let published_at = PUBLISHED_AT.load(Ordering::Relaxed);
    let targets = TARGETS.load(Ordering::Relaxed);
    let mut pending = 0;
    for (cpu, ack) in ACK.iter().enumerate() {
        let bit = 1 << cpu;
        if targets & bit != 0 && ack.load(Ordering::Acquire) < generation {
            pending |= bit;
        }
    }
    if pending == 0
        || !BUSY.load(Ordering::Acquire)
        || GENERATION.load(Ordering::Acquire) != generation
    {
        return None;
    }
    Some((
        generation,
        pending,
        cpu::rdtsc().saturating_sub(published_at),
    ))
}
