//! DMA buffers and bus mastering for a claimed PCI function (Phase 9d-2,
//! D-072, issue #70).
//!
//! Without an IOMMU a device with bus mastering on can read and write
//! **any** physical address. The kernel cannot stop that, but it keeps the
//! pieces it controls tight:
//! - DMA memory comes zeroed from the PMM, physically contiguous, owned by
//!   one [`DmaBuffer`] and reachable by the driver only through bounded,
//!   volatile accesses (`kitty_hal::DmaMemory`);
//! - bus mastering is off from `claim` until the owner asks for it with
//!   [`PciFunction::enable_bus_master`];
//! - a DMA page goes back to the PMM **only** through
//!   [`PciFunction::free_dma`], and only after reading back from the
//!   device that bus mastering is off and (on PCI Express) that no
//!   transaction is still pending. Otherwise the device could keep
//!   writing into a page that already belongs to someone else;
//! - turning bus mastering off does not make the device forget the
//!   addresses it was given (a descriptor ring, a command list): turned
//!   back on, an engine the driver forgot to stop would write into the
//!   freed page. So after the first successful `free_dma` the function is
//!   **retired from DMA**: bus mastering never comes back on (security
//!   review of 9d-2). Free DMA memory at teardown only; reuse buffers
//!   while the device runs;
//! - a [`DmaBuffer`] dropped any other way is **leaked**, never freed: a
//!   few lost pages are better than a use-after-free by the device.

use core::sync::atomic::{AtomicU64, Ordering};

use crate::mm::addr::PAGE_SIZE;
use crate::mm::hhdm;
use crate::mm::pmm::{self, ContiguousFrames};
use crate::mm::vmm::MmioValue;

use super::super::{PciAddress, with_mechanism};
use super::{CMD_BUS_MASTER, COMMAND, PciFunction, find_capability};

/// Largest single DMA buffer (256 KiB, [`pmm::MAX_CONTIGUOUS`] pages).
pub const MAX_DMA_LEN: u64 = pmm::MAX_CONTIGUOUS as u64 * PAGE_SIZE;
/// DMA pages alive at once, all functions together (4 MiB): a buggy
/// driver cannot take all of memory.
const MAX_DMA_PAGES: u64 = 1024;
/// Polls of the PCI Express "transactions pending" bit after bus
/// mastering is turned off.
const PENDING_POLLS: u32 = 100_000;
/// PCI Express capability ID.
const CAP_PCIE: u8 = 0x10;
/// Device Status bit 5 (in the upper half of the dword at cap + 8).
const TRANSACTIONS_PENDING: u32 = 1 << 21;

/// DMA pages currently handed out (live buffers).
static DMA_PAGES: AtomicU64 = AtomicU64::new(0);
/// DMA pages leaked because a buffer was dropped without `free_dma`.
static LEAKED_PAGES: AtomicU64 = AtomicU64::new(0);

/// Which physical addresses the device can reach.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DmaReach {
    /// Only the low 4 GiB (32-bit DMA addresses).
    Below4G,
    /// Any address (64-bit DMA addresses).
    Anywhere,
}

/// Why a DMA or bus mastering request was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DmaError {
    /// Length 0 or above [`MAX_DMA_LEN`].
    BadLength,
    /// No contiguous run of free memory in reach.
    NoMemory,
    /// The kernel-wide DMA page limit is reached.
    Quota,
    /// Bus mastering is still on: the buffer cannot be freed.
    BusMasterOn,
    /// The device did not turn bus mastering off, or still has
    /// transactions pending.
    Busy,
    /// The buffer belongs to another function.
    WrongOwner,
    /// A DMA buffer of this function was already freed: bus mastering
    /// stays off for good.
    Retired,
    /// Configuration space could not be read or written.
    Config,
}

/// Zeroed, physically contiguous memory a device may read and write by
/// DMA. Owned by one claimed function. Not `Clone`.
///
/// Free it with [`PciFunction::free_dma`]; dropping it leaks its pages.
pub struct DmaBuffer {
    owner: PciAddress,
    /// `None` once freed or leaked.
    frames: Option<ContiguousFrames>,
    /// HHDM address of the first byte.
    virt: u64,
    /// Physical (device) address of the first byte.
    phys: u64,
    len: u64,
}

