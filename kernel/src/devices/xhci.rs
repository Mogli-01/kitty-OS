//! Opt-in USB 2 boot HID service. The worker exclusively owns the controller.

use alloc::boxed::Box;

use crate::arch::x86_64::pci::{
    PciAddress,
    claim::{
        PciFunction, claim,
        dma::{DmaBuffer, DmaReach},
    },
};
use crate::mm::vmm::MmioRegion;
use kitty_usb_hid::{BootProtocol, Configuration};
use kitty_xhci::{
    ADDRESS_DMA_BYTES, InterruptEndpoint, OwnedCommandQueue, PortProtocols, QueueError,
    command_queue_dma_bytes, halt_and_reset, scan_ports, take_ownership,
};

type Queue = OwnedCommandQueue<MmioRegion, DmaBuffer>;
const POLLS: u32 = 1_000_000;

#[derive(Debug)]
enum Error {
    Scan,
    Missing,
    Claim,
    Registers,
    Reset,
    Dma,
    Queue(QueueError),
    Clock,
    Unstable,
}
impl From<QueueError> for Error {
    fn from(error: QueueError) -> Self {
        Self::Queue(error)
    }
}

struct Device {
    slot: u8,
    protocol: BootProtocol,
    keyboard: super::usb_hid::Keyboard,
}
struct Controller {
    function: PciFunction,
    queue: Option<Queue>,
    devices: [Option<Device>; 2],
    connected: [bool; 256],
    protocols: Box<PortProtocols>,
}

pub(super) fn init() {
    if let Err(error) = crate::sched::spawn("usb-input", worker) {
        crate::kprintln!("[usb] worker unavailable ({error:?})");
    }
}

fn worker() {
    // Do not change INPUT, PCI or DMA while the boot self-tests run.
    while !crate::bootstage::progress().1 {
        if !pause(10) {
            crate::sched::yield_now();
        }
    }
    #[cfg(feature = "selftest-usb-input")]
    let dma_before = crate::arch::x86_64::pci::claim::dma::stats();
    #[cfg(feature = "selftest-usb-input")]
    let _console_before = crate::console::input_pending();
    let mut controller = match Controller::open() {
        Ok(controller) => controller,
        Err(error) => {
            log_error("unavailable", &error);
            return;
        }
    };
    if let Err(error) = controller.enumerate() {
        log_error("enumeration failed", &error);
        controller.shutdown();
        return;
    }
    let mut last_scan = crate::time::monotonic_ms().unwrap_or(0);
    loop {
        let result = controller.poll_reports();
        #[cfg(feature = "selftest-usb-input")]
        if matches!(result, Ok(true)) {
            let stopped = controller.shutdown();
            assert!(stopped, "USB service teardown failed");
            assert_eq!(crate::arch::x86_64::pci::claim::dma::stats(), dma_before);
            // A Ring 3 reader owns the input stream when this marker was
            // active; generated keyboard text must not reach the console.
            #[cfg(feature = "selftest-usb-input-user")]
            assert_eq!(crate::console::input_pending(), _console_before);
            crate::kprintln!("[usb-service-test] stopped: DMA freed after reset");
            return;
        }
        if let Err(error) = result {
            // A disconnect can fail a transfer before its port event is consumed.
            if matches!(controller.connections_changed(), Ok(true)) {
                if let Err(error) = controller.restart() {
                    log_error("restart failed", &error);
                    controller.shutdown();
                    return;
                }
            } else {
                log_error("report failed", &error);
                controller.shutdown();
                return;
            }
        }
        for device in controller.devices.iter_mut().flatten() {
            if device.protocol == BootProtocol::Keyboard {
                device.keyboard.repeat();
            }
        }
        let Some(now) = crate::time::monotonic_ms() else {
            log_error("clock unavailable", &Error::Clock);
            controller.shutdown();
            return;
        };
        if now.saturating_sub(last_scan) >= 50 {
            last_scan = now;
            match controller.connections_changed() {
                Ok(true) => {
                    if let Err(error) = controller.restart() {
                        log_error("restart failed", &error);
                        controller.shutdown();
                        return;
                    }
                }
                Ok(false) => {}
                Err(error) => {
                    log_error("port scan failed", &error);
                    controller.shutdown();
                    return;
                }
            }
        }
        if !pause(1) {
            controller.shutdown();
            return;
        }
    }
}

