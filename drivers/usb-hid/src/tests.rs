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