impl core::fmt::Debug for DmaBuffer {
    // No addresses: this may end up in a panic message.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("DmaBuffer").field("len", &self.len).finish()
    }
}

impl Drop for DmaBuffer {
    fn drop(&mut self) {
        if let Some(frames) = self.frames.take() {
            // Not freed through `free_dma`: the device may still write here.
            // Leak the pages (they stay counted in DMA_PAGES).
            LEAKED_PAGES.fetch_add(frames.pages() as u64, Ordering::Relaxed);
            core::mem::forget(frames);
        }
    }
}

impl DmaBuffer {
    fn new(owner: PciAddress, len: u64, reach: DmaReach) -> Result<DmaBuffer, DmaError> {
        if len == 0 || len > MAX_DMA_LEN {
            return Err(DmaError::BadLength);
        }
        let pages = len.div_ceil(PAGE_SIZE);
        let taken = DMA_PAGES.fetch_add(pages, Ordering::AcqRel);
        if taken + pages > MAX_DMA_PAGES {
            DMA_PAGES.fetch_sub(pages, Ordering::AcqRel);
            return Err(DmaError::Quota);
        }
        let limit = match reach {
            DmaReach::Below4G => 1 << 32,
            DmaReach::Anywhere => u64::MAX,
        };
        let Some(frames) = pmm::alloc_contiguous(pages as usize, limit) else {
            DMA_PAGES.fetch_sub(pages, Ordering::AcqRel);
            return Err(DmaError::NoMemory);
        };
        let start = frames.start();
        Ok(DmaBuffer {
            owner,
            virt: hhdm::phys_to_virt(start).as_u64(),
            phys: start.as_u64(),
            len: pages * PAGE_SIZE,
            frames: Some(frames),
        })
    }

    /// Returns the pages to the PMM (which zeroes them). The caller has
    /// checked that the device can no longer reach them.
    fn release(mut self) {
        if let Some(frames) = self.frames.take() {
            DMA_PAGES.fetch_sub(frames.pages() as u64, Ordering::AcqRel);
            drop(frames);
        }
    }

    /// Size in bytes (the requested length rounded up to whole pages).
    pub fn len(&self) -> u64 {
        self.len
    }

    /// Whether the buffer is empty (never, once allocated).
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The device address of byte `offset`. Physical: serial output only.
    pub fn device_address(&self, offset: u64) -> Option<u64> {
        (offset < self.len).then(|| self.phys + offset)
    }

    fn ptr<T: MmioValue>(&self, offset: u64) -> Option<*mut T> {
        let size = core::mem::size_of::<T>() as u64;
        let end = offset.checked_add(size)?;
        if end > self.len || !offset.is_multiple_of(size) {
            return None;
        }
        Some(core::ptr::with_exposed_provenance_mut::<T>(
            (self.virt + offset) as usize,
        ))
    }

    /// Reads the value at `offset` (volatile: the device may change it).
    pub fn read<T: MmioValue>(&self, offset: u64) -> Option<T> {
        let p = self.ptr::<T>(offset)?;
        // SAFETY: `p` lies inside this buffer's frames (bounds checked
        // above), naturally aligned, in the HHDM (RAM mapped writable,
        // write-back; x86 DMA is cache coherent). The frames belong only to
        // this buffer while it lives. Writes on the CPU side need
        // `&mut self`, so this read races only with the device, which the
        // Rust memory model does not see (like MMIO); `T` is a plain
        // integer, valid for every bit pattern.
        Some(unsafe { p.read_volatile() })
    }

    /// Writes the value at `offset`.
    pub fn write<T: MmioValue>(&mut self, offset: u64, value: T) -> Option<()> {
        let p = self.ptr::<T>(offset)?;
        // SAFETY: as in `read`; `&mut self` makes this the only CPU-side
        // access to the buffer.
        unsafe { p.write_volatile(value) };
        Some(())
    }
}

