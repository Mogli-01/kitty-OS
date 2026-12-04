//! NVMe controller layout, queues and explicit read/write NVM namespaces.

#![no_std]
#![forbid(unsafe_code)]

mod read;
mod transport;
pub use read::{IO_DMA_BYTES, ReadQueue, WriteQueue};
mod controller;
pub use controller::{ControllerCapabilities, ControllerError, QueueDoorbells};
mod admin;
pub use admin::{ADMIN_DMA_BYTES, ADMIN_QUEUE_ENTRIES, AdminError, AdminQueue, disable};

const IDENTIFY_BYTES: usize = 4096;
const FORMAT_TABLE: usize = 128;
const FORMAT_BYTES: usize = 4;
const MAX_FORMATS: usize = 64;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum NamespaceError {
    Length,
    Capacity,
    Format,
    Metadata,
    Protection,
    SectorSize,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Namespace {
    sectors: u64,
    sector_bytes: u32,
}

impl Namespace {
    /// Decode the 4 KiB NVM Identify Namespace response. Accepts a current
    /// LBA format with 512 to 4096 data bytes and no metadata or protection
    /// information. Reads may address the full namespace size, including
    /// logical blocks that have not been allocated on a thin namespace.
    pub fn from_identify(bytes: &[u8]) -> Result<Self, NamespaceError> {
        let bytes: &[u8; IDENTIFY_BYTES] = bytes.try_into().map_err(|_| NamespaceError::Length)?;
        let sectors = read_le64(&bytes[..8])?;
        let capacity = read_le64(&bytes[8..16])?;
        let utilization = read_le64(&bytes[16..24])?;
        if capacity == 0 || capacity > sectors || utilization > capacity {
            return Err(NamespaceError::Capacity);
        }

        // NLBAF is zero-based. NULBAF counts additional formats as-is.
        // On revisions where NULBAF is reserved it reads as zero.
        let formats = usize::from(bytes[25]) + 1 + usize::from(bytes[82]);
        let active = bytes[26];
        if formats > MAX_FORMATS || active & 0x80 != 0 {
            return Err(NamespaceError::Format);
        }
        let mut selected = usize::from(active & 0x0f);
        if formats > 16 {
            selected |= usize::from(active & 0x60) >> 1;
        }
        if selected >= formats {
            return Err(NamespaceError::Format);
        }
        let format = FORMAT_TABLE + selected * FORMAT_BYTES;
        let metadata = u16::from_le_bytes([bytes[format], bytes[format + 1]]);
        if metadata != 0 {
            return Err(NamespaceError::Metadata);
        }
        if bytes[29] & 7 != 0 {
            return Err(NamespaceError::Protection);
        }
        let exponent = bytes[format + 2];
        if !(9..=12).contains(&exponent) {
            return Err(NamespaceError::SectorSize);
        }
        let sector_bytes = 1u32 << exponent;
        if sectors.checked_mul(u64::from(sector_bytes)).is_none() {
            return Err(NamespaceError::Capacity);
        }
        Ok(Self {
            sectors,
            sector_bytes,
        })
    }

    pub fn sector_count(self) -> u64 {
        self.sectors
    }

    pub fn sector_bytes(self) -> u32 {
        self.sector_bytes
    }
}

fn read_le64(bytes: &[u8]) -> Result<u64, NamespaceError> {
    bytes
        .try_into()
        .map(u64::from_le_bytes)
        .map_err(|_| NamespaceError::Length)
}

#[cfg(test)]
mod tests;
