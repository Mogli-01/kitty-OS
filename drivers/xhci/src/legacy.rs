use crate::{CAPABILITY_BYTES, Capabilities, Error, overlaps};
use kitty_hal::RegisterBlock;

const LEGACY_CAPABILITY: u8 = 1;
const MAX_EXTENDED_CAPABILITIES: usize = 256;
const BIOS_OWNED: u32 = 1 << 16;
const OS_OWNED: u32 = 1 << 24;
// USBLEGCTLSTS: preserve RsvdP fields and clear the three legacy events
// by writing one. All SMI enables and RsvdZ fields receive zero.
const CONTROL_PRESERVE: u32 = (0x7 << 1) | (0xff << 5) | (0x7 << 17);
const CONTROL_CLEAR_EVENTS: u32 = 0x7 << 29;
const CONTROL_SMI_ENABLES: u32 = (0x7 << 13) | (1 << 4) | 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Handoff {
    NotRequired,
    Acquired,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum HandoffError {
    Capabilities(Error),
    InvalidOffset(u64),
    InvalidCapabilityId(u64),
    DuplicateLegacy,
    CapabilityLimit,
    RegisterUnavailable(u64),
    OwnershipTimeout,
    SmiStillEnabled,
}

/// Transfer the optional xHCI USB Legacy Support capability to the OS.
///
/// The caller controls the MMIO grant and must wait for success before
/// writing operational registers or setting up DMA. If the BIOS does not
/// release ownership within `polls` reads, the caller must stop bring-up.
pub fn take_ownership(
    io: &impl RegisterBlock,
    window_bytes: u64,
    polls: u32,
) -> Result<Handoff, HandoffError> {
    let capabilities = Capabilities::read(io, window_bytes).map_err(HandoffError::Capabilities)?;
    let Some(offset) = legacy_offset(io, &capabilities, window_bytes)? else {
        return Ok(Handoff::NotRequired);
    };
    if polls == 0 {
        return Err(HandoffError::OwnershipTimeout);
    }

    let ownership = read(io, offset)?;
    if ownership & OS_OWNED == 0 {
        // The two semaphores are independently writable bytes. Preserve
        // the firmware's semaphore even if it changes after the read.
        let os_semaphore = offset + 3;
        io.write8(os_semaphore, ((ownership | OS_OWNED) >> 24) as u8)
            .ok_or(HandoffError::RegisterUnavailable(os_semaphore))?;
    }
    for _ in 0..polls {
        if read(io, offset)? & (BIOS_OWNED | OS_OWNED) == OS_OWNED {
            let control = offset + 4;
            let reserved = read(io, control)? & CONTROL_PRESERVE;
            write(io, control, reserved | CONTROL_CLEAR_EVENTS)?;
            if read(io, control)? & CONTROL_SMI_ENABLES != 0 {
                return Err(HandoffError::SmiStillEnabled);
            }
            return Ok(Handoff::Acquired);
        }
        core::hint::spin_loop();
    }
    Err(HandoffError::OwnershipTimeout)
}

fn legacy_offset(
    io: &impl RegisterBlock,
    capabilities: &Capabilities,
    window_bytes: u64,
) -> Result<Option<u64>, HandoffError> {
    let mut offset = capabilities.first_extended;
    if offset == 0 {
        return Ok(None);
    }
    let mut legacy = None;
    for _ in 0..MAX_EXTENDED_CAPABILITIES {
        check_range(capabilities, window_bytes, offset, 4)?;
        let header = read(io, offset)?;
        let next_dwords = u64::from((header >> 8) & 0xff);
        match header as u8 {
            0 => return Err(HandoffError::InvalidCapabilityId(offset)),
            LEGACY_CAPABILITY => {
                check_range(capabilities, window_bytes, offset, 8)?;
                if next_dwords == 1 {
                    return Err(HandoffError::InvalidOffset(offset + 4));
                }
                if legacy.replace(offset).is_some() {
                    return Err(HandoffError::DuplicateLegacy);
                }
            }
            _ => {}
        }
        if next_dwords == 0 {
            return Ok(legacy);
        }
        offset += next_dwords * 4;
    }
    Err(HandoffError::CapabilityLimit)
}

fn check_range(
    capabilities: &Capabilities,
    window_bytes: u64,
    offset: u64,
    bytes: u64,
) -> Result<(), HandoffError> {
    // xECP is a 16-bit dword offset. Each of at most 256 links adds at
    // most 255 dwords, so these offsets cannot overflow.
    let range = offset..offset + bytes;
    if offset < CAPABILITY_BYTES
        || range.end > window_bytes
        || overlaps(&range, &capabilities.operational)
        || overlaps(&range, &capabilities.doorbells)
        || overlaps(&range, &capabilities.runtime)
    {
        return Err(HandoffError::InvalidOffset(offset));
    }
    Ok(())
}

fn read(io: &impl RegisterBlock, offset: u64) -> Result<u32, HandoffError> {
    io.read32(offset)
        .filter(|&value| value != u32::MAX)
        .ok_or(HandoffError::RegisterUnavailable(offset))
}

fn write(io: &impl RegisterBlock, offset: u64, value: u32) -> Result<(), HandoffError> {
    io.write32(offset, value)
        .ok_or(HandoffError::RegisterUnavailable(offset))
}

#[cfg(test)]
mod tests;
