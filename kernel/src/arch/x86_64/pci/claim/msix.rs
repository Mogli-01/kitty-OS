//! MSI-X for a claimed PCI function (Phase 9d-3b, D-072).
//!
//! MSI-X is MSI with a **table** of messages, one per interrupt source
//! (virtio: one for configuration changes, one per queue). The table and
//! its Pending Bit Array (PBA) live in device memory, inside a memory BAR,
//! not in configuration space. Each 16-byte table entry holds an address,
//! a data word (the vector) and a mask bit. The rules:
//! - the **kernel** owns the table: the BARs holding the table or the PBA
//!   are never handed to the driver (`map_bar` gives `BarError::Interrupts`),
//!   or it could aim a message at any address with any vector. The kernel
//!   maps only the table's pages, for itself;
//! - the driver asks for an entry and gives a handler; the kernel picks the
//!   vector (0x30–0xEF, `irq::register_local`) and composes the message as
//!   for MSI (`msi::message`): boot CPU, physical, fixed, edge;
//! - turning MSI-X on masks **every** entry first (with the function mask
//!   held while doing so); an entry is unmasked only once its message reads
//!   back as written. At most [`MAX_VECTORS`] entries per function;
//! - an entry's vector is released only once the entry reads back masked,
//!   and all of them once MSI-X reads back off. A message already in flight
//!   reaches a vector with no handler: counted as unexpected and still
//!   acknowledged at the local APIC (`irq::dispatch`);
//! - MSI and MSI-X are never on together; INTx Disable is set, as for MSI;
//! - a message is a memory write by the device: none leaves while bus
//!   mastering is off.
//!
//! Limit (D-072): a function whose table shares a BAR with its other
//! registers cannot be driven yet (that BAR is refused whole). Without
//! interrupt remapping a hostile device can still send any message.

use crate::arch::x86_64::irq::{self, IrqHandler, Vector};
use crate::arch::x86_64::{ipi, smp};
use crate::mm::vmm::MmioRegion;

use super::super::{Mechanism, PciAddress, with_mechanism};
use super::{Bar, COMMAND, PciFunction, msi};
use msi::MsiError;

/// Message Control bits, as seen in the capability's first dword.
const MSIX_ENABLE: u32 = 1 << 31;
/// While set, no entry sends, whatever its own mask.
const FUNCTION_MASK: u32 = 1 << 30;
/// Table Size field (N − 1).
const TABLE_SIZE: u32 = 0x7FF << 16;
/// Command register: the device must not drive its INTx line.
const CMD_INTX_DISABLE: u32 = 1 << 10;
/// Bytes per table entry.
const ENTRY: u64 = 16;
/// Vector Control: the entry's mask bit.
const ENTRY_MASKED: u32 = 1;
/// Entries one function may have unmasked (vectors are a shared,
/// limited resource: 192 for every device of the machine).
pub const MAX_VECTORS: usize = 4;

/// Where a function's MSI-X table and PBA are (read at claim time).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Layout {
    cap: u8,
    /// Number of entries (1–2048).
    entries: u16,
    table_bar: u8,
    table_offset: u32,
    pba_bar: u8,
}

impl Layout {
    /// BARs that must never reach the driver (bit per BAR index), given the
    /// BARs as sized at claim time.
    pub(super) fn reserved_bars(self, bars: &[Bar; 6]) -> u8 {
        reserved_bars(self.table_bar, self.pba_bar, bars)
    }
}

/// The BARs holding the table (`table_bar`) and the PBA (`pba_bar`). A
/// BAR indicator that names no memory BAR (6 or 7, an I/O BAR, the upper
/// half of a 64-bit BAR) means the table could be anywhere in the
/// function's BARs: then **every** BAR is kept back (security review of
/// 9d-3b: never fail open). Pure: also run by the every-boot self-test.
pub fn reserved_bars(table_bar: u8, pba_bar: u8, bars: &[Bar; 6]) -> u8 {
    let mut mask = 0;
    for b in [table_bar, pba_bar] {
        match bars.get(usize::from(b)) {
            Some(Bar::Memory { .. }) => mask |= 1 << b,
            _ => return 0x3F,
        }
    }
    mask
}

