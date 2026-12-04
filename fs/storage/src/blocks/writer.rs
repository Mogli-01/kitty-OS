//! Exclusive byte writes over complete native sectors.
use super::{ReadSectors, SectorReader};
use crate::{ReadAt, ReadError};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum WriteError {
    /// Unsupported, empty or overflowing device geometry; no I/O took place.
    Geometry,
    /// The request was rejected before I/O.
    Bounds,
    /// The backend failed; contents or write durability may be uncertain.
    Io,
    /// A previous write/flush failure has invalidated this view.
    Poisoned,
}

/// Complete-sector writes to an exclusively owned device. Geometry must remain
/// fixed. Implementors must reject invalid ranges before I/O, and must not retry
/// writes with unknown results. Errors may leave some or all sectors changed.
/// Reading through shared references must not change the device contents.
/// The caller must exclude writes through any other aliases/controllers,
/// including throughout a partial-sector read/modify/write sequence.
pub trait WriteSectors: ReadSectors {
    fn write_sectors(&mut self, first: u64, input: &[u8]) -> Result<(), WriteError>;

    /// Confirm prior writes according to the device's persistence contract.
    /// A successful write alone may only acknowledge volatile cache.
    fn flush(&mut self) -> Result<(), WriteError>;
}

/// Byte writes to a fixed-size source. No growth, rollback or multi-byte
/// atomicity is promised. Parsers may borrow the source only while unchanged.
pub trait WriteAt: ReadAt {
    fn write_all_at(&mut self, offset: u64, input: &[u8]) -> Result<(), WriteError>;
    fn flush(&mut self) -> Result<(), WriteError>;
}

/// An exclusively owned device. Partial-sector writes read and preserve the
/// surrounding bytes. Any device failure during write/flush poisons this view;
/// later reads, writes and flushes fail without touching the device.
pub struct SectorWriter<D> {
    reader: SectorReader<D>,
    poisoned: bool,
}

impl<D: WriteSectors> SectorWriter<D> {
    pub fn new(device: D) -> Result<Self, WriteError> {
        Ok(Self {
            reader: SectorReader::new(device).map_err(|_| WriteError::Geometry)?,
            poisoned: false,
        })
    }

    pub const fn sector_bytes(&self) -> u32 {
        self.reader.sector_bytes()
    }

    /// Does not flush or repair a poisoned device. Reclaim it only for teardown
    /// after a failure; the caller must quiesce hardware before freeing DMA.
    pub fn into_inner(self) -> D {
        self.reader.device
    }

    fn write(&mut self, offset: u64, mut input: &[u8]) -> Result<(), WriteError> {
        let bytes = self.reader.sector_bytes as usize;
        let mut sector = offset / bytes as u64;
        let prefix = (offset % bytes as u64) as usize;
        let mut scratch = [0; super::MAX_SECTOR_BYTES];
        if prefix != 0 {
            self.reader
                .device
                .read_sectors(sector, &mut scratch[..bytes])
                .map_err(|_| WriteError::Io)?;
            let copied = input.len().min(bytes - prefix);
            let (head, rest) = input.split_at(copied);
            scratch[prefix..prefix + copied].copy_from_slice(head);
            self.reader
                .device
                .write_sectors(sector, &scratch[..bytes])?;
            input = rest;
            sector += 1;
        }
        let whole = input.len() / bytes * bytes;
        if whole != 0 {
            let (head, rest) = input.split_at(whole);
            self.reader.device.write_sectors(sector, head)?;
            input = rest;
            sector += (whole / bytes) as u64;
        }
        if !input.is_empty() {
            self.reader
                .device
                .read_sectors(sector, &mut scratch[..bytes])
                .map_err(|_| WriteError::Io)?;
            scratch[..input.len()].copy_from_slice(input);
            self.reader
                .device
                .write_sectors(sector, &scratch[..bytes])?;
        }
        Ok(())
    }
}

impl<D: WriteSectors> ReadAt for SectorWriter<D> {
    fn byte_len(&self) -> u64 {
        self.reader.byte_len()
    }

    fn read_exact_at(&self, offset: u64, out: &mut [u8]) -> Result<(), ReadError> {
        if self.poisoned {
            return Err(ReadError);
        }
        self.reader.read_exact_at(offset, out)
    }
}

impl<D: WriteSectors> WriteAt for SectorWriter<D> {
    fn write_all_at(&mut self, offset: u64, input: &[u8]) -> Result<(), WriteError> {
        if self.poisoned {
            return Err(WriteError::Poisoned);
        }
        if offset
            .checked_add(input.len() as u64)
            .is_none_or(|end| end > self.reader.byte_len())
        {
            return Err(WriteError::Bounds);
        }
        if input.is_empty() {
            return Ok(());
        }
        // Preflight is complete. Any failure from here can follow earlier writes
        // in this request, and invalidates the entire view without an auto-flush.
        if self.write(offset, input).is_err() {
            self.poisoned = true;
            return Err(WriteError::Io);
        }
        Ok(())
    }

    fn flush(&mut self) -> Result<(), WriteError> {
        if self.poisoned {
            return Err(WriteError::Poisoned);
        }
        if self.reader.device.flush().is_err() {
            self.poisoned = true;
            return Err(WriteError::Io);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
