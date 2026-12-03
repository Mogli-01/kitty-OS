//! Decodes USB HID 1.11 Appendix B boot reports after SET_PROTOCOL(BOOT).
//! The USB transport owns enumeration, device removal, and report delivery.

#![no_std]
#![forbid(unsafe_code)]

mod config;
mod input;
pub use input::{KeyboardInput, key_code};

pub use config::{BootInterface, BootProtocol, Configuration, ConfigurationError, InterruptIn};

const KEYBOARD_BYTES: usize = 8;
const FIRST_MODIFIER: u8 = 0xe0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReportError {
    Length,
    /// The keyboard reported rollover, POST failure, or an undefined error.
    UnreliableKeys,
    /// Boot keyboards report modifier usages in their own bitmap.
    ModifierInArray,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
struct KeyboardReport {
    modifiers: u8,
    keys: [u8; 6],
}

impl KeyboardReport {
    fn decode(bytes: &[u8]) -> Result<Self, ReportError> {
        let &[modifiers, _, usages @ ..]: &[u8; KEYBOARD_BYTES] =
            bytes.try_into().map_err(|_| ReportError::Length)?;
        let mut keys = [0; 6];
        for (index, usage) in usages.into_iter().enumerate() {
            match usage {
                1..=3 => return Err(ReportError::UnreliableKeys),
                0xe0..=0xe7 => return Err(ReportError::ModifierInArray),
                _ if keys[..index].contains(&usage) => {}
                _ => keys[index] = usage,
            }
        }
        Ok(Self { modifiers, keys })
    }

    fn contains(self, usage: u8) -> bool {
        if let FIRST_MODIFIER..=0xe7 = usage {
            self.modifiers & (1 << (usage - FIRST_MODIFIER)) != 0
        } else {
            self.keys.contains(&usage)
        }
    }

    fn usages(self) -> impl Iterator<Item = u8> {
        (0..8)
            .filter_map(move |bit| {
                (self.modifiers & (1 << bit) != 0).then_some(FIRST_MODIFIER + bit)
            })
            .chain(self.keys.into_iter().filter(|&usage| usage != 0))
    }
}

/// Previous valid snapshot for one keyboard interface.
#[derive(Default)]
pub struct Keyboard {
    last: KeyboardReport,
}

impl Keyboard {
    /// An invalid report leaves the last snapshot intact. Array order and
    /// duplicate usages do not create key transitions.
    pub fn update(&mut self, bytes: &[u8]) -> Result<KeyChanges, ReportError> {
        let current = KeyboardReport::decode(bytes)?;
        Ok(KeyChanges {
            previous: core::mem::replace(&mut self.last, current),
            current,
        })
    }

    /// Releases the last valid snapshot when this interface disconnects.
    pub fn reset(&mut self) -> KeyChanges {
        KeyChanges {
            previous: core::mem::take(&mut self.last),
            current: KeyboardReport::default(),
        }
    }
}

/// Changes from one keyboard snapshot to the next, as Keyboard/Keypad
/// usage IDs. Deliver releases before presses when integrating with input.
#[derive(Debug, Eq, PartialEq)]
pub struct KeyChanges {
    previous: KeyboardReport,
    current: KeyboardReport,
}

impl KeyChanges {
    pub fn pressed(&self) -> impl Iterator<Item = u8> + '_ {
        self.current
            .usages()
            .filter(|&usage| !self.previous.contains(usage))
    }

    pub fn released(&self) -> impl Iterator<Item = u8> + '_ {
        self.previous
            .usages()
            .filter(|&usage| !self.current.contains(usage))
    }
}

/// One relative mouse report in HID coordinates. Bits 0–2 are the left,
/// right and middle buttons. Unspecified trailing bytes are ignored.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MouseReport {
    pub buttons: u8,
    pub dx: i8,
    pub dy: i8,
}

impl MouseReport {
    pub fn decode(bytes: &[u8]) -> Result<Self, ReportError> {
        let [buttons, dx, dy] = *bytes.first_chunk::<3>().ok_or(ReportError::Length)?;
        Ok(Self {
            buttons: buttons & 0b111,
            dx: dx as i8,
            dy: dy as i8,
        })
    }
}

#[cfg(test)]
mod tests;
