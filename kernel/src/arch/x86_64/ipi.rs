//! Phase 9b: inter-processor interrupts through the local APIC (xAPIC).
//!
//! The kernel keeps its own mapping of the local APIC page (every CPU sees
//! its own APIC at the same physical address) and is the only code that
//! writes the ICR, the register that sends IPIs. The APIC driver's
//! capability never may (`apic.rs`): an INIT/SIPI would restart a CPU at a
//! low physical address, a full takeover. Here only two kinds are sent:
//! - **Fixed** IPIs on the kernel vectors [`VECTOR_CALL`] and
//!   [`VECTOR_TLB`], to one CPU by APIC ID;
//! - **NMI**, to one CPU by APIC ID, to stop it when the kernel panics.
//!
//! Never a broadcast shorthand: APs the kernel did not start sit in
//! Limine's loop or in `ap_park` with another IDT, and an interrupt there
//! could reset the machine.

use core::sync::atomic::{AtomicPtr, AtomicU64, Ordering};

use alloc::boxed::Box;

use super::cpu;
use crate::mm::vmm::{self, MmioRegion};
use crate::mm::{CacheType, PhysAddr};

/// Runs a function sent by another CPU (`smp::call_on`).
pub const VECTOR_CALL: u8 = 0xF1;
/// Flushes TLB entries another CPU asked for (`tlb::shootdown_page`).
pub const VECTOR_TLB: u8 = 0xF2;
/// Reschedule: the timer tick passed on by the boot CPU, or "work was
/// queued" for an idle CPU (Phase 9c).
pub const VECTOR_RESCHED: u8 = 0xF3;

const LAPIC_ID: u64 = 0x020;
const VERSION: u64 = 0x030;
const LVT_CMCI: u64 = 0x2F0;
const LVT_THERMAL: u64 = 0x330;
const LVT_PERF: u64 = 0x340;
const TPR: u64 = 0x080;
const EOI: u64 = 0x0B0;
/// In-service register: eight 32-bit registers, 16 bytes apart.
#[cfg(any(feature = "selftest-pci-claim", feature = "selftest-pci-msix"))]
const ISR: u64 = 0x100;
const SVR: u64 = 0x0F0;
const ICR_LOW: u64 = 0x300;
const ICR_HIGH: u64 = 0x310;
const LVT_TIMER: u64 = 0x320;
const LVT_LINT0: u64 = 0x350;
const LVT_LINT1: u64 = 0x360;
const LVT_ERROR: u64 = 0x370;

const SVR_ENABLE: u32 = 1 << 8;
const SPURIOUS_VECTOR: u32 = 0xFF;
const LVT_MASKED: u32 = 1 << 16;
const ICR_PENDING: u32 = 1 << 12;
const ICR_ASSERT: u32 = 1 << 14;
const ICR_FIXED: u32 = 0b000 << 8;
const ICR_NMI: u32 = 0b100 << 8;
/// Task priority that holds back every vector of class 0x0–0xE (all
/// device vectors, 0x20–0xEF) and lets 0xF0–0xFF through: an AP in 9b
/// only takes IPIs, never a device interrupt or the scheduler.
const TPR_KERNEL_ONLY: u32 = 0xE0;

/// The kernel's mapping of the local APIC page (set once, never freed).
static LAPIC: AtomicPtr<MmioRegion> = AtomicPtr::new(core::ptr::null_mut());
/// Physical page `LAPIC` maps (the boot CPU's IA32_APIC_BASE).
static LAPIC_PHYS: AtomicU64 = AtomicU64::new(0);

/// Why IPIs cannot be used on this machine (the APs then stay parked).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IpiError {
    /// IA32_APIC_BASE says the local APIC is off.
    ApicDisabled,
    /// The firmware left the CPU in x2APIC mode (no MMIO registers).
    X2Apic,
    /// The boot CPU's APIC is software-disabled (SVR): the kernel will not
    /// change how the firmware routes the 8259's interrupts.
    SoftwareDisabled,
    /// The register page could not be mapped.
    Map,
}

fn region() -> Option<&'static MmioRegion> {
    let p = LAPIC.load(Ordering::Acquire);
    // SAFETY: a non-null pointer only ever comes from `Box::leak` in
    // `init_bsp` and is never freed or written through, so it is a valid
    // shared reference for the rest of the kernel's life.
    unsafe { p.as_ref() }
}

fn read(offset: u64) -> u32 {
    region().and_then(|r| r.read::<u32>(offset)).unwrap_or(0)
}

fn write(offset: u64, value: u32) {
    if let Some(r) = region() {
        let _ = r.write::<u32>(offset, value);
    }
}

