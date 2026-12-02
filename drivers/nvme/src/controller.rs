//! Register layout for a PCIe NVMe controller using 4 KiB host pages.

const DOORBELL_BASE: u64 = 0x1000;
const DOORBELL_BYTES: u64 = 4;
const NVM_COMMAND_SET: u64 = 1 << 37;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ControllerError {
    RegisterUnavailable,
    IoQueueCapacity,
    CommandSet,
    PageSize,
    WindowTooSmall,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ControllerCapabilities {
    max_io_queue_entries: u32,
    doorbell_stride: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct QueueDoorbells {
    pub submission_tail: u64,
    pub completion_head: u64,
}

impl ControllerCapabilities {
    /// Decode CAP at BAR0 offset zero for the supported operating mode.
    pub fn from_cap(cap: u64) -> Result<Self, ControllerError> {
        if cap == u64::MAX {
            return Err(ControllerError::RegisterUnavailable);
        }
        let max_io_queue_entries = u32::from(cap as u16) + 1;
        if max_io_queue_entries < 2 {
            return Err(ControllerError::IoQueueCapacity);
        }
        if cap & NVM_COMMAND_SET == 0 {
            return Err(ControllerError::CommandSet);
        }
        if (cap >> 48) & 0xf != 0 {
            return Err(ControllerError::PageSize);
        }
        Ok(Self {
            max_io_queue_entries,
            doorbell_stride: DOORBELL_BYTES << ((cap >> 32) & 0xf),
        })
    }

    /// CAP.MQES limits I/O queues. Admin queue sizes are separate.
    pub const fn max_io_queue_entries(self) -> u32 {
        self.max_io_queue_entries
    }

    /// Extent from BAR0 offset zero through this queue's completion
    /// doorbell. The caller must negotiate the I/O queue IDs separately.
    pub fn required_register_bytes(self, queue_id: u16) -> u64 {
        DOORBELL_BASE + (2 * u64::from(queue_id) + 1) * self.doorbell_stride + DOORBELL_BYTES
    }

    /// Return the doorbell offsets only if both 32-bit properties fit
    /// within the granted window, starting from BAR0 offset zero.
    pub fn doorbells(
        self,
        queue_id: u16,
        window_bytes: u64,
    ) -> Result<QueueDoorbells, ControllerError> {
        let end = self.required_register_bytes(queue_id);
        if end > window_bytes {
            return Err(ControllerError::WindowTooSmall);
        }
        let completion_head = end - DOORBELL_BYTES;
        Ok(QueueDoorbells {
            submission_tail: completion_head - self.doorbell_stride,
            completion_head,
        })
    }
}

#[cfg(test)]
mod tests;
