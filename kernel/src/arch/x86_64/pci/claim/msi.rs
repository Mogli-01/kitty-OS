//! Message signalled interrupts (MSI) for a claimed PCI function (Phase
//! 9d-3a, D-072).
//!
//! With MSI a device raises an interrupt by **writing** a small message
//! (the "data", which holds the vector) to a special address (the local
//! APIC window at 0xFEE0_0000, with the target CPU in it). No interrupt
//! line, no I/O APIC: the message goes straight to the CPU. The rules:
//! - the **kernel** composes the message: the driver gives a handler and
//!   gets a vector from the IRQ core (0x30–0xEF), never an address or a
//!   vector of its choice. The target is always the boot CPU, in
//!   physical destination mode, fixed delivery, edge triggered;
//! - one vector per function (Multiple Message Enable stays 0); vectors
//!   the device supports beyond the first stay masked where the device
//!   has per-vector masking;
//! - an MSI is a memory write by the device, so it is only sent while bus
//!   mastering is on (`dma::enable_bus_master`): a function without a DMA
//!   grant cannot raise one;
//! - turning MSI on sets the command register's INTx Disable bit, so the
//!   device stops driving its legacy interrupt line;
//! - [`claim`](super::claim) turns MSI and MSI-X off, whatever the
//!   firmware left, and so does dropping the function;
//! - [`PciFunction::disable_msi`] releases the vector only once the
//!   enable bit reads back as clear. A message already in flight after
//!   that reaches a vector with no handler: it is counted as unexpected
//!   and still acknowledged (EOI) at the local APIC, see `irq::dispatch`.
//!
//! Limit (D-072): without an IOMMU with interrupt remapping a device with
//! bus mastering can write any message to the APIC window by itself, with
//! any vector. The kernel controls what a correct device sends; a hostile
//! one is not contained. Drivers are reviewed kernel code.

use crate::arch::x86_64::irq::{self, IrqHandler, Vector};
use crate::arch::x86_64::{ipi, smp};

use super::super::{Mechanism, PciAddress, with_mechanism};
use super::{BadCapabilityList, COMMAND, PciFunction, find_capability};

/// MSI capability ID.
const CAP_MSI: u8 = 0x05;
/// MSI-X capability ID.
const CAP_MSIX: u8 = 0x11;
/// Message Control bits, as seen in the capability's first dword (Message
/// Control is its upper half).
const MSI_ENABLE: u32 = 1 << 16;
/// Multiple Message Enable (3 bits): how many vectors the device may use.
const MSI_MULTIPLE: u32 = 0b111 << 20;
/// The message address has an upper half (64-bit capable).
const MSI_64BIT: u32 = 1 << 23;
/// The device has a mask bit per vector.
const MSI_MASKABLE: u32 = 1 << 24;
/// MSI-X Enable (Message Control bit 15).
const MSIX_ENABLE: u32 = 1 << 31;
/// Command register: the device must not drive its INTx line.
const CMD_INTX_DISABLE: u32 = 1 << 10;
/// The local APIC's message window (Intel SDM vol. 3, 11.11.1).
const MSI_WINDOW: u32 = 0xFEE0_0000;
/// Largest APIC ID a physical-mode message can name in xAPIC (0xFF is
/// the broadcast).
const MAX_DESTINATION: u32 = 0xFE;

/// An MSI message: (address, data).
pub type Message = (u32, u32);

/// Where a function's interrupt capabilities are (found at claim time).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Capabilities {
    pub(super) msi: Option<u8>,
    pub(super) msix: Option<u8>,
}

/// Why MSI could not be turned on or off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MsiError {
    /// The function has no MSI capability.
    NoCapability,
    /// No usable local APIC (x2APIC mode, disabled, or the boot CPU's APIC
    /// ID does not fit a message).
    NoLocalApic,
    /// No free device vector.
    NoVector,
    /// MSI is already on for this function.
    AlreadyEnabled,
    /// MSI is not on.
    NotEnabled,
    /// The device did not take the configuration (read back differs).
    Config,
    /// MSI-X: no such entry in the table.
    NoEntry,
    /// MSI-X: this function already has the most entries one may have.
    TooMany,
    /// MSI-X: the table is not inside a usable memory BAR.
    Table,
    /// MSI-X: the first enable needs bus mastering off.
    BusMasterOn,
}

