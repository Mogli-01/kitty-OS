//! Exclusive claims of a PCI function and its memory BARs (Phase 9d,
//! D-072, issue #70).
//!
//! A driver that wants a device asks for one function by address. The
//! kernel then:
//! - refuses anything that is not an ordinary endpoint (bridges, display
//!   controllers — the console owns the framebuffer — and base system
//!   peripherals such as interrupt controllers or IOMMUs);
//! - gives each function to one owner only, for the rest of the boot;
//! - **turns bus mastering off** (DMA is a separate, later grant), then
//!   sizes the BARs with decoding off, so a BAR briefly set to all ones
//!   never answers on top of something else;
//! - maps a memory BAR only if firmware placed it somewhere harmless:
//!   naturally aligned, at or above 1 MiB, not over RAM or firmware memory
//!   (`vmm::map_mmio`), not over the APIC/HPET range, not over another
//!   mapped BAR.
//!
//! The driver gets an [`MmioRegion`] (a `kitty_hal::RegisterBlock`) bounded
//! to the BAR's length, never the configuration ports. BAR addresses are
//! kept as firmware assigned them: the kernel never moves a BAR.
//!
//! Not here yet: I/O BARs, interrupts (INTx/MSI), DMA and bus mastering.

use crate::arch::x86_64::cpu;
use crate::mm::addr::PhysAddr;
use crate::mm::paging::CacheType;
use crate::mm::vmm::{self, MmioRegion};
use crate::sync::IrqSpinLock;

use super::{ConfigError, Mechanism, PciAddress, with_mechanism};

const COMMAND: u8 = 0x04;
const CLASS: u8 = 0x08;
const HEADER_TYPE: u8 = 0x0C;
const BAR0: u8 = 0x10;
const CMD_IO: u32 = 1 << 0;
const CMD_MEMORY: u32 = 1 << 1;
const CMD_BUS_MASTER: u32 = 1 << 2;

/// Base classes that are never claimable: display (03, the console's
/// framebuffer), bridge (06), base system peripherals (08: PIC, DMA
/// controller, timers, IOMMU).
const REFUSED_CLASSES: [u8; 3] = [0x03, 0x06, 0x08];

/// Largest BAR the kernel maps for a driver.
pub const MAX_BAR_LEN: u64 = 256 * 1024 * 1024;
/// Physical range of the I/O APIC, HPET and local APIC on PCs; a BAR here
/// would hand a driver the interrupt controllers.
const APIC_RANGE: (u64, u64) = (0xFEC0_0000, 0xFF00_0000);
/// Below 1 MiB: legacy video memory, BIOS areas.
const LOW_LIMIT: u64 = 0x10_0000;
/// Functions that can be claimed in one boot.
const MAX_CLAIMS: usize = 16;
/// BARs that can be mapped in one boot.
const MAX_MAPPED: usize = 32;

static CLAIMS: IrqSpinLock<[Option<PciAddress>; MAX_CLAIMS]> = IrqSpinLock::new([None; MAX_CLAIMS]);
static MAPPED: IrqSpinLock<[Option<(u64, u64)>; MAX_MAPPED]> = IrqSpinLock::new([None; MAX_MAPPED]);

/// What one BAR slot holds, as sized at claim time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bar {
    /// Unimplemented, or the upper half of a 64-bit BAR.
    None,
    /// An I/O port range (not mappable yet).
    Io { base: u32, len: u32 },
    /// A memory range.
    Memory {
        base: u64,
        len: u64,
        prefetchable: bool,
    },
}

/// Why a claim was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClaimError {
    /// Reading the configuration failed (absent function, no mechanism).
    Config(ConfigError),
    /// Not an ordinary endpoint (header type 0), or a refused class.
    NotClaimable,
    /// Someone already owns this function.
    AlreadyClaimed,
    /// The claim table is full.
    TooMany,
}

