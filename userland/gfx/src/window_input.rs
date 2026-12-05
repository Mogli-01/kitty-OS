//! Keyboard isolation for compositor-selected targets. No client can set focus.
pub mod pointer;

use crate::window_protocol::KeyState;
use kitty_ps2::KeyCode as K;

pub const LEFT_SHIFT: u32 = 1 << 0;
pub const RIGHT_SHIFT: u32 = 1 << 1;
pub const LEFT_CONTROL: u32 = 1 << 2;
pub const RIGHT_CONTROL: u32 = 1 << 3;
pub const LEFT_ALT: u32 = 1 << 4;
pub const RIGHT_ALT: u32 = 1 << 5;
pub const LEFT_META: u32 = 1 << 6;
pub const RIGHT_META: u32 = 1 << 7;
const KEYS: usize = 256;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FocusChange<T> {
    pub previous: Option<T>,
    pub current: Option<T>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeyRoute<T> {
    Ignored,
    Application {
        target: T,
        code: u16,
        state: KeyState,
        modifiers: u32,
    },
    NextWindow {
        previous: Option<T>,
    },
    SecureAttention {
        previous: Option<T>,
    },
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InputError {
    CodeOutOfRange,
    TrustedUiInactive,
    TrustedUiActive,
}
#[derive(Default)]
struct Keys([u64; KEYS / 64]);
impl Keys {
    fn contains(&self, code: u16) -> bool {
        self.0[usize::from(code) / 64] & (1 << (code % 64)) != 0
    }
    fn set(&mut self, code: u16, pressed: bool) {
        let word = &mut self.0[usize::from(code) / 64];
        let bit = 1 << (code % 64);
        if pressed {
            *word |= bit;
        } else {
            *word &= !bit;
        }
    }
}

/// Feed physical KEY records before layout translation. Targets must include
/// client identity and the window generation, selected by trusted compositor
/// policy. The caller emits FOCUS 0/1 from returned transitions, resets each
/// destination's layout/dead-key state and closes clients on enqueue failure.
/// Pointer capture and trusted UI rendering remain the compositor's job.
pub struct KeyboardFocus<T> {
    focus: Option<T>,
    physical: Keys,
    admitted: Keys,
    quarantine: Keys,
    trusted_ui: bool,
    tab_reserved: bool,
    delete_reserved: bool,
}
impl<T: Copy + Eq> Default for KeyboardFocus<T> {
    fn default() -> Self {
        Self::new()
    }
}
impl<T: Copy + Eq> KeyboardFocus<T> {
    pub const fn new() -> Self {
        Self {
            focus: None,
            physical: Keys([0; 4]),
            admitted: Keys([0; 4]),
            quarantine: Keys([0; 4]),
            trusted_ui: false,
            tab_reserved: false,
            delete_reserved: false,
        }
    }
    pub fn focused(&self) -> Option<T> {
        self.focus
    }
    pub fn trusted_ui_active(&self) -> bool {
        self.trusted_ui
    }

    /// Only call after applying the D-077 focus policy, never for a client
    /// request. An unchanged target preserves its current held-key state.
    pub fn set_focus(&mut self, target: Option<T>) -> Result<FocusChange<T>, InputError> {
        if self.trusted_ui {
            return Err(InputError::TrustedUiActive);
        }
        Ok(self.transition(target))
    }
    fn transition(&mut self, target: Option<T>) -> FocusChange<T> {
        let previous = self.focus;
        if previous != target {
            self.admitted = Keys::default();
        }
        self.focus = target;
        FocusChange {
            previous,
            current: target,
        }
    }
    /// A user action in trusted UI chooses a still-live target (or none).
    /// Held keys from that UI remain excluded until release and a fresh press.
    pub fn close_trusted_ui(&mut self, target: Option<T>) -> Result<FocusChange<T>, InputError> {
        if !self.trusted_ui {
            return Err(InputError::TrustedUiInactive);
        }
        self.trusted_ui = false;
        Ok(self.transition(target))
    }
    /// On KIND_LOST, revoke focus and quarantine every code until a release.
    /// Missing press/release records cannot become fresh input in another app.
    pub fn lost(&mut self) -> FocusChange<T> {
        self.physical = Keys::default();
        self.admitted = Keys::default();
        self.quarantine = Keys([u64::MAX; 4]);
        self.tab_reserved = false;
        self.delete_reserved = false;
        self.transition(None)
    }
    pub fn push(&mut self, code: u16, state: KeyState) -> Result<KeyRoute<T>, InputError> {
        self.push_filtered(code, state, true)
    }
    /// Update physical keys queued before the focus boundary. Only secure
    /// attention may escape this filter; no app delivery or Alt+Tab replay.
    pub fn push_before_focus(
        &mut self,
        code: u16,
        state: KeyState,
    ) -> Result<KeyRoute<T>, InputError> {
        self.push_filtered(code, state, false)
    }
    fn push_filtered(
        &mut self,
        code: u16,
        state: KeyState,
        admit: bool,
    ) -> Result<KeyRoute<T>, InputError> {
        if usize::from(code) >= KEYS {
            return Err(InputError::CodeOutOfRange);
        }
        let was_down = self.physical.contains(code);
        let down = state != KeyState::Released;
        self.physical.set(code, down);
        let reserved = (code == K::Tab as u16 && self.tab_reserved)
            || (code == K::Delete as u16 && self.delete_reserved);
        if !down {
            self.quarantine.set(code, false);
            if code == K::Tab as u16 {
                self.tab_reserved = false;
            }
            if code == K::Delete as u16 {
                self.delete_reserved = false;
            }
        }
        if down && !self.trusted_ui && !reserved {
            let control = self.physical.contains(K::LeftControl as u16)
                || self.physical.contains(K::RightControl as u16);
            let alt = self.physical.contains(K::LeftAlt as u16)
                || self.physical.contains(K::RightAlt as u16);
            if code == K::Delete as u16 && control && alt {
                self.delete_reserved = true;
                self.trusted_ui = true;
                let previous = self.transition(None).previous;
                return Ok(KeyRoute::SecureAttention { previous });
            }
            if code == K::Tab as u16 && alt {
                self.tab_reserved = true;
                let fresh = state == KeyState::Pressed && !was_down;
                if !admit
                    || self.quarantine.contains(code)
                    || (!fresh && !self.admitted.contains(code))
                {
                    return Ok(KeyRoute::Ignored);
                }
                let previous = self.transition(None).previous;
                return Ok(KeyRoute::NextWindow { previous });
            }
        }
        let admitted = self.admitted.contains(code);
        if !admit || self.trusted_ui || reserved || self.quarantine.contains(code) {
            self.admitted.set(code, false);
            return Ok(KeyRoute::Ignored);
        }
        if down && state == KeyState::Pressed && !was_down && self.focus.is_some() {
            self.admitted.set(code, true);
        } else if !admitted {
            return Ok(KeyRoute::Ignored);
        }
        if !down {
            self.admitted.set(code, false);
        }
        let Some(target) = self.focus else {
            return Ok(KeyRoute::Ignored);
        };
        let modifiers = self.modifiers();
        let state = if down && was_down {
            KeyState::Repeated
        } else {
            state
        };
        Ok(KeyRoute::Application {
            target,
            code,
            state,
            modifiers,
        })
    }
    fn modifiers(&self) -> u32 {
        [
            K::LeftShift,
            K::RightShift,
            K::LeftControl,
            K::RightControl,
            K::LeftAlt,
            K::RightAlt,
            K::LeftMeta,
            K::RightMeta,
        ]
        .iter()
        .enumerate()
        .fold(0, |mask, (bit, key)| {
            mask | (u32::from(self.admitted.contains(*key as u16)) << bit)
        })
    }
}
#[cfg(test)]
mod tests;
