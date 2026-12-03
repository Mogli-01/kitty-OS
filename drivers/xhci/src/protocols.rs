use crate::extended::{read, walk};
use crate::{Capabilities, Error, ExtendedError, Usb2Speed};
use kitty_hal::RegisterBlock;

const SUPPORTED_PROTOCOL: u8 = 2;
const HEADER_BYTES: u64 = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProtocolError {
    Capabilities(Error),
    Extended(ExtendedError),
    InvalidPortRange { first: u8, count: u8 },
    OverlappingPort(u8),
    InvalidUsb2SpeedId(u8),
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
    ports: [Option<PortInfo>; 256],
}

#[derive(Clone, Copy)]
struct PortInfo {
    protocol: PortProtocol,
    // Two bits per speed ID, stored as bytes to keep each port record compact.
    usb2_speeds: [u8; 4],
}

impl PortProtocols {
    /// Validate the complete capability chain and the port ranges without
    /// writing any registers. A port without a matching capability has no
    /// protocol. Protocol Speed ID entries are range checked.
    pub fn read(io: &impl RegisterBlock, window_bytes: u64) -> Result<Self, ProtocolError> {
        let mut protocols = Self::empty();
        protocols.load(io, window_bytes)?;
        Ok(protocols)
    }

    pub const fn empty() -> Self {
        Self { ports: [None; 256] }
    }

    /// Fill an existing map without copies of the whole port array on the
    /// stack. Failure clears the map, including any partially read entries.
    pub fn load(
        &mut self,
        io: &impl RegisterBlock,
        window_bytes: u64,
    ) -> Result<(), ProtocolError> {
        self.ports.fill(None);
        let capabilities =
            Capabilities::read(io, window_bytes).map_err(ProtocolError::Capabilities)?;
        let result = walk(io, &capabilities, window_bytes, |entry| {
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
            let ports = &mut self.ports[start..end];
            if let Some(overlap) = ports.iter().position(Option::is_some) {
                return Err(ProtocolError::OverlappingPort(first + overlap as u8));
            }
            let protocol = PortProtocol {
                name: read(io, entry.offset + 4)?.to_le_bytes(),
                major: (entry.header >> 24) as u8,
                minor: (entry.header >> 16) as u8,
                slot_type: (read(io, entry.offset + 12)? & 0x1f) as u8,
            };
            let mut usb2_speeds = [None; 16];
            if protocol.name == *b"USB " && protocol.major == 2 {
                if speed_id_count == 0 {
                    usb2_speeds[1..4].copy_from_slice(&[
                        Some(Usb2Speed::Full),
                        Some(Usb2Speed::Low),
                        Some(Usb2Speed::High),
                    ]);
                } else {
                    let mut seen = 0u16;
                    for index in 0..speed_id_count {
                        let value = read(io, entry.offset + HEADER_BYTES + 4 * index)?;
                        let id = (value & 0xf) as u8;
                        if id == 0 || seen & (1 << id) != 0 {
                            return Err(ProtocolError::InvalidUsb2SpeedId(id));
                        }
                        seen |= 1 << id;
                        usb2_speeds[usize::from(id)] = usb2_speed_from_psi(value);
                    }
                }
            }
            let packed = usb2_speeds
                .iter()
                .enumerate()
                .fold(0u32, |bits, (id, speed)| {
                    let code = match speed {
                        None => 0,
                        Some(Usb2Speed::Low) => 1,
                        Some(Usb2Speed::Full) => 2,
                        Some(Usb2Speed::High) => 3,
                    };
                    bits | (code << (2 * id))
                });
            ports.fill(Some(PortInfo {
                protocol,
                usb2_speeds: packed.to_le_bytes(),
            }));
            Ok(())
        });
        if result.is_err() {
            self.ports.fill(None);
        }
        result
    }

    pub fn for_port(&self, port: u8) -> Option<PortProtocol> {
        Some(self.ports[usize::from(port)]?.protocol)
    }

    /// Resolve a USB 2 PORTSC speed ID using that port's protocol.
    pub fn usb2_speed(&self, port: u8, id: u8) -> Option<Usb2Speed> {
        if id >= 16 {
            return None;
        }
        let packed = u32::from_le_bytes(self.ports[usize::from(port)]?.usb2_speeds);
        match (packed >> (2 * id)) & 3 {
            1 => Some(Usb2Speed::Low),
            2 => Some(Usb2Speed::Full),
            3 => Some(Usb2Speed::High),
            _ => None,
        }
    }
}

fn usb2_speed_from_psi(value: u32) -> Option<Usb2Speed> {
    // USB 2 speeds have the same bit rate in both link directions.
    if value & (3 << 6) != 0 {
        return None;
    }
    let bits_per_second = u64::from(value >> 16) * 1000u64.pow((value >> 4) & 3);
    match bits_per_second {
        1_500_000 => Some(Usb2Speed::Low),
        12_000_000 => Some(Usb2Speed::Full),
        480_000_000 => Some(Usb2Speed::High),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
