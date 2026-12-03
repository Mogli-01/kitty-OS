//! Input context for the initial Address Device command on a USB 2 root port.

use crate::{Capabilities, PortStatus};

const INPUT_CONTEXT_COUNT: usize = 33;
const TRB_ALIGNMENT: u64 = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Usb2Speed {
    Low,
    Full,
    High,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AddressContextError {
    Port,
    RingAddress,
    ContextSize,
    BufferTooSmall,
}

/// Encode an Input Control, Slot and Endpoint 0 context for a directly
/// attached USB 2 device. The caller must interpret the port's speed ID
/// according to its Supported Protocol capability and supply the matching
/// USB speed and the device address of an initialized transfer ring.
///
/// Returns the number of bytes initialized. The caller copies those bytes
/// into a 64-byte-aligned DMA grant before submitting the command.
pub fn write_usb2_address_context(
    capabilities: &Capabilities,
    port: PortStatus,
    speed: Usb2Speed,
    ring_address: u64,
    output: &mut [u8],
) -> Result<usize, AddressContextError> {
    let speed_id = port
        .speed_id
        .filter(|id| (1..=15).contains(id))
        .ok_or(AddressContextError::Port)?;
    if !port.connected || !port.enabled || !(1..=capabilities.max_ports).contains(&port.number) {
        return Err(AddressContextError::Port);
    }
    if ring_address == 0
        || !ring_address.is_multiple_of(TRB_ALIGNMENT)
        || (!capabilities.supports_64_bit_addresses && ring_address > u64::from(u32::MAX))
    {
        return Err(AddressContextError::RingAddress);
    }
    let stride = usize::from(capabilities.context_bytes);
    if !matches!(stride, 32 | 64) {
        return Err(AddressContextError::ContextSize);
    }
    let bytes = INPUT_CONTEXT_COUNT * stride;
    let output = output
        .get_mut(..bytes)
        .ok_or(AddressContextError::BufferTooSmall)?;
    output.fill(0);

    // Add flags for the Slot and Endpoint 0 contexts. Route String is zero
    // for a root port, and only the default endpoint is active.
    put(output, 4, 3);
    put(output, stride, (1 << 27) | (u32::from(speed_id) << 20));
    put(output, stride + 4, u32::from(port.number) << 16);

    // Full-speed endpoints start with eight bytes until enumeration
    // supplies the device's bMaxPacketSize0.
    let packet_bytes = match speed {
        Usb2Speed::Low | Usb2Speed::Full => 8,
        Usb2Speed::High => 64,
    };
    let endpoint = 2 * stride;
    put(
        output,
        endpoint + 4,
        (packet_bytes << 16) | (4 << 3) | (3 << 1),
    );
    output[endpoint + 8..endpoint + 16].copy_from_slice(&(ring_address | 1).to_le_bytes());
    put(output, endpoint + 16, 8);
    Ok(bytes)
}

fn put(output: &mut [u8], offset: usize, value: u32) {
    output[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}
