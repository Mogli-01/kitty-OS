use super::*;
use crate::window_input::pointer::{CLICK_GUARD_NS, TrustedArea};

fn raw(s: &mut WindowScene, client: ClientId, id: u32, x: i32, now: u64) -> WindowTarget {
    let t = target(client, id);
    s.insert(t, geometry(x), now).unwrap();
    t
}

#[test]
fn unseen_background_geometry_blocks_hover_and_clicks_then_starts_guard_at_presentation() {
    let mut s = scene();
    let a = s.register_client().unwrap();
    let b = s.register_client().unwrap();
    let at = raw(&mut s, a, 0, 20, 0);
    s.presented(0).unwrap();
    let bt = raw(&mut s, b, 0, 200, 1);
    assert!(!s.input_awaiting_presentation());
    assert!(!s.window(bt).unwrap().metadata.presented);
    let out = s.pointer(mouse(220, 0, OLD), OLD).unwrap();
    assert!(out.pointer.is_none() && out.trusted.is_none());
    let out = s.pointer(mouse(220, 1, OLD + 1), OLD + 1).unwrap();
    assert!(out.gained.is_none() && out.pointer.is_none());
    assert_eq!(s.focused(), Some(at));
    s.presented(2 * OLD).unwrap();
    assert_eq!(s.window(bt).unwrap().metadata.changed_at_ns, 2 * OLD);
    s.pointer(mouse(220, 0, 2 * OLD + 1), 2 * OLD + 1).unwrap();
    let last_guarded = 2 * OLD + CLICK_GUARD_NS - 1;
    assert!(
        s.pointer(mouse(220, 1, last_guarded), last_guarded)
            .unwrap()
            .gained
            .is_none()
    );
    s.pointer(mouse(220, 0, last_guarded + 1), last_guarded + 1)
        .unwrap();
    let t = last_guarded + 2;
    assert_eq!(s.pointer(mouse(220, 1, t), t).unwrap().gained, Some(bt));
    assert!(s.input_awaiting_presentation());
    s.presented(t + 1).unwrap();
    assert_eq!(s.window(bt).unwrap().metadata.changed_at_ns, 2 * OLD); // Click raise keeps its exception.
    s.pointer(mouse(220, 0, t + 2), t + 2).unwrap();
    assert_eq!(
        s.pointer(mouse(220, 1, t + 3), t + 3)
            .unwrap()
            .pointer
            .unwrap()
            .target,
        bt
    );
}

#[test]
fn keyboard_waits_for_visible_focus_and_queued_presses_cannot_be_replayed() {
    let mut s = scene();
    let a = s.register_client().unwrap();
    let at = raw(&mut s, a, 0, 20, 0);
    assert!(s.key(K::A as u16, P, OLD, OLD).unwrap().key.is_none());
    s.presented(2 * OLD).unwrap();
    assert!(
        s.key(K::B as u16, P, OLD + 1, 2 * OLD + 1)
            .unwrap()
            .key
            .is_none()
    );
    assert!(
        s.key(K::A as u16, R, 2 * OLD + 2, 2 * OLD + 2)
            .unwrap()
            .key
            .is_none()
    );
    assert!(
        s.key(K::A as u16, U, 2 * OLD + 3, 2 * OLD + 3)
            .unwrap()
            .key
            .is_none()
    );
    assert_eq!(
        s.key(K::A as u16, P, 2 * OLD + 4, 2 * OLD + 4)
            .unwrap()
            .key
            .unwrap()
            .target,
        at
    );
    assert!(
        s.key(K::B as u16, U, 2 * OLD + 5, 2 * OLD + 5)
            .unwrap()
            .key
            .is_none()
    );
    assert_eq!(
        s.key(K::B as u16, P, 2 * OLD + 6, 2 * OLD + 6)
            .unwrap()
            .key
            .unwrap()
            .target,
        at
    );
    s.presented(3 * OLD).unwrap(); // No focus/geometry change: do not swallow queued new input.
    assert_eq!(
        s.key(K::C as u16, P, 2 * OLD + 7, 3 * OLD + 1)
            .unwrap()
            .key
            .unwrap()
            .target,
        at
    );
    assert_eq!(s.window(at).unwrap().metadata.changed_at_ns, 2 * OLD);
}

