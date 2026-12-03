//! One interrupt IN endpoint, with at most one outstanding report.

use super::*;

// The control buffer ends at 7424. All offsets are within ADDRESS_DMA_BYTES.
const RING_OFFSET: u64 = 7424;
const DATA_OFFSET: u64 = RING_OFFSET + 256;
const MAX_PACKET: u16 = 64;

/// Validated USB 2 boot HID descriptors supply these fields. High-bandwidth
/// endpoints are unsupported: max_packet_bytes must contain no transaction bits.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InterruptEndpoint {
    pub address: u8,
    pub max_packet_bytes: u16,
    pub interval: u8,
}

pub(super) struct InterruptState {
    pub(super) endpoint: u8,
    packet_bytes: u16,
    pub(super) index: u64,
    cycle: u32,
    pending: bool,
}

impl InterruptEndpoint {
    pub(super) fn context(self, speed: crate::Usb2Speed) -> Result<(u8, u32), QueueError> {
        if self.address & 0xf0 != 0x80
            || self.address & 0x0f == 0
            || self.max_packet_bytes == 0
            || self.max_packet_bytes > MAX_PACKET
            || self.interval == 0
        {
            return Err(QueueError::Unsupported);
        }
        let interval = match speed {
            crate::Usb2Speed::Low if self.max_packet_bytes > 8 => {
                return Err(QueueError::Unsupported);
            }
            crate::Usb2Speed::Low | crate::Usb2Speed::Full => {
                // bInterval is in frames; xHCI uses log2(microframes), rounded down.
                (u32::from(self.interval) * 8).ilog2()
            }
            crate::Usb2Speed::High if self.interval <= 16 => u32::from(self.interval - 1),
            _ => return Err(QueueError::Unsupported),
        };
        Ok(((self.address & 0x0f) * 2 + 1, interval))
    }
}

