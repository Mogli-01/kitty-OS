//! A single polled command and one event-ring segment.

mod control;
mod interrupt;

pub use interrupt::InterruptEndpoint;

use crate::reset::{
    CONTROLLER_FAULTS, HALTED, INTERRUPT_ENABLES, NOT_READY, RUN, halt, poll, read, write,
};
use crate::{
    Capabilities, Error, PortError, PortProtocols, PortStatus, ProtocolError, ResetError, ports,
};
use core::sync::atomic::{Ordering, fence};
use kitty_hal::{DmaMemory, RegisterBlock};

pub const DMA_BYTES: u64 = 4096;
/// Extra memory appended to the command queue grant to address one device.
pub const ADDRESS_DMA_BYTES: u64 = 8192;
const TRB_BYTES: u64 = 16;
const RING_ENTRIES: u64 = 16;
const LINK_INDEX: u64 = RING_ENTRIES - 1;
const EVENT_RING: u64 = RING_ENTRIES * TRB_BYTES;
const SEGMENT_TABLE: u64 = EVENT_RING + RING_ENTRIES * TRB_BYTES;
const DEVICE_CONTEXTS: u64 = SEGMENT_TABLE + 64;

const USBSTS: u64 = 0x04;
const PAGESIZE: u64 = 0x08;
const CRCR: u64 = 0x18;
const DCBAAP: u64 = 0x30;
const CONFIG: u64 = 0x38;

const INTERRUPTER_0: u64 = 0x20;
const IMAN_ENABLE: u32 = 1 << 1;
const ERSTSZ: u64 = 0x08;
const ERSTBA: u64 = 0x10;
const ERDP: u64 = 0x18;

const CYCLE: u32 = 1;
const TOGGLE_CYCLE: u32 = 2;
const LINK: u32 = 6 << 10;
const COMMAND_COMPLETION: u32 = 33;
const PORT_STATUS_CHANGE: u32 = 34;
const COMPLETION_SUCCESS: u32 = 1;
const COMPLETION_NO_SLOTS: u32 = 9;
const EVENT_HANDLER_BUSY: u64 = 1 << 3;

/// Bytes in one 4 KiB-aligned DMA grant for the rings, DCBAA,
/// scratchpad pointer array and scratchpad buffers.
pub fn command_queue_dma_bytes(
    io: &impl RegisterBlock,
    window_bytes: u64,
) -> Result<u64, QueueError> {
    let caps = Capabilities::read(io, window_bytes).map_err(QueueError::Capabilities)?;
    Ok(dma_bytes(scratchpad_count(io, caps.operational.start)?))
}

fn scratchpad_count(io: &impl RegisterBlock, operational: u64) -> Result<u64, QueueError> {
    const HCSPARAMS2: u64 = 0x08;
    let limits = read(io, HCSPARAMS2)?;
    if read(io, operational + PAGESIZE)? & 1 == 0 {
        return Err(QueueError::Unsupported);
    }
    // Max Scratchpad Buffers is split into high and low five-bit fields.
    Ok(u64::from(((limits >> 16) & 0x3e0) | (limits >> 27)))
}

