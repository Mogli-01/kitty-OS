//! Converts HID Keyboard/Keypad usages to the physical key vocabulary used by INPUT.

use crate::{Keyboard, KeyboardReport, ReportError};
use kitty_ps2::{KeyAction, KeyCode, KeyEvent};

/// Keyboard/Keypad page (0x07) usage. Unsupported usages are ignored.
/// Both ANSI backslash and the ISO non-US hash position use Backslash.
pub fn key_code(usage: u8) -> Option<KeyCode> {
    Some(match usage {
        0x04 => KeyCode::A,
        0x05 => KeyCode::B,
        0x06 => KeyCode::C,
        0x07 => KeyCode::D,
        0x08 => KeyCode::E,
        0x09 => KeyCode::F,
        0x0a => KeyCode::G,
        0x0b => KeyCode::H,
        0x0c => KeyCode::I,
        0x0d => KeyCode::J,
        0x0e => KeyCode::K,
        0x0f => KeyCode::L,
        0x10 => KeyCode::M,
        0x11 => KeyCode::N,
        0x12 => KeyCode::O,
        0x13 => KeyCode::P,
        0x14 => KeyCode::Q,
        0x15 => KeyCode::R,
        0x16 => KeyCode::S,
        0x17 => KeyCode::T,
        0x18 => KeyCode::U,
        0x19 => KeyCode::V,
        0x1a => KeyCode::W,
        0x1b => KeyCode::X,
        0x1c => KeyCode::Y,
        0x1d => KeyCode::Z,
        0x1e => KeyCode::Digit1,
        0x1f => KeyCode::Digit2,
        0x20 => KeyCode::Digit3,
        0x21 => KeyCode::Digit4,
        0x22 => KeyCode::Digit5,
        0x23 => KeyCode::Digit6,
        0x24 => KeyCode::Digit7,
        0x25 => KeyCode::Digit8,
        0x26 => KeyCode::Digit9,
        0x27 => KeyCode::Digit0,
        0x28 => KeyCode::Enter,
        0x29 => KeyCode::Escape,
        0x2a => KeyCode::Backspace,
        0x2b => KeyCode::Tab,
        0x2c => KeyCode::Space,
        0x2d => KeyCode::Minus,
        0x2e => KeyCode::Equals,
        0x2f => KeyCode::LeftBracket,
        0x30 => KeyCode::RightBracket,
        0x31 => KeyCode::Backslash,
        0x32 => KeyCode::Backslash,
        0x33 => KeyCode::Semicolon,
        0x34 => KeyCode::Apostrophe,
        0x35 => KeyCode::Grave,
        0x36 => KeyCode::Comma,
        0x37 => KeyCode::Period,
        0x38 => KeyCode::Slash,
        0x39 => KeyCode::CapsLock,
        0x3a => KeyCode::F1,
        0x3b => KeyCode::F2,
        0x3c => KeyCode::F3,
        0x3d => KeyCode::F4,
        0x3e => KeyCode::F5,
        0x3f => KeyCode::F6,
        0x40 => KeyCode::F7,
        0x41 => KeyCode::F8,
        0x42 => KeyCode::F9,
        0x43 => KeyCode::F10,
        0x44 => KeyCode::F11,
        0x45 => KeyCode::F12,
        0x46 => KeyCode::PrintScreen,
        0x47 => KeyCode::ScrollLock,
        0x48 => KeyCode::Pause,
        0x49 => KeyCode::Insert,
        0x4a => KeyCode::Home,
        0x4b => KeyCode::PageUp,
        0x4c => KeyCode::Delete,
        0x4d => KeyCode::End,
        0x4e => KeyCode::PageDown,
        0x4f => KeyCode::ArrowRight,
        0x50 => KeyCode::ArrowLeft,
        0x51 => KeyCode::ArrowDown,
        0x52 => KeyCode::ArrowUp,
        0x53 => KeyCode::NumLock,
        0x54 => KeyCode::KeypadDivide,
        0x55 => KeyCode::KeypadMultiply,
        0x56 => KeyCode::KeypadMinus,
        0x57 => KeyCode::KeypadPlus,
        0x58 => KeyCode::KeypadEnter,
        0x59 => KeyCode::Keypad1,
        0x5a => KeyCode::Keypad2,
        0x5b => KeyCode::Keypad3,
        0x5c => KeyCode::Keypad4,
        0x5d => KeyCode::Keypad5,
        0x5e => KeyCode::Keypad6,
        0x5f => KeyCode::Keypad7,
        0x60 => KeyCode::Keypad8,
        0x61 => KeyCode::Keypad9,
        0x62 => KeyCode::Keypad0,
        0x63 => KeyCode::KeypadPeriod,
        0x64 => KeyCode::IsoExtra,
        0x65 => KeyCode::Menu,
        0xe0 => KeyCode::LeftControl,
        0xe1 => KeyCode::LeftShift,
        0xe2 => KeyCode::LeftAlt,
        0xe3 => KeyCode::LeftMeta,
        0xe4 => KeyCode::RightControl,
        0xe5 => KeyCode::RightShift,
        0xe6 => KeyCode::RightAlt,
        0xe7 => KeyCode::RightMeta,
        _ => return None,
    })
}

