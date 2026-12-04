//! Retains one read-only NVMe namespace for capability-based VFS access.
use crate::arch::x86_64::pci::{
    PciAddress,
    claim::{
        PciFunction, claim,
        dma::{DmaBuffer, DmaReach},
    },
};
use crate::{mm::vmm::MmioRegion, sync::IrqSpinLock};
use kitty_nvme::{ADMIN_DMA_BYTES, AdminQueue, IO_DMA_BYTES, Namespace, ReadQueue, disable};
use kitty_storage::{ReadError, ReadSectors};
const POLLS: u32 = 1_000_000;
const SECTOR_BYTES: usize = 512;

struct Controller {
    function: PciFunction,
    registers: MmioRegion,
    admin: Option<AdminQueue<DmaBuffer>>,
    read: Option<ReadQueue<DmaBuffer>>,
    pending_io: Option<DmaBuffer>,
    geometry: Option<Namespace>,
}
impl Controller {
    fn open() -> Result<Self, &'static str> {
        let mut address = None;
        super::pci::walk(|candidate, header| {
            if address.is_none()
                && matches!(header.layout, kitty_pci::Layout::Endpoint(_))
                && (header.class, header.subclass, header.programming_interface) == (1, 8, 2)
            {
                address = Some(candidate);
            }
        })
        .map_err(|_| "PCI scan")?;
        let address = address.ok_or("no NVMe controller")?;
        let address = PciAddress::new(address.bus, address.device, address.function)
            .map_err(|_| "PCI address")?;
        let mut function = claim(address).map_err(|_| "PCI claim")?;
        if function.bus_master_enabled() != Ok(false) {
            return Err("DMA enabled before setup");
        }
        let registers = function
            .map_bar(0)
            .map_err(|_| "NVMe registers unavailable")?;
        disable(&registers, POLLS).map_err(|_| "initial disable")?;
        let memory = function
            .alloc_dma(ADMIN_DMA_BYTES, DmaReach::Below4G)
            .map_err(|_| "admin DMA allocation")?;
        let admin = match AdminQueue::new(memory) {
            Ok(admin) => admin,
            Err((memory, _)) => {
                function.free_dma(memory).map_err(|_| "free unused DMA")?;
                return Err("admin DMA layout");
            }
        };
        let mut controller = Self {
            function,
            registers,
            admin: Some(admin),
            read: None,
            pending_io: None,
            geometry: None,
        };
        controller.configure()?;
        Ok(controller)
    }
    fn configure(&mut self) -> Result<(), &'static str> {
        // Both grants must exist before bus mastering is enabled. Keep the
        // second grant owned even if Identify or queue creation fails.
        self.pending_io = Some(
            self.function
                .alloc_dma(IO_DMA_BYTES, DmaReach::Below4G)
                .map_err(|_| "I/O DMA allocation")?,
        );
        let admin = self.admin.as_mut().ok_or("admin queue missing")?;
        admin
            .configure(&self.registers, self.registers.len())
            .map_err(|_| "admin configuration")?;
        self.function
            .enable_bus_master()
            .map_err(|_| "enable DMA")?;
        admin
            .start(&self.registers, POLLS)
            .map_err(|_| "controller start")?;
        let mut response = [0; 4096];
        admin
            .identify_namespace(&self.registers, 1, &mut response, POLLS)
            .map_err(|_| "Identify namespace 1")?;
        let geometry = Namespace::from_identify(&response).map_err(|_| "namespace geometry")?;
        // The current process mount path interprets GPT LBAs as 512-byte
        // sectors, like virtio/AHCI. Reject other native formats explicitly.
        if geometry.sector_bytes() != SECTOR_BYTES as u32 {
            return Err("unsupported native sector size");
        }
        let memory = self.pending_io.take().ok_or("I/O DMA missing")?;
        self.read = match ReadQueue::new(memory, 1, geometry) {
            Ok(queue) => Some(queue),
            Err((memory, _)) => {
                self.pending_io = Some(memory);
                return Err("I/O DMA layout");
            }
        };
        admin
            .create_io_queues(
                &self.registers,
                self.read.as_mut().ok_or("I/O queue missing")?,
                POLLS,
            )
            .map_err(|_| "I/O queue creation")?;
        self.geometry = Some(geometry);
        Ok(())
    }
    fn stop(&mut self) -> Result<(), &'static str> {
        let buffers = [
            self.admin.take().map(AdminQueue::into_dma),
            self.read.take().map(ReadQueue::into_dma),
            self.pending_io.take(),
        ];
        self.geometry = None;
        if buffers.iter().all(Option::is_none) {
            return Ok(());
        }
        let stopped = disable(&self.registers, POLLS);
        let disabled = self.function.disable_bus_master();
        if stopped.is_err() || disabled.is_err() {
            // Dropping the tokens quarantines their frames. Never recycle
            // either grant while any engine/PCI transaction might reach it.
            return Err("controller did not quiesce");
        }
        let mut failed = false;
        for memory in buffers.into_iter().flatten() {
            failed |= self.function.free_dma(memory).is_err();
        }
        if failed { Err("free DMA") } else { Ok(()) }
    }
}
impl Drop for Controller {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

struct Slot {
    controller: Option<Controller>,
    attempted: bool,
}
static DEVICE: IrqSpinLock<Slot> = IrqSpinLock::new(Slot {
    controller: None,
    attempted: false,
});

/// One attempt per boot, only when the preceding storage backends are absent.
pub(super) fn install() -> Result<(), &'static str> {
    let mut slot = DEVICE.lock();
    if slot.attempted {
        return Err("controller installation already attempted");
    }
    slot.attempted = true;
    #[cfg(feature = "selftest-nvme-failure")]
    let before = crate::arch::x86_64::pci::claim::dma::stats();
    let result = Controller::open();
    #[cfg(feature = "selftest-nvme-failure")]
    if result.is_err() {
        assert_eq!(
            crate::arch::x86_64::pci::claim::dma::stats(),
            before,
            "failed NVMe setup retained DMA"
        );
        crate::console::debug_print(format_args!(
            "[nvme] failed setup verified: DMA grants returned\n"
        ));
    }
    slot.controller = Some(result?);
    Ok(())
}
#[derive(Clone, Copy)]
pub(super) struct Disk {
    geometry: Namespace,
}
pub(super) fn disk() -> Option<Disk> {
    Some(Disk {
        geometry: DEVICE.lock().controller.as_ref()?.geometry?,
    })
}
impl Disk {
    #[cfg(feature = "selftest-disk-fs")]
    pub(super) fn shutdown(self) -> Result<(), ReadError> {
        #[cfg(feature = "selftest-nvme-disk-fs")]
        parallel_readers().map_err(|_| ReadError)?;
        let mut controller = DEVICE.lock().controller.take().ok_or(ReadError)?;
        #[cfg(feature = "selftest-nvme-disk-fs")]
        let before = crate::arch::x86_64::pci::claim::dma::stats();
        controller.stop().map_err(|_| ReadError)?;
        #[cfg(feature = "selftest-nvme-disk-fs")]
        {
            let after = crate::arch::x86_64::pci::claim::dma::stats();
            // stats reports live pages and leaked pages, not grant counts.
            let pages = (ADMIN_DMA_BYTES + IO_DMA_BYTES) / 4096;
            if after.0.checked_add(pages) != Some(before.0) || after.1 != before.1 {
                return Err(ReadError);
            }
            crate::console::debug_print(format_args!(
                "[nvme] persistent controller stopped: both DMA grants freed\n"
            ));
        }
        Ok(())
    }
}
impl ReadSectors for Disk {
    fn sector_bytes(&self) -> u32 {
        self.geometry.sector_bytes()
    }
    fn sector_count(&self) -> u64 {
        self.geometry.sector_count()
    }
    fn read_sectors(&self, first: u64, out: &mut [u8]) -> Result<(), ReadError> {
        if !out.len().is_multiple_of(SECTOR_BYTES)
            || first
                .checked_add((out.len() / SECTOR_BYTES) as u64)
                .is_none_or(|end| end > self.geometry.sector_count())
        {
            return Err(ReadError);
        }
        for (index, sector) in out.as_chunks_mut::<SECTOR_BYTES>().0.iter_mut().enumerate() {
            // One bounded command per lock; restore IRQs between sectors.
            let mut slot = DEVICE.lock();
            let controller = slot.controller.as_mut().ok_or(ReadError)?;
            if controller.geometry != Some(self.geometry) {
                return Err(ReadError);
            }
            controller
                .read
                .as_mut()
                .ok_or(ReadError)?
                .read_sector(&controller.registers, first + index as u64, sector, POLLS)
                .map_err(|_| ReadError)?;
        }
        Ok(())
    }
}

