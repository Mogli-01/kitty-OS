//! Bounded descriptor requests on the default control endpoint.

use super::*;

const MAX_DESCRIPTOR_BYTES: usize = 1024;
const TRANSFER_RING_OFFSET: u64 = 6144;
const DATA_OFFSET: u64 = TRANSFER_RING_OFFSET + 256;

impl<R: RegisterBlock, M: DmaMemory> CommandQueue<'_, R, M> {
    /// Fetch the initial eight bytes of the device descriptor once per slot.
    pub fn device_descriptor_prefix(
        &mut self,
        slot: u8,
        polls: u32,
    ) -> Result<[u8; 8], QueueError> {
        self.control_slot(slot)?;
        if self.descriptor_read {
            return Err(QueueError::InvalidSlot);
        }
        let mut bytes = [0; 8];
        self.get_descriptor(slot, 1, 0, &mut bytes, polls)?;
        if bytes[0] != 18 || bytes[1] != 1 || !matches!(bytes[7], 8 | 16 | 32 | 64) {
            self.state = State::Unavailable;
            return Err(QueueError::BadCompletion);
        }
        self.descriptor_packet_bytes = u16::from(bytes[7]);
        self.descriptor_read = true;
        Ok(bytes)
    }

    /// Fetch the complete standard device descriptor after its prefix.
    pub fn device_descriptor(&mut self, slot: u8, polls: u32) -> Result<[u8; 18], QueueError> {
        self.update_packet_size(slot, polls)?;
        let mut bytes = [0; 18];
        self.get_descriptor(slot, 1, 0, &mut bytes, polls)?;
        if bytes[0] != 18
            || bytes[1] != 1
            || u16::from(bytes[7]) != self.packet_bytes
            || bytes[17] == 0
        {
            self.state = State::Unavailable;
            return Err(QueueError::BadCompletion);
        }
        Ok(bytes)
    }

    /// Read a configuration header followed by its complete descriptor set.
    /// Sets are limited to 1024 bytes. An undersized caller buffer is refused
    /// after reading the header and leaves the control endpoint usable.
    pub fn configuration_descriptor(
        &mut self,
        slot: u8,
        index: u8,
        output: &mut [u8],
        polls: u32,
    ) -> Result<usize, QueueError> {
        self.update_packet_size(slot, polls)?;
        let mut header = [0; 9];
        self.get_descriptor(slot, 2, index, &mut header, polls)?;
        let bytes = usize::from(u16::from_le_bytes([header[2], header[3]]));
        if header[0] != 9 || header[1] != 2 || !(9..=MAX_DESCRIPTOR_BYTES).contains(&bytes) {
            self.state = State::Unavailable;
            return Err(QueueError::BadCompletion);
        }
        let output = output.get_mut(..bytes).ok_or(QueueError::DmaMemory)?;
        self.get_descriptor(slot, 2, index, output, polls)?;
        if output[..9] != header {
            self.state = State::Unavailable;
            return Err(QueueError::BadCompletion);
        }
        Ok(bytes)
    }

    fn control_slot(&self, slot: u8) -> Result<(), QueueError> {
        if self.state != State::Running {
            return Err(QueueError::State);
        }
        if self.addressed_slot != Some(slot) {
            return Err(QueueError::InvalidSlot);
        }
        Ok(())
    }

    fn update_packet_size(&mut self, slot: u8, polls: u32) -> Result<(), QueueError> {
        self.control_slot(slot)?;
        if !self.descriptor_read {
            return Err(QueueError::State);
        }
        if self.packet_bytes == self.descriptor_packet_bytes {
            return Ok(());
        }
        let caps =
            Capabilities::read(self.io, self.window_bytes).map_err(QueueError::Capabilities)?;
        let input = command_queue_dma_bytes(self.io, self.window_bytes)?;
        self.state = State::Unavailable;
        // Evaluate Context uses only Endpoint 0's Max Packet Size here.
        for offset in (0..33 * u64::from(caps.context_bytes)).step_by(8) {
            dma(self.memory.write64(input + offset, 0))?;
        }
        dma(self.memory.write32(input + 4, 2))?;
        dma(self.memory.write32(
            input + 2 * u64::from(caps.context_bytes) + 4,
            u32::from(self.descriptor_packet_bytes) << 16,
        ))?;
        fence(Ordering::Release);
        self.state = State::Running;
        self.submit(
            Command::EvaluateContext {
                slot,
                input: self.device_base + input,
            },
            polls,
        )?;
        let output_endpoint = input + 4096 + u64::from(caps.context_bytes);
        let packet = dma(self.memory.read32(output_endpoint + 4))? >> 16;
        if packet != u32::from(self.descriptor_packet_bytes) {
            self.state = State::Unavailable;
            return Err(QueueError::BadCompletion);
        }
        self.packet_bytes = self.descriptor_packet_bytes;
        Ok(())
    }

    fn get_descriptor(
        &mut self,
        slot: u8,
        kind: u8,
        index: u8,
        output: &mut [u8],
        polls: u32,
    ) -> Result<(), QueueError> {
        self.control_slot(slot)?;
        if output.is_empty() || output.len() > MAX_DESCRIPTOR_BYTES {
            return Err(QueueError::DmaMemory);
        }
        let input = command_queue_dma_bytes(self.io, self.window_bytes)?;
        let ring_base = input + TRANSFER_RING_OFFSET;
        let ring = ring_base + self.transfer_index * TRB_BYTES;
        let data = input + DATA_OFFSET;
        let cycle = self.transfer_cycle;
        self.state = State::Unavailable;
        for offset in (0..output.len().next_multiple_of(8)).step_by(8) {
            dma(self.memory.write64(data + offset as u64, 0))?;
        }
        let [low, high] = (output.len() as u16).to_le_bytes();
        dma(self.memory.write64(
            ring,
            u64::from_le_bytes([0x80, 6, index, kind, 0, 0, low, high]),
        ))?;
        dma(self.memory.write32(ring + 8, 8))?;
        let setup = (2 << 10) | (1 << 6) | (3 << 16);
        dma(self.memory.write32(ring + 12, setup | (cycle ^ CYCLE)))?;
        dma(self.memory.write64(ring + 16, self.device_base + data))?;
        dma(self.memory.write32(ring + 24, output.len() as u32))?;
        dma(self
            .memory
            .write32(ring + 28, (3 << 10) | (1 << 16) | cycle))?;
        dma(self.memory.write64(ring + 32, 0))?;
        dma(self.memory.write32(ring + 40, 0))?;
        dma(self.memory.write32(ring + 44, (4 << 10) | (1 << 5) | cycle))?;
        if self.transfer_index + 3 == LINK_INDEX {
            dma(self.memory.write32(
                ring_base + LINK_INDEX * TRB_BYTES + 12,
                LINK | TOGGLE_CYCLE | cycle,
            ))?;
        }
        fence(Ordering::Release);
        dma(self.memory.write32(ring + 12, setup | cycle))?;
        fence(Ordering::SeqCst);
        write(self.io, self.doorbell + u64::from(slot) * 4, 1)?;
        for _ in 0..polls {
            self.check_running()?;
            let event = EVENT_RING + self.event_index * TRB_BYTES;
            let control = dma(self.memory.read32(event + 12))?;
            if control & CYCLE != self.event_cycle {
                core::hint::spin_loop();
                continue;
            }
            fence(Ordering::Acquire);
            if (control >> 10) & 0x3f == 32 {
                let result = dma(self.memory.read32(event + 8))?;
                let pointer = dma(self.memory.read64(event))?;
                if (control >> 24) as u8 != slot
                    || (control >> 16) & 0x1f != 1
                    || result != COMPLETION_SUCCESS << 24
                    || pointer != self.device_base + ring + 32
                {
                    return Err(QueueError::BadCompletion);
                }
                self.consume_event()?;
                for (index, chunk) in output.chunks_mut(8).enumerate() {
                    let word = dma(self.memory.read64(data + index as u64 * 8))?.to_le_bytes();
                    chunk.copy_from_slice(&word[..chunk.len()]);
                }
                self.transfer_index += 3;
                if self.transfer_index == LINK_INDEX {
                    self.transfer_index = 0;
                    self.transfer_cycle ^= CYCLE;
                }
                self.state = State::Running;
                return Ok(());
            }
            match self.peek_event()? {
                Some(Event::PortChange(port)) => self.save_port_change(port)?,
                _ => return Err(QueueError::BadCompletion),
            }
        }
        Err(QueueError::CompletionTimeout)
    }
}
