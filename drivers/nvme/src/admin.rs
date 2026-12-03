//! Polling admin queue for Identify, with one command outstanding.

use crate::{ControllerCapabilities, ControllerError, QueueDoorbells};
use core::sync::atomic::{Ordering, fence};
use kitty_hal::{DmaMemory, RegisterBlock};

pub const ADMIN_DMA_BYTES: u64 = 3 * 4096;
pub const ADMIN_QUEUE_ENTRIES: u16 = 8;
const CQ: u64 = 4096;
const DATA: u64 = 8192;
const CC: u64 = 0x14;
const CSTS: u64 = 0x1c;
const CONFIG: u32 = (6 << 16) | (4 << 20); // 64-byte SQ / 16-byte CQ, NVM, 4 KiB pages.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdminError {
    Memory,
    Registers,
    State,
    Bounds,
    Timeout,
    Fatal,
    Completion,
    DeviceStatus(u16),
    Poisoned,
    Controller(ControllerError),
}

fn read(io: &impl RegisterBlock, offset: u64) -> Result<u32, AdminError> {
    io.read32(offset)
        .filter(|value| *value != u32::MAX)
        .ok_or(AdminError::Registers)
}
fn write(io: &impl RegisterBlock, offset: u64, value: u32) -> Result<(), AdminError> {
    io.write32(offset, value).ok_or(AdminError::Registers)
}

