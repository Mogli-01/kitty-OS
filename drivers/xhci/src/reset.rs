use crate::{Capabilities, Error};
use kitty_hal::RegisterBlock;

pub(super) const RUN: u32 = 1 << 0;
const RESET: u32 = 1 << 1;
const INTERRUPT_ENABLE: u32 = 1 << 2;
const SYSTEM_ERROR_ENABLE: u32 = 1 << 3;
const LIGHT_RESET: u32 = 1 << 7;
const SAVE_STATE: u32 = 1 << 8;
const RESTORE_STATE: u32 = 1 << 9;
const WRAP_EVENT_ENABLE: u32 = 1 << 10;
pub(super) const INTERRUPT_ENABLES: u32 =
    INTERRUPT_ENABLE | SYSTEM_ERROR_ENABLE | WRAP_EVENT_ENABLE;

pub(super) const HALTED: u32 = 1 << 0;
const SYSTEM_ERROR: u32 = 1 << 2;
pub(super) const NOT_READY: u32 = 1 << 11;
const CONTROLLER_ERROR: u32 = 1 << 12;
pub(super) const CONTROLLER_FAULTS: u32 = SYSTEM_ERROR | CONTROLLER_ERROR;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResetError {
    Capabilities(Error),
    RegisterUnavailable(u64),
    InitialReadyTimeout,
    CommandInProgress,
    HaltTimeout,
    ResetTimeout,
    ReadyTimeout,
    UnexpectedStatus(u32),
}

/// Validate the MMIO window, halt the controller and wait for a full reset.
///
/// The caller must own the controller after firmware handoff, with no active
/// driver queues and PCI bus mastering disabled. Each wait reads its register
/// at most `polls` times. Success leaves the controller halted and ready for
/// setup. On error the caller must keep DMA disabled and stop initialization.
pub fn halt_and_reset(
    io: &impl RegisterBlock,
    window_bytes: u64,
    polls: u32,
) -> Result<Capabilities, ResetError> {
    let capabilities = Capabilities::read(io, window_bytes).map_err(ResetError::Capabilities)?;
    let command = capabilities.operational.start;
    let status = command + 4;
    let stopped = halt(io, command, polls)?;
    write(io, command, stopped | RESET)?;
    poll(io, command, polls, |bits| bits & RESET == 0)?.ok_or(ResetError::ResetTimeout)?;
    let ready =
        poll(io, status, polls, |bits| bits & NOT_READY == 0)?.ok_or(ResetError::ReadyTimeout)?;
    if ready & (HALTED | CONTROLLER_FAULTS) != HALTED {
        return Err(ResetError::UnexpectedStatus(ready));
    }

    Ok(capabilities)
}

pub(super) fn halt(io: &impl RegisterBlock, command: u64, polls: u32) -> Result<u32, ResetError> {
    let status = command + 4;
    // USBCMD may only be written once the controller is ready.
    poll(io, status, polls, |bits| bits & NOT_READY == 0)?
        .ok_or(ResetError::InitialReadyTimeout)?;
    let active = read(io, command)?;
    if active & (RESET | LIGHT_RESET | SAVE_STATE | RESTORE_STATE) != 0 {
        return Err(ResetError::CommandInProgress);
    }
    let stopped = active & !(RUN | INTERRUPT_ENABLES);
    write(io, command, stopped)?;
    poll(io, status, polls, |bits| bits & HALTED != 0)?.ok_or(ResetError::HaltTimeout)?;
    Ok(stopped)
}

pub(super) fn read(io: &impl RegisterBlock, offset: u64) -> Result<u32, ResetError> {
    io.read32(offset)
        .filter(|&value| value != u32::MAX)
        .ok_or(ResetError::RegisterUnavailable(offset))
}

pub(super) fn write(io: &impl RegisterBlock, offset: u64, value: u32) -> Result<(), ResetError> {
    io.write32(offset, value)
        .ok_or(ResetError::RegisterUnavailable(offset))
}

pub(super) fn poll(
    io: &impl RegisterBlock,
    offset: u64,
    polls: u32,
    ready: impl Fn(u32) -> bool,
) -> Result<Option<u32>, ResetError> {
    for _ in 0..polls {
        let value = read(io, offset)?;
        if ready(value) {
            return Ok(Some(value));
        }
        core::hint::spin_loop();
    }
    Ok(None)
}

#[cfg(test)]
mod tests;