impl kitty_hal::DmaMemory for DmaBuffer {
    fn len(&self) -> u64 {
        self.len
    }
    fn device_address(&self, offset: u64) -> Option<u64> {
        DmaBuffer::device_address(self, offset)
    }
    fn read8(&self, offset: u64) -> Option<u8> {
        self.read(offset)
    }
    fn read16(&self, offset: u64) -> Option<u16> {
        self.read(offset)
    }
    fn read32(&self, offset: u64) -> Option<u32> {
        self.read(offset)
    }
    fn read64(&self, offset: u64) -> Option<u64> {
        self.read(offset)
    }
    fn write8(&mut self, offset: u64, value: u8) -> Option<()> {
        self.write(offset, value)
    }
    fn write16(&mut self, offset: u64, value: u16) -> Option<()> {
        self.write(offset, value)
    }
    fn write32(&mut self, offset: u64, value: u32) -> Option<()> {
        self.write(offset, value)
    }
    fn write64(&mut self, offset: u64, value: u64) -> Option<()> {
        self.write(offset, value)
    }
}

/// DMA pages alive and leaked so far (no addresses: safe to print). The
/// every-boot self-test leaks one page on purpose: (1, 1) is the baseline.
pub fn stats() -> (u64, u64) {
    (
        DMA_PAGES.load(Ordering::Acquire),
        LEAKED_PAGES.load(Ordering::Relaxed),
    )
}

/// Reads the command register; `None` if configuration space is gone.
fn command(address: PciAddress) -> Option<u32> {
    with_mechanism(|m| m.read32(address, COMMAND) & 0xFFFF).ok()
}

/// Writes the command half of the command/status dword (zeros in the
/// write-1-to-clear status half), then reads it back.
fn set_command(address: PciAddress, value: u32) -> Option<u32> {
    with_mechanism(|m| {
        m.write32(address, COMMAND, value & 0xFFFF);
        m.read32(address, COMMAND) & 0xFFFF
    })
    .ok()
}

/// Offset of the PCI Express capability: `Ok(None)` if the function has
/// none (conventional PCI). A list that points below the header or loops
/// is `Config`, never "no PCI Express": the pending check must not fail
/// open. The walk is bounded.
fn pcie_capability(address: PciAddress) -> Result<Option<u8>, DmaError> {
    with_mechanism(|m| find_capability(m, address, CAP_PCIE))
        .map_err(|_| DmaError::Config)?
        .map_err(|_| DmaError::Config)
}

/// Whether the device reports PCI Express transactions still pending.
/// Conventional PCI functions have no such bit: `false`.
fn transactions_pending(address: PciAddress, pcie: Option<u8>) -> Result<bool, DmaError> {
    let Some(cap) = pcie else {
        return Ok(false);
    };
    let offset = cap.checked_add(8).ok_or(DmaError::Config)?;
    let status = with_mechanism(|m| m.read32(address, offset)).map_err(|_| DmaError::Config)?;
    Ok(status & TRANSACTIONS_PENDING != 0)
}

impl PciFunction {
    /// Allocates a zeroed DMA buffer of at least `len` bytes (rounded up to
    /// whole pages) that the device can reach. Does not turn bus mastering
    /// on.
    pub fn alloc_dma(&mut self, len: u64, reach: DmaReach) -> Result<DmaBuffer, DmaError> {
        DmaBuffer::new(self.address, len, reach)
    }

    /// Turns bus mastering on: from now on the device can read and write
    /// memory by itself. Checked by reading the register back.
    ///
    /// Before calling it, the driver stops every engine the firmware may
    /// have left running (all of them: bus mastering is one switch for
    /// the whole function), or their old addresses go live again.
    /// `Retired` once a DMA buffer of this function was freed.
    pub fn enable_bus_master(&mut self) -> Result<(), DmaError> {
        if self.dma_retired {
            return Err(DmaError::Retired);
        }
        // Messages nobody chose could go out as soon as it is on.
        if self.interrupts_stuck {
            return Err(DmaError::Config);
        }
        let current = command(self.address).ok_or(DmaError::Config)?;
        let after = set_command(self.address, current | CMD_BUS_MASTER).ok_or(DmaError::Config)?;
        if after & CMD_BUS_MASTER == 0 {
            return Err(DmaError::Config);
        }
        Ok(())
    }