/// Why a BAR was not mapped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BarError {
    /// Index ≥ 6, or nothing implemented there.
    NoSuchBar,
    /// An I/O BAR.
    NotMemory,
    /// Size not a power of two, misaligned base, too large or zero base.
    Invalid,
    /// The range covers something the kernel protects (low memory, the
    /// APIC range, RAM or firmware memory, another mapped BAR).
    Protected,
    /// This BAR was already handed out.
    AlreadyMapped,
    /// No room left (mapping table or MMIO window).
    NoRoom,
}

/// Exclusive ownership of one PCI function, for the rest of the boot.
/// Not `Clone`: the only way to its BARs.
#[derive(Debug)]
pub struct PciFunction {
    address: PciAddress,
    class: (u8, u8, u8),
    bars: [Bar; 6],
    /// Bit per BAR already mapped.
    mapped: u8,
}

/// Claims the function at `address`. Turns its bus mastering off and
/// sizes its BARs; see the module docs for what is refused.
pub fn claim(address: PciAddress) -> Result<PciFunction, ClaimError> {
    // Classify first (read-only), so a refused function is never touched.
    let (header, class_reg) = with_mechanism(|m| {
        let vendor = m.read32(address, 0) & 0xFFFF;
        (
            vendor,
            m.read32(address, HEADER_TYPE),
            m.read32(address, CLASS),
        )
    })
    .map_err(ClaimError::Config)
    .and_then(|(vendor, header, class)| {
        if vendor == 0xFFFF {
            Err(ClaimError::Config(ConfigError::Absent))
        } else {
            Ok((header, class))
        }
    })?;
    let header_type = (header >> 16) & 0x7F;
    let class = (
        (class_reg >> 24) as u8,
        (class_reg >> 16) as u8,
        (class_reg >> 8) as u8,
    );
    if header_type != 0 || REFUSED_CLASSES.contains(&class.0) {
        return Err(ClaimError::NotClaimable);
    }

    {
        let mut claims = CLAIMS.lock();
        if claims.contains(&Some(address)) {
            return Err(ClaimError::AlreadyClaimed);
        }
        let slot = claims
            .iter_mut()
            .find(|c| c.is_none())
            .ok_or(ClaimError::TooMany)?;
        *slot = Some(address);
    }

    let bars = with_mechanism(|m| size_bars(m, address)).map_err(ClaimError::Config)?;
    Ok(PciFunction {
        address,
        class,
        bars,
        mapped: 0,
    })
}

/// Bus mastering off for good (until a DMA grant), then BAR sizing with
/// decoding off. Runs under the configuration lock, interrupts off.
fn size_bars(m: &Mechanism, address: PciAddress) -> [Bar; 6] {
    let command = m.read32(address, COMMAND);
    // Write only the command half (the status half is write-1-to-clear:
    // write zeros there). Turning bus mastering off cannot hurt the
    // machine: the device just stops starting DMA. Turning decoding off
    // makes the BARs answer nowhere while they hold the all-ones pattern.
    let quiet = command & 0xFFFF & !(CMD_BUS_MASTER | CMD_IO | CMD_MEMORY);
    m.write32(address, COMMAND, quiet);

    let mut bars = [Bar::None; 6];
    let mut i = 0;
    while i < 6 {
        let offset = BAR0 + 4 * i as u8;
        let original = m.read32(address, offset);
        // Sizing: the bits that stay zero after writing all ones give the
        // size. Decoding is off, so this address is never live; the
        // original is written back right after.
        m.write32(address, offset, u32::MAX);
        let probe = m.read32(address, offset);
        m.write32(address, offset, original);

        if original & 1 == 1 {
            let mask = probe & 0xFFFF_FFFC;
            let len = (!mask & 0xFFFF).wrapping_add(1);
            if mask != 0 {
                bars[i] = Bar::Io {
                    base: original & 0xFFFF_FFFC,
                    len,
                };
            }
            i += 1;
            continue;
        }
        let prefetchable = original & 0x8 != 0;
        match (original >> 1) & 0x3 {
            0 => {
                let mask = u64::from(probe & 0xFFFF_FFF0);
                if mask != 0 {
                    bars[i] = Bar::Memory {
                        base: u64::from(original & 0xFFFF_FFF0),
                        len: (!(mask | 0xFFFF_FFFF_0000_0000)).wrapping_add(1),
                        prefetchable,
                    };
                }
                i += 1;
            }
            2 if i < 5 => {
                let high_offset = offset + 4;
                let original_high = m.read32(address, high_offset);
                // Same sizing for the upper half (decoding still off).
                m.write32(address, high_offset, u32::MAX);
                let probe_high = m.read32(address, high_offset);
                m.write32(address, high_offset, original_high);
                let mask = (u64::from(probe_high) << 32) | u64::from(probe & 0xFFFF_FFF0);
                if mask != 0 {
                    bars[i] = Bar::Memory {
                        base: (u64::from(original_high) << 32) | u64::from(original & 0xFFFF_FFF0),
                        len: (!mask).wrapping_add(1),
                        prefetchable,
                    };
                }
                i += 2;
            }
            // Reserved type, or a 64-bit BAR in the last slot: unusable.
            _ => i += 1,
        }
    }
    // Decoding back as firmware left it; bus mastering stays off.
    m.write32(address, COMMAND, quiet | (command & (CMD_IO | CMD_MEMORY)));
    bars
}

