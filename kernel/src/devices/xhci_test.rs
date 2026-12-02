//! QEMU-only verification of xHCI capability discovery and reset.

use crate::arch::x86_64::pci::{
    PciAddress,
    claim::{BarError, claim},
};
use crate::mm::vmm::MmioRegion;
use kitty_hal::RegisterBlock;
use kitty_xhci::{Capabilities, Handoff, halt_and_reset, take_ownership};

const POLLS: u32 = 1_000_000;

pub(super) fn check() {
    let mut controller = None;
    if let Err(error) = super::pci::walk(|address, header| {
        if controller.is_none()
            && matches!(header.layout, kitty_pci::Layout::Endpoint(_))
            && (header.class, header.subclass, header.programming_interface) == (0x0c, 0x03, 0x30)
        {
            controller = Some(address);
        }
    }) {
        panic!("xHCI PCI scan failed: {error:?}");
    }
    let Some(address) = controller else {
        panic!("xHCI PCI self-test found no controller");
    };
    let Ok(address) = PciAddress::new(address.bus, address.device, address.function) else {
        panic!("xHCI PCI self-test found an invalid address");
    };
    let Ok(mut function) = claim(address) else {
        panic!("xHCI PCI self-test could not claim the controller");
    };
    assert_eq!(
        function.bus_master_enabled(),
        Ok(false),
        "xHCI PCI claim left bus mastering enabled"
    );
    let report = match function.map_bar(0) {
        Ok(registers) => Some(reset_check(&registers)),
        Err(BarError::Interrupts) => None,
        Err(error) => panic!("xHCI BAR0 mapping failed: {error:?}"),
    };
    assert_eq!(
        function.bus_master_enabled(),
        Ok(false),
        "xHCI bus mastering enabled during discovery or reset"
    );
    if let Some(capabilities) = report {
        crate::console::debug_print(format_args!(
            "[xhci] PCI capabilities verified: {} ports, {} slots, {} interrupters, {}-byte contexts; bus mastering disabled\n",
            capabilities.max_ports,
            capabilities.max_slots,
            capabilities.max_interrupters,
            capabilities.context_bytes,
        ));
        crate::console::debug_print(format_args!(
            "[xhci] controller reset verified: halted, ready, slot configuration cleared\n"
        ));
    } else {
        crate::console::debug_print(format_args!(
            "[xhci] BAR0 refused because it contains MSI-X; bus mastering disabled\n"
        ));
    }
}

fn reset_check(registers: &MmioRegion) -> Capabilities {
    assert_eq!(
        take_ownership(registers, registers.len(), POLLS),
        Ok(Handoff::NotRequired),
        "QEMU xHCI exposes protocol capabilities without BIOS legacy support"
    );
    crate::console::debug_print(format_args!(
        "[xhci] extended capabilities verified: firmware handoff not required\n"
    ));
    let reset = || match halt_and_reset(registers, registers.len(), POLLS) {
        Ok(capabilities) => capabilities,
        Err(error) => panic!("xHCI reset failed: {error:?}"),
    };
    let capabilities = reset();
    let config = capabilities.operational.start + 0x38;
    let Some(initial) = registers.read32(config) else {
        panic!("xHCI CONFIG register unavailable");
    };
    assert_eq!(initial & 0xff, 0, "xHCI enabled slots after reset");
    assert_eq!(registers.write32(config, initial | 1), Some(()));
    assert_eq!(registers.read32(config).map(|bits| bits & 0xff), Some(1));

    // A successful second reset must clear the value written by this test.
    reset();
    assert_eq!(
        registers.read32(config).map(|bits| bits & 0xff),
        Some(0),
        "xHCI reset left the configured slot enabled"
    );
    capabilities
}
