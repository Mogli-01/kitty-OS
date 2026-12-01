use crate::reset::{CONTROLLER_FAULTS, NOT_READY};
use crate::{Capabilities, Error, PORT_BANK, PORT_REGISTER_BYTES};
use kitty_hal::RegisterBlock;

const CONNECTED: u32 = 1 << 0;
const ENABLED: u32 = 1 << 1;
const SPEED_SHIFT: u32 = 10;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PortError {
    Capabilities(Error),
    ControllerUnavailable,
    RegisterUnavailable(u64),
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
    let read = |offset| {
        io.read32(offset)
            .filter(|&value| value != u32::MAX)
            .ok_or(PortError::RegisterUnavailable(offset))
    };
    if read(operational + 4)? & (NOT_READY | CONTROLLER_FAULTS) != 0 {
        return Err(PortError::ControllerUnavailable);
    }

    for number in 1..=capabilities.max_ports {
        let offset = operational + PORT_BANK + u64::from(number - 1) * PORT_REGISTER_BYTES;
        let bits = read(offset)?;
        let connected = bits & CONNECTED != 0;
        let speed = ((bits >> SPEED_SHIFT) & 0x0f) as u8;
        visit(PortStatus {
            number,
            connected,
            enabled: bits & ENABLED != 0,
            speed_id: (connected && speed != 0).then_some(speed),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests;
