use crate::{CAPABILITY_BYTES, Capabilities, overlaps};
use kitty_hal::RegisterBlock;

const MAX_CAPABILITIES: usize = 256;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExtendedError {
    InvalidOffset(u64),
    InvalidCapabilityId(u64),
    CapabilityLimit,
    RegisterUnavailable(u64),
}

pub(super) struct Entry {
    pub offset: u64,
    pub header: u32,
    next: Option<u64>,
}

impl Entry {
    pub fn check_span(
        &self,
        capabilities: &Capabilities,
        window_bytes: u64,
        bytes: u64,
    ) -> Result<(), ExtendedError> {
        check_range(capabilities, window_bytes, self.offset, bytes)?;
        if let Some(next) = self.next
            && self.offset + bytes > next
        {
            return Err(ExtendedError::InvalidOffset(next));
        }
        Ok(())
    }
}

pub(super) fn walk<E: From<ExtendedError>>(
    io: &impl RegisterBlock,
    capabilities: &Capabilities,
    window_bytes: u64,
    mut visit: impl FnMut(Entry) -> Result<(), E>,
) -> Result<(), E> {
    let mut offset = capabilities.first_extended;
    if offset == 0 {
        return Ok(());
    }
    for _ in 0..MAX_CAPABILITIES {
        check_range(capabilities, window_bytes, offset, 4)?;
        let header = read(io, offset)?;
        if header as u8 == 0 {
            return Err(ExtendedError::InvalidCapabilityId(offset).into());
        }
        // A 16-bit initial dword offset plus at most 256 links of 255
        // dwords cannot overflow. Positive links always advance.
        let distance = u64::from((header >> 8) & 0xff) * 4;
        let next = (distance != 0).then_some(offset + distance);
        visit(Entry {
            offset,
            header,
            next,
        })?;
        let Some(next) = next else {
            return Ok(());
        };
        offset = next;
    }
    Err(ExtendedError::CapabilityLimit.into())
}

fn check_range(
    capabilities: &Capabilities,
    window_bytes: u64,
    offset: u64,
    bytes: u64,
) -> Result<(), ExtendedError> {
    let range = offset..offset + bytes;
    if offset < CAPABILITY_BYTES
        || range.end > window_bytes
        || overlaps(&range, &capabilities.operational)
        || overlaps(&range, &capabilities.doorbells)
        || overlaps(&range, &capabilities.runtime)
    {
        return Err(ExtendedError::InvalidOffset(offset));
    }
    Ok(())
}

pub(super) fn read(io: &impl RegisterBlock, offset: u64) -> Result<u32, ExtendedError> {
    io.read32(offset)
        .filter(|&value| value != u32::MAX)
        .ok_or(ExtendedError::RegisterUnavailable(offset))
}