fn dma_bytes(scratchpads: u64) -> u64 {
    DMA_BYTES + (scratchpads * 8).next_multiple_of(DMA_BYTES) + scratchpads * DMA_BYTES
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueueError {
    Capabilities(Error),
    Registers(ResetError),
    DmaMemory,
    Unsupported,
    State,
    InvalidSlotType,
    InvalidSlot,
    NoSlots,
    DeviceCapacity,
    PortInUse,
    Port(PortError),
    Protocol(ProtocolError),
    PortResetTimeout,
    StartTimeout,
    CompletionTimeout,
    BadCompletion,
    AddressContext(crate::AddressContextError),
}

impl From<ResetError> for QueueError {
    fn from(error: ResetError) -> Self {
        Self::Registers(error)
    }
}

impl From<PortError> for QueueError {
    fn from(error: PortError) -> Self {
        Self::Port(error)
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum State {
    Prepared,
    Running,
    Unavailable,
}

#[derive(Clone, Copy)]
enum Command {
    NoOp,
    EnableSlot(u8),
    DisableSlot(u8),
    AddressDevice { slot: u8, input: u64 },
    EvaluateContext { slot: u8, input: u64 },
    ConfigureEndpoint { slot: u8, input: u64 },
}

impl Command {
    fn control(self) -> u32 {
        match self {
            Self::NoOp => 23 << 10,
            Self::EnableSlot(slot_type) => (9 << 10) | (u32::from(slot_type) << 16),
            Self::DisableSlot(slot) => (10 << 10) | (u32::from(slot) << 24),
            Self::ConfigureEndpoint { slot, .. } => (12 << 10) | (u32::from(slot) << 24),
            Self::EvaluateContext { slot, .. } => (13 << 10) | (u32::from(slot) << 24),
            Self::AddressDevice { slot, .. } => (11 << 10) | (u32::from(slot) << 24),
        }
    }
}

enum Event {
    Completion { pointer: u64, code: u32, slot: u8 },
    PortChange(u8),
}

/// One command may be outstanding. An invalid completion or timeout
/// requires teardown before the ring can be used again.
pub struct OwnedCommandQueue<R, M> {
    io: R,
    memory: M,
    device_base: u64,
    operational: u64,
    interrupter: u64,
    doorbell: u64,
    command_index: u64,
    command_cycle: u32,
    event_index: u64,
    event_cycle: u32,
    window_bytes: u64,
    port_count: u8,
    port_changes: [bool; 256],
    slot_limit: u8,
    active_slots: [bool; 256],
    devices: [Option<DeviceState>; 2],
    state: State,
}

/// Compatibility view for callers that retain the register window themselves.
pub type CommandQueue<'a, R, M> = OwnedCommandQueue<&'a R, M>;

#[derive(Clone, Copy)]
struct DeviceState {
    slot: u8,
    port: u8,
    input: u64,
    speed: crate::Usb2Speed,
    interrupt: Option<interrupt::InterruptState>,
    descriptor_read: bool,
    packet_bytes: u16,
    descriptor_packet_bytes: u16,
    transfer_index: u64,
    transfer_cycle: u32,
}

impl DeviceState {
    fn new(slot: u8, input: u64, speed: crate::Usb2Speed, port: u8) -> Self {
        Self {
            slot,
            port,
            input,
            speed,
            interrupt: None,
            descriptor_read: false,
            packet_bytes: if speed == crate::Usb2Speed::High {
                64
            } else {
                8
            },
            descriptor_packet_bytes: 0,
            transfer_index: 0,
            transfer_cycle: CYCLE,
        }
    }
}

impl<R: RegisterBlock, M: DmaMemory> OwnedCommandQueue<R, M> {
    fn device(&self, slot: u8) -> Result<&DeviceState, QueueError> {
        self.devices
            .iter()
            .flatten()
            .find(|device| device.slot == slot)
            .ok_or(QueueError::InvalidSlot)
    }

    fn device_mut(&mut self, slot: u8) -> Result<&mut DeviceState, QueueError> {
        self.devices
            .iter_mut()
            .flatten()
            .find(|device| device.slot == slot)
            .ok_or(QueueError::InvalidSlot)
    }

    /// Configure an exclusively owned controller after full reset, with
    /// bus mastering disabled. Supply a contiguous, 4 KiB-aligned grant
    /// below 4 GiB sized using [`command_queue_dma_bytes`].
    pub fn prepare_owned(
        io: R,
        window_bytes: u64,
        mut memory: M,
    ) -> Result<Self, (R, M, QueueError)> {
        let result = (|| {
            let caps = Capabilities::read(&io, window_bytes).map_err(QueueError::Capabilities)?;
            let operational = caps.operational.start;
            let interrupter = caps.runtime.start + INTERRUPTER_0;
            let status = read(&io, operational + USBSTS)?;
            let configuration = read(&io, operational + CONFIG)?;
            if status & (HALTED | NOT_READY | CONTROLLER_FAULTS) != HALTED
                || read(&io, operational)? & (RUN | INTERRUPT_ENABLES) != 0
                || read(&io, interrupter)? & IMAN_ENABLE != 0
                || configuration & 0xff != 0
            {
                return Err(QueueError::State);
            }
            let scratchpads = scratchpad_count(&io, operational)?;
            let base = dma(memory.device_address(0))?;
            let bytes = dma_bytes(scratchpads);
            if memory.len() < bytes
                || base == 0
                || !base.is_multiple_of(DMA_BYTES)
                || base > (1u64 << 32) - bytes
                || (0..bytes).any(|offset| memory.device_address(offset) != Some(base + offset))
            {
                return Err(QueueError::DmaMemory);
            }
            for offset in (0..bytes).step_by(8) {
                dma(memory.write64(offset, 0))?;
            }
            if scratchpads != 0 {
                let first_buffer = bytes - scratchpads * DMA_BYTES;
                for index in 0..scratchpads {
                    let buffer = base + first_buffer + index * DMA_BYTES;
                    dma(memory.write64(DMA_BYTES + index * 8, buffer))?;
                }
                // DCBAA entry zero points to the scratchpad array.
                dma(memory.write64(DEVICE_CONTEXTS, base + DMA_BYTES))?;
            }
            dma(memory.write64(LINK_INDEX * TRB_BYTES, base))?;
            dma(memory.write64(SEGMENT_TABLE, base + EVENT_RING))?;
            dma(memory.write32(SEGMENT_TABLE + 8, RING_ENTRIES as u32))?;
            fence(Ordering::Release);

            write_pointer(&io, operational + DCBAAP, base + DEVICE_CONTEXTS)?;
            write_pointer(&io, operational + CRCR, base | u64::from(CYCLE))?;
            let segments = read(&io, interrupter + ERSTSZ)?;
            write(&io, interrupter + ERSTSZ, (segments & !0xffff) | 1)?;
            write_pointer(&io, interrupter + ERDP, base + EVENT_RING)?;
            write(
                &io,
                operational + CONFIG,
                (configuration & !0xff) | u32::from(caps.max_slots),
            )?;
            Ok((caps, base))
        })();
        let (caps, device_base) = match result {
            Ok(values) => values,
            Err(error) => return Err((io, memory, error)),
        };
        Ok(Self {
            io,
            memory,
            device_base,
            operational: caps.operational.start,
            interrupter: caps.runtime.start + INTERRUPTER_0,
            doorbell: caps.doorbells.start,
            command_index: 0,
            command_cycle: CYCLE,
            event_index: 0,
            event_cycle: CYCLE,
            window_bytes,
            port_count: caps.max_ports,
            port_changes: [false; 256],
            slot_limit: caps.max_slots,
            active_slots: [false; 256],
            devices: [None; 2],
            state: State::Prepared,
        })
    }

    /// Start after the caller has enabled bus mastering. Interrupts stay off.
    pub fn start(&mut self, polls: u32) -> Result<(), QueueError> {
        if self.state != State::Prepared {
            return Err(QueueError::State);
        }
        self.state = State::Unavailable;
        // Publishing ERSTBA can cause the controller to fetch the table
        // while halted. Do it only after PCI DMA has been enabled.
        write_pointer(
            &self.io,
            self.interrupter + ERSTBA,
            self.device_base + SEGMENT_TABLE,
        )?;
        let command = read(&self.io, self.operational)?;
        write(&self.io, self.operational, command | RUN)?;
        let status = poll(&self.io, self.operational + USBSTS, polls, |bits| {
            bits & HALTED == 0 || bits & CONTROLLER_FAULTS != 0
        })?
        .ok_or(QueueError::StartTimeout)?;
        if status & (NOT_READY | CONTROLLER_FAULTS) != 0 {
            return Err(QueueError::State);
        }
        self.state = State::Running;
        Ok(())
    }

    pub fn no_op(&mut self, polls: u32) -> Result<(), QueueError> {
        self.submit(Command::NoOp, polls).map(|_| ())
    }

    /// Allocate a slot for a Supported Protocol's slot type. The slot is
    /// enabled and has no device address or endpoint contexts yet.
    pub fn enable_slot(&mut self, slot_type: u8, polls: u32) -> Result<u8, QueueError> {
        if slot_type > 0x1f {
            return Err(QueueError::InvalidSlotType);
        }
        self.submit(Command::EnableSlot(slot_type), polls)
    }

    /// Release a slot allocated by this queue.
    pub fn disable_slot(&mut self, slot: u8, polls: u32) -> Result<(), QueueError> {
        if !self.active_slots[usize::from(slot)] {
            return Err(QueueError::InvalidSlot);
        }
        self.submit(Command::DisableSlot(slot), polls).map(|_| ())
    }

    /// Address one directly connected USB 2 device after reset recovery.
    /// Append ADDRESS_DMA_BYTES to the grant sized by command_queue_dma_bytes.
    /// Up to two devices can be retained, each requiring ADDRESS_DMA_BYTES
    /// after the command grant. A command failure requires teardown.
    pub fn address_usb2_device(
        &mut self,
        slot: u8,
        port: u8,
        polls: u32,
    ) -> Result<u8, QueueError> {
        if self.state != State::Running || self.interrupt_pending() {
            return Err(QueueError::State);
        }
        if !self.active_slots[usize::from(slot)] || self.device(slot).is_ok() {
            return Err(QueueError::InvalidSlot);
        }
        if !(1..=self.port_count).contains(&port) {
            return Err(PortError::InvalidNumber.into());
        }
        if self
            .devices
            .iter()
            .flatten()
            .any(|device| device.port == port)
        {
            return Err(QueueError::PortInUse);
        }
        let mut protocols = PortProtocols::empty();
        protocols
            .load(&self.io, self.window_bytes)
            .map_err(QueueError::Protocol)?;
        let mut status = None;
        ports::scan_ports(&self.io, self.window_bytes, |sample| {
            if sample.number == port {
                status = Some(sample);
            }
        })?;
        let status = status.ok_or(PortError::InvalidNumber)?;
        let speed = status
            .speed_id
            .and_then(|id| protocols.usb2_speed(port, id))
            .ok_or(PortError::UnsupportedProtocol)?;
        let caps =
            Capabilities::read(&self.io, self.window_bytes).map_err(QueueError::Capabilities)?;
        let index = self
            .devices
            .iter()
            .position(Option::is_none)
            .ok_or(QueueError::DeviceCapacity)?;
        let input = command_queue_dma_bytes(&self.io, self.window_bytes)?
            + index as u64 * ADDRESS_DMA_BYTES;
        let end = input + ADDRESS_DMA_BYTES;
        if self.memory.len() < end
            || self.device_base > (1u64 << 32) - end
            || (input..end)
                .any(|offset| self.memory.device_address(offset) != Some(self.device_base + offset))
        {
            return Err(QueueError::DmaMemory);
        }
        let output = input + 4096;
        let ring = output + 2048;
        let mut context = [0; 2112];
        let bytes = crate::write_usb2_address_context(
            &caps,
            status,
            speed,
            self.device_base + ring,
            &mut context,
        )
        .map_err(QueueError::AddressContext)?;
        self.state = State::Unavailable;
        for offset in (input..end).step_by(8) {
            dma(self.memory.write64(offset, 0))?;
        }
        for (index, word) in context[..bytes].as_chunks::<8>().0.iter().enumerate() {
            dma(self
                .memory
                .write64(input + index as u64 * 8, u64::from_le_bytes(*word)))?;
        }
        // A 16-entry ring ends with a Link TRB pointing back to its start.
        dma(self
            .memory
            .write64(ring + LINK_INDEX * TRB_BYTES, self.device_base + ring))?;
        dma(self.memory.write32(
            ring + LINK_INDEX * TRB_BYTES + 12,
            LINK | TOGGLE_CYCLE | CYCLE,
        ))?;
        dma(self.memory.write64(
            DEVICE_CONTEXTS + u64::from(slot) * 8,
            self.device_base + output,
        ))?;
        fence(Ordering::Release);
        self.state = State::Running;
        self.submit(
            Command::AddressDevice {
                slot,
                input: self.device_base + input,
            },
            polls,
        )?;
        // The controller writes the output slot context before completion.
        self.state = State::Unavailable;
        let state = dma(self.memory.read32(output + 12))?;
        let address = (state & 0xff) as u8;
        if (state >> 27) & 0x1f != 2 || !(1..=127).contains(&address) {
            self.state = State::Unavailable;
            return Err(QueueError::BadCompletion);
        }
        self.devices[index] = Some(DeviceState::new(slot, input, speed, port));
        self.state = State::Running;
        Ok(address)
    }

    /// Wait at least 10 ms after a USB 2 reset, measured in 125 us microframes.
    pub fn wait_reset_recovery(&self, polls: u32) -> Result<(), QueueError> {
        if self.state != State::Running || self.interrupt_pending() {
            return Err(QueueError::State);
        }
        let caps =
            Capabilities::read(&self.io, self.window_bytes).map_err(QueueError::Capabilities)?;
        let start = read(&self.io, caps.runtime.start)? & 0x3fff;
        for _ in 0..polls {
            self.check_running()?;
            let now = read(&self.io, caps.runtime.start)? & 0x3fff;
            if now.wrapping_sub(start) & 0x3fff >= 80 {
                return Ok(());
            }
            core::hint::spin_loop();
        }
        Err(QueueError::PortResetTimeout)
    }

    /// Reset a USB 2 root port whose connection has completed debounce.
    /// The caller serializes enumeration and has no active device on this
    /// port. A successful reset still requires USB reset recovery time
    /// before the caller can address the device.
    pub fn reset_usb2_port(&mut self, port: u8, polls: u32) -> Result<PortStatus, QueueError> {
        if self.state != State::Running || self.interrupt_pending() {
            return Err(QueueError::State);
        }
        if !(1..=self.port_count).contains(&port) {
            return Err(PortError::InvalidNumber.into());
        }
        if self
            .devices
            .iter()
            .flatten()
            .any(|device| device.port == port)
        {
            return Err(QueueError::PortInUse);
        }
        let mut protocols = PortProtocols::empty();
        protocols
            .load(&self.io, self.window_bytes)
            .map_err(QueueError::Protocol)?;
        if !protocols
            .for_port(port)
            .is_some_and(|protocol| protocol.name == *b"USB " && protocol.major == 2)
        {
            return Err(PortError::UnsupportedProtocol.into());
        }
        if polls == 0 {
            return Err(QueueError::PortResetTimeout);
        }
        self.state = State::Unavailable;
        self.check_running()?;
        // Consume queued notifications from before this reset request.
        for _ in 0..RING_ENTRIES {
            match self.peek_event()? {
                Some(Event::PortChange(changed)) => self.save_port_change(changed)?,
                Some(Event::Completion { .. }) => return Err(QueueError::BadCompletion),
                None => break,
            }
        }
        let offset = ports::offset(self.operational, port);
        ports::begin_reset(&self.io, offset)?;
        self.port_changes[usize::from(port)] = false;

        let mut event_seen = false;
        for _ in 0..polls {
            self.check_running()?;
            match self.peek_event()? {
                Some(Event::PortChange(changed)) => {
                    self.save_port_change(changed)?;
                    event_seen |= changed == port;
                }
                Some(Event::Completion { .. }) => return Err(QueueError::BadCompletion),
                None => {}
            }
            if let Some(status) = ports::check_reset(&self.io, offset, port, event_seen)? {
                self.port_changes[usize::from(port)] = false;
                self.state = State::Running;
                return Ok(status);
            }
            core::hint::spin_loop();
        }
        Err(QueueError::PortResetTimeout)
    }

    /// Take a coalesced port notification observed while polling. The
    /// caller reads PORTSC to determine which changes are pending.
    pub fn take_port_change(&mut self, port: u8) -> bool {
        core::mem::take(&mut self.port_changes[usize::from(port)])
    }

    fn submit(&mut self, request: Command, polls: u32) -> Result<u8, QueueError> {
        if self.state != State::Running || self.interrupt_pending() {
            return Err(QueueError::State);
        }
        self.state = State::Unavailable;
        let command = self.command_index * TRB_BYTES;
        let link = self.command_index + 1 == LINK_INDEX;
        if link {
            dma(self.memory.write32(
                LINK_INDEX * TRB_BYTES + 12,
                LINK | TOGGLE_CYCLE | self.command_cycle,
            ))?;
            fence(Ordering::Release);
        }
        let parameter = match request {
            Command::AddressDevice { input, .. }
            | Command::EvaluateContext { input, .. }
            | Command::ConfigureEndpoint { input, .. } => input,
            _ => 0,
        };
        dma(self.memory.write64(command, parameter))?;
        dma(self.memory.write32(command + 8, 0))?;
        dma(self
            .memory
            .write32(command + 12, request.control() | self.command_cycle))?;
        fence(Ordering::SeqCst);
        write(&self.io, self.doorbell, 0)?;

        let (code, slot) = self.wait_for_completion(self.device_base + command, polls)?;
        self.command_index += 1;
        if link {
            self.command_index = 0;
            self.command_cycle ^= CYCLE;
        }
        let active = &mut self.active_slots[usize::from(slot)];
        let result = match (request, code) {
            (Command::NoOp, COMPLETION_SUCCESS) if slot == 0 => Ok(slot),
            (Command::EnableSlot(_), COMPLETION_SUCCESS)
                if slot != 0 && slot <= self.slot_limit && !*active =>
            {
                *active = true;
                Ok(slot)
            }
            (Command::EnableSlot(_), COMPLETION_NO_SLOTS) if slot == 0 => Err(QueueError::NoSlots),
            (Command::DisableSlot(expected), COMPLETION_SUCCESS) if slot == expected => {
                *active = false;
                for device in &mut self.devices {
                    if device.as_ref().is_some_and(|device| device.slot == slot) {
                        *device = None;
                    }
                }
                dma(self
                    .memory
                    .write64(DEVICE_CONTEXTS + u64::from(slot) * 8, 0))?;
                Ok(slot)
            }
            (Command::AddressDevice { slot: expected, .. }, COMPLETION_SUCCESS)
                if slot == expected && *active =>
            {
                Ok(slot)
            }
            (
                Command::EvaluateContext { slot: expected, .. }
                | Command::ConfigureEndpoint { slot: expected, .. },
                COMPLETION_SUCCESS,
            ) if slot == expected && *active => Ok(slot),
            _ => return Err(QueueError::BadCompletion),
        };
        self.state = State::Running;
        result
    }

    fn wait_for_completion(&mut self, command: u64, polls: u32) -> Result<(u32, u8), QueueError> {
        for _ in 0..polls {
            match self.peek_event()? {
                Some(Event::Completion {
                    pointer,
                    code,
                    slot,
                }) => {
                    if pointer == command {
                        self.consume_event()?;
                        return Ok((code, slot));
                    }
                    return Err(QueueError::BadCompletion);
                }
                Some(Event::PortChange(port)) => self.save_port_change(port)?,
                None => core::hint::spin_loop(),
            }
            self.check_running()?;
        }
        Err(QueueError::CompletionTimeout)
    }

    fn peek_event(&self) -> Result<Option<Event>, QueueError> {
        let event = EVENT_RING + self.event_index * TRB_BYTES;
        let control = dma(self.memory.read32(event + 12))?;
        if control & CYCLE != self.event_cycle {
            return Ok(None);
        }
        fence(Ordering::Acquire);
        let code = dma(self.memory.read32(event + 8))? >> 24;
        let parameter = dma(self.memory.read64(event))?;
        match (control >> 10) & 0x3f {
            COMMAND_COMPLETION => Ok(Some(Event::Completion {
                pointer: parameter,
                code,
                slot: (control >> 24) as u8,
            })),
            PORT_STATUS_CHANGE if code == COMPLETION_SUCCESS => {
                let port = (parameter >> 24) as u8;
                if (1..=self.port_count).contains(&port) {
                    Ok(Some(Event::PortChange(port)))
                } else {
                    Err(QueueError::BadCompletion)
                }
            }
            _ => Err(QueueError::BadCompletion),
        }
    }

    fn consume_event(&mut self) -> Result<(), QueueError> {
        self.event_index += 1;
        if self.event_index == RING_ENTRIES {
            self.event_index = 0;
            self.event_cycle ^= CYCLE;
        }
        let next_event = self.device_base + EVENT_RING + self.event_index * TRB_BYTES;
        write_pointer(
            &self.io,
            self.interrupter + ERDP,
            next_event | EVENT_HANDLER_BUSY,
        )
    }

    fn save_port_change(&mut self, port: u8) -> Result<(), QueueError> {
        self.consume_event()?;
        self.port_changes[usize::from(port)] = true;
        Ok(())
    }

    fn check_running(&self) -> Result<(), QueueError> {
        if read(&self.io, self.operational + USBSTS)? & (HALTED | NOT_READY | CONTROLLER_FAULTS)
            != 0
        {
            Err(QueueError::State)
        } else {
            Ok(())
        }
    }

    /// Stop the controller before disabling bus mastering and reclaiming DMA.
    /// Call this even after a start, command or completion failure.
    pub fn stop(&mut self, polls: u32) -> Result<(), QueueError> {
        self.state = State::Unavailable;
        halt(&self.io, self.operational, polls)?;
        Ok(())
    }

    /// Borrow the retained register window, for quiescing/reset before reclamation.
    pub fn registers(&self) -> &R {
        &self.io
    }

    /// Recover both capabilities after stop, PCI DMA quiescence and reset.
    pub fn into_parts(self) -> (R, M) {
        (self.io, self.memory)
    }

    /// Return the grant to the PCI owner. Reclamation requires a successful
    /// stop and reset, bus mastering off and no pending PCI transactions.
    pub fn into_dma(self) -> M {
        self.memory
    }
}

impl<'a, R: RegisterBlock, M: DmaMemory> OwnedCommandQueue<&'a R, M> {
    /// Prepare a queue borrowing its registers, preserving the original API.
    pub fn prepare(io: &'a R, window_bytes: u64, memory: M) -> Result<Self, (M, QueueError)> {
        Self::prepare_owned(io, window_bytes, memory).map_err(|(_, memory, error)| (memory, error))
    }
}

fn dma<T>(value: Option<T>) -> Result<T, QueueError> {
    value.ok_or(QueueError::DmaMemory)
}

fn write_pointer(io: &impl RegisterBlock, offset: u64, value: u64) -> Result<(), QueueError> {
    // Write low first, then high, including for the below-4-GiB case.
    write(io, offset, value as u32)?;
    write(io, offset + 4, (value >> 32) as u32)?;
    Ok(())
}

#[cfg(test)]
mod tests;