/// MSI-X state of a claimed function.
pub(super) struct Msix {
    layout: Layout,
    /// The table's pages, mapped for the kernel at the first enable.
    table: Option<MmioRegion>,
    /// MSI-X turned on by `enable_msix` (and not yet read back as off).
    on: bool,
    /// Unmasked entries and their vectors.
    vectors: [Option<(u16, Vector)>; MAX_VECTORS],
}

impl core::fmt::Debug for Msix {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Msix")
            .field("layout", &self.layout)
            .field("mapped", &self.table.is_some())
            .field("on", &self.on)
            .field("vectors", &self.vectors)
            .finish()
    }
}

impl Msix {
    pub(super) fn new(layout: Layout) -> Self {
        Self {
            layout,
            table: None,
            on: false,
            vectors: [None; MAX_VECTORS],
        }
    }

    /// Whether MSI-X is (or may be) on for this function.
    pub(super) fn active(&self) -> bool {
        self.on || self.vectors.iter().any(Option::is_some)
    }
}

/// Reads the table and PBA location of the MSI-X capability at `cap`.
pub(super) fn locate(
    m: &Mechanism,
    address: PciAddress,
    cap: u8,
) -> Result<Layout, super::BadCapabilityList> {
    let [control_at, table_at, pba_at] =
        super::msix_layout::registers(cap).ok_or(super::BadCapabilityList)?;
    let control = m.read32(address, control_at);
    let table = m.read32(address, table_at);
    let pba = m.read32(address, pba_at);
    Ok(Layout {
        cap,
        entries: (((control & TABLE_SIZE) >> 16) + 1) as u16,
        table_bar: (table & 0x7) as u8,
        table_offset: table & !0x7,
        pba_bar: (pba & 0x7) as u8,
    })
}

/// (BAR index, offset, length in bytes) of an MSI-X table.
pub type TableRange = (usize, u64, u64);

/// Where the table is inside its BAR, if it fits: (BAR index, offset,
/// length in bytes). Pure: also run by the every-boot self-test.
pub fn table_range(bar: u8, offset: u32, entries: u16, bar_len: Option<u64>) -> Option<TableRange> {
    let len = u64::from(entries) * ENTRY;
    let end = u64::from(offset).checked_add(len)?;
    if bar >= 6 || entries == 0 || entries > 2048 || end > bar_len? {
        return None;
    }
    Some((usize::from(bar), u64::from(offset), len))
}

impl PciFunction {
    /// Number of MSI-X table entries, if the function has MSI-X.
    pub fn msix_entries(&self) -> Option<u16> {
        self.msix.as_ref().map(|x| x.layout.entries)
    }

    /// Turns MSI-X on (the first time) and unmasks table entry `entry`,
    /// with a vector the kernel picks and `handler` on it. Returns the
    /// vector. The driver then tells the device which entry each source
    /// uses (virtio: the queue's `queue_msix_vector`).
    ///
    /// Same handler rules as `enable_msi`: interrupt context, short, may
    /// be called once with no work to do.
    ///
    /// The first `enable_msix` (MSI-X still off) needs bus mastering off:
    /// until every entry is masked, an entry the firmware left could send
    /// a message nobody chose (`BusMasterOn`).
    pub fn enable_msix(&mut self, entry: u16, handler: IrqHandler) -> Result<Vector, MsiError> {
        if self.interrupts_stuck {
            return Err(MsiError::Config);
        }
        if self.msi_vector.is_some() {
            return Err(MsiError::AlreadyEnabled);
        }
        let state = self.msix.as_ref().ok_or(MsiError::NoCapability)?;
        if !state.on && self.bus_master_enabled() != Ok(false) {
            return Err(MsiError::BusMasterOn);
        }
        let state = self.msix.as_ref().ok_or(MsiError::NoCapability)?;
        if entry >= state.layout.entries {
            return Err(MsiError::NoEntry);
        }
        if state.vectors.iter().flatten().any(|&(e, _)| e == entry) {
            return Err(MsiError::AlreadyEnabled);
        }
        if state.vectors.iter().all(Option::is_some) {
            return Err(MsiError::TooMany);
        }
        if !ipi::available() || smp::ipi_targets() & 1 == 0 {
            return Err(MsiError::NoLocalApic);
        }
        self.map_msix_table()?;
        self.msix_on()?;

        let vector = irq::register_local(handler).map_err(|_| MsiError::NoVector)?;
        let Some(msg) = msi::message(smp::apic_id_of(0), vector.0) else {
            let _ = irq::unregister_local(vector);
            return Err(MsiError::NoLocalApic);
        };
        let state = self.msix.as_mut().ok_or(MsiError::NoCapability)?;
        let table = state.table.as_ref().ok_or(MsiError::Table)?;
        let base = u64::from(entry) * ENTRY;
        if program_entry(table, base, msg)
            && let Some(slot) = state.vectors.iter_mut().find(|v| v.is_none())
        {
            *slot = Some((entry, vector));
            return Ok(vector);
        }
        // Masked again before the vector is free; if the mask will not
        // stick, the vector stays reserved and the function is marked.
        if mask_entry(table, base) {
            let _ = irq::unregister_local(vector);
        } else {
            self.mark_interrupts_stuck();
        }
        Err(MsiError::Config)
    }

