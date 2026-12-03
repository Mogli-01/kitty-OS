//! Retains an AHCI boot disk for capability-based VFS reads.

use crate::arch::x86_64::pci::claim::{
    PciFunction,
    dma::{DmaBuffer, DmaReach},
};
use crate::mm::vmm::MmioRegion;
use crate::sync::IrqSpinLock;
use kitty_ahci::{DMA_BYTES, Identify, ReadQueue, stop_all};
use kitty_storage::{ReadError, ReadSectors};

use super::ahci_probe::{self, ProbeError};

const POLLS: u32 = 10_000_000;
const SECTOR_BYTES: usize = 512;

struct Controller {
    function: PciFunction,
    registers: MmioRegion,
    queue: Option<ReadQueue<DmaBuffer>>,
    geometry: Option<Identify>,
}

impl Controller {
    fn open() -> Result<Self, &'static str> {
        let (mut function, registers, port) =
            ahci_probe::discover_disk().map_err(|error| match error {
                ProbeError::Claim => "PCI claim",
                ProbeError::Bar => "BAR mapping",
                ProbeError::Queue(kitty_ahci::QueueError::NoDisk) => "no ATA disk",
                ProbeError::Queue(_) => "SATA port registers",
            })?;
        stop_all(&registers, POLLS).map_err(|_| "stop motors before setup")?;
        let memory = function
            .alloc_dma(DMA_BYTES, DmaReach::Below4G)
            .map_err(|_| "DMA allocation")?;
        let queue = match ReadQueue::new(memory, port) {
            Ok(queue) => queue,
            Err((memory, _)) => {
                function.free_dma(memory).map_err(|_| "free unused DMA")?;
                return Err("invalid queue memory");
            }
        };
        let mut controller = Self {
            function,
            registers,
            queue: Some(queue),
            geometry: None,
        };
        controller.configure()?;
        Ok(controller)
    }

    fn configure(&mut self) -> Result<(), &'static str> {
        let queue = self.queue.as_mut().ok_or("queue unavailable")?;
        queue
            .configure(&self.registers)
            .map_err(|_| "queue configuration")?;
        self.function
            .enable_bus_master()
            .map_err(|_| "enable DMA")?;
        let geometry = queue
            .identify(&self.registers, POLLS)
            .map_err(|_| "IDENTIFY failed")?;
        if geometry.sector_bytes() != SECTOR_BYTES as u32 {
            return Err("unsupported sector size");
        }
        self.geometry = Some(geometry);
        Ok(())
    }

    fn stop(&mut self) -> Result<(), &'static str> {
        let Some(queue) = self.queue.take() else {
            return Ok(());
        };
        let stopped = stop_all(&self.registers, POLLS);
        let disabled = self.function.disable_bus_master();
        if stopped.is_err() || disabled.is_err() {
            // Dropping the DMA token leaves its frames unreclaimable.
            return Err("controller did not quiesce");
        }
        self.function
            .free_dma(queue.into_dma())
            .map_err(|_| "free DMA")
    }
}

impl Drop for Controller {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

struct Slot {
    controller: Option<Controller>,
    retired: bool,
}

static DEVICE: IrqSpinLock<Slot> = IrqSpinLock::new(Slot {
    controller: None,
    retired: false,
});

/// Called once during boot when no virtio block device is available.
pub(super) fn install() -> Result<(), &'static str> {
    let mut device = DEVICE.lock();
    if device.retired || device.controller.is_some() {
        return Err("device has already been installed");
    }
    device.controller = Some(Controller::open()?);
    Ok(())
}

#[derive(Clone, Copy)]
pub(super) struct Disk {
    geometry: Identify,
}

pub(super) fn disk() -> Option<Disk> {
    let device = DEVICE.lock();
    Some(Disk {
        geometry: device.controller.as_ref()?.geometry?,
    })
}

impl Disk {
    #[cfg(feature = "selftest-disk-fs")]
    pub(super) fn shutdown(self) -> Result<(), ReadError> {
        let mut device = {
            let mut slot = DEVICE.lock();
            let controller = slot.controller.take().ok_or(ReadError)?;
            slot.retired = true;
            controller
        };
        device.stop().map_err(|_| ReadError)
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
        let (sectors, tail) = out.as_chunks_mut::<SECTOR_BYTES>();
        if !tail.is_empty()
            || first
                .checked_add(sectors.len() as u64)
                .is_none_or(|end| end > self.sector_count())
        {
            return Err(ReadError);
        }
        for (index, sector) in sectors.iter_mut().enumerate() {
            // Restore interrupts between sectors and recheck the lifetime
            // of the controller before each command.
            let mut device = DEVICE.lock();
            let controller = device.controller.as_mut().ok_or(ReadError)?;
            let queue = controller.queue.as_mut().ok_or(ReadError)?;
            queue
                .read_sector(&controller.registers, first + index as u64, sector, POLLS)
                .map_err(|_| ReadError)?;
        }
        Ok(())
    }
}
