//! Adapts the kernel's configuration reader to the PCI driver's enumeration.

use crate::arch::x86_64::pci::{ConfigError, PciAddress, read_config};

pub fn enumerate() -> Result<usize, ConfigError> {
    let mut count = 0;
    walk(|address, header| {
        count += 1;
        #[cfg(not(feature = "selftest-pci-enumeration"))]
        let _ = (address, header);
        #[cfg(feature = "selftest-pci-enumeration")]
        crate::kprintln!(
            "[pci] {:02x}:{:02x}.{} class {:02x}:{:02x}",
            address.bus,
            address.device,
            address.function,
            header.class,
            header.subclass
        );
        #[cfg(any(feature = "selftest-virtio-blk-pci", feature = "virtio-block"))]
        if header.is_virtio_block() {
            crate::console::debug_print(format_args!(
                "[pci] virtio-blk device ID {:04x}\n",
                header.device_id,
            ));
            probe_virtio_block(address);
        }
    })?;
    Ok(count)
}

pub(super) fn walk(
    visit: impl FnMut(kitty_pci::Address, kitty_pci::Header),
) -> Result<(), ConfigError> {
    kitty_pci::enumerate(
        |address, bytes| {
            let address = PciAddress::new(address.bus, address.device, address.function)?;
            match read_config(address, bytes) {
                Ok(()) => Ok(true),
                Err(ConfigError::Absent) => Ok(false),
                Err(error) => Err(error),
            }
        },
        visit,
    )
}

#[cfg(any(feature = "selftest-virtio-blk-pci", feature = "virtio-block"))]
fn probe_virtio_block(address: kitty_pci::Address) {
    let mut snapshot = [0; crate::arch::x86_64::pci::CONVENTIONAL_LEN];
    let config = PciAddress::new(address.bus, address.device, address.function)
        .and_then(|address| read_config(address, &mut snapshot))
        .ok()
        .and_then(|()| kitty_pci::ConfigSpace::parse(&snapshot).ok());
    if let Some(config) = config
        && let Ok(Some(layout)) = config.virtio_block_layout()
    {
        crate::kprintln!("[pci] virtio-blk modern configuration discovered");
        #[cfg(feature = "virtio-block")]
        match super::virtio_block::install(address, layout) {
            Ok(()) => crate::console::debug_print(format_args!(
                "[storage] virtio-blk read-only controller ready\n"
            )),
            Err(error) => crate::console::debug_print(format_args!(
                "[storage] virtio-blk controller unavailable ({error:?})\n"
            )),
        }
        #[cfg(all(feature = "selftest-virtio-blk-mmio", not(feature = "virtio-block")))]
        assert!(
            probe_virtio_common(address, layout),
            "virtio-blk MMIO self-test failed"
        );
        #[cfg(not(feature = "selftest-virtio-blk-mmio"))]
        let _ = layout;
    }
}

/// Opt-in QEMU test: claims only a discovered modern virtio-blk endpoint.
#[cfg(all(feature = "selftest-virtio-blk-mmio", not(feature = "virtio-block")))]
fn probe_virtio_common(address: kitty_pci::Address, layout: kitty_pci::VirtioBlockLayout) -> bool {
    use crate::arch::x86_64::pci::claim::{Bar, claim};
    use kitty_hal::RegisterBlock;

    let Ok(address) = PciAddress::new(address.bus, address.device, address.function) else {
        return false;
    };
    let Ok(mut function) = claim(address) else {
        return false;
    };
    let lengths = core::array::from_fn(|index| match function.bar(index) {
        Bar::Memory { len, .. } => Some(len),
        _ => None,
    });
    if layout.validate_bar_lengths(&lengths).is_err() {
        return false;
    }
    let Ok(registers) = function.map_bar(usize::from(layout.common.bar)) else {
        return false;
    };
    if registers.read8(registers.len()).is_some()
        || registers.read16(1).is_some()
        || registers.write8(registers.len(), 0).is_some()
        || registers.write16(1, 0).is_some()
    {
        return false;
    }
    let Some(common) = layout.common_config(&registers) else {
        return false;
    };
    // Device writes remain disabled while resetting and negotiating.
    if common.num_queues == 0 || function.bus_master_enabled() != Ok(false) {
        return false;
    }
    let Ok(features) = layout.negotiate_read_only(&registers, 100_000) else {
        return false;
    };
    if function.bus_master_enabled() != Ok(false) {
        return false;
    }
    crate::console::debug_print(format_args!(
        "[pci] virtio-blk features accepted: VERSION_1, RO {} (queue not started)\n",
        features & (1 << 5) != 0
    ));
    #[cfg(any(
        feature = "selftest-virtio-blk-read",
        feature = "selftest-virtio-storage"
    ))]
    if let Err(error) = super::virtio_block_test::read_sector(&mut function, &registers, layout) {
        crate::console::debug_print(format_args!("[pci] virtio-blk read test failed: {error}\n"));
        return false;
    }
    crate::console::debug_print(format_args!(
        "[pci] virtio-blk common MMIO verified: {} queues, status {:#04x}, MSI-X config {:#06x}\n",
        common.num_queues, common.status, common.msix_config
    ));
    true
}
