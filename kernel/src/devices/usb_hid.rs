//! Per-interface USB HID delivery through the kernel's INPUT routing policy.

use crate::input::{self, KIND_KEY, KIND_MOUSE};
use kitty_ps2::{InputEvent, KeyAction, KeyEvent, PortugueseKeyboard};
use kitty_usb_hid::{KeyboardInput, MouseReport, ReportError};

/// Keep one instance for each enumerated keyboard interface.
#[derive(Default)]
pub struct Keyboard {
    decoder: KeyboardInput,
    layout: PortugueseKeyboard,
}

impl Keyboard {
    pub fn report(&mut self, bytes: &[u8]) -> Result<(), ReportError> {
        let Self { decoder, layout } = self;
        decoder.update(bytes, |key| publish_key(layout, key))
    }

    /// Releases the interface's keys and discards any pending dead accent.
    pub fn disconnect(&mut self) {
        let Self { decoder, layout } = self;
        decoder.reset(|key| publish_key(layout, key));
        *layout = PortugueseKeyboard::default();
    }
}

fn publish_key(layout: &mut PortugueseKeyboard, key: KeyEvent) {
    let text = layout.push(InputEvent::Key(key));
    let text = text.as_ref().map_or(&[][..], |bytes| bytes.as_bytes());
    input::push_key(
        input::InputEvent {
            kind: KIND_KEY,
            code: key.key as u16,
            value: u32::from(key.action == KeyAction::Pressed),
            ..input::InputEvent::default()
        },
        text,
    );
    #[cfg(any(
        all(feature = "qemu-exit", feature = "selftest-usb-hid"),
        feature = "selftest-usb-input"
    ))]
    crate::console::debug_print(format_args!(
        "[usb-input-test] {:?} {:?} text {:02x?}\n",
        key.key, key.action, text
    ));
}

pub fn mouse_report(bytes: &[u8]) -> Result<(), ReportError> {
    let report = MouseReport::decode(bytes)?;
    input::push(input::InputEvent {
        kind: KIND_MOUSE,
        value: u32::from(report.buttons),
        dx: i32::from(report.dx),
        // HID has positive-down Y; INPUT uses positive-up Y. Widen first,
        // so the most negative signed byte is also representable after negation.
        dy: -i32::from(report.dy),
        ..input::InputEvent::default()
    });
    #[cfg(any(
        all(feature = "qemu-exit", feature = "selftest-usb-hid"),
        feature = "selftest-usb-input"
    ))]
    crate::console::debug_print(format_args!(
        "[usb-input-test] mouse buttons={} dx={} dy={}\n",
        report.buttons,
        i32::from(report.dx),
        -i32::from(report.dy)
    ));
    Ok(())
}

pub fn mouse_disconnect() {
    input::push(input::InputEvent {
        kind: KIND_MOUSE,
        ..input::InputEvent::default()
    });
    #[cfg(feature = "selftest-usb-input")]
    crate::console::debug_print(format_args!(
        "[usb-input-test] mouse disconnected: buttons released\n"
    ));
}
