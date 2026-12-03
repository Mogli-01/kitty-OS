//! QEMU-only admin queue test. The production shared-BAR contract is #194.

use crate::arch::x86_64::pci::{
    PciAddress,
    claim::{
        BarError, claim,
        dma::{DmaError, DmaReach, stats},
    },
};
use kitty_nvme::{ADMIN_DMA_BYTES, AdminQueue, Namespace, disable};

const POLLS: u32 = 1_000_000;

pub(super) fn check() {
    if let Err(error) = run() {
        panic!("NVMe admin self-test failed: {error}");
    }
}

fn run() -> Result<(), &'static str> {
    let mut found = None;
    super::pci::walk(|address, header| {
        if found.is_none()
            && matches!(header.layout, kitty_pci::Layout::Endpoint(_))
            && (header.class, header.subclass, header.programming_interface) == (1, 8, 2)
        {
            found = Some(address);
        }
    })
    .map_err(|_| "PCI scan")?;
    let address = found.ok_or("no NVMe fixture")?;
    let address = PciAddress::new(address.bus, address.device, address.function)
        .map_err(|_| "PCI address")?;
    let mut function = claim(address).map_err(|_| "PCI claim")?;
    if function.bus_master_enabled() != Ok(false) {
        return Err("bus mastering enabled before setup");
    }
    let registers = match function.map_bar(0) {
        Ok(registers) => registers,
        Err(BarError::Interrupts) => {
            if function.bus_master_enabled() != Ok(false) {
                return Err("protected BAR enabled bus mastering");
            }
            crate::console::debug_print(format_args!(
                "[nvme] shared MSI-X BAR refused; bus mastering disabled\n"
            ));
            return Ok(());
        }
        Err(_) => return Err("BAR0 mapping"),
    };
    disable(&registers, POLLS).map_err(|_| "initial disable")?;
    let before = stats();
    let memory = function
        .alloc_dma(ADMIN_DMA_BYTES, DmaReach::Below4G)
        .map_err(|_| "DMA allocation")?;
    let mut queue = match AdminQueue::new(memory) {
        Ok(queue) => queue,
        Err((memory, _)) => {
            function
                .free_dma(memory)
                .map_err(|_| "DMA free after construction failure")?;
            return Err("DMA queue construction");
        }
    };
    let tested = (|| {
        queue
            .configure(&registers, registers.len())
            .map_err(|_| "queue configuration")?;
        function
            .enable_bus_master()
            .map_err(|_| "bus mastering enable")?;
        queue
            .start(&registers, POLLS)
            .map_err(|_| "controller start")?;
        let mut out = [0; 4096];
        for iteration in 0..40 {
            if iteration % 2 == 0 {
                queue
                    .identify_controller(&registers, &mut out, POLLS)
                    .map_err(|_| "Identify Controller")?;
                if &out[4..15] != b"kitty-admin" {
                    return Err("controller serial");
                }
            } else {
                queue
                    .identify_namespace(&registers, 1, &mut out, POLLS)
                    .map_err(|_| "Identify Namespace")?;
                let geometry = Namespace::from_identify(&out).map_err(|_| "namespace geometry")?;
                if geometry.sector_count() != 4096 || geometry.sector_bytes() != 512 {
                    return Err("fixture geometry");
                }
            }
        }
        Ok(())
    })();
    // Cleanup on success and on any command/configuration failure. A failed
    // disable retains the grant, rather than returning possibly active DMA.
    let stopped = disable(&registers, POLLS);
    let disabled = function.disable_bus_master();
    if stopped.is_err() || disabled.is_err() {
        return Err("controller quiescence");
    }
    function
        .free_dma(queue.into_dma())
        .map_err(|_| "DMA free")?;
    if stats() != before
        || function.bus_master_enabled() != Ok(false)
        || function.enable_bus_master() != Err(DmaError::Retired)
    {
        return Err("DMA teardown/retirement");
    }
    tested?;
    crate::console::debug_print(format_args!(
        "[nvme] admin verified: 40 Identify commands, SQ/CQ reused, namespace geometry, DMA freed after disable\n"
    ));
    Ok(())
}