    /// Masks table entry `entry` and releases its vector, once the mask
    /// reads back. On `Config` the vector stays reserved.
    pub fn disable_msix_entry(&mut self, entry: u16) -> Result<(), MsiError> {
        let state = self.msix.as_mut().ok_or(MsiError::NoCapability)?;
        let slot = state
            .vectors
            .iter_mut()
            .find(|v| v.is_some_and(|(e, _)| e == entry))
            .ok_or(MsiError::NotEnabled)?;
        let table = state.table.as_ref().ok_or(MsiError::Table)?;
        if !mask_entry(table, u64::from(entry) * ENTRY) {
            return Err(MsiError::Config);
        }
        if let Some((_, vector)) = slot.take() {
            let _ = irq::unregister_local(vector);
        }
        Ok(())
    }

    /// Turns MSI-X off and releases every vector, once the enable bit reads
    /// back as clear. On `Config` the vectors stay reserved.
    pub fn disable_msix(&mut self) -> Result<(), MsiError> {
        let address = self.address;
        let state = self.msix.as_mut().ok_or(MsiError::NoCapability)?;
        if !state.active() {
            return Err(MsiError::NotEnabled);
        }
        let cap = state.layout.cap;
        let off = with_mechanism(|m| {
            let control = m.read32(address, cap);
            m.write32(address, cap, control & !MSIX_ENABLE);
            m.read32(address, cap) & MSIX_ENABLE == 0
        })
        .unwrap_or(false);
        if !off {
            return Err(MsiError::Config);
        }
        state.on = false;
        for (_, vector) in state.vectors.iter_mut().filter_map(Option::take) {
            let _ = irq::unregister_local(vector);
        }
        Ok(())
    }

    /// Whether the device reports MSI-X enabled (read from the device).
    pub fn msix_enabled(&self) -> Result<bool, MsiError> {
        let cap = self.msix.as_ref().ok_or(MsiError::NoCapability)?.layout.cap;
        let address = self.address;
        with_mechanism(|m| m.read32(address, cap) & MSIX_ENABLE != 0).map_err(|_| MsiError::Config)
    }

    /// `Drop`: MSI-X off; vectors are released only if that read back.
    pub(super) fn drop_msix(&mut self) {
        if self.msix.as_ref().is_some_and(Msix::active) {
            let _ = self.disable_msix();
        }
    }

    /// Maps the table's pages for the kernel (once). The BAR is checked
    /// like any `map_bar`, and counts as mapped from then on.
    fn map_msix_table(&mut self) -> Result<(), MsiError> {
        let state = self.msix.as_ref().ok_or(MsiError::NoCapability)?;
        if state.table.is_some() {
            return Ok(());
        }
        let layout = state.layout;
        let bar_len = match self.bar(usize::from(layout.table_bar)) {
            Bar::Memory { len, .. } => Some(len),
            _ => None,
        };
        let (index, offset, len) = table_range(
            layout.table_bar,
            layout.table_offset,
            layout.entries,
            bar_len,
        )
        .ok_or(MsiError::Table)?;
        let region = self
            .map_range(index, offset, len)
            .map_err(|_| MsiError::Table)?;
        if let Some(state) = self.msix.as_mut() {
            state.table = Some(region);
        }
        Ok(())
    }