/// Maps the local APIC for the kernel, on the boot CPU (once). Refuses
/// machines where it is off, in x2APIC mode or software-disabled.
pub(crate) fn init_bsp() -> Result<(), IpiError> {
    if region().is_some() {
        return Ok(());
    }
    let state = cpu::local_apic_state();
    if !state.enabled {
        return Err(IpiError::ApicDisabled);
    }
    if state.x2apic {
        return Err(IpiError::X2Apic);
    }
    let phys = PhysAddr::new(state.base).ok_or(IpiError::Map)?;
    // SAFETY: this is the local APIC page (IA32_APIC_BASE), device memory.
    // The only registers this module writes are TPR, EOI, SVR, the LVTs
    // (always masked) and the ICR, where it only sends Fixed IPIs on the
    // kernel vectors and NMIs; never INIT/SIPI (which could make a CPU run
    // arbitrary memory). None of these can make the APIC write RAM.
    let lapic =
        unsafe { vmm::map_mmio(phys, 0x1000, CacheType::Uncached) }.map_err(|_| IpiError::Map)?;
    if lapic.read::<u32>(SVR).unwrap_or(0) & SVR_ENABLE == 0 {
        return Err(IpiError::SoftwareDisabled);
    }
    LAPIC_PHYS.store(state.base, Ordering::Relaxed);
    LAPIC.store(Box::leak(Box::new(lapic)), Ordering::Release);
    Ok(())
}

/// Readies the local APIC of the current AP: same register page as the
/// boot CPU, xAPIC mode, every local interrupt source masked, only kernel
/// vectors accepted, then enabled. Returns `false` (the AP must stay
/// parked) if it does not match.
pub(crate) fn init_ap() -> bool {
    let state = cpu::local_apic_state();
    // The kernel's mapping is the boot CPU's page: an AP whose APIC sits
    // elsewhere would program the boot CPU's APIC through it.
    if region().is_none()
        || !state.enabled
        || state.x2apic
        || state.base != LAPIC_PHYS.load(Ordering::Relaxed)
    {
        return false;
    }
    for lvt in [LVT_TIMER, LVT_LINT0, LVT_LINT1, LVT_ERROR] {
        write(lvt, LVT_MASKED);
    }
    // Optional LVTs, by the "max LVT entry" field of the version register
    // (4: + perfmon, 5: + thermal, 6: + CMCI). Left by the firmware with
    // NMI/SMI delivery they would ignore the TPR.
    let max_lvt = (read(VERSION) >> 16) & 0xFF;
    for (needed, lvt) in [(4, LVT_PERF), (5, LVT_THERMAL), (6, LVT_CMCI)] {
        if max_lvt >= needed {
            write(lvt, LVT_MASKED);
        }
    }
    write(TPR, TPR_KERNEL_ONLY);
    write(SVR, SVR_ENABLE | SPURIOUS_VECTOR);
    read(SVR) & SVR_ENABLE != 0
}

/// Whether the kernel can send IPIs (after a successful [`init_bsp`]).
pub fn available() -> bool {
    region().is_some()
}

/// APIC ID of the current CPU, read from its local APIC.
pub fn current_apic_id() -> u32 {
    read(LAPIC_ID) >> 24
}

/// Acknowledges the IPI being handled (Fixed IPIs set the in-service bit).
pub(crate) fn eoi() {
    write(EOI, 0);
}

/// Whether `vector` is in service at this CPU's local APIC (its ISR bit:
/// set on delivery, cleared by the EOI). For self-tests.
#[cfg(any(feature = "selftest-pci-claim", feature = "selftest-pci-msix"))]
pub(crate) fn in_service(vector: u8) -> bool {
    let register = ISR + 0x10 * u64::from(vector / 32);
    read(register) & (1 << (vector % 32)) != 0
}

/// Sends a Fixed IPI with `vector` to CPU `index`. Only to CPUs that
/// serve IPIs (`smp::ipi_targets`): never to an AP left in Limine's loop
/// or in `ap_park`, where another IDT would take it.
pub(crate) fn send(index: usize, vector: u8) {
    if matches!(vector, VECTOR_CALL | VECTOR_TLB | VECTOR_RESCHED) {
        send_to(index, ICR_FIXED | ICR_ASSERT | u32::from(vector));
    }
}

/// Sends an NMI to CPU `index` (to stop it on a panic). Same rule.
pub(crate) fn send_nmi(index: usize) {
    send_to(index, ICR_NMI | ICR_ASSERT);
}

fn send_to(index: usize, low: u32) {
    let serves = u32::try_from(index)
        .ok()
        .and_then(|i| 1u32.checked_shl(i))
        .is_some_and(|bit| super::smp::ipi_targets() & bit != 0);
    if serves {
        send_raw(super::smp::apic_id_of(index), low);
    }
}

fn send_raw(apic_id: u32, low: u32) {
    if region().is_none() || apic_id > 0xFE {
        return;
    }
    // ICR high then low must not be split by another send on this CPU
    // (an interrupt handler sending its own IPI in between): IF off.
    let were_enabled = cpu::interrupts_enabled();
    cpu::disable_interrupts();
    // xAPIC: wait until the previous IPI left (bounded; a stuck delivery
    // must not hang the kernel, the receiver's timeout catches it).
    let mut spins = 0u32;
    while read(ICR_LOW) & ICR_PENDING != 0 && spins < 1_000_000 {
        core::hint::spin_loop();
        spins += 1;
    }
    write(ICR_HIGH, apic_id << 24);
    write(ICR_LOW, low);
    if were_enabled {
        cpu::enable_interrupts();
    }
}