// Park only this worker; never halt a CPU with other runnable threads.
fn pause(ms: u64) -> bool {
    let Some(start) = crate::time::monotonic_ms() else {
        return false;
    };
    let deadline = start.saturating_add(ms);
    crate::time::timer_queue().wait_until(|| match crate::time::monotonic_ms() {
        Some(now) if now < deadline => {
            crate::time::arm(deadline);
            false
        }
        _ => true,
    });
    crate::time::monotonic_ms().is_some()
}

fn log_error(stage: &str, error: &Error) {
    // Keep diagnostics free of register and DMA addresses.
    match error {
        Error::Queue(reason) => crate::kprintln!("[usb] {stage} (queue {reason:?})"),
        _ => crate::kprintln!("[usb] {stage} ({error:?})"),
    }
}

impl Controller {
    #[inline(never)]
    fn open() -> Result<Box<Self>, Error> {
        let mut address = None;
        super::pci::walk(|candidate, header| {
            if address.is_none()
                && matches!(header.layout, kitty_pci::Layout::Endpoint(_))
                && (header.class, header.subclass, header.programming_interface)
                    == (0x0c, 0x03, 0x30)
            {
                address = Some(candidate);
            }
        })
        .map_err(|_| Error::Scan)?;
        let address = address.ok_or(Error::Missing)?;
        let address = PciAddress::new(address.bus, address.device, address.function)
            .map_err(|_| Error::Scan)?;
        let mut function = claim(address).map_err(|_| Error::Claim)?;
        let registers = function.map_bar(0).map_err(|_| Error::Registers)?;
        let window = registers.len();
        take_ownership(&registers, window, POLLS).map_err(|_| Error::Reset)?;
        halt_and_reset(&registers, window, POLLS).map_err(|_| Error::Reset)?;
        let protocols = load_protocols(&registers)?;
        let bytes = command_queue_dma_bytes(&registers, window)? + 2 * ADDRESS_DMA_BYTES;
        let memory = function
            .alloc_dma(bytes, DmaReach::Below4G)
            .map_err(|_| Error::Dma)?;
        let queue = prepare(&mut function, registers, memory)?;
        Ok(Box::new(Self {
            function,
            queue: Some(queue),
            devices: [None, None],
            connected: [false; 256],
            protocols,
        }))
    }

    fn queue(&mut self) -> Result<&mut Queue, Error> {
        self.queue.as_mut().ok_or(Error::Reset)
    }

    #[inline(never)]
    fn connections(&self) -> Result<[bool; 256], Error> {
        let queue = self.queue.as_ref().ok_or(Error::Reset)?;
        let io = queue.registers();
        let mut connected = [false; 256];
        scan_ports(io, io.len(), |port| {
            if self
                .protocols
                .for_port(port.number)
                .is_some_and(|p| p.major == 2 && p.name == *b"USB ")
            {
                connected[usize::from(port.number)] = port.connected;
            }
        })
        .map_err(|_| Error::Registers)?;
        Ok(connected)
    }

    fn slot_type(&self, port: u8) -> Result<u8, Error> {
        Ok(self
            .protocols
            .for_port(port)
            .ok_or(Error::Registers)?
            .slot_type)
    }