    /// Turns MSI-X on with every entry masked (once). Spec order, and never
    /// trusting one mask alone (security review of 9d-3b): every entry is
    /// masked and read back while MSI-X is still **off** (the table answers
    /// whatever the enable bit), then the function mask goes on, then the
    /// enable bit, and only then the function mask comes off.
    fn msix_on(&mut self) -> Result<(), MsiError> {
        let address = self.address;
        let state = self.msix.as_mut().ok_or(MsiError::NoCapability)?;
        if state.on {
            return Ok(());
        }
        let cap = state.layout.cap;
        let table = state.table.as_ref().ok_or(MsiError::Table)?;
        if !(0..u64::from(state.layout.entries)).all(|e| mask_entry(table, e * ENTRY)) {
            return Err(MsiError::Config);
        }
        let held = with_mechanism(|m| {
            let control = m.read32(address, cap) & !TABLE_SIZE & !MSIX_ENABLE;
            m.write32(address, cap, control | FUNCTION_MASK);
            m.write32(address, cap, control | FUNCTION_MASK | MSIX_ENABLE);
            let command = m.read32(address, COMMAND) & 0xFFFF;
            m.write32(address, COMMAND, command | CMD_INTX_DISABLE);
            m.read32(address, cap) & (MSIX_ENABLE | FUNCTION_MASK) == MSIX_ENABLE | FUNCTION_MASK
        })
        .unwrap_or(false);
        // From here MSI-X may be on: count it as on, so a failure below is
        // undone by `disable_msix` (or `Drop`).
        state.on = true;
        let released = held
            && with_mechanism(|m| {
                let control = m.read32(address, cap) & !TABLE_SIZE;
                m.write32(address, cap, control & !FUNCTION_MASK);
                m.read32(address, cap) & (MSIX_ENABLE | FUNCTION_MASK) == MSIX_ENABLE
            })
            .unwrap_or(false);
        if released {
            return Ok(());
        }
        if self.disable_msix().is_err() {
            self.mark_interrupts_stuck();
        }
        Err(MsiError::Config)
    }
}

/// Sets the entry's mask bit; whether it reads back set.
fn mask_entry(table: &MmioRegion, base: u64) -> bool {
    let control = base + 12;
    table
        .read::<u32>(control)
        .and_then(|c| table.write::<u32>(control, c | ENTRY_MASKED))
        .and_then(|()| table.read::<u32>(control))
        .is_some_and(|c| c & ENTRY_MASKED != 0)
}

/// Writes `msg` into the (masked) entry at `base` and unmasks it, only if
/// the message reads back as written: an upper address half left non-zero
/// would aim it at RAM.
fn program_entry(table: &MmioRegion, base: u64, msg: msi::Message) -> bool {
    let written = table.write::<u32>(base, msg.0).is_some()
        && table.write::<u32>(base + 4, 0).is_some()
        && table.write::<u32>(base + 8, msg.1).is_some()
        && table.read::<u32>(base) == Some(msg.0)
        && table.read::<u32>(base + 4) == Some(0)
        && table.read::<u32>(base + 8) == Some(msg.1);
    let control = base + 12;
    written
        && table
            .read::<u32>(control)
            .and_then(|c| table.write::<u32>(control, c & !ENTRY_MASKED))
            .and_then(|()| table.read::<u32>(control))
            .is_some_and(|c| c & ENTRY_MASKED == 0)
}

