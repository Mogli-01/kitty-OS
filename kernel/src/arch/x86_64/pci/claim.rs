//! Exclusive claims of a PCI function and its memory BARs (Phase 9d,
//! D-072, issue #70).
//!
//! A driver that wants a device asks for one function by address. The
//! kernel then:
//! - refuses anything that is not an ordinary endpoint (bridges, display
//!   controllers — the console owns the framebuffer — and base system
//!   peripherals such as interrupt controllers or IOMMUs);
//! - gives each function to one owner only, for the rest of the boot;
//! - **turns bus mastering off** (DMA is a separate, later grant) and
//!   **decoding off**, then sizes the BARs, so a BAR briefly set to all
//!   ones never answers on top of something else. Memory decoding comes
//!   back only in `map_bar`, once every memory BAR of the function passed
//!   the checks (it is one switch for all of them);
//! - maps a memory BAR only if firmware placed it somewhere harmless:
//!   naturally aligned, at or above 1 MiB, not over RAM or firmware memory
//!   (`vmm::map_mmio`), not over the APIC/HPET range, not over another
//!   mapped BAR.
//!
//! The driver gets an [`MmioRegion`] (a `kitty_hal::RegisterBlock`) bounded
//! to the BAR's length, never the configuration ports. BAR addresses are
//! kept as firmware assigned them: the kernel never moves a BAR.
//!
//! DMA buffers and the bus mastering switch are in [`dma`] (9d-2),
//! message signalled interrupts in [`msi`] (9d-3a) and [`msix`] (9d-3b).
//! A claim turns MSI and MSI-X off, so nothing the firmware programmed can
//! fire into a vector the kernel handed to someone else, and keeps the
//! BARs holding the MSI-X table and PBA back from the driver. Not here
//! yet: I/O BARs and INTx.

pub mod dma;
pub mod msi;
pub mod msix;
mod msix_layout;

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
/// Status bit 4 (in the command dword): the function has a capability
/// list.
const STATUS_CAP_LIST: u32 = 1 << 20;
/// Offset of the first capability pointer.
const CAP_POINTER: u8 = 0x34;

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
    /// The BAR holds the MSI-X table or its PBA: only the kernel writes
    /// interrupt messages (`msix`).
    Interrupts,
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
    /// Set by the first successful `dma::free_dma`: bus mastering never
    /// comes back on (the device may still hold the freed addresses).
    dma_retired: bool,
    /// Offset of the MSI capability, if any (found at claim time).
    msi_cap: Option<u8>,
    /// Vector of the enabled MSI, if any (`msi::enable_msi`).
    msi_vector: Option<crate::arch::x86_64::irq::Vector>,
    /// MSI-X table location and state, if the function has MSI-X.
    msix: Option<msix::Msix>,
    /// Bit per BAR holding the MSI-X table or PBA: never handed out.
    interrupt_bars: u8,
    /// An MSI or MSI-X enable bit would not clear (at claim time, or after
    /// a failed `enable_msi`): the device may send messages nobody chose,
    /// so bus mastering and MSI are refused for good (`Config`).
    interrupts_stuck: bool,
}

/// The capability list points into the header or loops.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct BadCapabilityList;

/// Offset of capability `id` in the conventional list: `Ok(None)` if the
/// function has none. A list that points into the header or loops is an
/// error, never "absent": callers must not fail open. The walk is bounded
/// (48 entries fit in 192 bytes), so a looping list cannot hang the
/// kernel.
pub(super) fn find_capability(
    m: &Mechanism,
    address: PciAddress,
    id: u8,
) -> Result<Option<u8>, BadCapabilityList> {
    if m.read32(address, COMMAND) & STATUS_CAP_LIST == 0 {
        return Ok(None);
    }
    let mut pointer = (m.read32(address, CAP_POINTER) & 0xFC) as u8;
    for _ in 0..48 {
        if pointer == 0 {
            return Ok(None);
        }
        if pointer < 0x40 {
            return Err(BadCapabilityList);
        }
        let header = m.read32(address, pointer);
        if header & 0xFF == u32::from(id) {
            return Ok(Some(pointer));
        }
        pointer = ((header >> 8) & 0xFC) as u8;
    }
    Err(BadCapabilityList)
}