/// The checks of [`PciFunction::map_bar`] that need no hardware (also run
/// by the boot self-test).
pub fn check_memory_bar(base: u64, len: u64, lapic_base: u64) -> Result<(), BarError> {
    if len < 16 || !len.is_power_of_two() || len > MAX_BAR_LEN || base == 0 {
        return Err(BarError::Invalid);
    }
    if !base.is_multiple_of(len) {
        return Err(BarError::Invalid);
    }
    let end = base.checked_add(len).ok_or(BarError::Invalid)?;
    if PhysAddr::new(end - 1).is_none() {
        return Err(BarError::Invalid);
    }
    let lapic_page = lapic_base & !0xFFF;
    let overlaps = |(s, e): (u64, u64)| base < e && s < end;
    if base < LOW_LIMIT || overlaps(APIC_RANGE) || overlaps((lapic_page, lapic_page + 0x1000)) {
        return Err(BarError::Protected);
    }
    Ok(())
}

impl PciFunction {
    /// The function's address.
    pub fn address(&self) -> PciAddress {
        self.address
    }

    /// Class, subclass and programming interface.
    pub fn class(&self) -> (u8, u8, u8) {
        self.class
    }

    /// BAR `index` as sized at claim time.
    pub fn bar(&self, index: usize) -> Bar {
        self.bars.get(index).copied().unwrap_or(Bar::None)
    }

    /// Maps memory BAR `index` uncached and turns memory decoding on.
    /// Each BAR is handed out once.
    pub fn map_bar(&mut self, index: usize) -> Result<MmioRegion, BarError> {
        let bit = 1u8.checked_shl(index as u32).filter(|_| index < 6);
        let bit = bit.ok_or(BarError::NoSuchBar)?;
        let (base, len) = match self.bar(index) {
            Bar::None => return Err(BarError::NoSuchBar),
            Bar::Io { .. } => return Err(BarError::NotMemory),
            Bar::Memory { base, len, .. } => (base, len),
        };
        if self.mapped & bit != 0 {
            return Err(BarError::AlreadyMapped);
        }
        check_memory_bar(base, len, cpu::local_apic_base())?;

        let mut mapped = MAPPED.lock();
        if mapped
            .iter()
            .flatten()
            .any(|&(s, e)| base < e && s < base + len)
        {
            return Err(BarError::Protected);
        }
        let slot = mapped
            .iter_mut()
            .find(|m| m.is_none())
            .ok_or(BarError::NoRoom)?;
        let phys = PhysAddr::new(base).ok_or(BarError::Invalid)?;
        // SAFETY: `[base, base + len)` is a memory BAR of a function this
        // caller owns exclusively, as firmware assigned it, checked above:
        // naturally aligned, at least 1 MiB up, outside the APIC/HPET
        // range and the local APIC page, not overlapping another BAR the
        // kernel mapped; `map_mmio` itself refuses RAM and firmware memory
        // from the memory map. Uncached, as device registers need. The
        // region is bounded to `len`, so the driver reaches nothing else.
        let region =
            unsafe { vmm::map_mmio(phys, len, CacheType::Uncached) }.map_err(|e| match e {
                crate::mm::paging::MapError::AlreadyMapped => BarError::Protected,
                _ => BarError::NoRoom,
            })?;
        *slot = Some((base, base + len));
        drop(mapped);
        self.mapped |= bit;
        let address = self.address;
        // Memory decoding on, so the BAR answers; bus mastering stays off.
        // A failure here (no mechanism) cannot happen once claimed.
        let _ = with_mechanism(|m| {
            let command = m.read32(address, COMMAND) & 0xFFFF;
            m.write32(address, COMMAND, (command | CMD_MEMORY) & !CMD_BUS_MASTER);
        });
        Ok(region)
    }
}

