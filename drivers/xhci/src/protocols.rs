use crate::extended::{read, walk};
use crate::{Capabilities, Error, ExtendedError};
use kitty_hal::RegisterBlock;

const SUPPORTED_PROTOCOL: u8 = 2;
const HEADER_BYTES: u64 = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProtocolError {
    Capabilities(Error),
    Extended(ExtendedError),
    InvalidPortRange { first: u8, count: u8 },
    OverlappingPort(u8),
}

impl From<ExtendedError> for ProtocolError {
    fn from(error: ExtendedError) -> Self {
        Self::Extended(error)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PortProtocol {
    pub name: [u8; 4],
    /// Major and minor revision fields as encoded in the capability.
    pub major: u8,
    pub minor: u8,
    /// Slot type to use with the controller's Enable Slot command.
    pub slot_type: u8,
}

/// Supported Protocol capabilities indexed by one-based root hub port.
pub struct PortProtocols {
    ports: [Option<PortProtocol>; 256],
}

impl PortProtocols {
    /// Validate the complete capability chain and the port ranges without
    /// writing any registers. A port without a matching capability has no
    /// protocol. Protocol Speed ID entries are range checked.
    pub fn read(io: &impl RegisterBlock, window_bytes: u64) -> Result<Self, ProtocolError> {
        let capabilities =
            Capabilities::read(io, window_bytes).map_err(ProtocolError::Capabilities)?;
        let mut protocols = Self { ports: [None; 256] };
        walk(io, &capabilities, window_bytes, |entry| {
            if entry.header as u8 != SUPPORTED_PROTOCOL {
                return Ok(());
            }
            entry.check_span(&capabilities, window_bytes, HEADER_BYTES)?;
            let range = read(io, entry.offset + 8)?;
            let speed_id_count = u64::from(range >> 28);
            entry.check_span(
                &capabilities,
                window_bytes,
                HEADER_BYTES + speed_id_count * 4,
            )?;
            let first = range as u8;
            let count = (range >> 8) as u8;
            let start = usize::from(first);
            let end = start + usize::from(count);
            if first == 0 || count == 0 || end > usize::from(capabilities.max_ports) + 1 {
                return Err(ProtocolError::InvalidPortRange { first, count });
            }
            let ports = &mut protocols.ports[start..end];
            if let Some(overlap) = ports.iter().position(Option::is_some) {
                return Err(ProtocolError::OverlappingPort(first + overlap as u8));
            }
            ports.fill(Some(PortProtocol {
                name: read(io, entry.offset + 4)?.to_le_bytes(),
                major: (entry.header >> 24) as u8,
                minor: (entry.header >> 16) as u8,
                slot_type: (read(io, entry.offset + 12)? & 0x1f) as u8,
            }));
            Ok(())
        })?;
        Ok(protocols)
    }

    pub fn for_port(&self, port: u8) -> Option<PortProtocol> {
        self.ports[usize::from(port)]
    }
}

#[cfg(test)]
mod tests;