/// Claims the function at `address`. Turns its bus mastering off and
/// sizes its BARs; see the module docs for what is refused.
pub fn claim(address: PciAddress) -> Result<PciFunction, ClaimError> {
    // Classify first (read-only), so a refused function is never touched.
    let class = classify(address)?;
    // Read-only too: a malformed capability list means MSI cannot be shown
    // to be off, so the claim is refused.
    let (interrupts, msix) = with_mechanism(|m| {
        let interrupts = msi::find(m, address)?;
        let layout = interrupts
            .msix
            .map(|cap| msix::locate(m, address, cap))
            .transpose()?;
        Ok::<_, BadCapabilityList>((interrupts, layout))
    })
    .map_err(ClaimError::Config)?
    .map_err(|_| ClaimError::NotClaimable)?;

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

    let (quiet, bars) =
        with_mechanism(|m| (msi::quiet(m, address, interrupts), size_bars(m, address)))
            .map_err(ClaimError::Config)?;
    Ok(PciFunction {
        address,
        class,
        bars,
        mapped: 0,
        dma_retired: false,
        msi_cap: interrupts.msi,
        msi_vector: None,
        interrupt_bars: msix.map_or(0, |layout| layout.reserved_bars(&bars)),
        msix: msix.map(msix::Msix::new),
        interrupts_stuck: !quiet,
    })
}

/// Whether `address` could be claimed, and its class. **Only reads**
/// configuration space (the every-boot self-test uses this, never
/// [`claim`]).
pub fn classify(address: PciAddress) -> Result<(u8, u8, u8), ClaimError> {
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
    Ok(class)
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
    // Decoding and bus mastering stay off: memory decoding comes back only
    // through `map_bar`, after every memory BAR passed the checks (second
    // security review of 9d-1). I/O decoding stays off too: there is no
    // I/O BAR grant yet.
    m.write32(address, COMMAND, quiet);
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
    /// Each BAR is handed out once. A BAR holding the MSI-X table or PBA
    /// is never handed out (`Interrupts`).
    pub fn map_bar(&mut self, index: usize) -> Result<MmioRegion, BarError> {
        let len = match self.bar(index) {
            Bar::Memory { len, .. } => len,
            Bar::Io { .. } => return Err(BarError::NotMemory),
            Bar::None => return Err(BarError::NoSuchBar),
        };
        if index < 6 && self.interrupt_bars & (1 << index) != 0 {
            return Err(BarError::Interrupts);
        }
        self.map_range(index, 0, len)
    }

    /// Maps `[offset, offset + size)` of memory BAR `index` and turns
    /// memory decoding on; the whole BAR counts as mapped (once). Callers:
    /// `map_bar` (the whole BAR, for the driver) and `msix` (only the
    /// table, for the kernel).
    fn map_range(&mut self, index: usize, offset: u64, size: u64) -> Result<MmioRegion, BarError> {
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
        if size == 0 || offset.checked_add(size).is_none_or(|end| end > len) {
            return Err(BarError::Invalid);
        }
        // Memory decoding is one switch for the whole function: it turns
        // on *every* memory BAR, not only this one. So every memory BAR
        // of the function must be harmless before it is turned on
        // (security review of 9d-1).
        let ranges = self.check_all_bars()?;

        // Every memory BAR of the function (all go live together) against
        // every BAR already mapped, this function's own excepted. Two
        // overlapping power-of-two aligned ranges always nest, so this
        // also catches ours inside a larger mapped one.
        let mut mapped = MAPPED.lock();
        let clash = mapped.iter().flatten().any(|&(s, e)| {
            !ranges.contains(&Some((s, e)))
                && ranges.iter().flatten().any(|&(b, end)| b < e && s < end)
        });
        if clash {
            return Err(BarError::Protected);
        }
        let slot = mapped
            .iter_mut()
            .find(|m| m.is_none())
            .ok_or(BarError::NoRoom)?;
        let phys = PhysAddr::new(base + offset).ok_or(BarError::Invalid)?;
        // SAFETY: `[base + offset, base + offset + size)` lies inside
        // `[base, base + len)` (checked above), a memory BAR of a function this
        // caller owns exclusively, as firmware assigned it, checked above
        // together with every other memory BAR of the function: naturally
        // aligned, at least 1 MiB up, outside the APIC/HPET range, the
        // local APIC page and every memory map entry (RAM, firmware,
        // reserved such as the ECAM), covering no other function's BAR
        // base, not overlapping another BAR the kernel mapped. Uncached, as
        // device registers need, and bounded to `size`. Bus mastering is
        // off since `claim`; only the owner turns it on (`dma`), and then
        // the registers can program DMA anywhere: there is no IOMMU, so
        // that rests on drivers being reviewed kernel code, never user
        // space (D-072 limit, `map_mmio` contract). A BAR holding the
        // MSI-X table or PBA reaches only `msix`, which writes there nothing
        // but masks and messages it composed (APIC window, upper half zero,
        // kernel vector): `map_bar` refuses those BARs, and no other memory
        // BAR of the function may overlap them (`check_all_bars`). If the
        // capability names no memory BAR, every BAR is refused. Another
        // limit: a device that mirrors its configuration space in a BAR
        // could turn bus mastering on by itself.
        let region =
            unsafe { vmm::map_mmio(phys, size, CacheType::Uncached) }.map_err(|e| match e {
                crate::mm::paging::MapError::AlreadyMapped => BarError::Protected,
                _ => BarError::NoRoom,
            })?;
        *slot = Some((base, base + len));
        drop(mapped);
        self.mapped |= bit;
        let address = self.address;
        // Memory decoding on, so the BAR answers; bus mastering as the
        // owner left it (`dma`). A failure here (no mechanism) cannot
        // happen once claimed.
        let _ = with_mechanism(|m| {
            let command = m.read32(address, COMMAND) & 0xFFFF;
            m.write32(address, COMMAND, command | CMD_MEMORY);
        });
        Ok(region)
    }
}

