//! QEMU-only verification of the xHCI capabilities through the PCI claim.

use crate::arch::x86_64::pci::{
    PciAddress,
    claim::{BarError, claim},
};
use kitty_xhci::Capabilities;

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
    let report = match function.map_bar(0) {
        Ok(registers) => match Capabilities::read(&registers, registers.len()) {
            Ok(capabilities) => Some(capabilities),
            Err(error) => panic!("xHCI capabilities rejected: {error:?}"),
        },
        Err(BarError::Interrupts) => None,
        Err(error) => panic!("xHCI BAR0 mapping failed: {error:?}"),
    };
    assert_eq!(
        function.bus_master_enabled(),
        Ok(false),
        "xHCI bus mastering enabled during discovery"
    );
    if let Some(capabilities) = report {
        crate::console::debug_print(format_args!(
            "[xhci] PCI capabilities verified: {} ports, {} slots, {} interrupters, {}-byte contexts; bus mastering disabled\n",
            capabilities.max_ports,
            capabilities.max_slots,
            capabilities.max_interrupters,
            capabilities.context_bytes,
        ));
    } else {
        crate::console::debug_print(format_args!(
            "[xhci] BAR0 refused because it contains MSI-X; bus mastering disabled\n"
        ));
    }
}
