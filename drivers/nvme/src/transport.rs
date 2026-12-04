//! Shared single-command SQ/CQ transport. No public arbitrary command API.
use crate::{AdminError, QueueDoorbells};
use core::sync::atomic::{Ordering, fence};
use kitty_hal::{DmaMemory, RegisterBlock};
pub(crate) const CQ: u64 = 4096;
pub(crate) const DATA: u64 = 8192;
pub(crate) const CSTS: u64 = 0x1c;
pub(crate) const DMA_BYTES: u64 = 12288;

pub(crate) fn read(io: &impl RegisterBlock, at: u64) -> Result<u32, AdminError> {
    io.read32(at)
        .filter(|v| *v != u32::MAX)
        .ok_or(AdminError::Registers)
}
pub(crate) fn write(io: &impl RegisterBlock, at: u64, value: u32) -> Result<(), AdminError> {
    io.write32(at, value).ok_or(AdminError::Registers)
}
pub(crate) fn init_memory(memory: &mut impl DmaMemory) -> Result<(), AdminError> {
    let valid = (|| {
        if memory.len() < DMA_BYTES {
            return None;
        }
        let base = memory.device_address(0)?;
        if base % 4096 != 0 || base.checked_add(DMA_BYTES - 1).is_none() {
            return None;
        }
        for at in 0..DMA_BYTES {
            if memory.device_address(at)? != base.checked_add(at)? {
                return None;
            }
        }
        for at in (0..DMA_BYTES).step_by(8) {
            memory.write64(at, 0)?;
        }
        Some(())
    })();
    valid.ok_or(AdminError::Memory)
}
#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum State {
    New,
    Configured,
    Running,
    Poisoned,
}

pub(crate) enum Transfer<'a> {
    Zero(u64),
    Input(&'a [u8]),
}

pub(crate) struct Ring {
    pub state: State,
    pub doorbells: QueueDoorbells,
    pub depth: u16,
    id: u16,
    tail: u16,
    head: u16,
    phase: bool,
    next_id: u16,
}
impl Ring {
    pub fn new(id: u16, depth: u16) -> Self {
        Self {
            state: State::New,
            doorbells: QueueDoorbells {
                submission_tail: 0,
                completion_head: 0,
            },
            depth,
            id,
            tail: 0,
            head: 0,
            phase: true,
            next_id: 0,
        }
    }
    pub fn require(&self, state: State) -> Result<(), AdminError> {
        if self.state == State::Poisoned {
            Err(AdminError::Poisoned)
        } else if self.state != state {
            Err(AdminError::State)
        } else {
            Ok(())
        }
    }
    pub fn submit(
        &mut self,
        memory: &mut impl DmaMemory,
        io: &impl RegisterBlock,
        mut command: [u32; 16],
        transfer: Transfer<'_>,
        polls: u32,
    ) -> Result<(), AdminError> {
        self.require(State::Running)?;
        let bytes = match transfer {
            Transfer::Zero(bytes) => bytes,
            Transfer::Input(bytes) => bytes.len() as u64,
        };
        if bytes > 4096 || !bytes.is_multiple_of(8) {
            return Err(AdminError::Bounds);
        }
        self.state = State::Poisoned;
        match transfer {
            Transfer::Zero(bytes) => {
                for at in (DATA..DATA + bytes).step_by(8) {
                    memory.write64(at, 0).ok_or(AdminError::Memory)?;
                }
            }
            Transfer::Input(bytes) => {
                for (index, word) in bytes.as_chunks::<8>().0.iter().enumerate() {
                    memory
                        .write64(DATA + index as u64 * 8, u64::from_le_bytes(*word))
                        .ok_or(AdminError::Memory)?;
                }
            }
        }
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        command[0] |= u32::from(id) << 16;
        for (index, word) in command.into_iter().enumerate() {
            memory
                .write32(u64::from(self.tail) * 64 + index as u64 * 4, word)
                .ok_or(AdminError::Memory)?;
        }
        let next_tail = (self.tail + 1) % self.depth;
        fence(Ordering::SeqCst);
        write(io, self.doorbells.submission_tail, u32::from(next_tail))?;
        self.wait(memory, io, next_tail, id, polls)?;
        self.tail = next_tail;
        self.state = State::Running;
        Ok(())
    }
    fn wait(
        &mut self,
        memory: &impl DmaMemory,
        io: &impl RegisterBlock,
        next_tail: u16,
        id: u16,
        polls: u32,
    ) -> Result<(), AdminError> {
        let entry = CQ + u64::from(self.head) * 16;
        for _ in 0..polls {
            let status = read(io, CSTS)?;
            if status & 2 != 0 {
                return Err(AdminError::Fatal);
            }
            if status & 1 == 0 {
                return Err(AdminError::State);
            }
            let phase = memory.read16(entry + 14).ok_or(AdminError::Memory)?;
            if (phase & 1 != 0) != self.phase {
                core::hint::spin_loop();
                continue;
            }
            fence(Ordering::Acquire);
            let queue = memory.read32(entry + 8).ok_or(AdminError::Memory)?;
            let result = memory.read32(entry + 12).ok_or(AdminError::Memory)?;
            if queue != u32::from(next_tail) | (u32::from(self.id) << 16)
                || result as u16 != id
                || (result & (1 << 16) != 0) != self.phase
            {
                return Err(AdminError::Completion);
            }
            let status = (result >> 16) as u16 & !1;
            if status != 0 {
                return Err(AdminError::DeviceStatus(status));
            }
            self.head = (self.head + 1) % self.depth;
            if self.head == 0 {
                self.phase = !self.phase;
            }
            fence(Ordering::SeqCst);
            write(io, self.doorbells.completion_head, u32::from(self.head))?;
            return Ok(());
        }
        Err(AdminError::Timeout)
    }
    #[inline(never)]
    pub fn publish<const N: usize>(
        &mut self,
        memory: &impl DmaMemory,
        out: &mut [u8],
    ) -> Result<(), AdminError> {
        self.state = State::Poisoned;
        let mut scratch = [0; N];
        for (index, byte) in scratch.iter_mut().enumerate() {
            *byte = memory
                .read8(DATA + index as u64)
                .ok_or(AdminError::Memory)?;
        }
        out.copy_from_slice(&scratch);
        self.state = State::Running;
        Ok(())
    }
}
