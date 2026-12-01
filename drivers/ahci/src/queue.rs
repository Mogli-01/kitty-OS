//! One non-NCQ read command at a time, with an owned DMA capability.

use crate::{Error, Identify};
use core::sync::atomic::{Ordering, fence};
use kitty_hal::{DmaMemory, RegisterBlock};

pub const DMA_BYTES: u64 = 8192;
const TABLE: u64 = 0x800;
const DATA: u64 = 0x1000;
const GHC: u64 = 4;
const PI: u64 = 0x0C;
const AE: u32 = 1 << 31;
const IE: u32 = 1 << 1;
const ST: u32 = 1;
const FRE: u32 = 1 << 4;
const FR: u32 = 1 << 14;
const CR: u32 = 1 << 15;
const TFES: u32 = 1 << 30;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueueError {
    Memory,
    Registers,
    State,
    NoDisk,
    Busy,
    Timeout,
    Device,
    Transfer,
    Geometry(Error),
    Bounds,
    Poisoned,
}

fn reg(io: &impl RegisterBlock, offset: u64) -> Result<u32, QueueError> {
    io.read32(offset).ok_or(QueueError::Registers)
}
fn set(io: &impl RegisterBlock, offset: u64, value: u32) -> Result<(), QueueError> {
    io.write32(offset, value).ok_or(QueueError::Registers)
}
fn wait_clear(io: &impl RegisterBlock, at: u64, mask: u32, polls: u32) -> Result<(), QueueError> {
    for _ in 0..polls {
        if reg(io, at)? & mask == 0 {
            return Ok(());
        }
        core::hint::spin_loop();
    }
    Err(QueueError::Timeout)
}

/// Caller owns the PCI function. Before initial setup, keep bus mastering
/// off. Stops every implemented port, since enabling it affects the whole
/// HBA. During teardown, stop first, then disable bus mastering and free DMA.
/// A failure forbids reclaiming DMA memory that the controller may use.
pub fn stop_all(io: &impl RegisterBlock, polls: u32) -> Result<(), QueueError> {
    wait_clear(io, GHC, 1, polls)?;
    set(io, GHC, (reg(io, GHC)? | AE) & !IE)?;
    if reg(io, GHC)? & (AE | IE) != AE {
        return Err(QueueError::State);
    }
    let ports = reg(io, PI)?;
    for port in 0..32 {
        if ports & (1 << port) == 0 {
            continue;
        }
        let base = 0x100 + port * 0x80;
        set(io, base + 0x14, 0)?;
        set(io, base + 0x18, reg(io, base + 0x18)? & !ST)?;
        wait_clear(io, base + 0x18, CR, polls)?;
        set(io, base + 0x18, reg(io, base + 0x18)? & !FRE)?;
        wait_clear(io, base + 0x18, FR, polls)?;
        set(io, base + 0x10, u32::MAX)?;
    }
    set(io, 8, u32::MAX)
}

/// Finds the lowest implemented port with an active SATA ATA link.
/// This scan only reads registers. Packet devices and empty ports are skipped.
pub fn first_ata_port(io: &impl RegisterBlock) -> Result<Option<u8>, QueueError> {
    let ports = reg(io, PI)?;
    for port in 0..32 {
        if ports & (1 << port) != 0 && ata_link(io, port_base(port))? {
            return Ok(Some(port));
        }
    }
    Ok(None)
}

fn port_base(port: u8) -> u64 {
    0x100 + u64::from(port) * 0x80
}

fn ata_link(io: &impl RegisterBlock, base: u64) -> Result<bool, QueueError> {
    Ok(reg(io, base + 0x28)? & 0xF0F == 0x103 && reg(io, base + 0x24)? == 0x101)
}

pub struct ReadQueue<M> {
    memory: M,
    base: u64,
    configured: bool,
    started: bool,
    poisoned: bool,
    geometry: Option<Identify>,
}