impl PciFunction {
    /// An MSI or MSI-X enable or mask would not stick: the device may send
    /// messages nobody chose. Bus mastering goes off now (messages are
    /// memory writes) and is refused from then on, as are MSI and MSI-X.
    fn mark_interrupts_stuck(&mut self) {
        self.interrupts_stuck = true;
        let address = self.address;
        let _ = with_mechanism(|m| {
            let command = m.read32(address, COMMAND) & 0xFFFF;
            m.write32(address, COMMAND, command & !CMD_BUS_MASTER);
        });
    }
}

impl Drop for PciFunction {
    /// The claim is never given back, but the device stops DMA: bus
    /// mastering off. Its DMA buffers can no longer be freed (they need the
    /// function) and stay leaked, which is safe. An enabled MSI or MSI-X
    /// goes off first and its vectors are released (`msi`, `msix`).
    fn drop(&mut self) {
        self.drop_msi();
        self.drop_msix();
        let address = self.address;
        let _ = with_mechanism(|m| {
            let command = m.read32(address, COMMAND) & 0xFFFF;
            m.write32(address, COMMAND, command & !CMD_BUS_MASTER);
        });
    }
}

impl PciFunction {
    /// Every memory BAR of this function passes [`check_memory_bar`],
    /// touches no memory map entry, and covers no other function's memory
    /// BAR base (firmware that assigned overlapping BARs). Returns the
    /// function's memory BAR ranges. This guards against misconfigured
    /// firmware, not hostile hardware: a hostile device can answer at any
    /// address whatever its BARs say (D-072).
    fn check_all_bars(&self) -> Result<[Option<(u64, u64)>; 6], BarError> {
        let lapic = cpu::local_apic_base();
        let mut ranges = [None; 6];
        for (slot, bar) in ranges.iter_mut().zip(self.bars) {
            if let Bar::Memory { base, len, .. } = bar {
                check_memory_bar(base, len, lapic)?;
                if vmm::in_memory_map(base, base + len) {
                    return Err(BarError::Protected);
                }
                *slot = Some((base, base + len));
            }
        }
        // Two BARs of this function must not overlap: an alias of the MSI-X
        // table BAR would hand the table to the driver (security review of
        // 9d-3b). Aligned powers of two overlap only by nesting.
        let overlap = ranges.iter().enumerate().any(|(i, a)| {
            ranges.iter().skip(i + 1).any(|b| match (a, b) {
                (Some((s1, e1)), Some((s2, e2))) => s1 < e2 && s2 < e1,
                _ => false,
            })
        });
        if overlap {
            return Err(BarError::Protected);
        }
        let me = self.address;
        let mut foreign = false;
        let scan = kitty_pci::enumerate(
            |a, bytes| {
                let address = PciAddress::new(a.bus, a.device, a.function)?;
                match super::read_config(address, bytes) {
                    Ok(()) => {
                        // Endpoints have six BARs, bridges two.
                        let slots = match bytes[0x0E] & 0x7F {
                            0 => 6,
                            1 => 2,
                            _ => 0,
                        };
                        if address != me {
                            foreign |= foreign_base_inside(bytes, slots, &ranges);
                        }
                        Ok(true)
                    }
                    Err(ConfigError::Absent) => Ok(false),
                    Err(error) => Err(error),
                }
            },
            |_, _| {},
        );
        if scan.is_err() || foreign {
            return Err(BarError::Protected);
        }
        Ok(ranges)
    }
}

