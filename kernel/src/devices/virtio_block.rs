//! Opt-in, read-only virtio-blk controller retained across kernel calls.

use crate::arch::x86_64::pci::{
    PciAddress,
    claim::{
        Bar, PciFunction, claim,
        dma::{DmaBuffer, DmaReach},
    },
};
use crate::mm::vmm::MmioRegion;
use crate::sync::IrqSpinLock;
use kitty_hal::RegisterBlock;
use kitty_pci::{OwnedVirtioBlockQueue, VirtioBlockLayout};
use kitty_storage::{ReadError, ReadSectors};

const POLLS: u32 = 10_000_000;
const SECTOR_BYTES: usize = 512;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Unavailable,
    Claim,
    Layout,
    Registers,
    Negotiation,
    Capacity,
    Dma,
    Queue,
    Reset,
}

struct Controller {
    address: PciAddress,
    function: PciFunction,
    bars: [Option<MmioRegion>; 6],
    layout: VirtioBlockLayout,
    capacity: u64,
    notify_offset: u64,
    queue: Option<OwnedVirtioBlockQueue<DmaBuffer>>,
}

impl Controller {
    fn start(address: PciAddress, layout: VirtioBlockLayout) -> Result<Self, Error> {
        let mut function = claim(address).map_err(|_| Error::Claim)?;
        let lengths = core::array::from_fn(|index| match function.bar(index) {
            Bar::Memory { len, .. } => Some(len),
            _ => None,
        });
        layout
            .validate_bar_lengths(&lengths)
            .map_err(|_| Error::Layout)?;
        let mut bars: [Option<MmioRegion>; 6] = core::array::from_fn(|_| None);
        for region in [layout.common, layout.device, layout.notify] {
            let index = usize::from(region.bar);
            let slot = bars.get_mut(index).ok_or(Error::Layout)?;
            if slot.is_none() {
                *slot = Some(function.map_bar(index).map_err(|_| Error::Registers)?);
            }
        }
        let mut controller = Self {
            address,
            function,
            bars,
            layout,
            capacity: 0,
            notify_offset: 0,
            queue: None,
        };
        controller.prepare()?;
        Ok(controller)
    }

    fn prepare(&mut self) -> Result<(), Error> {
        let common = self
            .bars
            .get(usize::from(self.layout.common.bar))
            .and_then(Option::as_ref)
            .ok_or(Error::Registers)?;
        let device = self
            .bars
            .get(usize::from(self.layout.device.bar))
            .and_then(Option::as_ref)
            .ok_or(Error::Registers)?;
        if self
            .layout
            .common_config(common)
            .is_none_or(|config| config.num_queues == 0)
        {
            return Err(Error::Registers);
        }
        if self.function.bus_master_enabled() != Ok(false) {
            return Err(Error::Dma);
        }
        self.layout
            .negotiate_read_only(common, POLLS)
            .map_err(|_| Error::Negotiation)?;
        self.capacity = self
            .layout
            .read_capacity(common, device, 100)
            .ok_or(Error::Capacity)?;
        let memory = self
            .function
            .alloc_dma(4096, DmaReach::Anywhere)
            .map_err(|_| Error::Dma)?;
        let queue = match OwnedVirtioBlockQueue::from_dma(memory, self.capacity) {
            Ok(queue) => queue,
            Err((memory, _)) => {
                reset_and_free(&mut self.function, common, self.layout, memory)?;
                return Err(Error::Queue);
            }
        };
        self.queue = Some(queue);
        let offset = self
            .queue
            .as_mut()
            .ok_or(Error::Queue)?
            .configure(common, &self.layout)
            .map_err(|_| Error::Queue)?;
        self.notify_offset = self
            .layout
            .queue_notify_bar_offset(offset)
            .map_err(|_| Error::Layout)?;
        self.function.enable_bus_master().map_err(|_| Error::Dma)?;
        let status = u64::from(self.layout.common.offset) + 20;
        common.write8(status, 15).ok_or(Error::Registers)?;
        if common.read8(status) != Some(15) {
            return Err(Error::Registers);
        }
        Ok(())
    }

    fn read_sector(&mut self, first: u64, out: &mut [u8; SECTOR_BYTES]) -> Result<(), ReadError> {
        let notify = self
            .bars
            .get(usize::from(self.layout.notify.bar))
            .and_then(Option::as_ref)
            .ok_or(ReadError)?;
        self.queue
            .as_mut()
            .ok_or(ReadError)?
            .read_sector(first, out, notify, self.notify_offset, POLLS)
            .map_err(|_| ReadError)
    }

    fn stop(&mut self) -> Result<(), Error> {
        let Some(queue) = self.queue.take() else {
            return Ok(());
        };
        let common = self
            .bars
            .get(usize::from(self.layout.common.bar))
            .and_then(Option::as_ref)
            .ok_or(Error::Registers)?;
        reset_and_free(&mut self.function, common, self.layout, queue.into_dma())
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        // A failed stop leaves the DMA buffer leaked by DmaBuffer::drop,
        // never returned to the allocator while a device may still use it.
        let _ = self.stop();
    }
}

fn reset_and_free(
    function: &mut PciFunction,
    common: &MmioRegion,
    layout: VirtioBlockLayout,
    memory: DmaBuffer,
) -> Result<(), Error> {
    let status = u64::from(layout.common.offset) + 20;
    common.write8(status, 0).ok_or(Error::Registers)?;
    if !(0..POLLS).any(|_| common.read8(status) == Some(0)) {
        return Err(Error::Reset);
    }
    function.disable_bus_master().map_err(|_| Error::Dma)?;
    function.free_dma(memory).map_err(|_| Error::Dma)
}

