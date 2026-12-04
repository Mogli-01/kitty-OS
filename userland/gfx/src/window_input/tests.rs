use super::*;
use KeyState::{Pressed as P, Released as U, Repeated as R};

fn key(f: &mut KeyboardFocus<u32>, code: K, state: KeyState) -> KeyRoute<u32> {
    f.push(code as u16, state).unwrap()
}
fn delivered(route: KeyRoute<u32>, target: u32, code: K, state: KeyState, modifiers: u32) {
    assert_eq!(
        route,
        KeyRoute::Application {
            target,
            code: code as u16,
            state,
            modifiers
        }
    );
}
#[test]
fn unpaired_keys_are_ignored_and_duplicate_presses_become_repeats() {
    let mut f = KeyboardFocus::new();
    assert_eq!(key(&mut f, K::A, P), KeyRoute::Ignored);
    f.set_focus(Some(1)).unwrap();
    assert_eq!(key(&mut f, K::A, R), KeyRoute::Ignored);
    assert_eq!(key(&mut f, K::A, U), KeyRoute::Ignored);
    assert_eq!(key(&mut f, K::B, R), KeyRoute::Ignored);
    assert_eq!(key(&mut f, K::B, P), KeyRoute::Ignored);
    assert_eq!(key(&mut f, K::B, U), KeyRoute::Ignored);
    delivered(key(&mut f, K::A, P), 1, K::A, P, 0);
    delivered(key(&mut f, K::A, P), 1, K::A, R, 0);
    delivered(key(&mut f, K::A, R), 1, K::A, R, 0);
    delivered(key(&mut f, K::A, U), 1, K::A, U, 0);
    assert_eq!(key(&mut f, K::A, U), KeyRoute::Ignored);
}
#[test]
fn focus_change_suppresses_held_keys_and_old_modifiers_even_when_switching_back() {
    let mut f = KeyboardFocus::new();
    f.set_focus(Some(1)).unwrap();
    key(&mut f, K::LeftShift, P);
    delivered(key(&mut f, K::A, P), 1, K::A, P, LEFT_SHIFT);
    assert_eq!(
        f.set_focus(Some(2)).unwrap(),
        FocusChange {
            previous: Some(1),
            current: Some(2)
        }
    );
    assert_eq!(key(&mut f, K::A, R), KeyRoute::Ignored);
    assert_eq!(key(&mut f, K::LeftShift, P), KeyRoute::Ignored);
    delivered(key(&mut f, K::B, P), 2, K::B, P, 0);
    f.set_focus(Some(1)).unwrap();
    assert_eq!(key(&mut f, K::A, R), KeyRoute::Ignored);
    assert_eq!(key(&mut f, K::A, U), KeyRoute::Ignored);
    assert_eq!(key(&mut f, K::B, U), KeyRoute::Ignored);
    assert_eq!(key(&mut f, K::LeftShift, U), KeyRoute::Ignored);
    delivered(key(&mut f, K::LeftShift, P), 1, K::LeftShift, P, LEFT_SHIFT);
    delivered(key(&mut f, K::A, P), 1, K::A, P, LEFT_SHIFT);
    f.set_focus(Some(1)).unwrap();
    delivered(key(&mut f, K::A, R), 1, K::A, R, LEFT_SHIFT);
}
#[test]
fn modifier_mask_tracks_each_new_press_and_release_independently() {
    let mut f = KeyboardFocus::new();
    f.set_focus(Some(1)).unwrap();
    let keys = [
        K::LeftShift,
        K::RightShift,
        K::LeftControl,
        K::RightControl,
        K::LeftAlt,
        K::RightAlt,
        K::LeftMeta,
        K::RightMeta,
    ];
    let mut mask = 0;
    for (bit, k) in keys.into_iter().enumerate() {
        mask |= 1 << bit;
        delivered(key(&mut f, k, P), 1, k, P, mask);
    }
    for (bit, k) in keys.into_iter().enumerate() {
        mask &= !(1 << bit);
        delivered(key(&mut f, k, U), 1, k, U, mask);
    }
}
#[test]
fn secure_attention_uses_all_physical_control_alt_combinations_and_blocks_ui_input() {
    for ctrl in [K::LeftControl, K::RightControl] {
        for alt in [K::LeftAlt, K::RightAlt] {
            let mut f = KeyboardFocus::new();
            f.set_focus(Some(1)).unwrap();
            key(&mut f, ctrl, P);
            f.set_focus(Some(2)).unwrap();
            key(&mut f, alt, P);
            assert_eq!(
                key(&mut f, K::Delete, P),
                KeyRoute::SecureAttention { previous: Some(2) }
            );
            assert!(f.trusted_ui_active());
            assert_eq!(f.focused(), None);
            assert_eq!(f.set_focus(Some(3)), Err(InputError::TrustedUiActive));
            for k in [K::A, K::Tab, K::Delete, ctrl, alt] {
                assert_eq!(key(&mut f, k, R), KeyRoute::Ignored);
            }
            assert_eq!(
                f.close_trusted_ui(Some(3)).unwrap(),
                FocusChange {
                    previous: None,
                    current: Some(3)
                }
            );
            assert_eq!(key(&mut f, K::Delete, R), KeyRoute::Ignored);
            assert_eq!(key(&mut f, K::Delete, U), KeyRoute::Ignored);
            assert_eq!(key(&mut f, K::A, U), KeyRoute::Ignored);
            assert_eq!(key(&mut f, ctrl, U), KeyRoute::Ignored);
            assert_eq!(key(&mut f, alt, U), KeyRoute::Ignored);
            delivered(key(&mut f, K::Delete, P), 3, K::Delete, P, 0);
        }
    }
}
#[test]
fn alt_tab_revokes_focus_and_swallows_release_even_after_alt_is_released() {
    for alt in [K::LeftAlt, K::RightAlt] {
        let mut f = KeyboardFocus::new();
        f.set_focus(Some(1)).unwrap();
        key(&mut f, alt, P);
        assert_eq!(
            key(&mut f, K::Tab, P),
            KeyRoute::NextWindow { previous: Some(1) }
        );
        assert_eq!(f.focused(), None);
        f.set_focus(Some(2)).unwrap();
        assert_eq!(key(&mut f, K::Tab, R), KeyRoute::Ignored);
        assert_eq!(key(&mut f, alt, U), KeyRoute::Ignored);
        assert_eq!(key(&mut f, K::Tab, U), KeyRoute::Ignored);
        delivered(key(&mut f, K::Tab, P), 2, K::Tab, P, 0);
    }
}
#[test]
fn shortcuts_can_take_over_an_already_held_normal_key_without_stuck_client_keys() {
    let mut f = KeyboardFocus::new();
    f.set_focus(Some(1)).unwrap();
    delivered(key(&mut f, K::Delete, P), 1, K::Delete, P, 0);
    key(&mut f, K::LeftAlt, P);
    key(&mut f, K::RightControl, P);
    assert_eq!(
        key(&mut f, K::Delete, R),
        KeyRoute::SecureAttention { previous: Some(1) }
    );
    f.close_trusted_ui(Some(1)).unwrap();
    for k in [K::Delete, K::LeftAlt, K::RightControl] {
        key(&mut f, k, U);
    }
    delivered(key(&mut f, K::Tab, P), 1, K::Tab, P, 0);
    key(&mut f, K::LeftAlt, P);
    assert_eq!(
        key(&mut f, K::Tab, R),
        KeyRoute::NextWindow { previous: Some(1) }
    );
    assert_eq!(f.focused(), None);
}
#[test]
fn loss_revokes_focus_and_requires_release_before_rearming_every_code() {
    let mut f = KeyboardFocus::new();
    f.set_focus(Some(1)).unwrap();
    key(&mut f, K::A, P);
    assert_eq!(
        f.lost(),
        FocusChange {
            previous: Some(1),
            current: None
        }
    );
    f.set_focus(Some(2)).unwrap();
    for code in 0..KEYS as u16 {
        assert_eq!(f.push(code, R), Ok(KeyRoute::Ignored));
        assert_eq!(f.push(code, P), Ok(KeyRoute::Ignored));
        assert_eq!(f.push(code, U), Ok(KeyRoute::Ignored));
    }
    delivered(key(&mut f, K::A, P), 2, K::A, P, 0);
    assert_eq!(
        f.close_trusted_ui(Some(3)),
        Err(InputError::TrustedUiInactive)
    );
    for code in [256, 511, u16::MAX] {
        assert_eq!(f.push(code, P), Err(InputError::CodeOutOfRange));
    }
    delivered(key(&mut f, K::A, U), 2, K::A, U, 0);
}