    /// Turns bus mastering off and waits until the device says it is off
    /// (read back) and, on PCI Express, has no transaction pending.
    /// `Busy` if it does not settle: its buffers then stay unfreeable.
    pub fn disable_bus_master(&mut self) -> Result<(), DmaError> {
        let current = command(self.address).ok_or(DmaError::Config)?;
        let after = set_command(self.address, current & !CMD_BUS_MASTER).ok_or(DmaError::Config)?;
        if after & CMD_BUS_MASTER != 0 {
            return Err(DmaError::Busy);
        }
        let pcie = pcie_capability(self.address)?;
        for _ in 0..PENDING_POLLS {
            if !transactions_pending(self.address, pcie)? {
                return Ok(());
            }
            core::hint::spin_loop();
        }
        Err(DmaError::Busy)
    }

    /// Whether bus mastering is on, as the device reports it.
    pub fn bus_master_enabled(&self) -> Result<bool, DmaError> {
        let command = command(self.address).ok_or(DmaError::Config)?;
        Ok(command & CMD_BUS_MASTER != 0)
    }

    /// Frees `buffer` back to the PMM, **only** if it belongs to this
    /// function and the device can no longer reach it: bus mastering read
    /// back as off and no PCI Express transaction pending. Otherwise the
    /// buffer comes back with the reason.
    ///
    /// `&mut self` matters: nothing can turn bus mastering back on between
    /// the check and the free (only this owner can, and drivers have no
    /// configuration writes). After the first success the function is
    /// retired: [`PciFunction::enable_bus_master`] refuses for good, so an
    /// engine still holding the freed address can never run again.
    pub fn free_dma(&mut self, buffer: DmaBuffer) -> Result<(), (DmaBuffer, DmaError)> {
        if buffer.owner != self.address {
            return Err((buffer, DmaError::WrongOwner));
        }
        match self.bus_master_enabled() {
            Ok(false) => {}
            Ok(true) => return Err((buffer, DmaError::BusMasterOn)),
            Err(error) => return Err((buffer, error)),
        }
        let pending =
            pcie_capability(self.address).and_then(|pcie| transactions_pending(self.address, pcie));
        match pending {
            Ok(false) => {}
            Ok(true) => return Err((buffer, DmaError::Busy)),
            Err(error) => return Err((buffer, error)),
        }
        self.dma_retired = true;
        buffer.release();
        Ok(())
    }
}

/// Buffer rules that need no device (part of the PCI validation self-test
/// that runs on every boot): sizes, bounds, alignment, device addresses,
/// zeroing, the page accounting and the leak on drop.
pub fn validation_selftest() -> Result<(), &'static str> {
    let owner = PciAddress::new(0, 0, 0).map_err(|_| "bad address")?;
    for len in [0, MAX_DMA_LEN + 1] {
        if DmaBuffer::new(owner, len, DmaReach::Anywhere).err() != Some(DmaError::BadLength) {
            return Err("a bad DMA length was accepted");
        }
    }
    let (live, leaked) = stats();
    let mut buffer = DmaBuffer::new(owner, PAGE_SIZE + 1, DmaReach::Below4G)
        .map_err(|_| "DMA allocation failed")?;
    if buffer.len() != 2 * PAGE_SIZE || stats().0 != live + 2 {
        return Err("DMA buffer not rounded to pages or not counted");
    }
    let Some(base) = buffer.device_address(0) else {
        return Err("no device address");
    };
    if base % PAGE_SIZE != 0
        || base + buffer.len() > 1 << 32
        || buffer.device_address(buffer.len() - 1) != Some(base + buffer.len() - 1)
        || buffer.device_address(buffer.len()).is_some()
    {
        return Err("wrong DMA device addresses");
    }
    if (0..buffer.len() / 8).any(|i| buffer.read::<u64>(i * 8) != Some(0)) {
        return Err("DMA buffer not zeroed");
    }
    let last = buffer.len() - 4;
    if buffer.write::<u32>(last, 0xC0FF_EE00).is_none()
        || buffer.read::<u32>(last) != Some(0xC0FF_EE00)
        || buffer.read::<u32>(last + 4).is_some()
        || buffer.write::<u64>(last, 0).is_some()
        || buffer.read::<u16>(1).is_some()
    {
        return Err("DMA buffer bounds or alignment not enforced");
    }
    buffer.release();
    if stats() != (live, leaked) {
        return Err("DMA pages not returned");
    }
    // Dropped without `free_dma`: leaked, never back in the PMM.
    let free_before = pmm::stats().free_frames;
    drop(DmaBuffer::new(owner, 1, DmaReach::Anywhere).map_err(|_| "DMA allocation failed")?);
    if stats() != (live + 1, leaked + 1) || pmm::stats().free_frames != free_before - 1 {
        return Err("a dropped DMA buffer was not leaked");
    }
    Ok(())
}