impl<M: DmaMemory> ReadQueue<M> {
    /// Uses the first 8 KiB, below 4 GiB for both 32/64-bit HBAs. The
    /// grant is returned on initialization failure, without enabling DMA.
    pub fn new(mut memory: M, port: u8) -> Result<Self, (M, QueueError)> {
        let valid = (|| {
            if port >= 32 || memory.len() < DMA_BYTES {
                return None;
            }
            let address = memory.device_address(0)?;
            let end = address.checked_add(DMA_BYTES - 1)?;
            if address % 1024 != 0
                || end > u64::from(u32::MAX)
                || memory.device_address(DMA_BYTES - 1)? != end
            {
                return None;
            }
            for offset in 0..DMA_BYTES {
                if memory.device_address(offset)? != address.checked_add(offset)? {
                    return None;
                }
            }
            for offset in (0..DMA_BYTES).step_by(8) {
                memory.write64(offset, 0)?;
            }
            Some(())
        })();
        if valid.is_none() {
            return Err((memory, QueueError::Memory));
        }
        Ok(Self {
            memory,
            base: port_base(port),
            configured: false,
            started: false,
            poisoned: false,
            geometry: None,
        })
    }

    /// Caller has stopped every port and still has bus mastering off.
    pub fn configure(&mut self, io: &impl RegisterBlock) -> Result<(), QueueError> {
        if self.configured || self.poisoned {
            return Err(QueueError::State);
        }
        let port = (self.base - 0x100) / 0x80;
        if reg(io, PI)? & (1 << port) == 0 || !ata_link(io, self.base)? {
            return Err(QueueError::NoDisk);
        }
        if reg(io, GHC)? & (AE | IE) != AE
            || reg(io, self.base + 0x18)? & (ST | FRE | FR | CR) != 0
            || reg(io, self.base + 0x38)? != 0
            || reg(io, self.base + 0x34)? != 0
        {
            return Err(QueueError::Busy);
        }
        let ports = reg(io, PI)?;
        for port in 0..32 {
            if ports & (1 << port) != 0
                && reg(io, 0x100 + port * 0x80 + 0x18)? & (ST | FRE | CR | FR) != 0
            {
                return Err(QueueError::Busy);
            }
        }
        let address = self.memory.device_address(0).ok_or(QueueError::Memory)?;
        set(io, self.base, address as u32)?;
        set(io, self.base + 4, 0)?;
        set(io, self.base + 8, (address + 0x400) as u32)?;
        set(io, self.base + 12, 0)?;
        set(io, self.base + 0x14, 0)?;
        self.configured = true;
        Ok(())
    }

    /// Caller enables bus mastering only after successful configuration.
    pub fn identify(
        &mut self,
        io: &impl RegisterBlock,
        polls: u32,
    ) -> Result<Identify, QueueError> {
        if self.geometry.is_some() {
            return Err(QueueError::State);
        }
        let mut fis = [0; 20];
        fis[..3].copy_from_slice(&[0x27, 0x80, 0xEC]);
        self.execute(io, &fis, 512, polls)?;
        let mut bytes = [0; 512];
        if let Err(error) = self.copy_data(&mut bytes) {
            self.poisoned = true;
            return Err(error);
        }
        let geometry = match Identify::parse(&bytes) {
            Ok(geometry) => geometry,
            Err(error) => {
                self.poisoned = true;
                return Err(QueueError::Geometry(error));
            }
        };
        self.geometry = Some(geometry);
        Ok(geometry)
    }

    pub fn geometry(&self) -> Option<Identify> {
        self.geometry
    }

    /// Exactly one logical sector. Bounds fail before any device command;
    /// all failures leave the caller's output unchanged. After a submitted
    /// request fails, the queue refuses further I/O until teardown.
    pub fn read_sector(
        &mut self,
        io: &impl RegisterBlock,
        first: u64,
        out: &mut [u8],
        polls: u32,
    ) -> Result<(), QueueError> {
        if self.poisoned {
            return Err(QueueError::Poisoned);
        }
        let geometry = self.geometry.ok_or(QueueError::State)?;
        if out.len() != geometry.sector_bytes() as usize {
            return Err(QueueError::Bounds);
        }
        let fis = geometry
            .read_dma_ext(first, 1)
            .map_err(|_| QueueError::Bounds)?;
        self.execute(io, &fis, out.len(), polls)?;
        match out.len() {
            512 => self.publish::<512>(out),
            1024 => self.publish::<1024>(out),
            2048 => self.publish::<2048>(out),
            4096 => self.publish::<4096>(out),
            _ => Err(QueueError::Bounds),
        }
    }

