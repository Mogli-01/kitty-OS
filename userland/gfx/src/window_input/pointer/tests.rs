use super::*;
use crate::window_session::geometry::Workspace;

const OLD: u64 = 1_000_000_000;
fn window(target: u32, x: i32, y: i32) -> PointerWindow<u32> {
    PointerWindow {
        target,
        geometry: Workspace::new(600, 400, 20, 16)
            .unwrap()
            .place_window((100, 100), Point { x, y }, 0)
            .unwrap(),
        changed_at_ns: 0,
        presented: true,
    }
}
fn sample(x: i32, y: i32, buttons: u32, time_ns: u64) -> PointerSample {
    PointerSample {
        position: Point { x, y },
        buttons,
        time_ns,
    }
}
fn router() -> PointerRouter<u32> {
    PointerRouter::new(600, 400, 20).unwrap()
}
fn no_app(out: PointerRouting<u32>) {
    assert!(out.pointer.is_none());
}
#[test]
fn hover_uses_topmost_rectangles_and_keeps_decorations_and_bar_trusted() {
    let windows = [window(1, 20, 20), window(2, 80, 40)];
    let mut r = router();
    let out = r
        .push(sample(30, 80, 0, OLD), &windows, Some(1), false)
        .unwrap();
    assert_eq!(out.pointer.unwrap().target, 1);
    let out = r
        .push(sample(100, 100, 0, OLD), &windows, Some(1), false)
        .unwrap();
    assert_eq!(out.leave, Some(1));
    assert_eq!(out.pointer.unwrap().target, 2);
    assert_eq!(out.pointer.unwrap().local, Point { x: 20, y: 44 });
    let out = r
        .push(sample(100, 45, 0, OLD), &windows, Some(1), false)
        .unwrap();
    assert_eq!(out.leave, Some(2));
    assert_eq!(out.trusted, Some(TrustedArea::Decoration(2)));
    assert!(out.pointer.is_none()); // No fall-through to window 1's content.
    let out = r
        .push(sample(100, 0, 0, OLD), &windows, Some(1), false)
        .unwrap();
    assert_eq!(out.trusted, Some(TrustedArea::TopBar));
    no_app(out);
}
#[test]
fn recent_and_future_windows_swallow_click_drag_and_release_without_fallthrough() {
    for changed in [OLD - CLICK_GUARD_NS + 1, OLD + 1, u64::MAX] {
        let mut r = router();
        let windows = [
            window(1, 20, 40),
            PointerWindow {
                changed_at_ns: changed,
                presented: true,
                ..window(2, 20, 40)
            },
        ];
        let out = r
            .push(sample(40, 80, 1, OLD), &windows, Some(1), false)
            .unwrap();
        assert_eq!(out.focus, None);
        assert_eq!(out.trusted, None);
        no_app(out);
        no_app(
            r.push(
                sample(40, 80, 1, OLD + CLICK_GUARD_NS),
                &windows[..1],
                Some(1),
                false,
            )
            .unwrap(),
        );
        no_app(
            r.push(
                sample(40, 80, 0, OLD + CLICK_GUARD_NS),
                &windows[..1],
                Some(1),
                false,
            )
            .unwrap(),
        );
    }
    let mut r = router();
    let windows = [PointerWindow {
        changed_at_ns: OLD - CLICK_GUARD_NS,
        presented: true,
        ..window(1, 20, 40)
    }];
    let out = r
        .push(sample(40, 80, 1, OLD), &windows, Some(1), false)
        .unwrap();
    assert_eq!(out.pointer.unwrap().target, 1); // Exactly 500 ms is allowed.
}
#[test]
fn first_click_only_requests_focus_and_mutes_every_button_until_all_are_up() {
    let windows = [window(1, 20, 40), window(2, 200, 40)];
    let mut r = router();
    let out = r
        .push(sample(220, 80, 1, OLD), &windows, Some(1), false)
        .unwrap();
    assert_eq!(out.focus, Some(2));
    no_app(out);
    for buttons in [3, u32::MAX, 1 << 31, 0] {
        let out = r
            .push(sample(40, 80, buttons, OLD), &windows, Some(2), false)
            .unwrap();
        assert_eq!(out.focus, None);
        assert_eq!(out.trusted, None);
        no_app(out);
    }
    assert_eq!(
        r.push(sample(40, 80, 0, OLD), &windows, Some(2), false)
            .unwrap()
            .pointer
            .unwrap()
            .target,
        1
    );
    assert_eq!(
        r.push(sample(220, 80, 1, OLD), &windows, Some(2), false)
            .unwrap()
            .pointer
            .unwrap()
            .target,
        2
    );
}
#[test]
fn capture_stays_with_its_origin_across_windows_buttons_and_outside_coordinates() {
    let windows = [window(1, 20, 40), window(2, 200, 40)];
    let mut r = router();
    let out = r
        .push(sample(40, 80, 1, OLD), &windows, Some(1), false)
        .unwrap();
    assert!(out.pointer.unwrap().button_transition);
    let out = r
        .push(sample(220, 80, 1, OLD), &windows, Some(1), false)
        .unwrap();
    let pointer = out.pointer.unwrap();
    assert_eq!(pointer.target, 1);
    assert_eq!(pointer.local, Point { x: 200, y: 24 });
    assert!(!pointer.button_transition);
    assert_eq!(out.leave, Some(1));
    for buttons in [3, 2, 0] {
        let out = r
            .push(sample(220, 80, buttons, OLD), &windows, Some(1), false)
            .unwrap();
        assert_eq!(out.pointer.unwrap().target, 1);
        assert!(out.pointer.unwrap().button_transition);
    }
    assert_eq!(
        r.push(sample(220, 80, 0, OLD), &windows, Some(1), false)
            .unwrap()
            .pointer
            .unwrap()
            .target,
        2
    );
    r.push(sample(40, 80, 1, OLD), &windows, Some(1), false)
        .unwrap();
    let out = r
        .push(sample(i32::MAX, i32::MIN, 1, OLD), &windows, Some(1), false)
        .unwrap();
    assert_eq!(out.position, Point { x: 599, y: 0 });
    assert_eq!(out.pointer.unwrap().local, Point { x: 579, y: -56 });
}
#[test]
fn focus_change_sak_and_explicit_cancellation_never_retarget_a_held_click() {
    let windows = [window(1, 20, 40), window(2, 200, 40)];
    let mut r = router();
    r.push(sample(40, 80, 1, OLD), &windows, Some(1), false)
        .unwrap();
    let out = r
        .push(sample(220, 80, 1, OLD), &windows, Some(2), false)
        .unwrap();
    assert_eq!(out.leave, Some(1));
    no_app(out);
    no_app(
        r.push(sample(220, 80, 0, OLD), &windows, Some(2), false)
            .unwrap(),
    );
    r.push(sample(220, 80, 1, OLD), &windows, Some(2), false)
        .unwrap();
    let out = r
        .push(sample(220, 80, 1, OLD), &windows, None, true)
        .unwrap();
    assert_eq!(out.leave, Some(2));
    assert_eq!(out.trusted, None);
    no_app(out);
    no_app(
        r.push(sample(220, 80, 1, OLD), &windows, Some(2), false)
            .unwrap(),
    );
    no_app(
        r.push(sample(220, 80, 0, OLD), &windows, Some(2), false)
            .unwrap(),
    );
    r.push(sample(220, 80, 1, OLD), &windows, Some(2), false)
        .unwrap();
    assert_eq!(r.cancel().leave, Some(2)); // SAK opened/closed between samples.
    no_app(
        r.push(sample(40, 80, 1, OLD), &windows, Some(2), false)
            .unwrap(),
    );
}
#[test]
fn destroyed_or_recycled_targets_cannot_keep_application_or_trusted_capture() {
    for y in [45, 80] {
        let mut r = router();
        r.push(sample(40, y, 1, OLD), &[window(1, 20, 40)], Some(1), false)
            .unwrap();
        let out = r
            .push(sample(40, y, 1, OLD), &[window(2, 20, 40)], Some(1), false)
            .unwrap();
        assert_eq!(out.trusted, None);
        no_app(out);
        no_app(
            r.push(sample(40, 80, 0, OLD), &[window(2, 20, 40)], Some(1), false)
                .unwrap(),
        );
    }
}
#[test]
fn trusted_controls_capture_their_own_sequence_and_recent_extra_clicks_are_muted() {
    for (y, area) in [(0, TrustedArea::TopBar), (45, TrustedArea::Decoration(1))] {
        let mut r = router();
        let windows = [window(1, 20, 40)];
        let out = r
            .push(sample(40, y, 1, OLD), &windows, Some(1), false)
            .unwrap();
        assert_eq!(out.trusted, Some(area));
        for buttons in [1, 0] {
            let out = r
                .push(sample(250, 80, buttons, OLD), &windows, Some(1), false)
                .unwrap();
            assert_eq!(out.trusted, Some(area));
            no_app(out);
        }
    }
    for y in [45, 80] {
        let mut r = router();
        r.push(sample(40, y, 1, OLD), &[window(1, 20, 40)], Some(1), false)
            .unwrap();
        let windows = [PointerWindow {
            changed_at_ns: OLD,
            presented: true,
            ..window(1, 20, 40)
        }];
        let out = r
            .push(sample(40, y, 3, OLD), &windows, Some(1), false)
            .unwrap();
        assert_eq!(out.trusted, None);
        no_app(out);
    }
}
#[test]
fn background_clicks_and_input_loss_require_a_neutral_mask_before_delivery() {
    let windows = [window(1, 20, 40)];
    let mut r = router();
    no_app(
        r.push(sample(400, 200, 1, OLD), &windows, Some(1), false)
            .unwrap(),
    );
    no_app(
        r.push(sample(40, 80, 1, OLD), &windows, Some(1), false)
            .unwrap(),
    );
    no_app(
        r.push(sample(40, 80, 0, OLD), &windows, Some(1), false)
            .unwrap(),
    );
    r.push(sample(40, 80, 0, OLD), &windows, Some(1), false)
        .unwrap();
    assert_eq!(r.lost().leave, Some(1));
    no_app(
        r.push(sample(40, 80, 1, 0), &windows, Some(1), false)
            .unwrap(),
    );
    no_app(
        r.push(sample(40, 80, 0, 0), &windows, Some(1), false)
            .unwrap(),
    );
    assert!(
        r.push(sample(40, 80, 0, OLD), &windows, Some(1), false)
            .unwrap()
            .pointer
            .is_some()
    );
}
#[test]
fn invalid_snapshots_and_clock_values_fail_before_mutation() {
    for (w, h, bar) in [
        (0, 400, 20),
        (600, 0, 20),
        (600, 400, 0),
        (600, 400, 400),
        (u32::MAX, 400, 20),
    ] {
        assert!(matches!(
            PointerRouter::<u32>::new(w, h, bar),
            Err(PointerError::InvalidDisplay)
        ));
    }
    let mut r = router();
    let w = window(1, 20, 40);
    r.push(sample(40, 80, 1, OLD), &[w], Some(1), false)
        .unwrap();
    assert_eq!(
        r.push(sample(40, 80, 0, OLD - 1), &[w], None, true),
        Err(PointerError::TimeWentBackwards)
    );
    assert_eq!(
        r.push(sample(40, 80, 0, OLD), &[w, w], None, true),
        Err(PointerError::DuplicateTarget)
    );
    assert_eq!(
        r.push(
            sample(40, 80, 0, OLD),
            &[w; MAX_POINTER_WINDOWS + 1],
            None,
            true
        ),
        Err(PointerError::TooManyWindows)
    );
    let bad = PointerWindow {
        geometry: Workspace::new(600, 400, 1, 16)
            .unwrap()
            .place_window((100, 100), Point { x: 0, y: 1 }, 0)
            .unwrap(),
        ..w
    };
    assert_eq!(
        r.push(sample(40, 80, 0, OLD), &[bad], None, true),
        Err(PointerError::InvalidGeometry)
    );
    let out = r
        .push(sample(40, 80, 1, u64::MAX), &[w], Some(1), false)
        .unwrap();
    assert_eq!(out.pointer.unwrap().target, 1);
    assert!(!out.pointer.unwrap().button_transition);
    assert_eq!(
        r.push(sample(40, 80, 0, 0), &[w], Some(1), false),
        Err(PointerError::TimeWentBackwards)
    );
}

