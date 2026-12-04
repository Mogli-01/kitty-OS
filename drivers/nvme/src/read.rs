//! One read-only NVM namespace and one outstanding sector read.
use crate::transport::{DATA, DMA_BYTES, Ring, State, Transfer, init_memory};
use crate::{AdminError, Namespace};
use kitty_hal::{DmaMemory, RegisterBlock};
pub const IO_DMA_BYTES: u64 = DMA_BYTES;

pub struct ReadQueue<M> {
    pub(crate) memory: M,
    pub(crate) ring: Ring,
    namespace: u32,
    geometry: Namespace,
}
impl<M: DmaMemory> ReadQueue<M> {
    /// The geometry must describe this namespace on the same controller as
    /// the admin queue. Allocate before enabling bus mastering. Returns the
    /// grant on failure; no command or MMIO access takes place here.
    pub fn new(
        mut memory: M,
        namespace: u32,
        geometry: Namespace,
    ) -> Result<Self, (M, AdminError)> {
        if namespace == 0 || namespace == u32::MAX {
            return Err((memory, AdminError::Bounds));
        }
        if let Err(error) = init_memory(&mut memory) {
            return Err((memory, error));
        }
        Ok(Self {
            memory,
            ring: Ring::new(1, 8),
            namespace,
            geometry,
        })
    }
    pub fn geometry(&self) -> Namespace {
        self.geometry
    }

    /// Exactly one native sector, 512–4096 bytes. Bounds errors are retryable;
    /// any failure after starting a command poisons the queue and preserves out.
    /// The admin queue must first successfully create this pair on this device.
    pub fn read_sector(
        &mut self,
        io: &impl RegisterBlock,
        lba: u64,
        out: &mut [u8],
        polls: u32,
    ) -> Result<(), AdminError> {
        self.ring.require(State::Running)?;
        if lba >= self.geometry.sector_count() || out.len() != self.geometry.sector_bytes() as usize
        {
            return Err(AdminError::Bounds);
        }
        let data = self.memory.device_address(DATA).ok_or(AdminError::Memory)?;
        let mut command = [0; 16];
        command[0] = 2; // NVM Read; no write opcode exposed.
        command[1] = self.namespace;
        command[6] = data as u32;
        command[7] = (data >> 32) as u32;
        command[10] = lba as u32;
        command[11] = (lba >> 32) as u32;
        // CDW12.NLB=0 means one block. The aligned page needs no PRP list.
        self.ring.submit(
            &mut self.memory,
            io,
            command,
            Transfer::Zero(out.len() as u64),
            polls,
        )?;
        match out.len() {
            512 => self.ring.publish::<512>(&self.memory, out),
            1024 => self.ring.publish::<1024>(&self.memory, out),
            2048 => self.ring.publish::<2048>(&self.memory, out),
            4096 => self.ring.publish::<4096>(&self.memory, out),
            _ => Err(AdminError::Bounds),
        }
    }
    /// Explicitly opt this queue into trusted block writes after creating it
    /// through the admin queue. Existing read-only users never need this API.
    pub fn into_writable(self) -> WriteQueue<M> {
        WriteQueue { read: self }
    }

    /// Does not stop DMA. Disable the entire controller and PCI bus mastering
    /// before freeing/reusing either admin or I/O grant; quarantine on failure.
    pub fn into_dma(self) -> M {
        self.memory
    }
}

/// An explicitly writable namespace. Consumes an existing read queue, retaining
/// its DMA, state and completion validation. Does not grant user-space rights.
pub struct WriteQueue<M> {
    read: ReadQueue<M>,
}
impl<M: DmaMemory> WriteQueue<M> {
    pub fn geometry(&self) -> Namespace {
        self.read.geometry()
    }

    pub fn read_sector(
        &mut self,
        io: &impl RegisterBlock,
        lba: u64,
        out: &mut [u8],
        polls: u32,
    ) -> Result<(), AdminError> {
        self.read.read_sector(io, lba, out, polls)
    }

    /// Write exactly one native sector from a private DMA copy. Completion may
    /// acknowledge volatile cache: call flush for persistence. On failure the
    /// medium may already have changed; never assume rollback or auto-retry.
    /// Bounds errors are retryable, command/staging failures poison the queue.
    pub fn write_sector(
        &mut self,
        io: &impl RegisterBlock,
        lba: u64,
        input: &[u8],
        polls: u32,
    ) -> Result<(), AdminError> {
        self.read.ring.require(State::Running)?;
        if lba >= self.geometry().sector_count()
            || input.len() != self.geometry().sector_bytes() as usize
        {
            return Err(AdminError::Bounds);
        }
        let data = self
            .read
            .memory
            .device_address(DATA)
            .ok_or(AdminError::Memory)?;
        let mut command = [0; 16];
        command[0] = 1; // NVM Write, one native LBA, no metadata or PRP list.
        command[1] = self.read.namespace;
        command[6] = data as u32;
        command[7] = (data >> 32) as u32;
        command[10] = lba as u32;
        command[11] = (lba >> 32) as u32;
        self.read.ring.submit(
            &mut self.read.memory,
            io,
            command,
            Transfer::Input(input),
            polls,
        )
    }

    /// Complete a namespace-scoped NVM Flush before reporting persistence.
    /// Failure poisons the queue and leaves write durability unknown.
    pub fn flush(&mut self, io: &impl RegisterBlock, polls: u32) -> Result<(), AdminError> {
        let mut command = [0; 16];
        command[1] = self.read.namespace;
        self.read
            .ring
            .submit(&mut self.read.memory, io, command, Transfer::Zero(0), polls)
    }

    /// Disable controller and PCI bus mastering before freeing; quarantine if
    /// either fails. This operation does not flush, stop DMA or undo writes.
    pub fn into_dma(self) -> M {
        self.read.into_dma()
    }
}
