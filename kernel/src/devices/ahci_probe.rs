//! PCI capability and SATA link discovery shared by the AHCI paths.

use crate::arch::x86_64::pci::{
    PciAddress,
    claim::{PciFunction, claim},
};
use crate::mm::vmm::MmioRegion;
use kitty_ahci::{QueueError, first_ata_port};

#[derive(Debug)]
pub(super) enum ProbeError {
    Claim,
    Bar,
    Queue(QueueError),
}

impl From<QueueError> for ProbeError {
    fn from(error: QueueError) -> Self {
        Self::Queue(error)
    }
}

pub(super) fn discover_disk() -> Result<(PciFunction, MmioRegion, u8), ProbeError> {
    let mut result = Err(ProbeError::Queue(QueueError::NoDisk));
    super::pci::walk(|address, header| {
        if result.is_ok()
            || !matches!(header.layout, kitty_pci::Layout::Endpoint(_))
            || (header.class, header.subclass, header.programming_interface) != (1, 6, 1)
        {
            return;
        }
        let candidate = probe(address);
        if !matches!(candidate, Err(ProbeError::Queue(QueueError::NoDisk))) {
            result = candidate;
        }
    })
    .map_err(|_| ProbeError::Claim)?;
    result
}

fn probe(address: kitty_pci::Address) -> Result<(PciFunction, MmioRegion, u8), ProbeError> {
    let address = PciAddress::new(address.bus, address.device, address.function)
        .map_err(|_| ProbeError::Claim)?;
    let mut function = claim(address).map_err(|_| ProbeError::Claim)?;
    let abar = function.map_bar(5).map_err(|_| ProbeError::Bar)?;
    let port = first_ata_port(&abar)?.ok_or(QueueError::NoDisk)?;
    crate::console::debug_print(format_args!(
        "[ahci] selected SATA port {port} at {:02x}:{:02x}.{}\n",
        address.bus(),
        address.device(),
        address.function(),
    ));
    Ok((function, abar, port))
}