/// Per-interface state. Emits releases before presses, with modifiers before
/// ordinary keys. Aliased usages and duplicate entries never repeat transitions.
#[derive(Default)]
pub struct KeyboardInput {
    keyboard: Keyboard,
    repeat: Option<(KeyCode, u64)>,
}

impl KeyboardInput {
    pub fn update(&mut self, bytes: &[u8], emit: impl FnMut(KeyEvent)) -> Result<(), ReportError> {
        self.update_at(bytes, 0, emit)
    }

    /// Use the same monotonic millisecond clock as repeat_at. A new press
    /// starts a 500 ms delay; unchanged snapshots do not postpone it.
    pub fn update_at(
        &mut self,
        bytes: &[u8],
        now: u64,
        mut emit: impl FnMut(KeyEvent),
    ) -> Result<(), ReportError> {
        let changes = match self.keyboard.update(bytes) {
            Ok(changes) => changes,
            Err(error) => {
                self.repeat = None;
                return Err(error);
            }
        };
        transitions(
            changes.previous,
            changes.current,
            KeyAction::Released,
            &mut |event: KeyEvent| {
                if self.repeat.is_some_and(|(key, _)| key == event.key) {
                    self.repeat = None;
                }
                emit(event);
            },
        );
        transitions(
            changes.current,
            changes.previous,
            KeyAction::Pressed,
            &mut |event: KeyEvent| {
                if repeatable(event.key) {
                    self.repeat = now.checked_add(500).map(|deadline| (event.key, deadline));
                }
                emit(event);
            },
        );
        Ok(())
    }

    /// Emit at most one repeat, then wait at least 33 ms. There is no burst
    /// to catch up after a delayed worker. The caller publishes value=2.
    pub fn repeat_at(&mut self, now: u64, mut emit: impl FnMut(KeyEvent)) -> bool {
        let Some((key, deadline)) = self.repeat else {
            return false;
        };
        if now < deadline {
            return false;
        }
        self.repeat = now.checked_add(33).map(|deadline| (key, deadline));
        emit(KeyEvent {
            key,
            action: KeyAction::Pressed,
        });
        true
    }

    /// Release every mapped key when this interface is lost. Also reset the
    /// destination's layout to discard dead accents and modifier state.
    pub fn reset(&mut self, mut emit: impl FnMut(KeyEvent)) {
        self.repeat = None;
        let changes = self.keyboard.reset();
        transitions(
            changes.previous,
            changes.current,
            KeyAction::Released,
            &mut emit,
        );
    }
}

fn transitions(
    from: KeyboardReport,
    to: KeyboardReport,
    action: KeyAction,
    emit: &mut impl FnMut(KeyEvent),
) {
    let mut seen = [None; 14]; // Eight modifier usages and six ordinary usages.
    for (index, usage) in from.usages().enumerate() {
        let Some(key) = key_code(usage) else {
            continue;
        };
        if seen.contains(&Some(key)) || to.usages().any(|usage| key_code(usage) == Some(key)) {
            continue;
        }
        if let Some(entry) = seen.get_mut(index) {
            *entry = Some(key);
        }
        emit(KeyEvent { key, action });
    }
}

fn repeatable(key: KeyCode) -> bool {
    !matches!(
        key,
        KeyCode::LeftControl
            | KeyCode::RightControl
            | KeyCode::LeftShift
            | KeyCode::RightShift
            | KeyCode::LeftAlt
            | KeyCode::RightAlt
            | KeyCode::LeftMeta
            | KeyCode::RightMeta
            | KeyCode::CapsLock
            | KeyCode::NumLock
            | KeyCode::ScrollLock
            | KeyCode::Pause
            | KeyCode::PrintScreen
            | KeyCode::Escape
    )
}