/// Input checks of the claim API that hold on any machine (part of the
/// PCI validation self-test that runs on every boot).
pub fn validation_selftest() -> Result<(), &'static str> {
    let lapic = 0xFEE0_0000;
    let cases: [(u64, u64, Result<(), BarError>); 9] = [
        (0xFEBF_0000, 0x1000, Ok(())),
        (0x8000_0000, 0x1000_0000, Ok(())),
        (0xFEBF_0000, 0x1800, Err(BarError::Invalid)), // not a power of two
        (0xFEBF_0800, 0x1000, Err(BarError::Invalid)), // misaligned
        (0, 0x1000, Err(BarError::Invalid)),           // unassigned
        (0x2000_0000, 0x2000_0000, Err(BarError::Invalid)), // too large
        (0x000A_0000, 0x1_0000, Err(BarError::Protected)), // legacy VGA
        (0xFEC0_0000, 0x1000, Err(BarError::Protected)), // I/O APIC
        (0xFE00_0000, 0x0200_0000, Err(BarError::Protected)), // over the APICs
    ];
    for (base, len, want) in cases {
        if check_memory_bar(base, len, lapic) != want {
            return Err("a BAR check gave the wrong answer");
        }
    }
    let host = PciAddress::new(0, 0, 0).map_err(|_| "00:00.0 refused")?;
    match claim(host) {
        Err(ClaimError::NotClaimable | ClaimError::Config(_)) => Ok(()),
        _ => Err("the host bridge was claimable"),
    }
}

/// QEMU matrix only (feature `selftest-pci-claim`): claims the q35 AHCI
/// controller (00:1f.2), refuses a second claim, refuses its I/O BAR,
/// maps its ABAR (BAR 5) and reads the AHCI version register. Returns the
/// BAR length and the version.
#[cfg(feature = "selftest-pci-claim")]
pub fn qemu_selftest() -> Result<(u64, u32), &'static str> {
    let ahci = PciAddress::new(0, 0x1F, 2).map_err(|_| "bad address")?;
    let mut function = claim(ahci).map_err(|_| "could not claim 00:1f.2")?;
    if function.class() != (0x01, 0x06, 0x01) {
        return Err("00:1f.2 is not an AHCI controller");
    }
    if claim(ahci).err() != Some(ClaimError::AlreadyClaimed) {
        return Err("a second claim was accepted");
    }
    if let Some(io) = (0..6).find(|&i| matches!(function.bar(i), Bar::Io { .. }))
        && function.map_bar(io).err() != Some(BarError::NotMemory)
    {
        return Err("an I/O BAR was mapped");
    }
    let Bar::Memory { len, .. } = function.bar(5) else {
        return Err("no ABAR");
    };
    let abar = function.map_bar(5).map_err(|_| "ABAR refused")?;
    if function.map_bar(5).err() != Some(BarError::AlreadyMapped) {
        return Err("a BAR was handed out twice");
    }
    // AHCI VS register (offset 0x10): major version in the upper half.
    let version = abar.read::<u32>(0x10).ok_or("VS not readable")?;
    if version >> 16 == 0 {
        return Err("implausible AHCI version");
    }
    Ok((len, version))
}