    // Keep 512-byte I/O on a 512-byte scratch frame, including debug
    // kernels. Larger native sectors must not inflate every call's stack.
    #[inline(never)]
    fn publish<const N: usize>(&mut self, out: &mut [u8]) -> Result<(), QueueError> {
        let mut scratch = [0; N];
        if let Err(error) = self.copy_data(&mut scratch) {
            self.poisoned = true;
            return Err(error);
        }
        out.copy_from_slice(&scratch);
        Ok(())
    }

    fn copy_data(&self, out: &mut [u8]) -> Result<(), QueueError> {
        for (index, byte) in out.iter_mut().enumerate() {
            *byte = self
                .memory
                .read8(DATA + index as u64)
                .ok_or(QueueError::Memory)?;
        }
        Ok(())
    }

    fn execute(
        &mut self,
        io: &impl RegisterBlock,
        fis: &[u8; 20],
        bytes: usize,
        polls: u32,
    ) -> Result<(), QueueError> {
        if self.poisoned {
            return Err(QueueError::Poisoned);
        }
        if !self.configured {
            return Err(QueueError::State);
        }
        let result = self.execute_inner(io, fis, bytes, polls);
        if result.is_err() {
            self.poisoned = true;
        }
        result
    }

    fn execute_inner(
        &mut self,
        io: &impl RegisterBlock,
        fis: &[u8; 20],
        bytes: usize,
        polls: u32,
    ) -> Result<(), QueueError> {
        if reg(io, self.base + 0x38)? != 0 || reg(io, self.base + 0x34)? != 0 {
            return Err(QueueError::Busy);
        }
        for offset in (0..32).step_by(8).chain((TABLE..TABLE + 0x100).step_by(8)) {
            self.memory.write64(offset, 0).ok_or(QueueError::Memory)?;
        }
        for offset in (DATA..DATA + bytes as u64).step_by(8) {
            self.memory.write64(offset, 0).ok_or(QueueError::Memory)?;
        }
        let table = self
            .memory
            .device_address(TABLE)
            .ok_or(QueueError::Memory)?;
        let data = self.memory.device_address(DATA).ok_or(QueueError::Memory)?;
        self.memory
            .write32(0, 5 | (1 << 16))
            .ok_or(QueueError::Memory)?;
        self.memory
            .write32(8, table as u32)
            .ok_or(QueueError::Memory)?;
        self.memory
            .write32(TABLE + 0x80, data as u32)
            .ok_or(QueueError::Memory)?;
        self.memory
            .write32(TABLE + 0x8C, bytes as u32 - 1)
            .ok_or(QueueError::Memory)?;
        for (index, byte) in fis.iter().enumerate() {
            self.memory
                .write8(TABLE + index as u64, *byte)
                .ok_or(QueueError::Memory)?;
        }
        if !self.started {
            set(io, self.base + 0x18, reg(io, self.base + 0x18)? | FRE)?;
            set(io, self.base + 0x18, reg(io, self.base + 0x18)? | ST)?;
            self.started = true;
        }
        wait_clear(io, self.base + 0x20, 0x88, polls)?;
        set(io, self.base + 0x30, u32::MAX)?;
        set(io, self.base + 0x10, u32::MAX)?;
        fence(Ordering::SeqCst);
        set(io, self.base + 0x38, 1)?;
        let mut complete = false;
        for _ in 0..polls {
            if reg(io, self.base + 0x10)? & TFES != 0 {
                return Err(QueueError::Device);
            }
            if reg(io, self.base + 0x38)? & 1 == 0 {
                complete = true;
                break;
            }
            core::hint::spin_loop();
        }
        if !complete {
            return Err(QueueError::Timeout);
        }
        fence(Ordering::SeqCst);
        if reg(io, self.base + 0x10)? & TFES != 0 || reg(io, self.base + 0x20)? & 0x21 != 0 {
            return Err(QueueError::Device);
        }
        if self.memory.read32(4) != Some(bytes as u32) {
            return Err(QueueError::Transfer);
        }
        Ok(())
    }

    /// Does not stop DMA. Confirm stop_all and bus mastering off before
    /// freeing/reusing the grant. On an unconfirmed stop, retain/leak it.
    pub fn into_dma(self) -> M {
        self.memory
    }
}

#[cfg(test)]
mod tests;