#[test]
fn full_protocol_scene_has_the_same_topmost_hit_in_rendering_and_pointer_routing() {
    extern crate std;
    use std::vec::Vec;
    let windows: Vec<_> = (0..MAX_POINTER_WINDOWS)
        .map(|id| window(id as u32, 20, 40))
        .collect();
    let mut stack = crate::WindowStack::new(600, 400).unwrap();
    for w in &windows {
        stack.insert(w.target, w.geometry.frame()).unwrap();
    }
    let point = Point { x: 40, y: 80 };
    let top = stack.hit_test(point).unwrap().id;
    let out = router()
        .push(sample(point.x, point.y, 0, OLD), &windows, None, false)
        .unwrap();
    assert_eq!(out.pointer.unwrap().target, top);
    assert_eq!(stack.windows().len(), MAX_POINTER_WINDOWS);
}

#[test]
fn ui_mode_switches_quarantine_old_gestures_but_allow_fresh_overlay_capture() {
    let windows = [window(1, 20, 40)];
    let mut r = router();
    r.push(sample(40, 80, 1, OLD), &windows, Some(1), false)
        .unwrap();
    assert!(
        r.push(sample(40, 80, 1, OLD), &windows, Some(1), true)
            .unwrap()
            .trusted
            .is_none()
    );
    assert!(
        r.push(sample(40, 80, 0, OLD), &windows, Some(1), true)
            .unwrap()
            .trusted
            .is_none()
    );
    for buttons in [1, 1, 0] {
        assert_eq!(
            r.push(sample(40, 80, buttons, OLD), &windows, Some(1), true)
                .unwrap()
                .trusted,
            Some(TrustedArea::Overlay)
        );
    }
    r.push(sample(40, 80, 1, OLD), &windows, Some(1), true)
        .unwrap();
    no_app(
        r.push(sample(40, 80, 1, OLD), &windows, Some(1), false)
            .unwrap(),
    );
    no_app(
        r.push(sample(40, 80, 0, OLD), &windows, Some(1), false)
            .unwrap(),
    );
}
#[test]
fn retirement_leaves_unrelated_gestures_live() {
    let windows = [window(1, 20, 40), window(2, 200, 40)];
    let mut r = router();
    r.push(sample(40, 80, 1, OLD), &windows, Some(1), false)
        .unwrap();
    assert_eq!(r.retire(2).leave, None);
    assert_eq!(
        r.push(sample(40, 80, 1, OLD), &windows, Some(1), false)
            .unwrap()
            .pointer
            .unwrap()
            .target,
        1
    );
    assert_eq!(r.retire(1).leave, Some(1));
    no_app(
        r.push(sample(40, 80, 1, OLD), &windows, Some(1), false)
            .unwrap(),
    );
}