    #[inline(never)]
    fn enumerate(&mut self) -> Result<(), Error> {
        self.function.enable_bus_master().map_err(|_| Error::Dma)?;
        self.queue()?.start(POLLS)?;
        let mut stable = self.connections()?;
        let mut debounced = false;
        for _ in 0..5 {
            if !pause(100) {
                return Err(Error::Clock);
            }
            let now = self.connections()?;
            if now == stable {
                debounced = true;
                break;
            }
            stable = now;
        }
        if !debounced {
            return Err(Error::Unstable);
        }
        self.connected = stable;
        for port in 1..=255u8 {
            if !self.connected[usize::from(port)] {
                continue;
            }
            if self.devices.iter().all(Option::is_some) {
                break;
            }
            let slot_type = self.slot_type(port)?;
            let occupied = self
                .devices
                .each_ref()
                .map(|device| device.as_ref().map(|device| device.protocol));
            let queue = self.queue()?;
            queue.reset_usb2_port(port, POLLS)?;
            queue.wait_reset_recovery(10 * POLLS)?;
            let slot = queue.enable_slot(slot_type, POLLS)?;
            queue.address_usb2_device(slot, port, POLLS)?;
            queue.device_descriptor_prefix(slot, POLLS)?;
            let device = queue.device_descriptor(slot, POLLS)?;
            if device[17] == 0 {
                return Err(Error::Registers);
            }
            let mut buffer = [0; 1024];
            let bytes = queue.configuration_descriptor(slot, 0, &mut buffer, POLLS)?;
            let config = match Configuration::parse(&buffer[..bytes]) {
                Ok(config) => config,
                Err(_) => {
                    queue.disable_slot(slot, POLLS)?;
                    continue;
                }
            };
            let mut selected = None;
            let mut malformed = false;
            for interface in config.boot_interfaces() {
                let Ok(interface) = interface else {
                    malformed = true;
                    break;
                };
                if selected.is_none()
                    && interface.alternate_setting == 0
                    && interface.input.transactions == 1
                    && interface.input.max_packet_bytes <= 64
                    && !occupied.contains(&Some(interface.protocol))
                {
                    selected = Some(interface);
                }
            }
            let interface = if malformed { None } else { selected };
            let Some(interface) = interface else {
                queue.disable_slot(slot, POLLS)?;
                continue;
            };
            queue.select_configuration(slot, config.value(), POLLS)?;
            queue.select_boot_protocol(slot, interface.number, POLLS)?;
            match queue.configure_interrupt_in(
                slot,
                InterruptEndpoint {
                    address: interface.input.address,
                    max_packet_bytes: interface.input.max_packet_bytes,
                    interval: interface.input.interval,
                },
                POLLS,
            ) {
                Ok(()) => {}
                Err(QueueError::Unsupported) => {
                    queue.disable_slot(slot, POLLS)?;
                    continue;
                }
                Err(error) => return Err(error.into()),
            }
            let entry = self
                .devices
                .iter_mut()
                .find(|entry| entry.is_none())
                .ok_or(Error::Registers)?;
            *entry = Some(Device {
                slot,
                protocol: interface.protocol,
                keyboard: super::usb_hid::Keyboard::default(),
            });
        }
        // Drain notifications generated by initial connection/reset before
        // treating later notifications as a reason to re-enumerate.
        self.queue()?.no_op(POLLS)?;
        for port in 1..=255 {
            self.queue()?.take_port_change(port);
        }
        for index in 0..2 {
            if let Some(device) = &self.devices[index] {
                let slot = device.slot;
                self.queue()?.submit_interrupt_read(slot)?;
            }
        }
        let keyboards = self
            .devices
            .iter()
            .flatten()
            .filter(|d| d.protocol == BootProtocol::Keyboard)
            .count();
        let mice = self
            .devices
            .iter()
            .flatten()
            .filter(|d| d.protocol == BootProtocol::Mouse)
            .count();
        crate::kprintln!("[usb] ready: {keyboards} keyboard, {mice} mouse");
        Ok(())
    }

    fn poll_reports(&mut self) -> Result<bool, Error> {
        for _ in 0..8 {
            let mut progress = false;
            for index in 0..2 {
                let Some(device) = &self.devices[index] else {
                    continue;
                };
                let slot = device.slot;
                let mut buffer = [0; 64];
                let Some(bytes) = self.queue()?.poll_interrupt_read(slot, &mut buffer)? else {
                    continue;
                };
                progress = true;
                if let Some(device) = &mut self.devices[index] {
                    match device.protocol {
                        BootProtocol::Keyboard => {
                            let _ = device.keyboard.report(&buffer[..bytes]);
                        }
                        BootProtocol::Mouse => {
                            let _ = super::usb_hid::mouse_report(&buffer[..bytes]);
                        }
                    }
                    #[cfg(feature = "selftest-usb-input")]
                    if device.protocol == BootProtocol::Keyboard
                        && buffer[..bytes]
                            .get(2..)
                            .is_some_and(|keys| keys.contains(&0x29))
                    {
                        return Ok(true);
                    }
                }
                self.queue()?.submit_interrupt_read(slot)?;
            }
            if !progress {
                break;
            }
        }
        Ok(false)
    }

