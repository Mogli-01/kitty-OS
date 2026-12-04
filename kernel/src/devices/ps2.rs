use crate::arch::irq::{self, Vector};
use crate::arch::legacy::{self, LegacyDevice, LegacyPorts};
use crate::input::{self, KIND_KEY, KIND_LOST, KIND_MOUSE};
use crate::kprintln;
use crate::sync::IrqSpinLock;
use kitty_ps2::mouse::MouseReport;
use kitty_ps2::{ControllerError, InputEvent, KeyAction, PortugueseKeyboard, Ps2Input};

const KEYBOARD_IRQ: u8 = 1;
const AUXILIARY_IRQ: u8 = 12;
static DEVICES: IrqSpinLock<Option<Ps2Input<LegacyPorts>>> = IrqSpinLock::new(None);

#[derive(Default)]
struct KeyboardState {
    layout: PortugueseKeyboard,
    pressed: u128,
}

impl KeyboardState {
    fn key_value(&mut self, code: u16, action: KeyAction) -> u32 {
        let bit = 1_u128.checked_shl(u32::from(code)).unwrap_or(0);
        match action {
            KeyAction::Pressed => {
                let repeated = self.pressed & bit != 0;
                self.pressed |= bit;
                if repeated { 2 } else { 1 }
            }
            KeyAction::Released => {
                self.pressed &= !bit;
                0
            }
            KeyAction::Tapped => 1,
        }
    }
}

fn on_keyboard_irq(_: Vector) {
    on_interrupt(KEYBOARD_IRQ);
}

fn on_auxiliary_irq(_: Vector) {
    on_interrupt(AUXILIARY_IRQ);
}

fn on_interrupt(_line: u8) {
    let mut state = DEVICES.lock();
    let Some(devices) = state.as_mut() else {
        return;
    };
    // The status byte determines the source because both IRQs share DATA.
    devices.on_interrupt();

    let event = devices.next_input();
    drop(state);
    let Some(event) = event else {
        return;
    };
    #[cfg(feature = "selftest-ps2-input")]
    log_test_event(_line, event);

    static KEYBOARD: IrqSpinLock<Option<KeyboardState>> = IrqSpinLock::new(None);
    match event {
        InputEvent::Key(key) => {
            let code = key.key as u16;
            let (text, value) = {
                let mut state = KEYBOARD.lock();
                let keyboard = state.get_or_insert_with(KeyboardState::default);
                (
                    keyboard.layout.push(event),
                    keyboard.key_value(code, key.action),
                )
            };
            let text = text.as_ref().map_or(&[][..], |text| text.as_bytes());
            let event = input::InputEvent {
                kind: KIND_KEY,
                time_ns: crate::time::monotonic_ns().unwrap_or(0),
                code,
                value,
                ..input::InputEvent::default()
            };
            input::push_key(event, text);
            if key.action == KeyAction::Tapped {
                input::push_key(input::InputEvent { value: 0, ..event }, &[]);
            }
            #[cfg(feature = "selftest-ps2-input")]
            if !text.is_empty() {
                crate::console::debug_print(format_args!("[kbd-test] text {:02x?}\n", text));
            }
        }
        InputEvent::Mouse(report) => input::push(mouse_event(report)),
        InputEvent::Lost => {
            *KEYBOARD.lock() = None;
            input::push(input::InputEvent {
                kind: KIND_LOST,
                time_ns: crate::time::monotonic_ns().unwrap_or(0),
                ..input::InputEvent::default()
            });
        }
    }
}

fn mouse_event(report: MouseReport) -> input::InputEvent {
    input::InputEvent {
        kind: KIND_MOUSE,
        time_ns: crate::time::monotonic_ns().unwrap_or(0),
        value: u32::from(report.buttons.left)
            | (u32::from(report.buttons.right) << 1)
            | (u32::from(report.buttons.middle) << 2),
        dx: i32::from(report.delta_x.unwrap_or_default()),
        // The decoder uses screen coordinates. INPUT preserves positive-up Y.
        dy: -i32::from(report.delta_y.unwrap_or_default()),
        ..input::InputEvent::default()
    }
}

#[cfg(feature = "selftest-ps2-input")]
fn log_test_event(line: u8, event: InputEvent) {
    match event {
        InputEvent::Key(event) => crate::console::debug_print(format_args!(
            "[kbd-test] {:?} {:?}\n",
            event.key, event.action
        )),
        InputEvent::Mouse(report) => crate::console::debug_print(format_args!(
            "[mouse-test] IRQ{line} dx={:?} dy={:?} left={} right={} middle={}\n",
            report.delta_x,
            report.delta_y,
            report.buttons.left,
            report.buttons.right,
            report.buttons.middle
        )),
        InputEvent::Lost => {
            crate::console::debug_print(format_args!(
                "[kbd-test] input lost\n[mouse-test] input lost\n"
            ));
        }
    }
}

pub(super) fn init() {
    let Some(ports) = legacy::claim(LegacyDevice::I8042) else {
        kprintln!("[kbd] i8042 ports unavailable");
        return;
    };
    let mut devices = match Ps2Input::initialize(ports) {
        Ok(devices) => devices,
        Err(error) => {
            kprintln!("[kbd] i8042 initialization failed: {:?}", error);
            return;
        }
    };
    let mut mouse_ready = match devices.initialize_mouse() {
        Ok(()) => true,
        Err(ControllerError::KeyboardRestoreFailed) => {
            let _ = devices.stop();
            kprintln!("[ps2] controller recovery failed");
            return;
        }
        Err(error) => {
            kprintln!("[mouse] AUX not enabled: {:?}", error);
            false
        }
    };

    *DEVICES.lock() = Some(devices);
    if let Err(error) = irq::register_isa(KEYBOARD_IRQ, on_keyboard_irq) {
        stop_controller();
        kprintln!("[kbd] IRQ1 registration failed: {:?}", error);
        return;
    }
    if mouse_ready && let Err(error) = irq::register_isa(AUXILIARY_IRQ, on_auxiliary_irq) {
        kprintln!("[mouse] IRQ12 registration failed: {:?}", error);
        let stopped = DEVICES
            .lock()
            .as_mut()
            .is_some_and(|devices| devices.stop_mouse().is_ok());
        if !stopped {
            let _ = irq::unregister_isa(KEYBOARD_IRQ);
            stop_controller();
            kprintln!("[ps2] controller recovery failed");
            return;
        }
        mouse_ready = false;
    }

    kprintln!("[kbd] PS/2 keyboard ready on IRQ1");
    if mouse_ready {
        kprintln!("[mouse] PS/2 mouse ready on IRQ12");
    }
}

fn stop_controller() {
    let devices = DEVICES.lock().take();
    if let Some(devices) = devices {
        let _ = devices.stop();
    }
}
