//! One synchronous 512-byte read at a time through a modern split queue.
//! The queue owns a DMA grant or a mutable loan. Stop/reset the device and
//! disable bus mastering before freeing it, including after any error.

use core::sync::atomic::{Ordering, fence};
use kitty_hal::{DmaMemory, RegisterBlock};

use super::{COMMON_MIN, CONFIG_ALIGNMENT, VirtioBlockLayout, VirtioSplitQueueLayout};

pub const BLOCK_QUEUE_SIZE: u16 = 8;
pub const BLOCK_SECTOR_BYTES: usize = 512;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VirtioQueueError {
    Memory,
    Registers,
    Capacity,
    NotConfigured,
    AlreadyConfigured,
    Failed,
    OutOfRange,
    Timeout,
    InvalidCompletion,
    Device(u8),
}

/// An owned grant allows the queue to live inside a persistent controller
/// without self-references. An error after submission poisons the queue.
pub struct OwnedVirtioBlockQueue<M: DmaMemory> {
    memory: M,
    capacity: u64,
    available: u64,
    used: u64,
    header: u64,
    data: u64,
    status: u64,
    next: u16,
    configured: bool,
    failed: bool,
}

/// Compatible borrowed view of the queue for temporary controller use.
pub type VirtioBlockQueue<'a, M> = OwnedVirtioBlockQueue<&'a mut M>;

impl<'a, M: DmaMemory> VirtioBlockQueue<'a, M> {
    pub fn new(memory: &'a mut M, capacity: u64) -> Result<Self, VirtioQueueError> {
        Self::from_dma(memory, capacity).map_err(|(_, error)| error)
    }
}

impl<M: DmaMemory> OwnedVirtioBlockQueue<M> {
    /// Own a grant for the lifetime of the queue. On initialization failure,
    /// return the grant to the caller, including after a partial write.
    /// The device must be stopped before initializing or reusing the grant.
    pub fn from_dma(mut memory: M, capacity: u64) -> Result<Self, (M, VirtioQueueError)> {
        let prepared = (|| {
            use VirtioQueueError::*;

            if capacity == 0 {
                return Err(Capacity);
            }
            let layout = VirtioSplitQueueLayout::new(BLOCK_QUEUE_SIZE).ok_or(Memory)?;
            let available = u64::from(layout.descriptors.length);
            let used = (available + u64::from(layout.available.length) + 3) & !3;
            let header = (used + u64::from(layout.used.length) + 15) & !15;
            let data = header + 16;
            let status = data + BLOCK_SECTOR_BYTES as u64;
            let base = memory.device_address(0).ok_or(Memory)?;
            let end = base.checked_add(status).ok_or(Memory)?;
            if memory.len() <= status
                || !base.is_multiple_of(16)
                || memory.device_address(status) != Some(end)
            {
                return Err(Memory);
            }
            for offset in 0..=status {
                memory.write8(offset, 0).ok_or(Memory)?;
            }
            // Three descriptors: request header, device-written data and status.
            for (slot, address, len, flags, next) in [
                (0, base + header, 16u32, 1u16, 1u16),
                (16, base + data, BLOCK_SECTOR_BYTES as u32, 3, 2),
                (32, base + status, 1, 2, 0),
            ] {
                memory.write64(slot, address.to_le()).ok_or(Memory)?;
                memory.write32(slot + 8, len.to_le()).ok_or(Memory)?;
                memory.write16(slot + 12, flags.to_le()).ok_or(Memory)?;
                memory.write16(slot + 14, next.to_le()).ok_or(Memory)?;
            }
            // Polling transport: suppress interrupts in the available ring.
            memory.write16(available, 1u16.to_le()).ok_or(Memory)?;
            Ok((available, used, header, data, status))
        })();
        let (available, used, header, data, status) = match prepared {
            Ok(offsets) => offsets,
            Err(error) => return Err((memory, error)),
        };
        Ok(Self {
            memory,
            capacity,
            available,
            used,
            header,
            data,
            status,
            next: 0,
            configured: false,
            failed: false,
        })
    }

    /// Recover the grant for device teardown. This does not stop DMA: the
    /// caller must confirm device reset and bus-master shutdown before
    /// freeing or reusing it, even after a failed read.
    pub fn into_dma(self) -> M {
        self.memory
    }

