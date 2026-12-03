//! QEMU-only verification of xHCI discovery, reset and command processing.

use crate::arch::x86_64::pci::{
    PciAddress,
    claim::{
        BarError, PciFunction, claim,
        dma::{DmaError, DmaReach, stats},
    },
};
use crate::mm::vmm::MmioRegion;
use kitty_hal::RegisterBlock;
use kitty_xhci::{
    ADDRESS_DMA_BYTES, Capabilities, Handoff, InterruptEndpoint, OwnedCommandQueue, PortProtocols,
    QueueError, command_queue_dma_bytes, halt_and_reset, scan_ports, take_ownership,
};

const POLLS: u32 = 1_000_000;
const NO_OPS: u32 = 48;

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
        Ok(registers) => {
            let caps = reset_check(&registers);
            assert_eq!(function.bus_master_enabled(), Ok(false));
            let ports = check_root_ports(&registers, caps.max_ports);
            check_command_queue(registers, &mut function, ports);
            Some(caps)
        }
        Err(BarError::Interrupts) => None,
        Err(error) => panic!("xHCI BAR0 mapping failed: {error:?}"),
    };
    assert_eq!(
        function.bus_master_enabled(),
        Ok(false),
        "xHCI bus mastering still enabled after the self-test"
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

fn check_root_ports(registers: &MmioRegion, ports: u8) -> [(u8, u8); 2] {
    let protocols = match PortProtocols::read(registers, registers.len()) {
        Ok(protocols) => protocols,
        Err(error) => panic!("xHCI Supported Protocol capabilities rejected: {error:?}"),
    };
    let mut scanned = 0;
    let mut connected = 0;
    let mut usb2 = 0;
    let mut usb3 = 0;
    let mut connected_ports = [(0, 0); 2];
    if let Err(error) = scan_ports(registers, registers.len(), |port| {
        scanned += 1;
        let Some(protocol) = protocols.for_port(port.number) else {
            panic!("xHCI root hub port has no protocol");
        };
        assert_eq!(protocol.name, *b"USB ");
        match protocol.major {
            2 => usb2 += 1,
            3 if !port.connected => usb3 += 1,
            _ => panic!("unexpected protocol or fixture attachment on xHCI root hub"),
        }
        if port.connected {
            let Some(port_and_type) = connected_ports.get_mut(connected) else {
                panic!("unexpected device on the xHCI test controller");
            };
            *port_and_type = (port.number, protocol.slot_type);
            connected += 1;
        }
    }) {
        panic!("xHCI root port scan failed: {error:?}");
    }
    assert_eq!(scanned, ports);
    assert_eq!(connected, 2, "xHCI USB keyboard and mouse must be attached");
    assert_eq!((usb2, usb3), (3, 2));
    crate::console::debug_print(format_args!(
        "[xhci] port protocols verified: {usb2} USB 2 ports, {usb3} USB 3 ports\n"
    ));
    crate::console::debug_print(format_args!(
        "[xhci] root hub scan verified: {connected} of {scanned} ports connected\n"
    ));
    connected_ports
}

fn check_command_queue(registers: MmioRegion, function: &mut PciFunction, ports: [(u8, u8); 2]) {
    let dma_before = stats();
    let window = registers.len();
    let bytes = match command_queue_dma_bytes(&registers, window) {
        Ok(bytes) => bytes,
        Err(error) => panic!("xHCI command queue sizing failed: {error:?}"),
    };
    let Ok(buffer) = function.alloc_dma(bytes + 2 * ADDRESS_DMA_BYTES, DmaReach::Below4G) else {
        panic!("xHCI self-test could not allocate command and scratchpad DMA");
    };
    let mut queue = match OwnedCommandQueue::prepare_owned(registers, window, buffer) {
        Ok(queue) => queue,
        Err((registers, buffer, error)) => {
            if halt_and_reset(&registers, window, POLLS).is_ok() {
                assert!(function.free_dma(buffer).is_ok());
            }
            panic!("xHCI self-test queue setup failed: {error:?}");
        }
    };

    let enabled = function.enable_bus_master();
    let commands = enabled.is_ok().then(|| -> Result<(), QueueError> {
        let protocols =
            PortProtocols::read(queue.registers(), window).map_err(QueueError::Protocol)?;
        queue.start(POLLS)?;
        for (port, _) in ports {
            let status = queue.reset_usb2_port(port, POLLS)?;
            let speed = status
                .speed_id
                .and_then(|id| protocols.usb2_speed(port, id));
            if status.number != port
                || !status.enabled
                || speed.is_none()
                || queue.take_port_change(port)
            {
                return Err(QueueError::BadCompletion);
            }
        }
        for _ in 0..NO_OPS {
            queue.no_op(POLLS)?;
        }
        let [(_, first_type), (_, second_type)] = ports;
        let first = queue.enable_slot(first_type, POLLS)?;
        let second = queue.enable_slot(second_type, POLLS)?;
        queue.wait_reset_recovery(10 * POLLS)?;
        let first_address = queue.address_usb2_device(first, ports[0].0, POLLS)?;
        let first_descriptor = queue.device_descriptor_prefix(first, POLLS)?;
        check_descriptors(&mut queue, first, kitty_usb_hid::BootProtocol::Keyboard)?;
        let second_address = queue.address_usb2_device(second, ports[1].0, POLLS)?;
        let second_descriptor = queue.device_descriptor_prefix(second, POLLS)?;
        check_descriptors(&mut queue, second, kitty_usb_hid::BootProtocol::Mouse)?;
        #[cfg(feature = "selftest-usb-hid")]
        {
            queue.submit_interrupt_read(second)?;
            check_reports(&mut queue, first, kitty_usb_hid::BootProtocol::Keyboard)?;
            check_reports(&mut queue, second, kitty_usb_hid::BootProtocol::Mouse)?;
            crate::console::debug_print(format_args!("[xhci] concurrent interrupt requests verified: keyboard reports while mouse pending\n"));
        }
        queue.disable_slot(first, POLLS)?;
        if !matches!(first_descriptor[7], 8 | 16 | 32 | 64)
            || !matches!(second_descriptor[7], 8 | 16 | 32 | 64)
        {
            return Err(QueueError::BadCompletion);
        }
        if first_address == 0 || second_address == 0 || first_address == second_address {
            return Err(QueueError::BadCompletion);
        }
        let reused = queue.enable_slot(first_type, POLLS)?;
        if reused != first {
            return Err(QueueError::BadCompletion);
        }
        queue.disable_slot(reused, POLLS)?;
        queue.disable_slot(second, POLLS)?;
        Ok(())
    });

    // Both operations are attempted even if a command or the halt failed.
    // A failed teardown leaves the DMA grant quarantined by its owner.
    let stopped = queue.stop(POLLS);
    let disabled = function.disable_bus_master();
    assert_eq!(stopped, Ok(()), "xHCI queue did not halt");
    assert_eq!(disabled, Ok(()), "xHCI DMA did not quiesce");
    if let Err(error) = halt_and_reset(queue.registers(), window, POLLS) {
        panic!("xHCI reset after queue teardown failed: {error:?}");
    }
    let (registers, buffer) = queue.into_parts();
    assert!(function.free_dma(buffer).is_ok(), "xHCI DMA release failed");
    assert_eq!(registers.len(), window);
    assert_eq!(stats(), dma_before);
    assert_eq!(function.enable_bus_master(), Err(DmaError::Retired));

    assert_eq!(enabled, Ok(()), "xHCI could not enable DMA");
    assert_eq!(commands, Some(Ok(())), "xHCI command self-test failed");
    crate::console::debug_print(format_args!(
        "[xhci] USB interrupt endpoints verified: keyboard and mouse running\n"
    ));
    crate::console::debug_print(format_args!(
        "[xhci] USB HID selection verified: keyboard and mouse configuration and boot protocol\n"
    ));
    crate::console::debug_print(format_args!(
        "[xhci] USB enumeration verified: complete device and HID configuration descriptors, control ring reused\n"
    ));
    crate::console::debug_print(format_args!(
        "[xhci] USB device descriptor prefixes verified: keyboard and mouse, valid endpoint zero packet sizes\n"
    ));
    crate::console::debug_print(format_args!(
        "[xhci] USB 2 addressing verified: keyboard and mouse have device addresses\n"
    ));
    crate::console::debug_print(format_args!(
        "[xhci] USB 2 resets verified: two enabled ports and matching status change events\n"
    ));
    crate::console::debug_print(format_args!(
        "[xhci] {NO_OPS} No Op commands completed: command and event rings reused, DMA freed after reset\n"
    ));
    crate::console::debug_print(format_args!(
        "[xhci] device slots verified: two enabled, one reused, both released\n"
    ));
}

fn check_descriptors(
    queue: &mut OwnedCommandQueue<MmioRegion, crate::arch::x86_64::pci::claim::dma::DmaBuffer>,
    slot: u8,
    protocol: kitty_usb_hid::BootProtocol,
) -> Result<(), QueueError> {
    let device = queue.device_descriptor(slot, POLLS)?;
    if device[17] != 1 {
        return Err(QueueError::BadCompletion);
    }
    let mut buffer = [0; 1024];
    for attempt in 0..6 {
        let bytes = queue.configuration_descriptor(slot, 0, &mut buffer, POLLS)?;
        let config = kitty_usb_hid::Configuration::parse(&buffer[..bytes])
            .map_err(|_| QueueError::BadCompletion)?;
        let interface = config
            .boot_interfaces()
            .next()
            .ok_or(QueueError::BadCompletion)?
            .map_err(|_| QueueError::BadCompletion)?;
        if interface.protocol != protocol
            || interface.alternate_setting != 0
            || interface.input.address & 0x80 == 0
        {
            return Err(QueueError::BadCompletion);
        }
        if attempt == 5 {
            queue.select_configuration(slot, config.value(), POLLS)?;
            queue.select_boot_protocol(slot, interface.number, POLLS)?;
            if interface.input.transactions != 1 {
                return Err(QueueError::Unsupported);
            }
            queue.configure_interrupt_in(
                slot,
                InterruptEndpoint {
                    address: interface.input.address,
                    max_packet_bytes: interface.input.max_packet_bytes,
                    interval: interface.input.interval,
                },
                POLLS,
            )?;
        }
    }
    Ok(())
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

#[cfg(feature = "selftest-usb-hid")]
fn check_reports(
    queue: &mut OwnedCommandQueue<MmioRegion, crate::arch::x86_64::pci::claim::dma::DmaBuffer>,
    slot: u8,
    protocol: kitty_usb_hid::BootProtocol,
) -> Result<(), QueueError> {
    use kitty_usb_hid::{BootProtocol, Keyboard, MouseReport};
    // Model an INPUT owner before publishing events. This tests the same
    // anti-keylogger route as input_read without contaminating the later
    // console self-test. The grant's Drop restores routing on every exit.
    let grant = crate::input::grant().ok_or(QueueError::State)?;
    crate::input::mark_active();
    let console_pending = crate::console::input_pending();
    let dropped = crate::input::dropped();
    let mut buffer = [0; 64];
    match protocol {
        BootProtocol::Keyboard => {
            let mut keyboard = Keyboard::default();
            let mut input = super::usb_hid::Keyboard::default();
            // Thirty-two transfers also exercise the Link TRB twice.
            for round in 0..16 {
                let expected_usage = match round {
                    1 => 0x30,
                    2 => 8,
                    3 => 0x33,
                    _ => 4,
                };
                queue.submit_interrupt_read(slot)?;
                crate::console::debug_print(format_args!(
                    "[usb-hid-test] keyboard ready {round}\n"
                ));
                let bytes = wait_report(queue, slot, &mut buffer)?;
                input
                    .report(&buffer[..bytes])
                    .map_err(|_| QueueError::BadCompletion)?;
                let changes = keyboard
                    .update(&buffer[..bytes])
                    .map_err(|_| QueueError::BadCompletion)?;
                if !changes.pressed().eq([expected_usage]) || changes.released().next().is_some() {
                    return Err(QueueError::BadCompletion);
                }
                queue.submit_interrupt_read(slot)?;
                let bytes = wait_report(queue, slot, &mut buffer)?;
                input
                    .report(&buffer[..bytes])
                    .map_err(|_| QueueError::BadCompletion)?;
                let changes = keyboard
                    .update(&buffer[..bytes])
                    .map_err(|_| QueueError::BadCompletion)?;
                if !changes.released().eq([expected_usage]) || changes.pressed().next().is_some() {
                    return Err(QueueError::BadCompletion);
                }
            }
            input.disconnect();
            crate::console::debug_print(format_args!(
                "[usb-hid-test] keyboard verified: 16 presses and releases\n"
            ));
        }
        BootProtocol::Mouse => {
            for round in 0..6 {
                for (step, expected) in [(0, (0, 7, 4)), (1, (1, 0, 0)), (2, (0, 0, 0))] {
                    if round != 0 || step != 0 {
                        queue.submit_interrupt_read(slot)?;
                    }
                    crate::console::debug_print(format_args!(
                        "[usb-hid-test] mouse ready {round} {step}\n"
                    ));
                    let bytes = wait_report(queue, slot, &mut buffer)?;
                    let report = MouseReport::decode(&buffer[..bytes])
                        .map_err(|_| QueueError::BadCompletion)?;
                    super::usb_hid::mouse_report(&buffer[..bytes])
                        .map_err(|_| QueueError::BadCompletion)?;
                    if (report.buttons, report.dx, report.dy) != expected {
                        return Err(QueueError::BadCompletion);
                    }
                }
            }
            super::usb_hid::mouse_disconnect();
            crate::console::debug_print(format_args!(
                "[usb-hid-test] mouse verified: 6 moves, presses and releases\n"
            ));
        }
    }
    if !crate::input::readable()
        || crate::input::dropped() != dropped
        || crate::console::input_pending() != console_pending
    {
        return Err(QueueError::BadCompletion);
    }
    drop(grant);
    if crate::input::active() || crate::input::readable() {
        return Err(QueueError::BadCompletion);
    }
    crate::console::debug_print(format_args!(
        "[usb-input-test] routing verified: events queued, console isolated, grant released\n"
    ));
    Ok(())
}

#[cfg(feature = "selftest-usb-hid")]
fn wait_report(
    queue: &mut OwnedCommandQueue<MmioRegion, crate::arch::x86_64::pci::claim::dma::DmaBuffer>,
    slot: u8,
    buffer: &mut [u8],
) -> Result<usize, QueueError> {
    for _ in 0..50 * POLLS {
        if let Some(bytes) = queue.poll_interrupt_read(slot, buffer)? {
            return Ok(bytes);
        }
        core::hint::spin_loop();
    }
    Err(QueueError::CompletionTimeout)
}
