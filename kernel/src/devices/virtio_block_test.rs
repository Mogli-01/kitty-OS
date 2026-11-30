//! QEMU-only synthetic sector or GPT/FAT32 reads through the virtio split queue.

use crate::arch::x86_64::pci::claim::PciFunction;
use crate::arch::x86_64::pci::claim::dma::{DmaBuffer, DmaReach};
use crate::mm::vmm::MmioRegion;
use kitty_pci::{OwnedVirtioBlockQueue, VirtioBlockLayout};

const POLLS: u32 = 10_000_000;

pub(super) fn read_sector(
    function: &mut PciFunction,
    common: &MmioRegion,
    layout: VirtioBlockLayout,
) -> Result<(), &'static str> {
    // The initial probe already owns the common BAR. Map any other BARs
    // used for the device configuration and notification exactly once.
    let mut extra: [Option<MmioRegion>; 6] = core::array::from_fn(|_| None);
    for region in [layout.device, layout.notify] {
        let index = usize::from(region.bar);
        let slot = extra.get_mut(index).ok_or("invalid BAR index")?;
        if region.bar != layout.common.bar && slot.is_none() {
            *slot = Some(function.map_bar(index).map_err(|_| "BAR map refused")?);
        }
    }
    let bar = |index: u8| {
        if index == layout.common.bar {
            Some(common)
        } else {
            extra.get(usize::from(index)).and_then(Option::as_ref)
        }
    };
    let device = bar(layout.device.bar).ok_or("device BAR missing")?;
    let notify = bar(layout.notify.bar).ok_or("notification BAR missing")?;
    let base = u64::from(layout.common.offset);
    let capacity = layout
        .read_capacity(common, device, 100)
        .ok_or("capacity unavailable or kept changing")?;
    let memory = function
        .alloc_dma(4096, DmaReach::Anywhere)
        .map_err(|_| "DMA allocation refused")?;
    let mut queue = match OwnedVirtioBlockQueue::from_dma(memory, capacity) {
        Ok(queue) => queue,
        Err((memory, _)) => {
            stop_and_free(function, common, base, memory)?;
            return Err("queue initialization refused");
        }
    };
    let tested = (|| {
        let offset = queue
            .configure(common, &layout)
            .map_err(|_| "queue configuration refused")?;
        let notify_offset = layout
            .queue_notify_bar_offset(offset)
            .map_err(|_| "notification outside BAR")?;
        function
            .enable_bus_master()
            .map_err(|_| "bus mastering refused")?;
        common
            .write::<u8>(base + 20, 15)
            .ok_or("DRIVER_OK unavailable")?;
        if common.read::<u8>(base + 20) != Some(15) {
            return Err("DRIVER_OK refused");
        }
        #[cfg(feature = "selftest-virtio-storage")]
        let result = super::storage_test::read_disk(&mut queue, notify, notify_offset, capacity)?;
        #[cfg(not(feature = "selftest-virtio-storage"))]
        let result = "sectors";
        #[cfg(not(feature = "selftest-virtio-storage"))]
        let mut bytes = [0; 512];
        // Reuse the queue beyond its eight ring entries.
        #[cfg(not(feature = "selftest-virtio-storage"))]
        for sector in 0..12 {
            queue
                .read_sector(sector, &mut bytes, notify, notify_offset, POLLS)
                .map_err(|_| "sector read failed")?;
            for (offset, byte) in bytes.iter().enumerate() {
                let expected = ((sector * 17 + offset as u64) % 251) as u8;
                if *byte != expected {
                    return Err("sector content mismatch");
                }
            }
        }
        Ok(result)
    })();
    stop_and_free(function, common, base, queue.into_dma())?;
    let result = tested?;
    #[cfg(feature = "selftest-virtio-storage")]
    crate::console::debug_print(format_args!(
        "[storage] virtio GPT/FAT32 read verified ({result} GPT), DMA freed after reset\n"
    ));
    #[cfg(not(feature = "selftest-virtio-storage"))]
    let _ = result;
    #[cfg(not(feature = "selftest-virtio-storage"))]
    crate::console::debug_print(format_args!(
        "[pci] virtio-blk sector reads verified: 12 sectors, ring reused, DMA freed after reset\n"
    ));
    Ok(())
}

fn stop_and_free(
    function: &mut PciFunction,
    common: &MmioRegion,
    base: u64,
    memory: DmaBuffer,
) -> Result<(), &'static str> {
    // Stop the device before returning any DMA page, even after a timeout.
    common
        .write::<u8>(base + 20, 0)
        .ok_or("reset unavailable")?;
    let stopped = (0..POLLS).any(|_| common.read::<u8>(base + 20) == Some(0));
    if !stopped {
        return Err("device did not reset");
    }
    function
        .disable_bus_master()
        .map_err(|_| "bus mastering did not stop")?;
    function
        .free_dma(memory)
        .map_err(|_| "DMA release refused")?;
    Ok(())
}