    /// Install queue 0 while bus mastering and DRIVER_OK are still off.
    /// Returns queue_notify_off for the layout's checked notification helper.
    pub fn configure(
        &mut self,
        common: &impl RegisterBlock,
        layout: &VirtioBlockLayout,
    ) -> Result<u16, VirtioQueueError> {
        use VirtioQueueError::*;

        if self.failed {
            return Err(Failed);
        }
        if self.configured {
            return Err(AlreadyConfigured);
        }
        if layout.common.length < COMMON_MIN
            || !layout.common.offset.is_multiple_of(CONFIG_ALIGNMENT)
        {
            return Err(Registers);
        }
        let base = u64::from(layout.common.offset);
        let result = (|| {
            if common.read8(base + 20) != Some(11) {
                return Err(Registers);
            }
            common.write16(base + 22, 0).ok_or(Registers)?;
            let maximum = common.read16(base + 24).ok_or(Registers)?;
            if maximum < BLOCK_QUEUE_SIZE || common.read16(base + 28) != Some(0) {
                return Err(Registers);
            }
            common
                .write16(base + 24, BLOCK_QUEUE_SIZE)
                .ok_or(Registers)?;
            if common.read16(base + 24) != Some(BLOCK_QUEUE_SIZE) {
                return Err(Registers);
            }
            common.write16(base + 26, u16::MAX).ok_or(Registers)?;
            for (register, offset) in [(32, 0), (40, self.available), (48, self.used)] {
                let address = self.memory.device_address(offset).ok_or(Memory)?;
                common
                    .write32(base + register, address as u32)
                    .ok_or(Registers)?;
                common
                    .write32(base + register + 4, (address >> 32) as u32)
                    .ok_or(Registers)?;
            }
            let notify = common.read16(base + 30).ok_or(Registers)?;
            fence(Ordering::Release);
            common.write16(base + 28, 1).ok_or(Registers)?;
            if common.read16(base + 28) != Some(1) {
                return Err(Registers);
            }
            Ok(notify)
        })();
        self.configured = result.is_ok();
        self.failed = result.is_err();
        result
    }

    /// Read a sector after the caller enabled bus mastering and DRIVER_OK.
    /// No caller output is modified on failure. Timeout and malformed
    /// completions require device teardown before the buffer can be reused.
    pub fn read_sector(
        &mut self,
        sector: u64,
        out: &mut [u8; BLOCK_SECTOR_BYTES],
        notify: &impl RegisterBlock,
        notify_offset: u64,
        polls: u32,
    ) -> Result<(), VirtioQueueError> {
        use VirtioQueueError::*;

        if self.failed {
            return Err(Failed);
        }
        if !self.configured {
            return Err(NotConfigured);
        }
        if sector >= self.capacity {
            return Err(OutOfRange);
        }
        if polls == 0 {
            return Err(Timeout);
        }
        let result = self.read_pending(sector, out, notify, notify_offset, polls);
        self.failed = result.is_err();
        result
    }

    fn read_pending(
        &mut self,
        sector: u64,
        out: &mut [u8; BLOCK_SECTOR_BYTES],
        notify: &impl RegisterBlock,
        notify_offset: u64,
        polls: u32,
    ) -> Result<(), VirtioQueueError> {
        use VirtioQueueError::*;

        self.memory
            .write64(self.header + 8, sector.to_le())
            .ok_or(Memory)?;
        self.memory.write8(self.status, u8::MAX).ok_or(Memory)?;
        let slot = u64::from(self.next % BLOCK_QUEUE_SIZE);
        self.memory
            .write16(self.available + 4 + 2 * slot, 0)
            .ok_or(Memory)?;
        let next = self.next.wrapping_add(1);
        fence(Ordering::Release);
        self.memory
            .write16(self.available + 2, next.to_le())
            .ok_or(Memory)?;
        fence(Ordering::Release);
        notify.write16(notify_offset, 0).ok_or(Registers)?;
        for _ in 0..polls {
            let used = u16::from_le(self.memory.read16(self.used + 2).ok_or(Memory)?);
            if used == self.next {
                core::hint::spin_loop();
                continue;
            }
            fence(Ordering::Acquire);
            let entry = self.used + 4 + 8 * slot;
            if used != next || self.memory.read32(entry) != Some(0) {
                return Err(InvalidCompletion);
            }
            let status = self.memory.read8(self.status).ok_or(Memory)?;
            if status != 0 {
                return Err(Device(status));
            }
            if u32::from_le(self.memory.read32(entry + 4).ok_or(Memory)?)
                != BLOCK_SECTOR_BYTES as u32 + 1
            {
                return Err(InvalidCompletion);
            }
            let mut data = [0; BLOCK_SECTOR_BYTES];
            for (i, byte) in data.iter_mut().enumerate() {
                *byte = self.memory.read8(self.data + i as u64).ok_or(Memory)?;
            }
            out.copy_from_slice(&data);
            self.next = next;
            return Ok(());
        }
        Err(Timeout)
    }
}

#[cfg(test)]
mod tests;
