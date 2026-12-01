use crate::extended::{read, walk};
use crate::{Capabilities, Error, ExtendedError};
use kitty_hal::RegisterBlock;

const LEGACY_CAPABILITY: u8 = 1;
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

impl From<ExtendedError> for HandoffError {
    fn from(error: ExtendedError) -> Self {
        match error {
            ExtendedError::InvalidOffset(offset) => Self::InvalidOffset(offset),
            ExtendedError::InvalidCapabilityId(offset) => Self::InvalidCapabilityId(offset),
            ExtendedError::CapabilityLimit => Self::CapabilityLimit,
            ExtendedError::RegisterUnavailable(offset) => Self::RegisterUnavailable(offset),
        }
    }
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
    let mut legacy = None;
    walk(io, capabilities, window_bytes, |entry| {
        if entry.header as u8 == LEGACY_CAPABILITY {
            entry.check_span(capabilities, window_bytes, 8)?;
            if legacy.replace(entry.offset).is_some() {
                return Err(HandoffError::DuplicateLegacy);
            }
        }
        Ok(())
    })?;
    Ok(legacy)
}

fn write(io: &impl RegisterBlock, offset: u64, value: u32) -> Result<(), HandoffError> {
    io.write32(offset, value)
        .ok_or(HandoffError::RegisterUnavailable(offset))
}

#[cfg(test)]
mod tests;
