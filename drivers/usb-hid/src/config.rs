//! Enumeration data for HID boot interfaces in USB configurations.

const CONFIGURATION: u8 = 2;
const INTERFACE: u8 = 4;
const ENDPOINT: u8 = 5;
const HID: u8 = 0x21;
const REPORT: u8 = 0x22;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConfigurationError {
    Header,
    Truncated,
    Descriptor,
    Endpoint,
    EndpointCount,
    HidDescriptor,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum BootProtocol {
    Keyboard = 1,
    Mouse = 2,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InterruptIn {
    /// USB endpoint address including the IN direction bit.
    pub address: u8,
    pub max_packet_bytes: u16,
    /// Transactions advertised by wMaxPacketSize per service interval.
    pub transactions: u8,
    /// Raw bInterval. Interpretation depends on the device's speed.
    pub interval: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct BootInterface {
    pub number: u8,
    pub alternate_setting: u8,
    pub protocol: BootProtocol,
    pub input: InterruptIn,
    pub report_descriptor_bytes: u16,
}

/// A length-checked USB configuration. The transport must select its
/// configuration value and alternate setting before using an endpoint.
pub struct Configuration<'a> {
    value: u8,
    descriptors: &'a [u8],
}

impl<'a> Configuration<'a> {
    pub fn parse(bytes: &'a [u8]) -> Result<Self, ConfigurationError> {
        let header = bytes
            .first_chunk::<9>()
            .ok_or(ConfigurationError::Truncated)?;
        let header_len = usize::from(header[0]);
        let total = usize::from(u16::from_le_bytes([header[2], header[3]]));
        if header_len < 9 || header[1] != CONFIGURATION || header[5] == 0 || total < header_len {
            return Err(ConfigurationError::Header);
        }
        let descriptors = bytes
            .get(header_len..total)
            .ok_or(ConfigurationError::Truncated)?;
        let mut rest = descriptors;
        while !rest.is_empty() {
            let (record, next) = take_descriptor(rest).ok_or(ConfigurationError::Descriptor)?;
            if matches!(record[1], INTERFACE) && record.len() < 9
                || matches!(record[1], ENDPOINT) && record.len() < 7
            {
                return Err(ConfigurationError::Descriptor);
            }
            rest = next;
        }
        Ok(Self {
            value: header[5],
            descriptors,
        })
    }

    pub const fn value(&self) -> u8 {
        self.value
    }

    /// Lists boot interfaces and errors confined to an individual interface.
    pub fn boot_interfaces(
        &self,
    ) -> impl Iterator<Item = Result<BootInterface, ConfigurationError>> + 'a {
        let mut rest = self.descriptors;
        core::iter::from_fn(move || {
            while let Some((header, next)) = take_descriptor(rest) {
                rest = next;
                if header[1] != INTERFACE {
                    continue;
                }
                let protocol = match (header[5], header[6], header[7]) {
                    (3, 1, 1) => BootProtocol::Keyboard,
                    (3, 1, 2) => BootProtocol::Mouse,
                    _ => continue,
                };
                let start = rest;
                while let Some((record, next)) = take_descriptor(rest) {
                    if record[1] == INTERFACE {
                        break;
                    }
                    rest = next;
                }
                let region = &start[..start.len() - rest.len()];
                return Some(boot_interface(header, protocol, region));
            }
            None
        })
    }
}

fn boot_interface(
    header: &[u8],
    protocol: BootProtocol,
    mut rest: &[u8],
) -> Result<BootInterface, ConfigurationError> {
    let (mut input, mut report_descriptor_bytes) = (None, None);
    let mut endpoints = 0;
    let mut addresses = 0u32;
    while let Some((record, next)) = take_descriptor(rest) {
        rest = next;
        match record[1] {
            ENDPOINT => {
                let address = record[2];
                let number = address & 0x0f;
                if number == 0 || address & 0x70 != 0 {
                    return Err(ConfigurationError::Endpoint);
                }
                let bit = 1u32 << (number + (address >> 7) * 16);
                if addresses & bit != 0 {
                    return Err(ConfigurationError::Endpoint);
                }
                addresses |= bit;
                endpoints += 1;
                if address & 0x80 != 0 && record[3] & 3 == 3 {
                    let endpoint = interrupt_in(record, protocol)?;
                    if input.replace(endpoint).is_some() {
                        return Err(ConfigurationError::Endpoint);
                    }
                }
            }
            HID => {
                let bytes = report_length(record).ok_or(ConfigurationError::HidDescriptor)?;
                if report_descriptor_bytes.replace(bytes).is_some() {
                    return Err(ConfigurationError::HidDescriptor);
                }
            }
            _ => {}
        }
    }
    if endpoints != usize::from(header[4]) {
        return Err(ConfigurationError::EndpointCount);
    }
    Ok(BootInterface {
        number: header[2],
        alternate_setting: header[3],
        protocol,
        input: input.ok_or(ConfigurationError::Endpoint)?,
        report_descriptor_bytes: report_descriptor_bytes
            .ok_or(ConfigurationError::HidDescriptor)?,
    })
}

fn interrupt_in(record: &[u8], protocol: BootProtocol) -> Result<InterruptIn, ConfigurationError> {
    let raw = u16::from_le_bytes([record[4], record[5]]);
    let packet = raw & 0x07ff;
    let additional_transactions = ((raw >> 11) & 3) as u8;
    let minimum = match protocol {
        BootProtocol::Keyboard => super::KEYBOARD_BYTES as u16,
        BootProtocol::Mouse => 3,
    };
    if raw & 0xe000 != 0
        || additional_transactions == 3
        || !(minimum..=1024).contains(&packet)
        || record[6] == 0
    {
        return Err(ConfigurationError::Endpoint);
    }
    Ok(InterruptIn {
        address: record[2],
        max_packet_bytes: packet,
        transactions: additional_transactions + 1,
        interval: record[6],
    })
}

fn report_length(record: &[u8]) -> Option<u16> {
    let count = usize::from(*record.get(5)?);
    let mut result = None;
    for &[kind, low, high] in record.get(6..6 + 3 * count)?.as_chunks::<3>().0 {
        if kind == REPORT {
            let length = u16::from_le_bytes([low, high]);
            if length == 0 || result.replace(length).is_some() {
                return None;
            }
        }
    }
    result
}

fn take_descriptor(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let length = usize::from(*bytes.first()?);
    if length < 2 {
        return None;
    }
    bytes.split_at_checked(length)
}

#[cfg(test)]
mod tests;