/// Finds the MSI and MSI-X capabilities. Read-only.
pub(super) fn find(m: &Mechanism, address: PciAddress) -> Result<Capabilities, BadCapabilityList> {
    Ok(Capabilities {
        msi: find_capability(m, address, CAP_MSI)?,
        msix: find_capability(m, address, CAP_MSIX)?,
    })
}

/// Turns MSI and MSI-X off (claim time). Only the enable bits change; the
/// capability's low half (ID and next pointer) is read-only. Returns
/// whether both read back as off (security review of 9d-3a: never assume).
pub(super) fn quiet(m: &Mechanism, address: PciAddress, caps: Capabilities) -> bool {
    let mut off = true;
    for (cap, enable) in [(caps.msi, MSI_ENABLE), (caps.msix, MSIX_ENABLE)] {
        if let Some(cap) = cap {
            let header = m.read32(address, cap);
            m.write32(address, cap, header & !enable);
            off &= m.read32(address, cap) & enable == 0;
        }
    }
    off
}

/// The message for `vector` on the CPU with APIC ID `destination`:
/// (address, data). Physical destination, no redirection hint; fixed
/// delivery, edge triggered. Only device vectors and representable
/// destinations.
pub fn message(destination: u32, vector: u8) -> Option<Message> {
    if destination > MAX_DESTINATION || !irq::DEVICE_VECTORS.contains(&vector) {
        return None;
    }
    Some((MSI_WINDOW | (destination << 12), u32::from(vector)))
}

/// Writes the message into the capability at `cap` and turns MSI on with
/// one vector. Returns whether the device took it (read back).
fn program(m: &Mechanism, address: PciAddress, cap: u8, msg: Message) -> bool {
    let header = m.read32(address, cap);
    // The capability lies inside the 256-byte space: the largest layout
    // (64-bit, maskable) is 0x18 bytes, so it starts at 0xE8 at most.
    if header & 0xFF != u32::from(CAP_MSI) || cap > 0xE8 {
        return false;
    }
    let control = header & !(MSI_ENABLE | MSI_MULTIPLE);
    // Off while it is reprogrammed: never a half-written message.
    m.write32(address, cap, control);
    let wide = header & MSI_64BIT != 0;
    let (data, mask) = if wide {
        m.write32(address, cap + 8, 0);
        (cap + 0xC, cap + 0x10)
    } else {
        (cap + 8, cap + 0xC)
    };
    m.write32(address, cap + 4, msg.0);
    // The data register is 16 bits; the upper half (extended data) zero.
    m.write32(address, data, msg.1);
    if header & MSI_MASKABLE != 0 {
        // Only vector 0 unmasked.
        m.write32(address, mask, !1);
    }
    let command = m.read32(address, COMMAND) & 0xFFFF;
    m.write32(address, COMMAND, command | CMD_INTX_DISABLE);
    m.write32(address, cap, control | MSI_ENABLE);
    m.read32(address, cap) & (MSI_ENABLE | MSI_MULTIPLE) == MSI_ENABLE
        && m.read32(address, cap + 4) == msg.0
        // A stale upper half would aim the message at RAM.
        && (!wide || m.read32(address, cap + 8) == 0)
        && m.read32(address, data) & 0xFFFF == msg.1
}

/// Turns MSI off; whether the enable bit reads back as clear.
fn turn_off(address: PciAddress, cap: u8) -> bool {
    with_mechanism(|m| {
        let header = m.read32(address, cap);
        m.write32(address, cap, header & !MSI_ENABLE);
        m.read32(address, cap) & MSI_ENABLE == 0
    })
    .unwrap_or(false)
}