/// Checks that need no device (part of the every-boot PCI self-test).
pub fn validation_selftest() -> Result<(), &'static str> {
    // (BAR, offset, entries, BAR length if memory, expected range)
    type Case = (u8, u32, u16, Option<u64>, Option<TableRange>);
    let cases: [Case; 7] = [
        (1, 0, 3, Some(0x1000), Some((1, 0, 48))),
        (0, 0x2000, 64, Some(0x4000), Some((0, 0x2000, 1024))),
        (2, 0x1000, 256, Some(0x2000), Some((2, 0x1000, 4096))),
        (2, 0x1000, 257, Some(0x2000), None), // past the BAR's end
        (6, 0, 1, Some(0x1000), None),        // reserved BAR index
        (1, 0, 1, None, None),                // not a memory BAR
        (1, !7, 2048, Some(0x1000), None),
    ];
    for (bar, offset, entries, len, want) in cases {
        if table_range(bar, offset, entries, len) != want {
            return Err("an MSI-X table range was checked wrongly");
        }
    }
    // BAR 0 is 64-bit (slot 1 is its upper half), BAR 2 is I/O, BAR 3 and
    // BAR 4 are memory.
    let memory = Bar::Memory {
        base: 0x8000_0000,
        len: 0x1000,
        prefetchable: false,
    };
    let bars = [
        memory,
        Bar::None,
        Bar::Io {
            base: 0xC000,
            len: 0x20,
        },
        memory,
        memory,
        Bar::None,
    ];
    let kept: [(u8, u8, u8); 6] = [
        (3, 4, 0b1_1000),
        (0, 0, 0b0_0001),
        (1, 3, 0x3F), // upper half of the 64-bit BAR 0: keep all back
        (3, 2, 0x3F), // the PBA in an I/O BAR
        (6, 3, 0x3F), // reserved indicator
        (3, 7, 0x3F),
    ];
    for (table, pba, want) in kept {
        if reserved_bars(table, pba, &bars) != want {
            return Err("the MSI-X BARs were not kept back");
        }
    }
    Ok(())
}

