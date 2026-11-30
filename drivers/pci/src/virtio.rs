//! Modern virtio-blk discovery, feature negotiation and read-only split queue.

mod queue;
pub use queue::{
    BLOCK_QUEUE_SIZE, BLOCK_SECTOR_BYTES, OwnedVirtioBlockQueue, VirtioBlockQueue, VirtioQueueError,
};

use crate::{CapabilityError, ConfigSpace, Header, Layout};

const VIRTIO_VENDOR: u16 = 0x1af4;
const VIRTIO_BLOCK_TRANSITIONAL: u16 = 0x1001;
const VIRTIO_BLOCK_MODERN: u16 = 0x1042;
const VENDOR_CAPABILITY: u8 = 0x09;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VirtioRegion {
    pub bar: u8,
    pub offset: u32,
    pub length: u32,
}

/// Contiguous byte length and start alignment of one split queue area.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VirtioQueueArea {
    pub length: u32,
    pub alignment: u32,
}

/// Memory requirements for the three independently addressed split queue areas.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VirtioSplitQueueLayout {
    pub descriptors: VirtioQueueArea,
    pub available: VirtioQueueArea,
    pub used: VirtioQueueArea,
}

impl VirtioSplitQueueLayout {
    /// Apply Virtio 1.2 section 2.7 to the selected queue size. A valid size
    /// is a nonzero power of two, at most 32768 in the 16-bit field.
    /// The ring lengths include space for the event index fields.
    pub fn new(queue_size: u16) -> Option<Self> {
        if !queue_size.is_power_of_two() {
            return None;
        }
        let entries = u32::from(queue_size);
        Some(Self {
            descriptors: VirtioQueueArea {
                length: 16 * entries,
                alignment: 16,
            },
            available: VirtioQueueArea {
                length: 6 + 2 * entries,
                alignment: 2,
            },
            used: VirtioQueueArea {
                length: 6 + 8 * entries,
                alignment: 4,
            },
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VirtioBlockLayout {
    pub common: VirtioRegion,
    pub notify: VirtioRegion,
    pub notify_multiplier: u32,
    pub isr: VirtioRegion,
    pub device: VirtioRegion,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VirtioLayoutError {
    List(CapabilityError),
    InvalidCapability(u8),
    DuplicateKind(u8),
    MissingKind(u8),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VirtioBoundsError {
    MissingBar(u8),
    RegionTooShort(u8),
    MisalignedRegion(u8),
    RegionOutsideBar(u8),
    InvalidNotificationMultiplier,
    InvalidNotificationOffset,
}

/// Read-only state of the common virtio configuration (Virtio 1.2, 4.1.4.3).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VirtioBlockCommon {
    pub status: u8,
    pub num_queues: u16,
    pub msix_config: u16,
}

/// Failure to reset a modern device or negotiate a read-only transport.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum VirtioTransportError {
    InvalidCommonRegion,
    Registers,
    ResetTimeout,
    VersionOneMissing,
    FeaturesRejected,
}

impl VirtioBlockLayout {
    /// Capacity in 512-byte sectors, sampled with the configuration
    /// generation counter so the two 32-bit halves belong together.
    pub fn read_capacity(
        &self,
        common_bar: &impl kitty_hal::RegisterBlock,
        device_bar: &impl kitty_hal::RegisterBlock,
        polls: u32,
    ) -> Option<u64> {
        if self.common.length < COMMON_MIN
            || !self.common.offset.is_multiple_of(CONFIG_ALIGNMENT)
            || self.device.length < DEVICE_MIN
            || !self.device.offset.is_multiple_of(CONFIG_ALIGNMENT)
        {
            return None;
        }
        let generation = u64::from(self.common.offset) + 21;
        let base = u64::from(self.device.offset);
        for _ in 0..polls {
            let before = common_bar.read8(generation)?;
            let low = device_bar.read32(base)?;
            let high = device_bar.read32(base + 4)?;
            if common_bar.read8(generation)? == before {
                return Some(u64::from(low) | (u64::from(high) << 32));
            }
        }
        None
    }

    /// Resets the device and negotiates VERSION_1 plus RO when offered.
    /// Bus mastering must remain disabled. On success, FEATURES_OK is
    /// confirmed but DRIVER_OK is left clear until the DMA queue is ready.
    /// Returns the accepted feature bitmap. On error, marks FAILED when
    /// the status register remains accessible.
    pub fn negotiate_read_only(
        &self,
        common_bar: &impl kitty_hal::RegisterBlock,
        reset_polls: u32,
    ) -> Result<u64, VirtioTransportError> {
        use VirtioTransportError::*;

        if self.common.length < COMMON_MIN || !self.common.offset.is_multiple_of(CONFIG_ALIGNMENT) {
            return Err(InvalidCommonRegion);
        }
        let base = u64::from(self.common.offset);
        let status = base + 20;
        let result = (|| {
            common_bar.write8(status, 0).ok_or(Registers)?;
            let mut reset = false;
            for _ in 0..reset_polls {
                if common_bar.read8(status).ok_or(Registers)? == 0 {
                    reset = true;
                    break;
                }
                core::hint::spin_loop();
            }
            if !reset {
                return Err(ResetTimeout);
            }
            common_bar.write8(status, 1).ok_or(Registers)?; // ACKNOWLEDGE
            common_bar.write8(status, 3).ok_or(Registers)?; // DRIVER

            common_bar.write32(base, 0).ok_or(Registers)?;
            let low = u64::from(common_bar.read32(base + 4).ok_or(Registers)?);
            common_bar.write32(base, 1).ok_or(Registers)?;
            let high = u64::from(common_bar.read32(base + 4).ok_or(Registers)?);
            let offered = low | (high << 32);
            const VERSION_ONE: u64 = 1 << 32;
            const READ_ONLY: u64 = 1 << 5;
            if offered & VERSION_ONE == 0 {
                return Err(VersionOneMissing);
            }
            // No packed rings, event index, indirect descriptors or
            // notification data: the first transport uses one split queue.
            let accepted = VERSION_ONE | (offered & READ_ONLY);
            common_bar.write32(base + 8, 0).ok_or(Registers)?;
            common_bar
                .write32(base + 12, accepted as u32)
                .ok_or(Registers)?;
            common_bar.write32(base + 8, 1).ok_or(Registers)?;
            common_bar
                .write32(base + 12, (accepted >> 32) as u32)
                .ok_or(Registers)?;
            common_bar.write8(status, 11).ok_or(Registers)?; // FEATURES_OK
            if common_bar.read8(status).ok_or(Registers)? != 11 {
                return Err(FeaturesRejected);
            }
            Ok(accepted)
        })();
        if result.is_err() {
            let previous = common_bar.read8(status).unwrap_or(0);
            let _ = common_bar.write8(status, previous | 128); // FAILED
        }
        result
    }

    /// Reads byte and word registers from the BAR containing `common`.
    /// The caller validates the layout against the function's BAR grants
    /// before passing the corresponding register capability here.
    pub fn common_config(
        &self,
        common_bar: &impl kitty_hal::RegisterBlock,
    ) -> Option<VirtioBlockCommon> {
        if self.common.length < COMMON_MIN || !self.common.offset.is_multiple_of(CONFIG_ALIGNMENT) {
            return None;
        }
        let base = u64::from(self.common.offset);
        Some(VirtioBlockCommon {
            status: common_bar.read8(base + 20)?,
            num_queues: common_bar.read16(base + 18)?,
            msix_config: common_bar.read16(base + 16)?,
        })
    }

    /// Check every region against lengths supplied by the memory BAR grants
    /// for this function. Use `None` for unavailable or non-memory slots,
    /// including the upper half of a 64-bit BAR.
    pub fn validate_bar_lengths(
        &self,
        lengths: &[Option<u64>; 6],
    ) -> Result<(), VirtioBoundsError> {
        for (region, minimum, alignment) in [
            (self.common, COMMON_MIN, CONFIG_ALIGNMENT),
            (self.notify, NOTIFY_MIN, NOTIFY_MIN),
            (self.isr, ISR_MIN, 1),
            (self.device, DEVICE_MIN, CONFIG_ALIGNMENT),
        ] {
            let bar_length = lengths
                .get(usize::from(region.bar))
                .copied()
                .flatten()
                .ok_or(VirtioBoundsError::MissingBar(region.bar))?;
            if region.length < minimum {
                return Err(VirtioBoundsError::RegionTooShort(region.bar));
            }
            if !region.offset.is_multiple_of(alignment) {
                return Err(VirtioBoundsError::MisalignedRegion(region.bar));
            }
            if u64::from(region.offset) + u64::from(region.length) > bar_length {
                return Err(VirtioBoundsError::RegionOutsideBar(region.bar));
            }
        }
        if !valid_notification_multiplier(self.notify_multiplier) {
            return Err(VirtioBoundsError::InvalidNotificationMultiplier);
        }
        Ok(())
    }

    /// BAR-relative offset of the 16-bit notification register for a queue
    /// when VIRTIO_F_NOTIFICATION_DATA has not been negotiated. Validate
    /// the layout against BAR grants before using the resulting offset.
    pub fn queue_notify_bar_offset(&self, queue_notify_off: u16) -> Result<u64, VirtioBoundsError> {
        if !valid_notification_multiplier(self.notify_multiplier) {
            return Err(VirtioBoundsError::InvalidNotificationMultiplier);
        }
        let offset = u64::from(queue_notify_off) * u64::from(self.notify_multiplier);
        let bar_offset = u64::from(self.notify.offset) + offset;
        if offset + u64::from(NOTIFY_MIN) > u64::from(self.notify.length)
            || !bar_offset.is_multiple_of(u64::from(NOTIFY_MIN))
        {
            return Err(VirtioBoundsError::InvalidNotificationOffset);
        }
        Ok(bar_offset)
    }
}

const COMMON_MIN: u32 = 56;
const NOTIFY_MIN: u32 = 2;
const ISR_MIN: u32 = 1;
const DEVICE_MIN: u32 = 8;
const CONFIG_ALIGNMENT: u32 = 4;

fn valid_notification_multiplier(multiplier: u32) -> bool {
    multiplier == 0 || (multiplier >= NOTIFY_MIN && multiplier.is_power_of_two())
}

impl Header {
    pub fn is_virtio_block(&self) -> bool {
        self.vendor_id == VIRTIO_VENDOR
            && matches!(
                self.device_id,
                VIRTIO_BLOCK_TRANSITIONAL | VIRTIO_BLOCK_MODERN
            )
            && matches!(self.layout, Layout::Endpoint(_))
    }
}

impl ConfigSpace<'_> {
    /// Find the four modern capabilities on a virtio-blk endpoint.
    /// The returned ranges are descriptors. Before touching any register,
    /// a caller must validate them against its own BAR resource grant.
    pub fn virtio_block_layout(&self) -> Result<Option<VirtioBlockLayout>, VirtioLayoutError> {
        if !self.header().is_virtio_block() {
            return Ok(None);
        }

        let mut regions = [None; 4];
        let mut notify_multiplier = 0;
        for entry in self.capabilities() {
            let entry = entry.map_err(VirtioLayoutError::List)?;
            if entry.id != VENDOR_CAPABILITY {
                continue;
            }
            let invalid = VirtioLayoutError::InvalidCapability(entry.offset);
            let tail = self.bytes.get(usize::from(entry.offset)..).ok_or(invalid)?;
            let &[_, _, length, kind] = tail.first_chunk::<4>().ok_or(invalid)?;
            let (header_len, minimum_region, alignment) = match kind {
                1 => (16, COMMON_MIN, CONFIG_ALIGNMENT),
                2 => (20, NOTIFY_MIN, NOTIFY_MIN),
                3 => (16, ISR_MIN, 1),
                4 => (16, DEVICE_MIN, CONFIG_ALIGNMENT),
                _ => continue,
            };
            let cap = tail.get(..usize::from(length)).ok_or(invalid)?;
            if cap.len() < header_len || cap[4] >= 6 {
                return Err(invalid);
            }
            let word = |start| {
                cap.get(start..)
                    .and_then(<[u8]>::first_chunk)
                    .copied()
                    .map(u32::from_le_bytes)
                    .ok_or(invalid)
            };
            let region = VirtioRegion {
                bar: cap[4],
                offset: word(8)?,
                length: word(12)?,
            };
            if region.length < minimum_region || !region.offset.is_multiple_of(alignment) {
                return Err(invalid);
            }
            if regions[usize::from(kind - 1)].replace(region).is_some() {
                return Err(VirtioLayoutError::DuplicateKind(kind));
            }
            if kind == 2 {
                notify_multiplier = word(16)?;
                if !valid_notification_multiplier(notify_multiplier) {
                    return Err(invalid);
                }
            }
        }
        let [common, notify, isr, device] = regions;
        Ok(Some(VirtioBlockLayout {
            common: common.ok_or(VirtioLayoutError::MissingKind(1))?,
            notify: notify.ok_or(VirtioLayoutError::MissingKind(2))?,
            notify_multiplier,
            isr: isr.ok_or(VirtioLayoutError::MissingKind(3))?,
            device: device.ok_or(VirtioLayoutError::MissingKind(4))?,
        }))
    }
}