impl<R: RegisterBlock, M: DmaMemory> CommandQueue<'_, R, M> {
    pub(super) fn interrupt_pending(&self) -> bool {
        self.interrupt.as_ref().is_some_and(|state| state.pending)
    }

    /// Add one interrupt IN endpoint after SET_CONFIGURATION and SET_PROTOCOL.
    /// Only a directly attached USB 2 endpoint with packets up to 64 bytes and
    /// one transaction per interval is supported. Disable the slot to replace it.
    pub fn configure_interrupt_in(
        &mut self,
        slot: u8,
        descriptor: InterruptEndpoint,
        polls: u32,
    ) -> Result<(), QueueError> {
        self.control_slot(slot)?;
        if self.interrupt.is_some() {
            return Err(QueueError::State);
        }
        let speed = self.usb2_speed.ok_or(QueueError::State)?;
        let (endpoint, interval) = descriptor.context(speed)?;
        let caps =
            Capabilities::read(self.io, self.window_bytes).map_err(QueueError::Capabilities)?;
        let stride = u64::from(caps.context_bytes);
        let input = command_queue_dma_bytes(self.io, self.window_bytes)?;
        let output = input + 4096;
        let ring = input + RING_OFFSET;
        self.state = State::Unavailable;
        for offset in (0..33 * stride).step_by(8) {
            dma(self.memory.write64(input + offset, 0))?;
        }
        dma(self.memory.write32(input + 4, 1 | (1 << endpoint)))?;
        // Preserve routing, speed and root port from the controller's slot.
        // Read-only Slot State and Device Address are zero in the input context.
        for offset in [0, 4, 8] {
            let mut word = dma(self.memory.read32(output + offset))?;
            if offset == 0 {
                word = (word & !(0x1f << 27)) | (u32::from(endpoint) << 27);
            }
            dma(self.memory.write32(input + stride + offset, word))?;
        }
        let context = input + (u64::from(endpoint) + 1) * stride;
        dma(self.memory.write32(context, interval << 16))?;
        dma(self.memory.write32(
            context + 4,
            (u32::from(descriptor.max_packet_bytes) << 16) | (7 << 3) | (3 << 1),
        ))?;
        dma(self
            .memory
            .write64(context + 8, (self.device_base + ring) | 1))?;
        let packet = u32::from(descriptor.max_packet_bytes);
        dma(self.memory.write32(context + 16, (packet << 16) | packet))?;
        for offset in (0..256).step_by(8) {
            dma(self.memory.write64(ring + offset, 0))?;
        }
        dma(self
            .memory
            .write64(ring + LINK_INDEX * TRB_BYTES, self.device_base + ring))?;
        dma(self.memory.write32(
            ring + LINK_INDEX * TRB_BYTES + 12,
            LINK | TOGGLE_CYCLE | CYCLE,
        ))?;
        fence(Ordering::Release);
        self.state = State::Running;
        self.submit(
            Command::ConfigureEndpoint {
                slot,
                input: self.device_base + input,
            },
            polls,
        )?;
        self.state = State::Unavailable;
        if dma(self.memory.read32(output + u64::from(endpoint) * stride))? & 7 != 1 {
            return Err(QueueError::BadCompletion);
        }
        self.state = State::Running;
        self.interrupt = Some(InterruptState {
            endpoint,
            packet_bytes: descriptor.max_packet_bytes,
            index: 0,
            cycle: CYCLE,
            pending: false,
        });
        Ok(())
    }

    /// Queue one report of up to the configured endpoint's maximum packet size.
    /// Poll it to completion before commands, control requests or another read.
    /// A device NAK leaves the request pending. Stop/reset also cancels it safely.
    pub fn submit_interrupt_read(&mut self, slot: u8) -> Result<(), QueueError> {
        self.control_slot(slot)?;
        let state = self.interrupt.as_ref().ok_or(QueueError::State)?;
        let (index, cycle, packet, endpoint) =
            (state.index, state.cycle, state.packet_bytes, state.endpoint);
        let input = command_queue_dma_bytes(self.io, self.window_bytes)?;
        let ring_base = input + RING_OFFSET;
        let trb = ring_base + index * TRB_BYTES;
        self.state = State::Unavailable;
        for offset in (0..u64::from(packet).next_multiple_of(8)).step_by(8) {
            dma(self.memory.write64(input + DATA_OFFSET + offset, 0))?;
        }
        dma(self
            .memory
            .write64(trb, self.device_base + input + DATA_OFFSET))?;
        dma(self.memory.write32(trb + 8, u32::from(packet)))?;
        if index + 1 == LINK_INDEX {
            dma(self.memory.write32(
                ring_base + LINK_INDEX * TRB_BYTES + 12,
                LINK | TOGGLE_CYCLE | cycle,
            ))?;
        }
        fence(Ordering::Release);
        // Normal TRB: interrupt on completion and on short packet; no chaining.
        dma(self
            .memory
            .write32(trb + 12, (1 << 10) | (1 << 5) | (1 << 2) | cycle))?;
        fence(Ordering::SeqCst);
        write(
            self.io,
            self.doorbell + u64::from(slot) * 4,
            u32::from(endpoint),
        )?;
        if let Some(state) = self.interrupt.as_mut() {
            state.pending = true;
        }
        self.state = State::Running;
        Ok(())
    }

    /// Return None while the device has no report. The output buffer must fit
    /// max_packet_bytes. Only the completed bytes are copied, including short
    /// packets; invalid completions make the queue unavailable until teardown.
    pub fn poll_interrupt_read(
        &mut self,
        slot: u8,
        output: &mut [u8],
    ) -> Result<Option<usize>, QueueError> {
        if self.state != State::Running {
            return Err(QueueError::State);
        }
        if self.addressed_slot != Some(slot) {
            return Err(QueueError::InvalidSlot);
        }
        let state = self
            .interrupt
            .as_ref()
            .filter(|state| state.pending)
            .ok_or(QueueError::State)?;
        let (index, endpoint, packet) = (state.index, state.endpoint, state.packet_bytes);
        if output.len() < usize::from(packet) {
            return Err(QueueError::DmaMemory);
        }
        self.state = State::Unavailable;
        self.check_running()?;
        for _ in 0..RING_ENTRIES {
            let event = EVENT_RING + self.event_index * TRB_BYTES;
            let control = dma(self.memory.read32(event + 12))?;
            if control & CYCLE != self.event_cycle {
                self.state = State::Running;
                return Ok(None);
            }
            fence(Ordering::Acquire);
            if (control >> 10) & 0x3f != 32 {
                match self.peek_event()? {
                    Some(Event::PortChange(port)) => {
                        self.save_port_change(port)?;
                        continue;
                    }
                    _ => return Err(QueueError::BadCompletion),
                }
            }
            let input = command_queue_dma_bytes(self.io, self.window_bytes)?;
            let expected = self.device_base + input + RING_OFFSET + index * TRB_BYTES;
            let result = dma(self.memory.read32(event + 8))?;
            let residual = result & 0xff_ffff;
            let code = result >> 24;
            if (control >> 24) as u8 != slot
                || (control >> 16) & 0x1f != u32::from(endpoint)
                || control & (1 << 2) != 0
                || dma(self.memory.read64(event))? != expected
                || residual > u32::from(packet)
                || !matches!(code, 1 | 13)
                || (code == 1 && residual != 0)
            {
                return Err(QueueError::BadCompletion);
            }
            let bytes = usize::from(packet) - residual as usize;
            for (index, chunk) in output[..bytes].chunks_mut(8).enumerate() {
                let word =
                    dma(self.memory.read64(input + DATA_OFFSET + index as u64 * 8))?.to_le_bytes();
                chunk.copy_from_slice(&word[..chunk.len()]);
            }
            self.consume_event()?;
            if let Some(state) = self.interrupt.as_mut() {
                state.pending = false;
                state.index += 1;
                if state.index == LINK_INDEX {
                    state.index = 0;
                    state.cycle ^= CYCLE;
                }
            }
            self.state = State::Running;
            return Ok(Some(bytes));
        }
        self.state = State::Running;
        Ok(None)
    }
}