impl PciFunction {
    /// Turns MSI on with one vector, delivered to the boot CPU, and
    /// installs `handler` on it. Returns the vector.
    ///
    /// The handler runs in interrupt context (`irq` rules: short, no
    /// blocking, EOI done by the core). Messages only arrive while bus
    /// mastering is on. A handler may be called once with no work to do
    /// (a message in flight from an earlier owner of the vector): it
    /// checks the device's status, never assumes.
    pub fn enable_msi(&mut self, handler: IrqHandler) -> Result<Vector, MsiError> {
        // MSI and MSI-X are never on together.
        if self.msi_vector.is_some() || self.msix.as_ref().is_some_and(super::msix::Msix::active) {
            return Err(MsiError::AlreadyEnabled);
        }
        if self.interrupts_stuck {
            return Err(MsiError::Config);
        }
        let cap = self.msi_cap.ok_or(MsiError::NoCapability)?;
        // The boot CPU serves IPIs only if its local APIC answered with the
        // ID the bootloader reported (`smp`): only then is `apic_id_of(0)`
        // the APIC a message to it reaches, never an AP in another IDT.
        if !ipi::available() || smp::ipi_targets() & 1 == 0 {
            return Err(MsiError::NoLocalApic);
        }
        let vector = irq::register_local(handler).map_err(|_| MsiError::NoVector)?;
        let Some(msg) = message(smp::apic_id_of(0), vector.0) else {
            let _ = irq::unregister_local(vector);
            return Err(MsiError::NoLocalApic);
        };
        let address = self.address;
        if !with_mechanism(|m| program(m, address, cap, msg)).unwrap_or(false) {
            // Leave it off; the vector is free again only if it is.
            // Otherwise it stays reserved, and this function never gets
            // another one (no vector leak per retry) nor bus mastering.
            if turn_off(address, cap) {
                let _ = irq::unregister_local(vector);
            } else {
                self.mark_interrupts_stuck();
            }
            return Err(MsiError::Config);
        }
        self.msi_vector = Some(vector);
        Ok(vector)
    }

    /// Turns MSI off and releases its vector, once the device reads back
    /// with MSI disabled. On `Config` the vector stays reserved (the
    /// device might still send it) and MSI counts as on.
    pub fn disable_msi(&mut self) -> Result<(), MsiError> {
        let vector = self.msi_vector.ok_or(MsiError::NotEnabled)?;
        let cap = self.msi_cap.ok_or(MsiError::NoCapability)?;
        if !turn_off(self.address, cap) {
            return Err(MsiError::Config);
        }
        self.msi_vector = None;
        let _ = irq::unregister_local(vector);
        Ok(())
    }

    /// Whether the device reports MSI enabled (read from the device).
    pub fn msi_enabled(&self) -> Result<bool, MsiError> {
        let cap = self.msi_cap.ok_or(MsiError::NoCapability)?;
        let address = self.address;
        with_mechanism(|m| m.read32(address, cap) & MSI_ENABLE != 0).map_err(|_| MsiError::Config)
    }

    /// `Drop`: MSI off; the vector is released only if that read back.
    pub(super) fn drop_msi(&mut self) {
        let _ = self.disable_msi();
    }
}

/// Checks that need no device (part of the every-boot PCI self-test).
pub fn validation_selftest() -> Result<(), &'static str> {
    let cases: [(u32, u8, Option<Message>); 6] = [
        (0, 0x30, Some((0xFEE0_0000, 0x30))),
        (3, 0xEF, Some((0xFEE0_3000, 0xEF))),
        (0xFE, 0x41, Some((0xFEEF_E000, 0x41))),
        (0xFF, 0x41, None),  // broadcast
        (0x100, 0x41, None), // x2APIC-only ID
        (0, 0x20, None),     // a legacy PIC vector
    ];
    for (destination, vector, want) in cases {
        if message(destination, vector) != want {
            return Err("an MSI message was composed wrongly");
        }
    }
    for vector in [0x0E, 0xF1, 0xFF] {
        if message(0, vector).is_some() {
            return Err("an MSI message named an exception or kernel vector");
        }
    }
    Ok(())
}
