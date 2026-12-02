//! A single polled command and one event-ring segment.

use crate::reset::{
    CONTROLLER_FAULTS, HALTED, INTERRUPT_ENABLES, NOT_READY, RUN, halt, poll, read, write,
};
use crate::{Capabilities, Error, ResetError};
use core::sync::atomic::{Ordering, fence};
use kitty_hal::{DmaMemory, RegisterBlock};

pub const DMA_BYTES: u64 = 4096;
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
const NO_OP: u32 = 23 << 10;
const COMMAND_COMPLETION: u32 = 33;
const COMPLETION_SUCCESS: u32 = 1;
const EVENT_HANDLER_BUSY: u64 = 1 << 3;
const SCRATCHPAD_COUNT: u32 = (0x1f << 21) | (0x1f << 27);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueueError {
    Capabilities(Error),
    Registers(ResetError),
    DmaMemory,
    Unsupported,
    State,
    StartTimeout,
    CompletionTimeout,
    BadCompletion,
}

impl From<ResetError> for QueueError {
    fn from(error: ResetError) -> Self {
        Self::Registers(error)
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum State {
    Prepared,
    Running,
    Unavailable,
}

/// One No Op may be outstanding. A failed operation requires teardown
/// before the ring can be used again.
pub struct CommandQueue<'a, R, M> {
    io: &'a R,
    memory: M,
    device_base: u64,
    operational: u64,
    interrupter: u64,
    doorbell: u64,
    command_index: u64,
    command_cycle: u32,
    event_index: u64,
    event_cycle: u32,
    state: State,
}

impl<'a, R: RegisterBlock, M: DmaMemory> CommandQueue<'a, R, M> {
    /// Configure an exclusively owned controller after full reset, with
    /// bus mastering disabled. This first implementation requires a
    /// contiguous 4 KiB DMA page below 4 GiB and no scratchpad buffers.
    pub fn prepare(io: &'a R, window_bytes: u64, mut memory: M) -> Result<Self, (M, QueueError)> {
        let result = (|| {
            let caps = Capabilities::read(io, window_bytes).map_err(QueueError::Capabilities)?;
            let operational = caps.operational.start;
            let interrupter = caps.runtime.start + INTERRUPTER_0;
            let status = read(io, operational + USBSTS)?;
            let configuration = read(io, operational + CONFIG)?;
            if status & (HALTED | NOT_READY | CONTROLLER_FAULTS) != HALTED
                || read(io, operational)? & (RUN | INTERRUPT_ENABLES) != 0
                || read(io, interrupter)? & IMAN_ENABLE != 0
                || configuration & 0xff != 0
            {
                return Err(QueueError::State);
            }
            if read(io, 0x08)? & SCRATCHPAD_COUNT != 0 || read(io, operational + PAGESIZE)? & 1 == 0
            {
                return Err(QueueError::Unsupported);
            }

            let base = dma(memory.device_address(0))?;
            if memory.len() < DMA_BYTES
                || base == 0
                || !base.is_multiple_of(DMA_BYTES)
                || base > (1u64 << 32) - DMA_BYTES
                || (0..DMA_BYTES).any(|offset| memory.device_address(offset) != Some(base + offset))
            {
                return Err(QueueError::DmaMemory);
            }
            for offset in (0..DMA_BYTES).step_by(8) {
                dma(memory.write64(offset, 0))?;
            }
            dma(memory.write64(LINK_INDEX * TRB_BYTES, base))?;
            dma(memory.write64(SEGMENT_TABLE, base + EVENT_RING))?;
            dma(memory.write32(SEGMENT_TABLE + 8, RING_ENTRIES as u32))?;
            fence(Ordering::Release);

            write_pointer(io, operational + DCBAAP, base + DEVICE_CONTEXTS)?;
            write_pointer(io, operational + CRCR, base | u64::from(CYCLE))?;
            let segments = read(io, interrupter + ERSTSZ)?;
            write(io, interrupter + ERSTSZ, (segments & !0xffff) | 1)?;
            write_pointer(io, interrupter + ERDP, base + EVENT_RING)?;
            write(io, operational + CONFIG, (configuration & !0xff) | 1)?;
            Ok((caps, base))
        })();
        let (caps, device_base) = match result {
            Ok(values) => values,
            Err(error) => return Err((memory, error)),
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
            self.io,
            self.interrupter + ERSTBA,
            self.device_base + SEGMENT_TABLE,
        )?;
        let command = read(self.io, self.operational)?;
        write(self.io, self.operational, command | RUN)?;
        let status = poll(self.io, self.operational + USBSTS, polls, |bits| {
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
        if self.state != State::Running {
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
        dma(self
            .memory
            .write32(command + 12, NO_OP | self.command_cycle))?;
        fence(Ordering::SeqCst);
        write(self.io, self.doorbell, 0)?;

        self.wait_for_completion(self.device_base + command, polls)?;
        self.command_index += 1;
        if link {
            self.command_index = 0;
            self.command_cycle ^= CYCLE;
        }
        self.state = State::Running;
        Ok(())
    }

    fn wait_for_completion(&mut self, command: u64, polls: u32) -> Result<(), QueueError> {
        let event = EVENT_RING + self.event_index * TRB_BYTES;
        for _ in 0..polls {
            let control = dma(self.memory.read32(event + 12))?;
            if control & CYCLE == self.event_cycle {
                fence(Ordering::Acquire);
                if (control >> 10) & 0x3f != COMMAND_COMPLETION
                    || control >> 24 != 0
                    || dma(self.memory.read64(event))? != command
                    || dma(self.memory.read32(event + 8))? >> 24 != COMPLETION_SUCCESS
                {
                    return Err(QueueError::BadCompletion);
                }
                self.event_index += 1;
                if self.event_index == RING_ENTRIES {
                    self.event_index = 0;
                    self.event_cycle ^= CYCLE;
                }
                let next_event = self.device_base + EVENT_RING + self.event_index * TRB_BYTES;
                write_pointer(
                    self.io,
                    self.interrupter + ERDP,
                    next_event | EVENT_HANDLER_BUSY,
                )?;
                return Ok(());
            }
            if read(self.io, self.operational + USBSTS)? & (HALTED | NOT_READY | CONTROLLER_FAULTS)
                != 0
            {
                return Err(QueueError::State);
            }
            core::hint::spin_loop();
        }
        Err(QueueError::CompletionTimeout)
    }

    /// Stop the controller before disabling bus mastering and reclaiming DMA.
    /// Call this even after a start, command or completion failure.
    pub fn stop(&mut self, polls: u32) -> Result<(), QueueError> {
        self.state = State::Unavailable;
        halt(self.io, self.operational, polls)?;
        Ok(())
    }

    /// Return the grant to the PCI owner. Reclamation requires a successful
    /// stop and reset, bus mastering off and no pending PCI transactions.
    pub fn into_dma(self) -> M {
        self.memory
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