#[test]
fn secure_attention_remains_global_but_overlay_and_restore_must_be_presented() {
    let mut s = scene();
    let a = s.register_client().unwrap();
    let at = raw(&mut s, a, 0, 20, 0);
    s.key(K::LeftControl as u16, P, 1, 1).unwrap();
    s.key(K::LeftAlt as u16, P, 2, 2).unwrap();
    let out = s.key(K::Delete as u16, P, 3, 3).unwrap();
    assert_eq!(out.trusted_ui_changed, Some(true));
    assert_eq!(out.lost, Some(at));
    assert!(s.pointer(mouse(40, 1, OLD), OLD).unwrap().trusted.is_none());
    assert_eq!(
        s.close_trusted_ui(UiChoice::Restore, OLD + 1),
        Err(SceneError::PresentationPending)
    );
    s.presented(2 * OLD).unwrap();
    assert!(
        s.pointer(mouse(40, 1, 2 * OLD + 1), 2 * OLD + 1)
            .unwrap()
            .trusted
            .is_none()
    );
    assert!(
        s.pointer(mouse(40, 0, 2 * OLD + 2), 2 * OLD + 2)
            .unwrap()
            .trusted
            .is_none()
    );
    assert_eq!(
        s.pointer(mouse(40, 1, 2 * OLD + 3), 2 * OLD + 3)
            .unwrap()
            .trusted,
        Some(TrustedArea::Overlay)
    );
    s.close_trusted_ui(UiChoice::Restore, 2 * OLD + 4).unwrap();
    assert!(
        s.pointer(mouse(40, 0, 2 * OLD + 5), 2 * OLD + 5)
            .unwrap()
            .trusted
            .is_none()
    );
    assert!(
        s.key(K::B as u16, P, 2 * OLD + 6, 2 * OLD + 6)
            .unwrap()
            .key
            .is_none()
    );
    s.presented(2 * OLD + 7).unwrap();
    assert!(
        s.key(K::B as u16, R, 2 * OLD + 8, 2 * OLD + 8)
            .unwrap()
            .key
            .is_none()
    );
    assert!(
        s.key(K::B as u16, U, 2 * OLD + 9, 2 * OLD + 9)
            .unwrap()
            .key
            .is_none()
    );
    let key = s
        .key(K::B as u16, P, 2 * OLD + 10, 2 * OLD + 10)
        .unwrap()
        .key
        .unwrap();
    assert_eq!((key.target, key.modifiers), (at, 0));
}

#[test]
fn closing_overlay_restarts_the_guard_for_all_uncovered_application_windows() {
    let mut s = scene();
    let a = s.register_client().unwrap();
    let b = s.register_client().unwrap();
    let at = raw(&mut s, a, 0, 20, 0);
    s.presented(0).unwrap();
    let bt = raw(&mut s, b, 0, 200, 1);
    s.presented(1).unwrap();
    s.key(K::LeftControl as u16, P, 10, 10).unwrap();
    s.key(K::LeftAlt as u16, P, 11, 11).unwrap();
    s.key(K::Delete as u16, P, 12, 12).unwrap();
    s.presented(OLD).unwrap();
    s.close_trusted_ui(UiChoice::Restore, 2 * OLD).unwrap();
    assert!(!s.window(bt).unwrap().metadata.presented);
    s.presented(3 * OLD).unwrap();
    assert_eq!(s.window(bt).unwrap().metadata.changed_at_ns, 3 * OLD);
    let out = s.pointer(mouse(220, 1, 3 * OLD + 1), 3 * OLD + 1).unwrap();
    assert!(out.gained.is_none() && out.pointer.is_none());
    assert_eq!(s.focused(), Some(at));
}

#[test]
fn background_creation_and_repeated_frames_do_not_mute_or_reset_the_existing_focus() {
    let mut s = scene();
    let a = s.register_client().unwrap();
    let b = s.register_client().unwrap();
    let at = raw(&mut s, a, 0, 20, 0);
    s.presented(0).unwrap();
    assert!(s.key(K::A as u16, P, 1, 1).unwrap().key.is_some());
    let bt = raw(&mut s, b, 0, 200, 2);
    assert!(!s.input_awaiting_presentation());
    assert!(s.key(K::A as u16, R, 3, 3).unwrap().key.is_some());
    s.presented(OLD).unwrap();
    assert_eq!(s.window(at).unwrap().metadata.changed_at_ns, 0);
    assert_eq!(s.window(bt).unwrap().metadata.changed_at_ns, OLD);
    assert!(s.key(K::A as u16, U, 4, OLD + 1).unwrap().key.is_some());
    s.presented(2 * OLD).unwrap();
    assert_eq!(s.window(bt).unwrap().metadata.changed_at_ns, OLD);
    assert_eq!(s.window(at).unwrap().metadata.changed_at_ns, 0);
}

