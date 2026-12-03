//! Discovery, reset and command processing for an xHCI controller.
//!
//! The caller supplies the length of the granted MMIO window. Discovery
//! reads only the fixed capability header and checks the advertised
//! banks before code can use them to access controller state.

#![no_std]
#![forbid(unsafe_code)]

use core::ops::Range;
use kitty_hal::RegisterBlock;

mod address;
mod extended;
mod legacy;
mod ports;
mod protocols;
mod queue;
mod reset;
pub use address::{AddressContextError, Usb2Speed, write_usb2_address_context};
pub use extended::ExtendedError;
pub use legacy::{Handoff, HandoffError, take_ownership};
pub use ports::{PortError, PortStatus, scan_ports};
pub use protocols::{PortProtocol, PortProtocols, ProtocolError};
pub use queue::{
    ADDRESS_DMA_BYTES, CommandQueue, DMA_BYTES, InterruptEndpoint, OwnedCommandQueue, QueueError,
    command_queue_dma_bytes,
};
pub use reset::{ResetError, halt_and_reset};

const CAPABILITY_BYTES: u64 = 0x20;
const PORT_BANK: u64 = 0x400;
const PORT_REGISTER_BYTES: u64 = 0x10;
const INTERRUPTER_BANK: u64 = 0x20;
const INTERRUPTER_REGISTER_BYTES: u64 = 0x20;
const DOORBELL_BYTES: u64 = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    RegisterUnavailable(u64),
    InvalidHeader,
    InvalidLimits,
    WindowTooSmall,
    OverlappingBanks,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Capabilities {
    /// xHCI interface version in BCD.
    pub version: u16,
    pub max_slots: u8,
    pub max_ports: u8,
    pub max_interrupters: u16,
    pub supports_64_bit_addresses: bool,
    pub context_bytes: u8,
    /// Operational registers, including the port register bank.
    pub operational: Range<u64>,
    /// Runtime registers, including all advertised interrupters.
    pub runtime: Range<u64>,
    /// Host doorbell followed by one doorbell per advertised slot.
    pub doorbells: Range<u64>,
    first_extended: u64,
}

impl Capabilities {
    /// Read the fixed capability registers of an xHCI 1.0 or later controller.
    pub fn read(io: &impl RegisterBlock, window_bytes: u64) -> Result<Self, Error> {
        if window_bytes < CAPABILITY_BYTES {
            return Err(Error::WindowTooSmall);
        }
        let read = |offset| io.read32(offset).ok_or(Error::RegisterUnavailable(offset));
        let header = read(0x00)?;
        let operational_start = u64::from(header & 0xff);
        let version = (header >> 16) as u16;
        if version < 0x0100
            || operational_start < CAPABILITY_BYTES
            || !operational_start.is_multiple_of(4)
        {
            return Err(Error::InvalidHeader);
        }

        let limits = read(0x04)?;
        let max_slots = limits as u8;
        let max_interrupters = ((limits >> 8) & 0x7ff) as u16;
        let max_ports = (limits >> 24) as u8;
        if max_slots == 0 || max_ports == 0 || !(1..=1024).contains(&max_interrupters) {
            return Err(Error::InvalidLimits);
        }
        let parameters = read(0x10)?;
        let doorbell_start = u64::from(read(0x14)? & !0x03);
        let runtime_start = u64::from(read(0x18)? & !0x1f);

        let operational = operational_start
            ..operational_start + PORT_BANK + u64::from(max_ports) * PORT_REGISTER_BYTES;
        let runtime = runtime_start
            ..runtime_start
                + INTERRUPTER_BANK
                + u64::from(max_interrupters) * INTERRUPTER_REGISTER_BYTES;
        let doorbells =
            doorbell_start..doorbell_start + (u64::from(max_slots) + 1) * DOORBELL_BYTES;

        if [&operational, &runtime, &doorbells]
            .into_iter()
            .any(|bank| bank.end > window_bytes)
        {
            return Err(Error::WindowTooSmall);
        }
        // CAPLENGTH covers the entire capability header, including optional fields.
        if doorbell_start < operational_start
            || runtime_start < operational_start
            || overlaps(&operational, &runtime)
            || overlaps(&operational, &doorbells)
            || overlaps(&runtime, &doorbells)
        {
            return Err(Error::OverlappingBanks);
        }
        Ok(Self {
            version,
            max_slots,
            max_ports,
            max_interrupters,
            supports_64_bit_addresses: parameters & 1 != 0,
            context_bytes: if parameters & 4 == 0 { 32 } else { 64 },
            operational,
            runtime,
            doorbells,
            first_extended: u64::from(parameters >> 16) * 4,
        })
    }
}

fn overlaps(first: &Range<u64>, second: &Range<u64>) -> bool {
    first.start < second.end && second.start < first.end
}

#[cfg(test)]
mod tests;