/// Whether one of the first `slots` raw memory BAR bases in header
/// `bytes` falls inside one of `ranges`.
fn foreign_base_inside(bytes: &[u8], slots: usize, ranges: &[Option<(u64, u64)>; 6]) -> bool {
    let raw = |i: usize| {
        bytes
            .get(0x10 + 4 * i..0x14 + 4 * i)
            .and_then(|b| b.try_into().ok())
            .map_or(0, u32::from_le_bytes)
    };
    let mut i = 0;
    while i < slots.min(6) {
        let low = raw(i);
        if low & 1 == 1 {
            i += 1;
            continue;
        }
        let wide = (low >> 1) & 0x3 == 2;
        let high = if wide { raw(i + 1) } else { 0 };
        let base = (u64::from(high) << 32) | u64::from(low & 0xFFFF_FFF0);
        if base != 0 && ranges.iter().flatten().any(|&(s, e)| s <= base && base < e) {
            return true;
        }
        i += if wide { 2 } else { 1 };
    }
    false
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
    // A neighbour's header: an I/O BAR whose raw bits, read as memory,
    // would fall at 0xC000_2000; a 64-bit BAR at 0x1_C000_1000 (the upper
    // half matters); a 32-bit BAR at 0xD000_0000 in slot 3.
    let mut header = [0u8; 64];
    header[0x10..0x14].copy_from_slice(&0xC000_2001u32.to_le_bytes()); // I/O
    header[0x14..0x18].copy_from_slice(&0xC000_1004u32.to_le_bytes()); // 64-bit low
    header[0x18..0x1C].copy_from_slice(&0x0000_0001u32.to_le_bytes()); // 64-bit high
    header[0x1C..0x20].copy_from_slice(&0xD000_0000u32.to_le_bytes());
    let one = |s: u64, e: u64| [Some((s, e)), None, None, None, None, None];
    let checks = [
        // Only an I/O BAR mistaken for memory, or a lost upper half, would
        // hit these:
        (6, one(0xC000_0000, 0xC001_0000), false),
        (6, one(0x1_C000_0000, 0x1_C001_0000), true),
        (6, one(0xD000_0000, 0xD001_0000), true),
        // A bridge has two BARs: slot 3 is not one of them.
        (2, one(0xD000_0000, 0xD001_0000), false),
        (6, one(0xE000_0000, 0xE001_0000), false),
    ];
    for (slots, ranges, want) in checks {
        if foreign_base_inside(&header, slots, &ranges) != want {
            return Err("the neighbouring BAR check gave the wrong answer");
        }
    }
    dma::validation_selftest()?;
    msi::validation_selftest()?;
    msix::validation_selftest()?;
    // Read-only: `classify`, never `claim` (which writes the command
    // register), so a machine with an unusual 00:00.0 is not touched.
    let host = PciAddress::new(0, 0, 0).map_err(|_| "00:00.0 refused")?;
    match classify(host) {
        Err(ClaimError::NotClaimable | ClaimError::Config(_)) => Ok(()),
        _ => Err("the host bridge was claimable"),
    }
}

/// QEMU matrix only (feature `selftest-pci-claim`): claims the q35 AHCI
/// controller (00:1f.2), refuses a second claim, refuses its I/O BAR,
/// maps its ABAR (BAR 5) and reads the AHCI version register. Returns the
/// BAR length and the version. Then the DMA and MSI self-test (`dma`),
/// which returns the AHCI port and the MSI vector used.
#[cfg(feature = "selftest-pci-claim")]
pub fn qemu_selftest() -> Result<(u64, u32, u8, u8), &'static str> {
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
    let (port, vector) = dma::qemu_selftest(&mut function, &abar)?;
    Ok((len, version, port, vector))
}