#[test]
fn input_loss_keeps_trusted_ui_open_and_quarantines_keys_pressed_during_it() {
    let mut f = KeyboardFocus::new();
    f.set_focus(Some(1)).unwrap();
    key(&mut f, K::LeftControl, P);
    key(&mut f, K::RightAlt, P);
    assert_eq!(
        key(&mut f, K::Delete, P),
        KeyRoute::SecureAttention { previous: Some(1) }
    );
    assert_eq!(
        f.lost(),
        FocusChange {
            previous: None,
            current: None
        }
    );
    assert!(f.trusted_ui_active());
    assert_eq!(f.set_focus(Some(2)), Err(InputError::TrustedUiActive));
    assert_eq!(key(&mut f, K::B, P), KeyRoute::Ignored);
    f.close_trusted_ui(Some(2)).unwrap();
    assert_eq!(key(&mut f, K::B, R), KeyRoute::Ignored);
    assert_eq!(key(&mut f, K::B, U), KeyRoute::Ignored);
    assert_eq!(key(&mut f, K::Delete, U), KeyRoute::Ignored);
    delivered(key(&mut f, K::B, P), 2, K::B, P, 0);
}

#[test]
fn unpaired_or_quarantined_tab_cannot_select_another_window() {
    let mut f = KeyboardFocus::new();
    f.set_focus(Some(1)).unwrap();
    key(&mut f, K::LeftAlt, P);
    assert_eq!(key(&mut f, K::Tab, R), KeyRoute::Ignored);
    assert_eq!(f.focused(), Some(1));
    key(&mut f, K::Tab, U);
    f.lost();
    f.set_focus(Some(2)).unwrap();
    key(&mut f, K::LeftAlt, P);
    assert_eq!(key(&mut f, K::Tab, P), KeyRoute::Ignored);
    assert_eq!(f.focused(), Some(2));
    key(&mut f, K::Tab, U);
    assert_eq!(
        key(&mut f, K::Tab, P),
        KeyRoute::NextWindow { previous: Some(2) }
    );
}

#[test]
fn queued_before_focus_keys_only_update_physical_state_and_secure_attention() {
    let mut f = KeyboardFocus::new();
    f.set_focus(Some(1)).unwrap();
    assert_eq!(
        f.push_before_focus(K::LeftAlt as u16, P),
        Ok(KeyRoute::Ignored)
    );
    assert_eq!(f.push_before_focus(K::Tab as u16, P), Ok(KeyRoute::Ignored));
    assert_eq!(f.focused(), Some(1));
    assert_eq!(
        f.push_before_focus(K::RightControl as u16, P),
        Ok(KeyRoute::Ignored)
    );
    assert_eq!(
        f.push_before_focus(K::Delete as u16, P),
        Ok(KeyRoute::SecureAttention { previous: Some(1) })
    );
}