#[test]
fn uncover_and_move_wait_for_their_frame_without_resetting_unrelated_windows() {
    let mut s = scene();
    let a = s.register_client().unwrap();
    let b = s.register_client().unwrap();
    let c = s.register_client().unwrap();
    let at = raw(&mut s, a, 0, 20, 0);
    s.presented(0).unwrap();
    let bt = raw(&mut s, b, 0, 20, 1);
    let ct = raw(&mut s, c, 0, 450, 2);
    s.presented(2).unwrap();
    s.move_window(at, geometry(300), OLD).unwrap();
    assert!(!s.window(at).unwrap().metadata.presented);
    assert!(!s.window(bt).unwrap().metadata.presented);
    assert!(s.window(ct).unwrap().metadata.presented);
    assert!(
        s.pointer(mouse(40, 0, OLD + 1), OLD + 1)
            .unwrap()
            .pointer
            .is_none()
    );
    s.presented(2 * OLD).unwrap();
    assert_eq!(s.window(bt).unwrap().metadata.changed_at_ns, 2 * OLD);
    assert_eq!(s.window(at).unwrap().metadata.changed_at_ns, 2 * OLD);
    assert_eq!(s.window(ct).unwrap().metadata.changed_at_ns, 2);
    let t = 2 * OLD + CLICK_GUARD_NS;
    assert_eq!(s.pointer(mouse(40, 1, t), t).unwrap().gained, Some(bt));
}

#[test]
fn application_drag_is_muted_when_its_geometry_is_not_yet_presented() {
    let mut s = scene();
    let a = s.register_client().unwrap();
    let at = raw(&mut s, a, 0, 20, 0);
    s.presented(0).unwrap();
    assert!(s.pointer(mouse(40, 1, OLD), OLD).unwrap().pointer.is_some());
    s.move_window(at, geometry(30), OLD + 1).unwrap();
    let out = s.pointer(mouse(40, 1, OLD + 2), OLD + 2).unwrap();
    assert_eq!(out.leave, Some(at));
    assert!(out.pointer.is_none());
    s.presented(2 * OLD).unwrap();
    assert!(
        s.pointer(mouse(40, 1, 2 * OLD + 1), 2 * OLD + 1)
            .unwrap()
            .pointer
            .is_none()
    );
    assert!(
        s.pointer(mouse(40, 0, 2 * OLD + 2), 2 * OLD + 2)
            .unwrap()
            .pointer
            .is_none()
    );
    let t = 2 * OLD + CLICK_GUARD_NS;
    assert_eq!(
        s.pointer(mouse(40, 1, t), t)
            .unwrap()
            .pointer
            .unwrap()
            .target,
        at
    );
}

#[test]
fn trusted_decoration_drag_continues_but_cannot_add_a_new_activation_while_unpresented() {
    let mut s = scene();
    let a = s.register_client().unwrap();
    let at = raw(&mut s, a, 0, 20, 0);
    s.presented(0).unwrap();
    let sample = |buttons, time_ns| PointerSample {
        position: Point { x: 60, y: 45 },
        buttons,
        time_ns,
    };
    assert_eq!(
        s.pointer(sample(1, OLD), OLD).unwrap().trusted,
        Some(TrustedArea::Decoration(at))
    );
    s.move_window(at, geometry(40), OLD + 1).unwrap();
    assert_eq!(
        s.pointer(sample(1, OLD + 2), OLD + 2).unwrap().trusted,
        Some(TrustedArea::Decoration(at))
    );
    assert!(
        s.pointer(sample(3, OLD + 3), OLD + 3)
            .unwrap()
            .trusted
            .is_none()
    );
    s.presented(2 * OLD).unwrap();
    assert!(
        s.pointer(sample(1, 2 * OLD + 1), 2 * OLD + 1)
            .unwrap()
            .trusted
            .is_none()
    );
    assert!(
        s.pointer(sample(0, 2 * OLD + 2), 2 * OLD + 2)
            .unwrap()
            .trusted
            .is_none()
    );
    let t = 2 * OLD + CLICK_GUARD_NS;
    assert_eq!(
        s.pointer(sample(1, t), t).unwrap().trusted,
        Some(TrustedArea::Decoration(at))
    );
}

#[test]
fn recycled_window_geometry_needs_its_own_presentation_and_guard() {
    let mut s = scene();
    let a = s.register_client().unwrap();
    let old = raw(&mut s, a, 0, 20, 0);
    s.presented(0).unwrap();
    s.remove(old, 1).unwrap();
    let new = raw(&mut s, a, 1 << 16, 20, 2);
    assert!(s.window(old).is_none());
    assert!(!s.window(new).unwrap().metadata.presented);
    assert!(s.pointer(mouse(40, 1, OLD), OLD).unwrap().gained.is_none());
    s.presented(2 * OLD).unwrap();
    s.pointer(mouse(40, 0, 2 * OLD + 1), 2 * OLD + 1).unwrap();
    let t = 2 * OLD + CLICK_GUARD_NS;
    assert_eq!(s.pointer(mouse(40, 1, t), t).unwrap().gained, Some(new));
}
