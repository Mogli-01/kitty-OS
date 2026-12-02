use crate::reset::{CONTROLLER_FAULTS, NOT_READY};
use crate::{Capabilities, Error, PORT_BANK, PORT_REGISTER_BYTES};
use kitty_hal::RegisterBlock;

const CONNECTED: u32 = 1 << 0;
const ENABLED: u32 = 1 << 1;
const OVER_CURRENT: u32 = 1 << 3;
const RESET: u32 = 1 << 4;
const LINK_STATE: u32 = 0xf << 5;
const POWERED: u32 = 1 << 9;
const SPEED_SHIFT: u32 = 10;
const CONNECT_CHANGE: u32 = 1 << 17;
const RESET_CHANGE: u32 = 1 << 21;
const ALL_CHANGES: u32 = 0x7f << 17;
const WARM_RESET: u32 = 1 << 31;
// Ordinary RW fields: link state (LWS is left clear), power, indicator
// control and wake enables. A command never replays change or action bits.
const CONTROL_FIELDS: u32 = LINK_STATE | POWERED | (3 << 14) | (7 << 25);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PortError {
    Capabilities(Error),
    ControllerUnavailable,
    RegisterUnavailable(u64),
    InvalidNumber,
    UnsupportedProtocol,
    Unavailable,
    Changed,
    ResetFailed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PortStatus {
    /// xHCI root hub port number, starting at one.
    pub number: u8,
    pub connected: bool,
    pub enabled: bool,
    /// Protocol speed identifier as reported by PORTSC. Its meaning
    /// comes from the protocol capability for this port.
    pub speed_id: Option<u8>,
}

/// Read PORTSC once for each advertised root hub port. The controller must
/// be ready. This does not acknowledge changes or modify port state.
/// Samples can change between reads. An MMIO error ends the scan.
pub fn scan_ports(
    io: &impl RegisterBlock,
    window_bytes: u64,
    mut visit: impl FnMut(PortStatus),
) -> Result<(), PortError> {
    let capabilities = Capabilities::read(io, window_bytes).map_err(PortError::Capabilities)?;
    let operational = capabilities.operational.start;
    if read(io, operational + 4)? & (NOT_READY | CONTROLLER_FAULTS) != 0 {
        return Err(PortError::ControllerUnavailable);
    }

    for number in 1..=capabilities.max_ports {
        visit(status(number, read(io, offset(operational, number))?));
    }
    Ok(())
}

pub(super) fn offset(operational: u64, number: u8) -> u64 {
    operational + PORT_BANK + u64::from(number - 1) * PORT_REGISTER_BYTES
}

pub(super) fn begin_reset(io: &impl RegisterBlock, offset: u64) -> Result<(), PortError> {
    let mut bits = read(io, offset)?;
    check_connection(bits)?;
    if bits & (RESET | WARM_RESET | (ALL_CHANGES & !(CONNECT_CHANGE | RESET_CHANGE))) != 0 {
        return Err(PortError::Changed);
    }

    // The caller has sampled the stable connection. Clear its notification
    // and any old reset completion before starting a new event-generating
    // transition. Other change flags belong to the port's event handler.
    let stale = bits & (CONNECT_CHANGE | RESET_CHANGE);
    if stale != 0 {
        write_control(io, offset, bits, stale)?;
        bits = read(io, offset)?;
        check_connection(bits)?;
        if bits & (RESET | WARM_RESET | ALL_CHANGES) != 0 {
            return Err(PortError::Changed);
        }
    }
    write_control(io, offset, bits, RESET)
}

pub(super) fn check_reset(
    io: &impl RegisterBlock,
    offset: u64,
    number: u8,
    event_seen: bool,
) -> Result<Option<PortStatus>, PortError> {
    let bits = read(io, offset)?;
    check_connection(bits)?;
    if bits & (WARM_RESET | (ALL_CHANGES & !RESET_CHANGE)) != 0 {
        return Err(PortError::Changed);
    }
    if !event_seen || bits & (RESET | RESET_CHANGE) != RESET_CHANGE {
        return Ok(None);
    }
    let sample = status(number, bits);
    if !sample.enabled || sample.speed_id.is_none() || bits & LINK_STATE != 0 {
        return Err(PortError::ResetFailed);
    }
    write_control(io, offset, bits, RESET_CHANGE)?;
    Ok(Some(sample))
}

fn check_connection(bits: u32) -> Result<(), PortError> {
    if bits & (CONNECTED | POWERED | OVER_CURRENT) == CONNECTED | POWERED {
        Ok(())
    } else {
        Err(PortError::Unavailable)
    }
}

fn status(number: u8, bits: u32) -> PortStatus {
    let connected = bits & CONNECTED != 0;
    let speed = ((bits >> SPEED_SHIFT) & 0x0f) as u8;
    PortStatus {
        number,
        connected,
        enabled: bits & ENABLED != 0,
        speed_id: (connected && speed != 0).then_some(speed),
    }
}

fn read(io: &impl RegisterBlock, offset: u64) -> Result<u32, PortError> {
    io.read32(offset)
        .filter(|&value| value != u32::MAX)
        .ok_or(PortError::RegisterUnavailable(offset))
}

fn write_control(
    io: &impl RegisterBlock,
    offset: u64,
    bits: u32,
    flags: u32,
) -> Result<(), PortError> {
    io.write32(offset, (bits & CONTROL_FIELDS) | flags)
        .ok_or(PortError::RegisterUnavailable(offset))
}

#[cfg(test)]
mod tests;
