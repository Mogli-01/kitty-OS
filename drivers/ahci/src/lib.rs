//! Safe AHCI reads over granted MMIO and DMA capabilities.
//! Geometry and read-only commands are validated without allocation.

#![no_std]
#![forbid(unsafe_code)]

mod queue;
pub use queue::{DMA_BYTES, QueueError, ReadQueue, first_ata_port, stop_all};

const LBA_LIMIT: u64 = 1 << 48;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Length,
    Checksum,
    PacketDevice,
    UnsupportedCommands,
    SectorSize,
    Capacity,
    Bounds,
}

/// Geometry validated for READ DMA EXT. ATA packet devices and drives
/// without DMA/LBA48 support are deliberately outside this first stage.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Identify {
    sector_bytes: u32,
    sectors: u64,
}

impl Identify {
    /// Decodes the 512-byte IDENTIFY DEVICE response in ATA byte order.
    /// Requires DMA, LBA and LBA48. Supports 512/1024/2048/4096-byte
    /// logical sectors; a zero legacy word 106 means 512-byte sectors.
    /// If word 255 carries the optional A5 integrity signature, verifies
    /// the checksum of all 512 bytes before trusting any geometry.
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        let bytes: &[u8; 512] = bytes.try_into().map_err(|_| Error::Length)?;
        if bytes[510] == 0xA5 && bytes.iter().fold(0u8, |sum, byte| sum.wrapping_add(*byte)) != 0 {
            return Err(Error::Checksum);
        }
        let word = |index: usize| u16::from_le_bytes([bytes[index * 2], bytes[index * 2 + 1]]);
        if word(0) & 0x8000 != 0 {
            return Err(Error::PacketDevice);
        }
        if word(49) & 0x0300 != 0x0300 || word(83) & 0xC400 != 0x4400 {
            return Err(Error::UnsupportedCommands);
        }
        let sectors = u64::from(word(100))
            | (u64::from(word(101)) << 16)
            | (u64::from(word(102)) << 32)
            | (u64::from(word(103)) << 48);
        if sectors == 0 || sectors > LBA_LIMIT {
            return Err(Error::Capacity);
        }
        let geometry = word(106);
        let sector_bytes = if geometry == 0 {
            512
        } else {
            if geometry & 0xC000 != 0x4000 {
                return Err(Error::SectorSize);
            }
            if geometry & 0x1000 == 0 {
                512
            } else {
                let words = u32::from(word(117)) | (u32::from(word(118)) << 16);
                let bytes = words.checked_mul(2).ok_or(Error::SectorSize)?;
                if bytes <= 512 || bytes > 4096 || !bytes.is_power_of_two() {
                    return Err(Error::SectorSize);
                }
                bytes
            }
        };
        Ok(Self {
            sector_bytes,
            sectors,
        })
    }

    pub fn sector_bytes(self) -> u32 {
        self.sector_bytes
    }

    pub fn sector_count(self) -> u64 {
        self.sectors
    }

    /// Register Host-to-Device FIS, port multiplier 0, command bit set.
    /// Zero counts are refused rather than encoding ATA's special 65536.
    /// Only READ DMA EXT (0x25) is ever emitted; no write command exists.
    pub fn read_dma_ext(self, first: u64, count: u16) -> Result<[u8; 20], Error> {
        if count == 0
            || first
                .checked_add(u64::from(count))
                .is_none_or(|end| end > self.sectors)
        {
            return Err(Error::Bounds);
        }
        let lba = first.to_le_bytes();
        let count = count.to_le_bytes();
        let mut fis = [0; 20];
        fis[0] = 0x27;
        fis[1] = 0x80;
        fis[2] = 0x25;
        fis[4..7].copy_from_slice(&lba[..3]);
        fis[7] = 0x40;
        fis[8..11].copy_from_slice(&lba[3..6]);
        fis[12..14].copy_from_slice(&count);
        Ok(fis)
    }
}

#[cfg(test)]
mod tests;
