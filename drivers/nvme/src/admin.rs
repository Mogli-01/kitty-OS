//! Polling admin queue for Identify and one I/O queue pair.

use crate::transport::{CQ, CSTS, DATA, Ring, State, Transfer, init_memory, read, write};
use crate::{ControllerCapabilities, ControllerError, ReadQueue};
use core::sync::atomic::{Ordering, fence};
use kitty_hal::{DmaMemory, RegisterBlock};

pub const ADMIN_DMA_BYTES: u64 = crate::transport::DMA_BYTES;
pub const ADMIN_QUEUE_ENTRIES: u16 = 8;
const CC: u64 = 0x14;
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

/// Owns three contiguous 4 KiB DMA pages: SQ, CQ and one Identify buffer.
/// Configure while the controller and PCI bus mastering are disabled; then
/// enable bus mastering and call start. After use, disable the controller,
/// disable PCI bus mastering, and only then free the recovered DMA grant.
pub struct AdminQueue<M> {
    memory: M,
    ring: Ring,
    caps: Option<ControllerCapabilities>,
    window_bytes: u64,
    io_created: bool,
}
impl<M: DmaMemory> AdminQueue<M> {
    /// Returns ownership on failure. Never accesses registers or starts DMA.
    pub fn new(mut memory: M) -> Result<Self, (M, AdminError)> {
        if let Err(error) = init_memory(&mut memory) {
            return Err((memory, error));
        }
        Ok(Self {
            memory,
            ring: Ring::new(0, ADMIN_QUEUE_ENTRIES),
            caps: None,
            window_bytes: 0,
            io_created: false,
        })
    }
    /// window_bytes is the extent of the granted BAR0 register window.
    /// Unsupported CAP, a short window or an active controller fail before
    /// any MMIO write. An access failure during programming poisons the queue.
    pub fn configure(
        &mut self,
        io: &impl RegisterBlock,
        window_bytes: u64,
    ) -> Result<(), AdminError> {
        self.ring.require(State::New)?;
        let cap = io.read64(0).ok_or(AdminError::Registers)?;
        let caps = ControllerCapabilities::from_cap(cap).map_err(AdminError::Controller)?;
        let doorbells = caps
            .doorbells(0, window_bytes)
            .map_err(AdminError::Controller)?;
        if read(io, CC)? & 1 != 0 || read(io, CSTS)? & 3 != 0 {
            return Err(AdminError::State);
        }
        self.ring.state = State::Poisoned;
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
        self.ring.doorbells = doorbells;
        self.caps = Some(caps);
        self.window_bytes = window_bytes;
        self.ring.state = State::Configured;
        Ok(())
    }

    /// Caller has enabled PCI bus mastering after successful configure.
    /// polls bounds the wait; the platform chooses it for the controller's
    /// timeout budget (CAP.TO), rather than assuming each poll is a millisecond.
    pub fn start(&mut self, io: &impl RegisterBlock, polls: u32) -> Result<(), AdminError> {
        self.ring.require(State::Configured)?;
        self.ring.state = State::Poisoned;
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
                self.ring.state = State::Running;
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
        self.ring.require(State::Running)?;
        if out.len() != 4096 {
            return Err(AdminError::Bounds);
        }
        let data = self.memory.device_address(DATA).ok_or(AdminError::Memory)?;
        let mut command = [0; 16];
        command[0] = 6;
        command[1] = namespace;
        command[6] = data as u32;
        command[7] = (data >> 32) as u32;
        command[10] = cns;
        self.ring
            .submit(&mut self.memory, io, command, Transfer::Zero(4096), polls)?;
        self.ring.publish::<4096>(&self.memory, out)
    }

    /// Configure exactly one polling I/O queue pair (ID 1). The I/O grant
    /// must belong to this same PCI function and remain live until controller
    /// disable. A partial creation failure requires teardown of both grants.
    pub fn create_io_queues<N: DmaMemory>(
        &mut self,
        io: &impl RegisterBlock,
        queue: &mut ReadQueue<N>,
        polls: u32,
    ) -> Result<(), AdminError> {
        self.ring.require(State::Running)?;
        queue.ring.require(State::New)?;
        if self.io_created {
            return Err(AdminError::State);
        }
        let caps = self.caps.ok_or(AdminError::State)?;
        let doorbells = caps
            .doorbells(1, self.window_bytes)
            .map_err(AdminError::Controller)?;
        let depth = caps.max_io_queue_entries().min(8) as u16;
        let sq = queue.memory.device_address(0).ok_or(AdminError::Memory)?;
        let cq = queue.memory.device_address(CQ).ok_or(AdminError::Memory)?;
        // Reserve ID 1 before programming any part of the pair. No retries
        // or second pair may alias queues retained by a partially failed setup.
        self.io_created = true;
        queue.ring.state = State::Poisoned;
        let mut command = [0; 16];
        command[0] = 9; // Set Features: Number of Queues, one SQ and one CQ.
        command[10] = 7;
        self.ring
            .submit(&mut self.memory, io, command, Transfer::Zero(0), polls)?;
        for (opcode, address, flags) in [(5, cq, 1), (1, sq, (1 << 16) | 1)] {
            let mut command = [0; 16];
            command[0] = opcode;
            command[6] = address as u32;
            command[7] = (address >> 32) as u32;
            command[10] = (u32::from(depth - 1) << 16) | 1;
            command[11] = flags; // PC=1, CQ interrupt disabled, SQ targets CQ 1.
            self.ring
                .submit(&mut self.memory, io, command, Transfer::Zero(0), polls)?;
        }
        queue.ring.depth = depth;
        queue.ring.doorbells = doorbells;
        queue.ring.state = State::Running;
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