static DEVICE: IrqSpinLock<Option<Controller>> = IrqSpinLock::new(None);

/// Read-only token for one controller identity and stable geometry.
/// It carries no process rights; only trusted kernel code obtains it.
#[derive(Clone, Copy)]
pub struct Disk {
    address: PciAddress,
    capacity: u64,
}

pub(super) fn install(address: kitty_pci::Address, layout: VirtioBlockLayout) -> Result<(), Error> {
    let mut slot = DEVICE.lock();
    if slot.is_some() {
        return Ok(());
    }
    let address = PciAddress::new(address.bus, address.device, address.function)
        .map_err(|_| Error::Layout)?;
    *slot = Some(Controller::start(address, layout)?);
    Ok(())
}

pub fn disk() -> Option<Disk> {
    DEVICE.lock().as_ref().map(|controller| Disk {
        address: controller.address,
        capacity: controller.capacity,
    })
}

/// Stops the controller and invalidates its read tokens. No new controller
/// can silently replace the device behind an existing token.
pub fn shutdown() -> Result<(), Error> {
    let mut controller = DEVICE.lock().take().ok_or(Error::Unavailable)?;
    controller.stop()
}

impl ReadSectors for Disk {
    fn sector_bytes(&self) -> u32 {
        SECTOR_BYTES as u32
    }
    fn sector_count(&self) -> u64 {
        self.capacity
    }
    fn read_sectors(&self, first: u64, out: &mut [u8]) -> Result<(), ReadError> {
        let count = (out.len() / SECTOR_BYTES) as u64;
        if !out.len().is_multiple_of(SECTOR_BYTES)
            || first
                .checked_add(count)
                .is_none_or(|end| end > self.capacity)
        {
            return Err(ReadError);
        }
        for (index, sector) in out.as_chunks_mut::<SECTOR_BYTES>().0.iter_mut().enumerate() {
            // Serialize one sector at a time and restore interrupts between
            // sectors. Every hardware wait has a fixed poll limit.
            let mut slot = DEVICE.lock();
            let controller = slot.as_mut().ok_or(ReadError)?;
            if controller.address != self.address || controller.capacity != self.capacity {
                return Err(ReadError);
            }
            controller.read_sector(first + index as u64, sector)?;
        }
        Ok(())
    }
}

#[cfg(feature = "selftest-virtio-persistent")]
pub fn selftest_late() -> Result<(), &'static str> {
    let source = disk().ok_or("controller missing")?;
    let mut untouched = [0xA5; SECTOR_BYTES];
    let tested = (|| {
        if source.read_sectors(source.capacity, &mut untouched) != Err(ReadError)
            || untouched != [0xA5; SECTOR_BYTES]
        {
            return Err("out-of-range sector was accepted");
        }
        let first = super::storage_test::verify(source)?;
        let second = super::storage_test::verify(source)?;
        if first != second {
            return Err("GPT changed between reads");
        }
        parallel_readers()?;
        Ok(first)
    })();
    shutdown().map_err(|_| "controller shutdown failed")?;
    if disk().is_some() || source.read_sectors(0, &mut untouched) != Err(ReadError) {
        return Err("stale token still reads after shutdown");
    }
    let copy = tested?;
    crate::console::debug_print(format_args!(
        "[storage] persistent virtio GPT/FAT32 verified after process self-tests ({copy:?} GPT), DMA freed after reset\n"
    ));
    Ok(())
}

#[cfg(feature = "selftest-virtio-persistent")]
fn parallel_readers() -> Result<(), &'static str> {
    use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};
    static DONE: AtomicU8 = AtomicU8::new(0);
    static FAILED: AtomicBool = AtomicBool::new(false);
    fn reader() {
        // Keep worker stacks bounded to a sector buffer. GPT/FAT32 mount
        // validation runs on the boot stack before these transport readers.
        let verified = disk().is_some_and(|source| {
            let mut bytes = [0; SECTOR_BYTES];
            let Some(last) = source.capacity.checked_sub(1) else {
                return false;
            };
            source.read_sectors(0, &mut bytes).is_ok()
                && bytes[450] == 0xEE
                && bytes[510..] == [0x55, 0xAA]
                && source.read_sectors(last, &mut bytes).is_ok()
                && bytes[..8] == *b"EFI PART"
        });
        if !verified {
            FAILED.store(true, Ordering::Release);
        }
        DONE.fetch_add(1, Ordering::Release);
    }
    DONE.store(0, Ordering::Release);
    FAILED.store(false, Ordering::Release);
    crate::sched::spawn("virtio-reader-a", reader).map_err(|_| "cannot spawn first reader")?;
    crate::sched::spawn("virtio-reader-b", reader).map_err(|_| "cannot spawn second reader")?;
    for _ in 0..1_000_000 {
        if DONE.load(Ordering::Acquire) == 2 {
            if FAILED.load(Ordering::Acquire) {
                return Err("concurrent reader failed");
            }
            crate::console::debug_print(format_args!(
                "[storage] persistent virtio readers completed: 2\n"
            ));
            return Ok(());
        }
        crate::sched::yield_now();
    }
    Err("concurrent readers did not complete")
}
