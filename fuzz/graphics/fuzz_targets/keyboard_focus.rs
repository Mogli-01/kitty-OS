#![no_main]
use kitty_gfx::window_input::{InputError, KeyRoute, KeyboardFocus};
use kitty_gfx::window_protocol::KeyState;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let mut focus = KeyboardFocus::<u8>::new();
    let mut seen = [false; 256];
    for chunk in data.as_chunks::<4>().0.iter().take(1024) {
        let before = focus.focused();
        let target = (chunk[1] % 5 != 0).then_some(chunk[1] % 5);
        match chunk[0] % 6 {
            0 => {
                if focus.set_focus(target).is_ok() {
                    if before != target {
                        seen.fill(false);
                    }
                } else {
                    assert!(focus.trusted_ui_active());
                }
            }
            1 => {
                if focus.close_trusted_ui(target).is_ok() {
                    seen.fill(false);
                } else {
                    assert!(!focus.trusted_ui_active());
                }
            }
            2 => {
                focus.lost();
                seen.fill(false);
            }
            _ => {
                let code = u16::from_le_bytes([chunk[1], chunk[2]]);
                let state = match chunk[3] % 3 {
                    0 => KeyState::Released,
                    1 => KeyState::Pressed,
                    _ => KeyState::Repeated,
                };
                match focus.push(code, state) {
                    Ok(KeyRoute::Application {
                        target,
                        code: routed,
                        state,
                        modifiers,
                    }) => {
                        assert!(!focus.trusted_ui_active());
                        assert_eq!(Some(target), before);
                        assert_eq!(routed, code);
                        assert_eq!(modifiers & !0xff, 0);
                        let held = &mut seen[usize::from(code)];
                        match state {
                            KeyState::Pressed => {
                                assert!(!*held);
                                *held = true;
                            }
                            KeyState::Repeated => assert!(*held),
                            KeyState::Released => {
                                assert!(*held);
                                *held = false;
                            }
                        }
                    }
                    Ok(KeyRoute::NextWindow { previous }) => {
                        assert_eq!(previous, before);
                        assert_eq!(focus.focused(), None);
                        assert!(!focus.trusted_ui_active());
                        seen.fill(false);
                    }
                    Ok(KeyRoute::SecureAttention { previous }) => {
                        assert_eq!(previous, before);
                        assert_eq!(focus.focused(), None);
                        assert!(focus.trusted_ui_active());
                        seen.fill(false);
                    }
                    Ok(KeyRoute::Ignored) => {}
                    Err(InputError::CodeOutOfRange) => assert!(code >= 256),
                    Err(_) => panic!("unexpected key error"),
                }
            }
        }
    }
});