/// Bounded wait: polls `done` up to `polls` times. No PAUSE: under QEMU
/// 8.2 TCG every PAUSE takes the big lock and can stall the device model.
#[cfg(feature = "selftest-pci-claim")]
fn wait_until(polls: u32, mut done: impl FnMut() -> bool) -> bool {
    (0..polls).any(|_| done())
}

/// QEMU matrix only (feature `selftest-pci-claim`), on the claimed q35
/// AHCI controller and its mapped ABAR: real DMA. Sends IDENTIFY (or
/// IDENTIFY PACKET for a CD) to the first port with a device, through a
/// command list, command table and data area in one DMA page, and checks
/// that the device wrote the "QEMU" model string there. Also checks that
/// the buffer cannot be freed while bus mastering is on, and is freed
/// once it is off.
///
/// MSI (9d-3a): the command completes with a real message signalled
/// interrupt, delivered to the boot CPU on the vector the kernel chose.
/// Then MSI goes off and its vector is released. Returns the port and
/// the MSI vector used.
#[cfg(feature = "selftest-pci-claim")]
pub fn qemu_selftest(
    function: &mut PciFunction,
    abar: &crate::mm::vmm::MmioRegion,
) -> Result<(u8, u8), &'static str> {
    use super::msi::MsiError;
    use crate::arch::x86_64::{cpu, irq::Vector};
    use core::sync::atomic::AtomicU32;

    static MSI_HITS: AtomicU32 = AtomicU32::new(0);
    static MSI_VECTOR: AtomicU32 = AtomicU32::new(0);
    fn on_msi(vector: Vector) {
        MSI_VECTOR.store(u32::from(vector.0), Ordering::Relaxed);
        MSI_HITS.fetch_add(1, Ordering::Relaxed);
    }

    const GHC: u64 = 0x04;
    const IS: u64 = 0x08;
    const PI: u64 = 0x0C;
    const GHC_AE: u32 = 1 << 31;
    const GHC_IE: u32 = 1 << 1;
    const P_IE: u64 = 0x14;
    // D2H Register FIS and PIO Setup FIS interrupts (IDENTIFY is PIO-in).
    const IE_DONE: u32 = 0b11;
    const P_CLB: u64 = 0x00;
    const P_FB: u64 = 0x08;
    const P_IS: u64 = 0x10;
    const P_CMD: u64 = 0x18;
    const P_TFD: u64 = 0x20;
    const P_SIG: u64 = 0x24;
    const P_SSTS: u64 = 0x28;
    const P_SERR: u64 = 0x30;
    const P_CI: u64 = 0x38;
    const CMD_ST: u32 = 1 << 0;
    const CMD_FRE: u32 = 1 << 4;
    const CMD_FR: u32 = 1 << 14;
    const CMD_CR: u32 = 1 << 15;
    const IS_TFES: u32 = 1 << 30;
    // Layout of the one DMA page.
    const LIST: u64 = 0x000; // command list, 1 KiB aligned
    const FIS: u64 = 0x400; // received FIS area, 256 B aligned
    const TABLE: u64 = 0x800; // command table, 128 B aligned
    const DATA: u64 = 0xC00; // 512 bytes of IDENTIFY data
    const POLLS: u32 = 10_000_000;

    let reg = |offset: u64| abar.read::<u32>(offset).ok_or("ABAR read refused");
    let set =
        |offset: u64, value: u32| abar.write::<u32>(offset, value).ok_or("ABAR write refused");

    set(GHC, reg(GHC)? | GHC_AE)?;
    let implemented = reg(PI)?;
    let port = (0..32u8)
        .filter(|p| implemented & (1 << p) != 0)
        .find(|&p| {
            abar.read::<u32>(0x100 + 0x80 * u64::from(p) + P_SSTS)
                .is_some_and(|s| s & 0xF == 3)
        })
        .ok_or("no AHCI port with a device")?;
    let base_of = |p: u8| 0x100 + 0x80 * u64::from(p);
    let base = base_of(port);
    let stop_port = |base: u64| -> Result<(), &'static str> {
        set(base + P_CMD, reg(base + P_CMD)? & !CMD_ST)?;
        if !wait_until(POLLS, || {
            abar.read::<u32>(base + P_CMD)
                .is_some_and(|c| c & CMD_CR == 0)
        }) {
            return Err("command list engine did not stop");
        }
        set(base + P_CMD, reg(base + P_CMD)? & !CMD_FRE)?;
        if !wait_until(POLLS, || {
            abar.read::<u32>(base + P_CMD)
                .is_some_and(|c| c & CMD_FR == 0)
        }) {
            return Err("FIS receive engine did not stop");
        }
        Ok(())
    };
    let stop = || stop_port(base);
    // The firmware may have left any port running, with addresses in
    // memory that is now ours; bus mastering is one switch for the whole
    // HBA, so stop them all before it goes on.
    for p in (0..32u8).filter(|p| implemented & (1 << p) != 0) {
        stop_port(base_of(p))?;
    }

    // A claim turned whatever MSI the firmware left off.
    if function.msi_enabled() != Ok(false) {
        return Err("MSI was on after the claim");
    }
    if function.disable_msi() != Err(MsiError::NotEnabled) {
        return Err("MSI turned off while never on");
    }
    let vector = function.enable_msi(on_msi).map_err(|_| "MSI not enabled")?;
    if function.enable_msi(on_msi) != Err(MsiError::AlreadyEnabled)
        || function.msi_enabled() != Ok(true)
    {
        return Err("MSI state wrong after enabling");
    }

    let mut buffer = function
        .alloc_dma(PAGE_SIZE, DmaReach::Below4G)
        .map_err(|_| "no DMA page")?;
    let at = |b: &DmaBuffer, offset: u64| b.device_address(offset).ok_or("no device address");
    let (list, fis, table, data) = (
        at(&buffer, LIST)?,
        at(&buffer, FIS)?,
        at(&buffer, TABLE)?,
        at(&buffer, DATA)?,
    );
    let atapi = reg(base + P_SIG)? == 0xEB14_0101;
    let command: u32 = if atapi { 0xA1 } else { 0xEC };
    {
        let mut put = |offset: u64, value: u32| {
            buffer
                .write::<u32>(offset, value)
                .ok_or("DMA write refused")
        };
        // Command header 0: 5-dword FIS, one PRD entry, device-to-memory.
        put(LIST, 5 | (1 << 16))?;
        put(LIST + 8, table as u32)?;
        put(LIST + 12, (table >> 32) as u32)?;
        // Register H2D FIS: type 0x27, "command" bit, the command.
        put(TABLE, 0x27 | (0x80 << 8) | (command << 16))?;
        // PRD entry 0: 512 bytes at DATA.
        put(TABLE + 0x80, data as u32)?;
        put(TABLE + 0x84, (data >> 32) as u32)?;
        put(TABLE + 0x8C, 511)?;
    }

    set(base + P_CLB, list as u32)?;
    set(base + P_CLB + 4, (list >> 32) as u32)?;
    set(base + P_FB, fis as u32)?;
    set(base + P_FB + 4, (fis >> 32) as u32)?;
    set(base + P_SERR, u32::MAX)?;
    set(base + P_IS, u32::MAX)?;
    set(IS, u32::MAX)?;
    set(base + P_IE, IE_DONE)?;
    set(GHC, reg(GHC)? | GHC_IE)?;

    function
        .enable_bus_master()
        .map_err(|_| "bus mastering not enabled")?;
    set(base + P_CMD, reg(base + P_CMD)? | CMD_FRE)?;
    set(base + P_CMD, reg(base + P_CMD)? | CMD_ST)?;
    set(base + P_CI, 1)?;
    let completed = wait_until(POLLS, || {
        abar.read::<u32>(base + P_CI).is_some_and(|ci| ci & 1 == 0)
    });
    let failed = reg(base + P_IS)? & IS_TFES != 0 || reg(base + P_TFD)? & 1 != 0;
    let transferred = buffer.read::<u32>(LIST + 4);

    // Interrupts were off while polling: the message waits in the local
    // APIC until they are on. No other source is unmasked yet at this
    // point of the boot (the PIC is fully masked).
    let was_on = cpu::interrupts_enabled();
    cpu::enable_interrupts();
    let delivered = wait_until(POLLS, || MSI_HITS.load(Ordering::Relaxed) > 0);
    if !was_on {
        cpu::disable_interrupts();
    }
    // Quiet the HBA's interrupt sources (write-1-to-clear status).
    set(GHC, reg(GHC)? & !GHC_IE)?;
    set(base + P_IE, 0)?;
    set(base + P_IS, u32::MAX)?;
    set(IS, u32::MAX)?;
    function.disable_msi().map_err(|_| "MSI did not turn off")?;
    if function.msi_enabled() != Ok(false) || function.disable_msi() != Err(MsiError::NotEnabled) {
        return Err("MSI state wrong after disabling");
    }
    if !delivered || MSI_VECTOR.load(Ordering::Relaxed) != u32::from(vector.0) {
        return Err("the completion MSI did not arrive on its vector");
    }
    // Acknowledged at the local APIC (with the PIC active too), or the
    // in-service bit would hold back this vector and every lower one.
    if crate::arch::x86_64::ipi::in_service(vector.0) {
        return Err("the MSI was not acknowledged at the local APIC");
    }

    // While bus mastering is on, the page must not be freeable.
    let buffer = match function.free_dma(buffer) {
        Err((buffer, DmaError::BusMasterOn)) => buffer,
        _ => return Err("a DMA page was freeable with bus mastering on"),
    };
    stop()?;
    function
        .disable_bus_master()
        .map_err(|_| "bus mastering did not turn off")?;

    if !completed || failed || transferred != Some(512) {
        return Err("IDENTIFY by DMA did not complete");
    }
    // Model number: words 27..46, two ASCII characters per word, high
    // byte first.
    let mut model = [0u8; 4];
    for (i, byte) in model.iter_mut().enumerate() {
        let swapped = (DATA + 54 + i as u64) ^ 1;
        *byte = buffer.read::<u8>(swapped).ok_or("DMA read refused")?;
    }
    if &model != b"QEMU" {
        return Err("the device did not write the IDENTIFY data by DMA");
    }
    #[cfg(feature = "selftest-ahci-identify")]
    let identification = {
        let mut bytes = [0; 512];
        for (index, byte) in bytes.iter_mut().enumerate() {
            *byte = buffer
                .read::<u8>(DATA + index as u64)
                .ok_or("IDENTIFY byte read refused")?;
        }
        bytes
    };
    let (live, _) = stats();
    function
        .free_dma(buffer)
        .map_err(|_| "the DMA page was not freed with bus mastering off")?;
    if stats().0 != live - 1 {
        return Err("the freed DMA page was not returned");
    }
    // Retired: the freed address may still sit in the HBA's registers.
    if function.enable_bus_master() != Err(DmaError::Retired)
        || function.bus_master_enabled() != Ok(false)
    {
        return Err("bus mastering came back after a DMA page was freed");
    }
    #[cfg(feature = "selftest-ahci-identify")]
    {
        let geometry = kitty_ahci::Identify::parse(&identification)
            .map_err(|_| "ATA IDENTIFY geometry refused after DMA cleanup")?;
        geometry
            .read_dma_ext(geometry.sector_count() - 1, 1)
            .map_err(|_| "last ATA sector command refused")?;
        if geometry.read_dma_ext(geometry.sector_count(), 1).is_ok() {
            return Err("ATA command beyond the device was accepted");
        }
        crate::console::debug_print(format_args!(
            "[ahci] ATA geometry verified: {} bytes/sector, {} sectors, read DMA EXT encoded after DMA cleanup\n",
            geometry.sector_bytes(),
            geometry.sector_count()
        ));
    }
    Ok((port, vector.0))
}