    fn connections_changed(&mut self) -> Result<bool, Error> {
        let mut changed = self.connections()? != self.connected;
        let protocols = &self.protocols;
        let queue = self.queue.as_mut().ok_or(Error::Reset)?;
        for port in 1..=255 {
            let notification = queue.take_port_change(port);
            changed |= notification
                && protocols
                    .for_port(port)
                    .is_some_and(|p| p.major == 2 && p.name == *b"USB ");
        }
        Ok(changed)
    }

    fn release_devices(&mut self) {
        for device in self.devices.iter_mut().filter_map(Option::take) {
            let mut device = device;
            match device.protocol {
                BootProtocol::Keyboard => device.keyboard.disconnect(),
                BootProtocol::Mouse => super::usb_hid::mouse_disconnect(),
            }
        }
    }

    fn restart(&mut self) -> Result<(), Error> {
        #[cfg(feature = "selftest-usb-input")]
        let before = crate::arch::x86_64::pci::claim::dma::stats();
        self.release_devices();
        let mut queue = self.queue.take().ok_or(Error::Reset)?;
        let stopped = queue.stop(POLLS);
        let disabled = self.function.disable_bus_master();
        if stopped.is_err() || disabled.is_err() {
            self.queue = Some(queue);
            return Err(Error::Reset);
        }
        let io = queue.registers();
        if halt_and_reset(io, io.len(), POLLS).is_err() {
            self.queue = Some(queue);
            return Err(Error::Reset);
        }
        let (registers, memory) = queue.into_parts();
        self.queue = Some(prepare(&mut self.function, registers, memory)?);
        let queue = self.queue.as_ref().ok_or(Error::Reset)?;
        self.protocols
            .load(queue.registers(), queue.registers().len())
            .map_err(|_| Error::Registers)?;
        self.enumerate()?;
        #[cfg(feature = "selftest-usb-input")]
        {
            assert_eq!(crate::arch::x86_64::pci::claim::dma::stats(), before);
            crate::kprintln!("[usb-service-test] restart verified: DMA grant reused");
        }
        Ok(())
    }

    fn shutdown(mut self: Box<Self>) -> bool {
        self.release_devices();
        let Some(mut queue) = self.queue.take() else {
            return false;
        };
        let stopped = queue.stop(POLLS);
        let disabled = self.function.disable_bus_master();
        let io = queue.registers();
        let reset = halt_and_reset(io, io.len(), POLLS);
        let (_, memory) = queue.into_parts();
        if stopped.is_ok() && disabled.is_ok() && reset.is_ok() {
            self.function.free_dma(memory).is_ok()
        } else {
            crate::kprintln!("[usb] DMA grant quarantined after teardown failure");
            false
        } // DmaBuffer Drop quarantines the grant.
    }
}

// Keep the temporary protocol-map copies off the worker's long-lived frame.
#[inline(never)]
fn load_protocols(registers: &MmioRegion) -> Result<Box<PortProtocols>, Error> {
    let mut protocols = Box::new(PortProtocols::empty());
    protocols
        .load(registers, registers.len())
        .map_err(|_| Error::Registers)?;
    Ok(protocols)
}

fn prepare(
    function: &mut PciFunction,
    registers: MmioRegion,
    memory: DmaBuffer,
) -> Result<Queue, Error> {
    let window = registers.len();
    match OwnedCommandQueue::prepare_owned(registers, window, memory) {
        Ok(queue) => Ok(queue),
        Err((registers, memory, error)) => {
            if halt_and_reset(&registers, registers.len(), POLLS).is_ok() {
                let _ = function.free_dma(memory);
            }
            Err(Error::Queue(error))
        }
    }
}