#[cfg(feature = "selftest-nvme-disk-fs")]
fn parallel_readers() -> Result<(), &'static str> {
    use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};
    static DONE: AtomicU8 = AtomicU8::new(0);
    static FAILED: AtomicBool = AtomicBool::new(false);
    fn reader() {
        let good = disk().is_some_and(|disk| {
            let mut bytes = [0; SECTOR_BYTES];
            let Some(last) = disk.sector_count().checked_sub(1) else {
                return false;
            };
            for _ in 0..4 {
                if disk.read_sectors(0, &mut bytes).is_err()
                    || bytes[450] != 0xee
                    || bytes[510..] != [0x55, 0xaa]
                    || disk.read_sectors(last, &mut bytes).is_err()
                    || &bytes[..8] != b"EFI PART"
                {
                    return false;
                }
            }
            true
        });
        if !good {
            FAILED.store(true, Ordering::Release);
        }
        DONE.fetch_add(1, Ordering::Release);
    }
    DONE.store(0, Ordering::Release);
    FAILED.store(false, Ordering::Release);
    crate::sched::spawn("nvme-reader-a", reader).map_err(|_| "first reader spawn")?;
    crate::sched::spawn("nvme-reader-b", reader).map_err(|_| "second reader spawn")?;
    for _ in 0..1_000_000 {
        if DONE.load(Ordering::Acquire) == 2 {
            if FAILED.load(Ordering::Acquire) {
                return Err("concurrent NVMe read");
            }
            crate::console::debug_print(format_args!("[nvme] persistent readers completed: 2\n"));
            return Ok(());
        }
        crate::sched::yield_now();
    }
    Err("concurrent NVMe reader timeout")
}
