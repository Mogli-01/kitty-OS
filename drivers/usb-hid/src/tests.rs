use super::*;

#[test]
fn keyboard_reports_transitions_for_modifiers_and_keys() {
    let mut keyboard = Keyboard::default();
    let first = keyboard.update(&[0x01, 0, 4, 5, 0, 0, 0, 0]).unwrap();
    assert!(first.pressed().eq([0xe0, 4, 5]));
    assert_eq!(first.released().next(), None);

    let second = keyboard.update(&[0x10, 0, 5, 6, 0, 0, 0, 0]).unwrap();
    assert!(second.pressed().eq([0xe4, 6]));
    assert!(second.released().eq([0xe0, 4]));
    assert!(keyboard.reset().released().eq([0xe4, 5, 6]));
    assert_eq!(keyboard.reset().released().next(), None);
}

#[test]
fn reordering_and_duplicates_do_not_change_held_keys() {
    let mut keyboard = Keyboard::default();
    let first = keyboard.update(&[0, 0, 4, 5, 4, 6, 0, 0]).unwrap();
    assert!(first.pressed().eq([4, 5, 6]));
    let same = keyboard.update(&[0, 0, 0, 6, 5, 4, 4, 6]).unwrap();
    assert_eq!(same.pressed().next(), None);
    assert_eq!(same.released().next(), None);
}

#[test]
fn unreliable_or_malformed_reports_preserve_the_snapshot() {
    let mut keyboard = Keyboard::default();
    keyboard.update(&[0x01, 0, 4, 0, 0, 0, 0, 0]).unwrap();
    for code in 1..=3 {
        assert_eq!(
            keyboard.update(&[0, 0, 0, code, 0, 0, 0, 0]),
            Err(ReportError::UnreliableKeys)
        );
    }
    assert_eq!(keyboard.update(&[0; 7]), Err(ReportError::Length));
    assert_eq!(keyboard.update(&[0; 9]), Err(ReportError::Length));
    assert_eq!(
        keyboard.update(&[0, 0, 0xe0, 0, 0, 0, 0, 0]),
        Err(ReportError::ModifierInArray)
    );
    let recovered = keyboard.update(&[0; KEYBOARD_BYTES]).unwrap();
    assert!(recovered.released().eq([0xe0, 4]));
}

#[test]
fn mouse_reports_use_signed_axes_and_ignore_padding() {
    let expected = Ok(MouseReport {
        buttons: 5,
        dx: -126,
        dy: 127,
    });
    assert_eq!(MouseReport::decode(&[0x85, 0x82, 0x7f]), expected);
    assert_eq!(MouseReport::decode(&[0x85, 0x82, 0x7f, 0xff]), expected);
    assert_eq!(MouseReport::decode(&[0, 0]), Err(ReportError::Length));
    assert_eq!(MouseReport::decode(&[]), Err(ReportError::Length));
}

#[test]
fn physical_key_mapping_covers_boot_positions_and_all_modifiers() {
    use kitty_ps2::KeyCode as K;
    for (usage, key) in [
        (4, K::A),
        (29, K::Z),
        (30, K::Digit1),
        (39, K::Digit0),
        (0x28, K::Enter),
        (0x32, K::Backslash),
        (0x33, K::Semicolon),
        (0x64, K::IsoExtra),
        (0x65, K::Menu),
        (0xe0, K::LeftControl),
        (0xe7, K::RightMeta),
    ] {
        assert_eq!(key_code(usage), Some(key));
    }
    for usage in 0..=255 {
        assert_eq!(
            key_code(usage).is_some(),
            matches!(usage, 4..=0x65 | 0xe0..=0xe7)
        );
    }
}

#[test]
fn mapped_transitions_are_ordered_and_aliases_do_not_release_held_keys() {
    use kitty_ps2::{KeyAction as A, KeyCode as K};
    let mut keyboard = KeyboardInput::default();
    let mut events = [None; 16];
    let mut count = 0;
    {
        let mut emit = |key: kitty_ps2::KeyEvent| {
            events[count] = Some((key.key, key.action));
            count += 1;
        };
        keyboard
            .update(&[2, 0, 4, 0x31, 0x32, 0, 0, 0], &mut emit)
            .unwrap();
        keyboard
            .update(&[2, 0, 0x32, 4, 0, 0, 0, 0], &mut emit)
            .unwrap();
        keyboard
            .update(&[0, 0, 0x31, 0, 0, 0, 0, 0], &mut emit)
            .unwrap();
        keyboard.reset(&mut emit);
        keyboard.reset(&mut emit);
    }
    assert_eq!(
        &events[..count],
        &[
            Some((K::LeftShift, A::Pressed)),
            Some((K::A, A::Pressed)),
            Some((K::Backslash, A::Pressed)),
            Some((K::LeftShift, A::Released)),
            Some((K::A, A::Released)),
            Some((K::Backslash, A::Released))
        ]
    );
}