/// QEMU matrix only (feature `selftest-pci-msix`, run with `--disk`): on
/// the modern virtio-blk function. Its MSI-X table BAR is refused to the
/// driver, MSI-X goes on with every entry masked, entry 0 gets a kernel
/// vector, queue 0 (a minimal split queue, interrupts wanted) is pointed at
/// it, and a sector read completes with a real MSI-X message. Then the entry is masked, MSI-X goes off and the
/// vector is released. Returns the vector.
#[cfg(feature = "selftest-pci-msix")]
pub fn qemu_selftest() -> Result<u8, &'static str> {
    use super::dma::DmaReach;
    use super::{BarError, claim};
    use crate::arch::x86_64::cpu;
    use core::sync::atomic::{AtomicU32, Ordering};
    use kitty_hal::{DmaMemory, RegisterBlock};

    static HITS: AtomicU32 = AtomicU32::new(0);
    static SEEN: AtomicU32 = AtomicU32::new(0);
    fn on_msix(vector: Vector) {
        SEEN.store(u32::from(vector.0), Ordering::Relaxed);
        HITS.fetch_add(1, Ordering::Relaxed);
    }
    const POLLS: u32 = 10_000_000;
    // Common configuration (virtio 1.x, 4.1.4.3).
    const STATUS: u64 = 20;
    const QUEUE_SELECT: u64 = 22;
    const QUEUE_SIZE: u64 = 24;
    const QUEUE_MSIX: u64 = 26;
    const QUEUE_ENABLE: u64 = 28;
    const QUEUE_NOTIFY_OFF: u64 = 30;
    const QUEUE_DESC: u64 = 32;
    const QUEUE_DRIVER: u64 = 40;
    const QUEUE_DEVICE: u64 = 48;

    let (address, layout) = find_virtio_block().ok_or("no modern virtio-blk (run with --disk)")?;
    let mut function = claim(address).map_err(|_| "could not claim virtio-blk")?;
    let msix = function
        .msix
        .as_ref()
        .ok_or("virtio-blk has no MSI-X")?
        .layout;
    if function.msix_enabled() != Ok(false) {
        return Err("MSI-X was on after the claim");
    }
    let reserved = function.interrupt_bars;
    let index = (0..6)
        .find(|i| reserved & (1 << i) != 0)
        .ok_or("no table BAR")?;
    if function.map_bar(index).err() != Some(BarError::Interrupts) {
        return Err("the MSI-X table BAR was handed to the driver");
    }
    let mut bars: [Option<MmioRegion>; 6] = core::array::from_fn(|_| None);
    for region in [layout.common, layout.device, layout.notify] {
        let i = usize::from(region.bar);
        let slot = bars.get_mut(i).ok_or("bad BAR index")?;
        if slot.is_none() {
            *slot = Some(function.map_bar(i).map_err(|_| "virtio BAR refused")?);
        }
    }
    let bar = |i: u8| bars.get(usize::from(i)).and_then(Option::as_ref);
    let common = bar(layout.common.bar).ok_or("no common BAR")?;
    let notify = bar(layout.notify.bar).ok_or("no notify BAR")?;
    let base = u64::from(layout.common.offset);

    // The first enable needs bus mastering off (entries not yet masked).
    function
        .enable_bus_master()
        .map_err(|_| "bus mastering refused")?;
    let early = function.enable_msix(0, on_msix);
    function
        .disable_bus_master()
        .map_err(|_| "bus mastering did not turn off")?;
    if early.err() != Some(MsiError::BusMasterOn) || function.msix_enabled() != Ok(false) {
        return Err("MSI-X was turned on with bus mastering on");
    }
    if function.enable_msix(msix.entries, on_msix).err() != Some(MsiError::NoEntry) {
        return Err("an entry past the table was accepted");
    }
    let vector = function
        .enable_msix(0, on_msix)
        .map_err(|_| "MSI-X refused")?;
    if function.enable_msix(0, on_msix).err() != Some(MsiError::AlreadyEnabled)
        || function.enable_msi(on_msix).err() != Some(MsiError::AlreadyEnabled)
    {
        return Err("a second interrupt grant was accepted");
    }

    layout
        .negotiate_read_only(common, POLLS)
        .map_err(|_| "virtio negotiation failed")?;
    let mut memory = function
        .alloc_dma(4096, DmaReach::Anywhere)
        .map_err(|_| "DMA refused")?;
    let tested = (|| {
        // A minimal split queue of 4 in one page, interrupts **not**
        // suppressed (the driver's queue polls with them off): descriptors
        // at 0, available ring at 64, used ring at 128, request header at
        // 256, data at 512, status byte at 1024.
        const SIZE: u16 = 4;
        const AVAIL: u64 = 64;
        const USED: u64 = 128;
        const HEADER: u64 = 256;
        const DATA: u64 = 512;
        const STATE: u64 = 1024;
        const NEXT: u16 = 1;
        const WRITE: u16 = 2;
        let page = memory.device_address(0).ok_or("DMA address")?;
        let dev = |o: u64| page + o;
        let chain = [
            (dev(HEADER), 16u32, NEXT, 1u16),
            (dev(DATA), 512, NEXT | WRITE, 2),
            (dev(STATE), 1, WRITE, 0),
        ];
        for (i, (addr, len, flags, next)) in chain.into_iter().enumerate() {
            let d = 16 * i as u64;
            memory.write64(d, addr).ok_or("desc")?;
            memory.write32(d + 8, len).ok_or("desc")?;
            memory.write16(d + 12, flags).ok_or("desc")?;
            memory.write16(d + 14, next).ok_or("desc")?;
        }
        // VIRTIO_BLK_T_IN, sector 0.
        memory.write32(HEADER, 0).ok_or("header")?;
        memory.write64(HEADER + 8, 0).ok_or("header")?;
        memory.write8(STATE, 0xFF).ok_or("status")?;
        memory.write16(AVAIL, 0).ok_or("avail")?; // flags: interrupts wanted
        memory.write16(AVAIL + 4, 0).ok_or("avail")?; // ring[0] = descriptor 0

        common.write16(base + QUEUE_SELECT, 0).ok_or("select")?;
        if common
            .read16(base + QUEUE_SIZE)
            .is_none_or(|max| max < SIZE)
        {
            return Err("queue 0 too small");
        }
        common.write16(base + QUEUE_SIZE, SIZE).ok_or("size")?;
        for (register, offset) in [(QUEUE_DESC, 0), (QUEUE_DRIVER, AVAIL), (QUEUE_DEVICE, USED)] {
            // 32-bit halves: the common configuration takes at most 4 bytes.
            let address = dev(offset);
            common
                .write32(base + register, address as u32)
                .ok_or("ring")?;
            common
                .write32(base + register + 4, (address >> 32) as u32)
                .ok_or("ring")?;
        }
        // Queue 0 signals through table entry 0.
        common.write16(base + QUEUE_MSIX, 0).ok_or("vector")?;
        if common.read16(base + QUEUE_MSIX) != Some(0) {
            return Err("the device refused MSI-X entry 0 for queue 0");
        }
        let notify_offset = layout
            .queue_notify_bar_offset(common.read16(base + QUEUE_NOTIFY_OFF).ok_or("notify")?)
            .map_err(|_| "notification outside BAR")?;
        common.write16(base + QUEUE_ENABLE, 1).ok_or("enable")?;
        function
            .enable_bus_master()
            .map_err(|_| "bus mastering refused")?;
        common.write8(base + STATUS, 15).ok_or("DRIVER_OK")?;
        if common.read8(base + STATUS) != Some(15) {
            return Err("DRIVER_OK refused");
        }

        let was_on = cpu::interrupts_enabled();
        cpu::enable_interrupts();
        core::sync::atomic::fence(Ordering::Release);
        memory.write16(AVAIL + 2, 1).ok_or("avail")?; // idx
        core::sync::atomic::fence(Ordering::SeqCst);
        notify.write16(notify_offset, 0).ok_or("notify")?;
        let delivered = (0..POLLS).any(|_| HITS.load(Ordering::Relaxed) > 0);
        if !was_on {
            cpu::disable_interrupts();
        }
        if memory.read16(USED + 2) != Some(1) || memory.read8(STATE) != Some(0) {
            return Err("the sector read did not complete");
        }
        if !delivered || SEEN.load(Ordering::Relaxed) != u32::from(vector.0) {
            return Err("the completion did not arrive as MSI-X on its vector");
        }
        if ipi::in_service(vector.0) {
            return Err("the MSI-X message was not acknowledged at the local APIC");
        }
        Ok(())
    })();

    // Teardown whatever happened: entry masked, MSI-X off, device reset,
    // bus mastering off, page freed.
    let masked = function.disable_msix_entry(0);
    let off = function.disable_msix();
    common.write8(base + STATUS, 0).ok_or("reset")?;
    if !(0..POLLS).any(|_| common.read8(base + STATUS) == Some(0)) {
        return Err("virtio-blk did not reset (DMA page leaked)");
    }
    function
        .disable_bus_master()
        .map_err(|_| "bus mastering did not turn off")?;
    function
        .free_dma(memory)
        .map_err(|_| "DMA page not freed")?;
    tested?;
    if masked.is_err()
        || off.is_err()
        || function.msix_enabled() != Ok(false)
        || function.disable_msix() != Err(MsiError::NotEnabled)
        || function.disable_msix_entry(0) != Err(MsiError::NotEnabled)
    {
        return Err("MSI-X state wrong after disabling");
    }
    // A fresh enable, then `disable_msix` alone releases every vector.
    function
        .enable_msix(1, on_msix)
        .map_err(|_| "re-enable refused")?;
    function
        .disable_msix()
        .map_err(|_| "MSI-X did not turn off")?;
    if function.msix_enabled() != Ok(false) || function.msix.as_ref().is_some_and(Msix::active) {
        return Err("MSI-X state wrong after the second disable");
    }
    Ok(vector.0)
}

/// The first modern virtio-blk function and its layout (read-only scan).
#[cfg(feature = "selftest-pci-msix")]
fn find_virtio_block() -> Option<(PciAddress, kitty_pci::VirtioBlockLayout)> {
    use super::super::{CONVENTIONAL_LEN, ConfigError, read_config};
    let mut found = None;
    let _ = kitty_pci::enumerate(
        |a, bytes| {
            let address = PciAddress::new(a.bus, a.device, a.function)?;
            match read_config(address, bytes) {
                Ok(()) => Ok(true),
                Err(ConfigError::Absent) => Ok(false),
                Err(error) => Err(error),
            }
        },
        |a, header| {
            if found.is_some() || !header.is_virtio_block() {
                return;
            }
            let mut snapshot = [0; CONVENTIONAL_LEN];
            let Ok(address) = PciAddress::new(a.bus, a.device, a.function) else {
                return;
            };
            if read_config(address, &mut snapshot).is_ok()
                && let Ok(config) = kitty_pci::ConfigSpace::parse(&snapshot)
                && let Ok(Some(layout)) = config.virtio_block_layout()
            {
                found = Some((address, layout));
            }
        },
    );
    found
}