/// Clear CC.EN and confirm CSTS.RDY=0 with a bounded wait. The caller must
/// also disable PCI bus mastering before freeing/reusing DMA, even on error.
/// A failed disable does not authorize returning DMA to the allocator.
pub fn disable(io: &impl RegisterBlock, polls: u32) -> Result<(), AdminError> {
    write(io, CC, read(io, CC)? & !1)?;
    for _ in 0..polls {
        if read(io, CSTS)? & 1 == 0 {
            return Ok(());
        }
        core::hint::spin_loop();
    }
    Err(AdminError::Timeout)
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum State {
    New,
    Configured,
    Running,
    Poisoned,
}

/// Owns three contiguous 4 KiB DMA pages: SQ, CQ and one Identify buffer.
/// Configure while the controller and PCI bus mastering are disabled; then
/// enable bus mastering and call start. After use, disable the controller,
/// disable PCI bus mastering, and only then free the recovered DMA grant.
pub struct AdminQueue<M> {
    memory: M,
    state: State,
    doorbells: QueueDoorbells,
    tail: u16,
    head: u16,
    phase: bool,
    next_id: u16,
}

impl<M: DmaMemory> AdminQueue<M> {
    /// Return ownership on failure. Never accesses registers or starts DMA.
    pub fn new(mut memory: M) -> Result<Self, (M, AdminError)> {
        let valid = (|| {
            if memory.len() < ADMIN_DMA_BYTES {
                return None;
            }
            let base = memory.device_address(0)?;
            if base % 4096 != 0 || base.checked_add(ADMIN_DMA_BYTES - 1).is_none() {
                return None;
            }
            for offset in 0..ADMIN_DMA_BYTES {
                if memory.device_address(offset)? != base.checked_add(offset)? {
                    return None;
                }
            }
            for offset in (0..ADMIN_DMA_BYTES).step_by(8) {
                memory.write64(offset, 0)?;
            }
            Some(())
        })();
        if valid.is_none() {
            return Err((memory, AdminError::Memory));
        }
        Ok(Self {
            memory,
            state: State::New,
            doorbells: QueueDoorbells {
                submission_tail: 0,
                completion_head: 0,
            },
            tail: 0,
            head: 0,
            phase: true,
            next_id: 0,
        })
    }

    fn require(&self, state: State) -> Result<(), AdminError> {
        if self.state == State::Poisoned {
            Err(AdminError::Poisoned)
        } else if self.state != state {
            Err(AdminError::State)
        } else {
            Ok(())
        }
    }

    /// window_bytes is the extent of the granted BAR0 register window.
    /// Unsupported CAP, a short window or an active controller fail before
    /// any MMIO write. An access failure during programming poisons the queue.
    pub fn configure(
        &mut self,
        io: &impl RegisterBlock,
        window_bytes: u64,
    ) -> Result<(), AdminError> {
        self.require(State::New)?;
        let cap = io.read64(0).ok_or(AdminError::Registers)?;
        let caps = ControllerCapabilities::from_cap(cap).map_err(AdminError::Controller)?;
        let doorbells = caps
            .doorbells(0, window_bytes)
            .map_err(AdminError::Controller)?;
        if read(io, CC)? & 1 != 0 || read(io, CSTS)? & 3 != 0 {
            return Err(AdminError::State);
        }
        self.state = State::Poisoned;
        write(io, 0x0c, u32::MAX)?; // INTMS: polling, no interrupt source enabled.
        write(io, CC, CONFIG)?;
        let size = u32::from(ADMIN_QUEUE_ENTRIES - 1);
        write(io, 0x24, size | (size << 16))?;
        for (register, offset) in [(0x28, 0), (0x30, CQ)] {
            let address = self
                .memory
                .device_address(offset)
                .ok_or(AdminError::Memory)?;
            io.write64(register, address).ok_or(AdminError::Registers)?;
        }
        self.doorbells = doorbells;
        self.state = State::Configured;
        Ok(())
    }

    /// Caller has enabled PCI bus mastering after successful configure.
    /// polls bounds the wait; the platform chooses it for the controller's
    /// timeout budget (CAP.TO), rather than assuming each poll is a millisecond.
    pub fn start(&mut self, io: &impl RegisterBlock, polls: u32) -> Result<(), AdminError> {
        self.require(State::Configured)?;
        self.state = State::Poisoned;
        if read(io, CC)? != CONFIG || read(io, CSTS)? & 3 != 0 {
            return Err(AdminError::State);
        }
        fence(Ordering::SeqCst);
        write(io, CC, CONFIG | 1)?;
        for _ in 0..polls {
            let status = read(io, CSTS)?;
            if status & 2 != 0 {
                return Err(AdminError::Fatal);
            }
            if status & 1 != 0 {
                self.state = State::Running;
                return Ok(());
            }
            core::hint::spin_loop();
        }
        Err(AdminError::Timeout)
    }

    pub fn identify_controller(
        &mut self,
        io: &impl RegisterBlock,
        out: &mut [u8],
        polls: u32,
    ) -> Result<(), AdminError> {
        self.identify(io, 0, 1, out, polls)
    }

    pub fn identify_namespace(
        &mut self,
        io: &impl RegisterBlock,
        namespace: u32,
        out: &mut [u8],
        polls: u32,
    ) -> Result<(), AdminError> {
        if namespace == 0 || namespace == u32::MAX {
            return Err(AdminError::Bounds);
        }
        self.identify(io, namespace, 0, out, polls)
    }

    fn identify(
        &mut self,
        io: &impl RegisterBlock,
        namespace: u32,
        cns: u32,
        out: &mut [u8],
        polls: u32,
    ) -> Result<(), AdminError> {
        self.require(State::Running)?;
        if out.len() != 4096 {
            return Err(AdminError::Bounds);
        }
        // From the first DMA write onward, failure forbids any resubmission.
        self.state = State::Poisoned;
        let command = u64::from(self.tail) * 64;
        for offset in (command..command + 64)
            .step_by(8)
            .chain((DATA..ADMIN_DMA_BYTES).step_by(8))
        {
            self.memory.write64(offset, 0).ok_or(AdminError::Memory)?;
        }
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        let data = self.memory.device_address(DATA).ok_or(AdminError::Memory)?;
        self.memory
            .write32(command, 0x06 | (u32::from(id) << 16))
            .ok_or(AdminError::Memory)?;
        self.memory
            .write32(command + 4, namespace)
            .ok_or(AdminError::Memory)?;
        self.memory
            .write64(command + 24, data)
            .ok_or(AdminError::Memory)?;
        self.memory
            .write32(command + 40, cns)
            .ok_or(AdminError::Memory)?;
        let next_tail = (self.tail + 1) % ADMIN_QUEUE_ENTRIES;
        fence(Ordering::SeqCst);
        write(io, self.doorbells.submission_tail, u32::from(next_tail))?;
        self.wait_completion(io, next_tail, id, polls)?;
        // Copy only after a verified completion, through scratch storage so
        // an inaccessible byte cannot expose a partially updated response.
        self.publish(out)?;
        self.tail = next_tail;
        self.state = State::Running;
        Ok(())
    }

    fn wait_completion(
        &mut self,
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
            let phase = self.memory.read16(entry + 14).ok_or(AdminError::Memory)?;
            if (phase & 1 != 0) != self.phase {
                core::hint::spin_loop();
                continue;
            }
            fence(Ordering::Acquire);
            let queue = self.memory.read32(entry + 8).ok_or(AdminError::Memory)?;
            let result = self.memory.read32(entry + 12).ok_or(AdminError::Memory)?;
            if queue != u32::from(next_tail)
                || result as u16 != id
                || (result & (1 << 16) != 0) != self.phase
            {
                return Err(AdminError::Completion);
            }
            let status = (result >> 16) as u16 & !1;
            if status != 0 {
                return Err(AdminError::DeviceStatus(status));
            }
            self.head = (self.head + 1) % ADMIN_QUEUE_ENTRIES;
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
    fn publish(&self, out: &mut [u8]) -> Result<(), AdminError> {
        let mut scratch = [0; 4096];
        for (index, byte) in scratch.iter_mut().enumerate() {
            *byte = self
                .memory
                .read8(DATA + index as u64)
                .ok_or(AdminError::Memory)?;
        }
        out.copy_from_slice(&scratch);
        Ok(())
    }

    /// Does not stop DMA. The caller must first confirm disable and turn off
    /// PCI bus mastering; on failure, quarantine the grant instead of freeing it.
    pub fn into_dma(self) -> M {
        self.memory
    }
}

#[cfg(test)]
mod tests;