#[test]
fn a_bad_report_cannot_mutate_mapped_keys_or_emit_partial_events() {
    use kitty_ps2::{KeyAction as A, KeyCode as K};
    let mut keyboard = KeyboardInput::default();
    keyboard.update(&[1, 0, 4, 0, 0, 0, 0, 0], |_| {}).unwrap();
    for bytes in [
        &[0; 7][..],
        &[0, 0, 1, 0, 0, 0, 0, 0][..],
        &[0, 0, 0xe0, 0, 0, 0, 0, 0][..],
    ] {
        assert!(
            keyboard
                .update(bytes, |_| panic!("partial transition"))
                .is_err()
        );
    }
    let mut count = 0;
    keyboard.reset(|key| {
        assert_eq!(
            (key.key, key.action),
            if count == 0 {
                (K::LeftControl, A::Released)
            } else {
                (K::A, A::Released)
            }
        );
        count += 1;
    });
    assert_eq!(count, 2);
}

#[test]
fn mapped_usb_keys_use_the_existing_portuguese_layout() {
    use kitty_ps2::{InputEvent, PortugueseKeyboard};
    let mut keyboard = KeyboardInput::default();
    let mut layout = PortugueseKeyboard::default();
    let mut output = [0; 16];
    let mut count = 0;
    let mut emit = |key: kitty_ps2::KeyEvent| {
        if let Some(text) = layout.push(InputEvent::Key(key)) {
            for byte in text.as_bytes() {
                output[count] = *byte;
                count += 1;
            }
        }
    };
    // Acute dead key + E, C-cedilla, and AltGr+2 on an ISO PT-PT keyboard.
    for report in [
        [0, 0, 0x30, 0, 0, 0, 0, 0],
        [0; 8],
        [0, 0, 8, 0, 0, 0, 0, 0],
        [0; 8],
        [0, 0, 0x33, 0, 0, 0, 0, 0],
        [0; 8],
        [0x40, 0, 0x1f, 0, 0, 0, 0, 0],
        [0; 8],
    ] {
        keyboard.update(&report, &mut emit).unwrap();
    }
    assert_eq!(&output[..count], "éç@".as_bytes());
}

#[test]
fn repeats_start_after_delay_and_never_catch_up_in_a_burst() {
    let mut keyboard = KeyboardInput::default();
    keyboard
        .update_at(&[0, 0, 4, 0, 0, 0, 0, 0], 100, |_| {})
        .unwrap();
    keyboard
        .update_at(&[0, 0, 4, 0, 0, 0, 0, 0], 500, |_| panic!("unchanged key"))
        .unwrap();
    assert!(!keyboard.repeat_at(599, |_| panic!("early repeat")));
    let mut count = 0;
    assert!(keyboard.repeat_at(600, |event| {
        assert_eq!(event.key, kitty_ps2::KeyCode::A);
        count += 1;
    }));
    assert!(!keyboard.repeat_at(632, |_| panic!("fast repeat")));
    assert!(keyboard.repeat_at(10_000, |_| count += 1));
    assert!(!keyboard.repeat_at(10_000, |_| panic!("catch-up burst")));
    assert_eq!(count, 2);
}

#[test]
fn releases_disconnects_and_invalid_reports_cancel_repeats() {
    let mut keyboard = KeyboardInput::default();
    for cancel in 0..3 {
        keyboard
            .update_at(&[0, 0, 4, 0, 0, 0, 0, 0], 0, |_| {})
            .unwrap();
        match cancel {
            0 => {
                keyboard.update_at(&[0; 8], 1, |_| {}).unwrap();
            }
            1 => keyboard.reset(|_| {}),
            _ => {
                assert!(keyboard.update_at(&[0; 7], 1, |_| {}).is_err());
            }
        }
        assert!(!keyboard.repeat_at(1000, |_| panic!("cancelled key repeated")));
        keyboard.reset(|_| {});
    }
}

#[test]
fn modifiers_and_locks_do_not_repeat_or_postpone_a_held_key() {
    let mut keyboard = KeyboardInput::default();
    keyboard
        .update_at(&[0, 0, 4, 0, 0, 0, 0, 0], 0, |_| {})
        .unwrap();
    keyboard
        .update_at(&[2, 0, 4, 0, 0, 0, 0, 0], 400, |_| {})
        .unwrap();
    assert!(keyboard.repeat_at(500, |event| assert_eq!(event.key, kitty_ps2::KeyCode::A)));
    keyboard.reset(|_| {});
    for usage in [0, 0x39, 0x47, 0x53, 0x48, 0x46, 0x29] {
        keyboard
            .update_at(&[0xff, 0, usage, 0, 0, 0, 0, 0], 0, |_| {})
            .unwrap();
        assert!(!keyboard.repeat_at(1000, |_| panic!("modifier or lock repeated")));
        keyboard.reset(|_| {});
    }
}

#[test]
fn repeat_deadlines_do_not_wrap() {
    let mut keyboard = KeyboardInput::default();
    keyboard
        .update_at(&[0, 0, 4, 0, 0, 0, 0, 0], u64::MAX, |_| {})
        .unwrap();
    assert!(!keyboard.repeat_at(u64::MAX, |_| panic!("overflow repeated")));
}
