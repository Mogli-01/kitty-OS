extern crate std;
mod visibility;
use super::*;
use KeyState::{Pressed as P, Released as U, Repeated as R};
use kitty_ps2::KeyCode as K;
use std::vec::Vec;
const OLD: u64 = 1_000_000_000;
fn scene() -> WindowScene {
    WindowScene::new(600, 400, 20, 16).unwrap()
}
fn geometry(x: i32) -> WindowGeometry {
    Workspace::new(600, 400, 20, 16)
        .unwrap()
        .place_window((100, 100), Point { x, y: 40 }, 0)
        .unwrap()
}
fn target(client: ClientId, window: u32) -> WindowTarget {
    WindowTarget { client, window }
}
fn mouse(x: i32, buttons: u32, time: u64) -> PointerSample {
    PointerSample {
        position: Point { x, y: 80 },
        buttons,
        time_ns: time,
    }
}
fn key(s: &mut WindowScene, k: K, state: KeyState, time: u64) -> SceneUpdate {
    s.shown_key(k as u16, state, time, time).unwrap()
}
fn add(s: &mut WindowScene, client: ClientId, id: u32, x: i32, time: u64) -> WindowTarget {
    let t = target(client, id);
    s.insert(t, geometry(x), time).unwrap();
    s.presented(time).unwrap();
    t
}
#[test]
fn creation_cannot_steal_another_clients_focus_and_destruction_stays_in_client() {
    let mut s = scene();
    let a = s.register_client().unwrap();
    let b = s.register_client().unwrap();
    let a0 = add(&mut s, a, 0, 20, 0);
    let b0 = add(&mut s, b, 0, 200, 1);
    assert_eq!(s.focused(), Some(a0));
    assert_eq!(s.windows().next().unwrap().metadata.target, b0);
    assert!(s.window(b0).unwrap().attention);
    let a1 = add(&mut s, a, 1, 40, 2);
    assert_eq!(s.focused(), Some(a1));
    assert_eq!(s.windows().last().unwrap().metadata.target, a1);
    let out = s.remove(a1, 3).unwrap();
    assert_eq!((out.lost, out.gained), (Some(a1), Some(a0)));
    assert_eq!(s.windows().last().unwrap().metadata.target, a0);
    let out = s.remove(a0, 4).unwrap();
    assert_eq!((out.lost, out.gained), (Some(a0), None));
    assert_eq!(s.focused(), None); // Never falls back to B.
    s.remove(b0, 5).unwrap();
    let b1 = add(&mut s, b, 1 << 16, 200, 6);
    assert_eq!(s.focused(), None); // "First window" is never re-armed.
    assert!(s.window(b1).unwrap().attention);
}
#[test]
fn focus_click_raises_without_restarting_guard_and_queued_keys_cannot_cross_boundary() {
    let mut s = scene();
    let a = s.register_client().unwrap();
    let b = s.register_client().unwrap();
    add(&mut s, a, 0, 20, 0);
    let b0 = add(&mut s, b, 0, 200, 0);
    let out = s.shown_pointer(mouse(220, 1, OLD), 2 * OLD).unwrap();
    assert_eq!(out.gained, Some(b0));
    assert!(out.pointer.is_none());
    assert_eq!(s.window(b0).unwrap().metadata.changed_at_ns, 0);
    assert!(!s.window(b0).unwrap().attention);
    assert!(
        s.shown_key(K::A as u16, P, OLD + 1, 2 * OLD + 1)
            .unwrap()
            .key
            .is_none()
    );
    assert!(
        s.shown_key(K::A as u16, R, 2 * OLD + 2, 2 * OLD + 2)
            .unwrap()
            .key
            .is_none()
    );
    assert!(key(&mut s, K::A, U, 2 * OLD + 3).key.is_none());
    assert_eq!(key(&mut s, K::A, P, 2 * OLD + 4).key.unwrap().target, b0);
    assert!(
        s.shown_pointer(mouse(220, 0, 2 * OLD + 5), 2 * OLD + 5)
            .unwrap()
            .pointer
            .is_none()
    );
    assert_eq!(
        s.shown_pointer(mouse(220, 1, 2 * OLD + 6), 2 * OLD + 6)
            .unwrap()
            .pointer
            .unwrap()
            .target,
        b0
    );
}
#[test]
fn same_tick_and_queued_modifiers_are_not_admitted_but_sak_still_works() {
    let mut s = scene();
    let a = s.register_client().unwrap();
    add(&mut s, a, 0, 20, OLD);
    assert!(key(&mut s, K::LeftShift, P, OLD).key.is_none());
    assert_eq!(key(&mut s, K::A, P, OLD + 1).key.unwrap().modifiers, 0);
    assert!(
        s.shown_key(K::LeftAlt as u16, P, OLD + 2, 2 * OLD)
            .unwrap()
            .key
            .is_some()
    );
    let a1 = add(&mut s, a, 1, 40, 2 * OLD + 1);
    assert!(
        s.shown_key(K::Tab as u16, P, OLD + 3, 2 * OLD + 2)
            .unwrap()
            .gained
            .is_none()
    );
    assert_eq!(s.focused(), Some(a1));
    s.shown_key(K::RightControl as u16, P, OLD + 4, 2 * OLD + 3)
        .unwrap();
    let out = s
        .shown_key(K::Delete as u16, P, OLD + 5, 2 * OLD + 4)
        .unwrap();
    assert_eq!(out.lost, Some(a1));
    assert_eq!(out.trusted_ui_changed, Some(true));
    assert!(s.trusted_ui_active());
    assert_eq!(s.focused(), None);
}
#[test]
fn trusted_ui_never_inherits_a_prior_pointer_gesture_and_restores_live_focus() {
    let mut s = scene();
    let a = s.register_client().unwrap();
    let a0 = add(&mut s, a, 0, 20, 0);
    assert!(
        s.shown_pointer(mouse(40, 1, OLD), OLD)
            .unwrap()
            .pointer
            .is_some()
    );
    key(&mut s, K::LeftControl, P, OLD + 1);
    key(&mut s, K::LeftAlt, P, OLD + 2);
    let out = s.shown_key(K::Delete as u16, P, OLD + 3, 2 * OLD).unwrap();
    assert_eq!(out.leave, Some(a0));
    let out = s.shown_pointer(mouse(40, 1, OLD + 4), 2 * OLD + 1).unwrap();
    assert!(out.trusted.is_none() && out.pointer.is_none());
    let out = s
        .shown_pointer(mouse(40, 0, 2 * OLD + 2), 2 * OLD + 2)
        .unwrap();
    assert!(out.trusted.is_none() && out.pointer.is_none());
    for (buttons, t) in [(1, 3), (1, 4), (0, 5)] {
        let out = s
            .shown_pointer(mouse(40, buttons, 2 * OLD + t), 2 * OLD + t)
            .unwrap();
        assert_eq!(out.trusted, Some(TrustedArea::Overlay));
        assert!(out.pointer.is_none());
    }
    let out = s.shown_close(UiChoice::Restore, 2 * OLD + 6).unwrap();
    assert_eq!(out.gained, Some(a0));
    assert!(!s.trusted_ui_active());
    assert_eq!(s.window(a0).unwrap().metadata.changed_at_ns, 2 * OLD + 6);
}
#[test]
fn ui_creation_destruction_and_disconnect_do_not_restore_a_foreign_client() {
    let mut s = scene();
    let a = s.register_client().unwrap();
    let b = s.register_client().unwrap();
    let a0 = add(&mut s, a, 0, 20, 0);
    key(&mut s, K::LeftControl, P, OLD);
    key(&mut s, K::RightAlt, P, OLD + 1);
    key(&mut s, K::Delete, P, OLD + 2);
    let b0 = add(&mut s, b, 0, 200, OLD + 3);
    let a1 = add(&mut s, a, 1, 40, OLD + 4);
    assert_eq!(s.focused(), None);
    s.remove(a0, OLD + 5).unwrap();
    assert_eq!(
        s.shown_close(UiChoice::Restore, OLD + 6).unwrap().gained,
        Some(a1)
    );
    for k in [K::Delete, K::LeftControl, K::RightAlt] {
        key(&mut s, k, U, OLD + 7);
    }
    key(&mut s, K::LeftControl, P, OLD + 8);
    key(&mut s, K::LeftAlt, P, OLD + 9);
    key(&mut s, K::Delete, P, OLD + 10);
    s.disconnect(a, OLD + 11).unwrap();
    assert!(s.shown_close(UiChoice::Select(Some(a0)), OLD + 12).is_err());
    assert!(s.trusted_ui_active());
    assert_eq!(
        s.shown_close(UiChoice::Restore, OLD + 12).unwrap().gained,
        None
    );
    assert!(s.window(b0).is_some());
    assert_eq!(s.focused(), None);
}
#[test]
fn removal_and_motion_protect_exposed_windows_but_not_unrelated_backgrounds() {
    let mut s = scene();
    let a = s.register_client().unwrap();
    let b = s.register_client().unwrap();
    let c = s.register_client().unwrap();
    let a0 = add(&mut s, a, 0, 20, 0);
    let b0 = add(&mut s, b, 0, 20, 0);
    let c0 = add(&mut s, c, 0, 450, 0);
    s.shown_pointer(mouse(40, 1, OLD), OLD).unwrap();
    s.shown_move(a0, geometry(300), OLD + 1).unwrap();
    assert_eq!(s.window(b0).unwrap().metadata.changed_at_ns, OLD + 1);
    assert_eq!(s.window(c0).unwrap().metadata.changed_at_ns, 0);
    let out = s.shown_pointer(mouse(40, 1, OLD + 2), OLD + 2).unwrap();
    assert_eq!(out.pointer.unwrap().target, a0); // Moving does not destroy its drag.
    assert!(
        s.shown_pointer(mouse(40, 3, OLD + 3), OLD + 3)
            .unwrap()
            .pointer
            .is_none()
    );
    s.shown_pointer(mouse(40, 0, OLD + 4), OLD + 4).unwrap();
    s.remove(a0, OLD + 5).unwrap();
    assert_eq!(s.focused(), None);
    let out = s.shown_pointer(mouse(40, 1, OLD + 6), OLD + 6).unwrap();
    assert!(out.gained.is_none() && out.pointer.is_none());
    s.shown_pointer(mouse(40, 0, OLD + 7), OLD + 7).unwrap();
    let t = OLD + 1 + crate::window_input::pointer::CLICK_GUARD_NS;
    assert_eq!(
        s.shown_pointer(mouse(40, 1, t), t).unwrap().gained,
        Some(b0)
    );
}
#[test]
fn alt_tab_clears_keys_even_when_only_one_window_can_be_selected() {
    let mut s = scene();
    let a = s.register_client().unwrap();
    let a0 = add(&mut s, a, 0, 20, 0);
    key(&mut s, K::LeftAlt, P, OLD);
    let out = key(&mut s, K::Tab, P, OLD + 1);
    assert_eq!((out.lost, out.gained), (Some(a0), Some(a0)));
    assert!(key(&mut s, K::Tab, U, OLD + 2).key.is_none());
    assert!(key(&mut s, K::LeftAlt, U, OLD + 3).key.is_none());
    assert_eq!(key(&mut s, K::A, P, OLD + 4).key.unwrap().modifiers, 0);
}
#[test]
fn disconnecting_an_unrelated_client_does_not_cancel_an_active_capture() {
    let mut s = scene();
    let a = s.register_client().unwrap();
    let b = s.register_client().unwrap();
    let a0 = add(&mut s, a, 0, 20, 0);
    add(&mut s, b, 0, 200, 0);
    s.shown_pointer(mouse(40, 1, OLD), OLD).unwrap();
    assert_eq!(s.disconnect(b, OLD + 1).unwrap().lost, None);
    let out = s.shown_pointer(mouse(40, 1, OLD + 2), OLD + 2).unwrap();
    assert_eq!(out.pointer.unwrap().target, a0);
    assert!(!out.pointer.unwrap().button_transition);
}
#[test]
fn client_and_window_identities_are_not_revived_or_shared_between_scenes() {
    let mut s = scene();
    let a = s.register_client().unwrap();
    let a0 = add(&mut s, a, 0, 20, 0);
    s.remove(a0, 1).unwrap();
    assert_eq!(s.insert(a0, geometry(20), 2), Err(SceneError::StaleWindow));
    let a1 = add(&mut s, a, 1 << 16, 20, 2);
    assert_eq!(
        s.insert(target(a, 2 << 16), geometry(20), 3),
        Err(SceneError::WindowSlotBusy)
    );
    s.remove(a1, 3).unwrap();
    let last = add(&mut s, a, u32::from(u16::MAX) << 16, 20, 4);
    s.remove(last, 5).unwrap();
    assert_eq!(s.insert(a0, geometry(20), 6), Err(SceneError::StaleWindow));
    s.disconnect(a, 6).unwrap();
    assert_eq!(
        s.insert(target(a, 1), geometry(20), 7),
        Err(SceneError::UnknownClient)
    );
    assert_ne!(s.register_client().unwrap(), a);
    let mut other = scene();
    let b = other.register_client().unwrap();
    assert_ne!(a, b);
    assert_eq!(
        other.insert(a0, geometry(20), 0),
        Err(SceneError::UnknownClient)
    );
    let counter = AtomicU64::new(u64::MAX - 1);
    assert_eq!(client_id(&counter), Ok(ClientId(u64::MAX - 1)));
    assert_eq!(client_id(&counter), Err(SceneError::IdentityExhausted));
    assert_eq!(client_id(&counter), Err(SceneError::IdentityExhausted));
    assert_eq!(
        client_id(&AtomicU64::new(0)),
        Err(SceneError::IdentityExhausted)
    );
}
#[test]
fn full_protocol_limits_and_validation_errors_preserve_the_scene() {
    let mut s = scene();
    let clients: Vec<_> = (0..MAX_CLIENTS)
        .map(|_| s.register_client().unwrap())
        .collect();
    assert_eq!(s.register_client(), Err(SceneError::ClientLimit));
    for c in &clients {
        for id in 0..MAX_WINDOWS_PER_CLIENT {
            add(&mut s, *c, id as u32, 20, 0);
        }
    }
    assert_eq!(s.windows().len(), MAX_WINDOWS);
    assert_eq!(s.focused(), s.windows().last().map(|w| w.metadata.target));
    let before: Vec<_> = s.windows().collect();
    let focus = s.focused();
    let first = target(clients[0], 0);
    assert_eq!(
        s.insert(target(clients[0], 4), geometry(20), 1),
        Err(SceneError::InvalidWindowId)
    );
    let resize = Workspace::new(600, 400, 20, 16)
        .unwrap()
        .place_window((120, 100), Point { x: 20, y: 40 }, 0)
        .unwrap();
    assert_eq!(
        s.shown_move(first, resize, 1),
        Err(SceneError::ResizeUnsupported)
    );
    assert_eq!(
        s.shown_key(256, P, 1, 1),
        Err(SceneError::Input(InputError::CodeOutOfRange))
    );
    assert_eq!(
        s.shown_key(K::A as u16, P, 2, 1),
        Err(SceneError::FutureInput)
    );
    assert_eq!(s.windows().collect::<Vec<_>>(), before);
    assert_eq!(s.focused(), focus);
    assert_eq!(
        s.shown_key(K::A as u16, P, 1, 2)
            .unwrap()
            .key
            .unwrap()
            .target,
        focus.unwrap()
    );
    assert_eq!(
        s.shown_pointer(mouse(40, 0, 0), 2),
        Err(SceneError::TimeWentBackwards)
    );
    assert!(s.shown_move(first, geometry(20), 1).is_err());
    assert_eq!(s.windows().collect::<Vec<_>>(), before);
}
#[test]
fn input_loss_and_ui_before_the_first_window_never_grant_accidental_focus() {
    let mut s = scene();
    let a = s.register_client().unwrap();
    key(&mut s, K::LeftControl, P, 1);
    key(&mut s, K::LeftAlt, P, 2);
    key(&mut s, K::Delete, P, 3);
    let a0 = add(&mut s, a, 0, 20, 4);
    assert_eq!(s.focused(), None);
    s.shown_lost(5).unwrap();
    assert!(s.trusted_ui_active());
    assert_eq!(s.shown_close(UiChoice::Restore, 6).unwrap().gained, None);
    assert!(s.window(a0).unwrap().attention);
    assert!(s.shown_key(K::A as u16, P, 1, 7).unwrap().key.is_none());
    assert_eq!(s.focused(), None);
}

// Existing policy fixtures model a renderer that presents synchronously after
// each successful operation. Delayed-presentation regressions use the raw API.
trait ShownInput {
    fn shown_key(
        &mut self,
        code: u16,
        state: KeyState,
        event: u64,
        now: u64,
    ) -> Result<SceneUpdate, SceneError>;
    fn shown_pointer(&mut self, sample: PointerSample, now: u64)
    -> Result<SceneUpdate, SceneError>;
    fn shown_close(&mut self, choice: UiChoice, now: u64) -> Result<SceneUpdate, SceneError>;
    fn shown_lost(&mut self, now: u64) -> Result<SceneUpdate, SceneError>;
    fn shown_move(
        &mut self,
        target: WindowTarget,
        geometry: WindowGeometry,
        now: u64,
    ) -> Result<SceneUpdate, SceneError>;
}
impl ShownInput for WindowScene {
    fn shown_key(
        &mut self,
        code: u16,
        state: KeyState,
        event: u64,
        now: u64,
    ) -> Result<SceneUpdate, SceneError> {
        let out = self.key(code, state, event, now)?;
        self.presented(now)?;
        Ok(out)
    }
    fn shown_pointer(
        &mut self,
        sample: PointerSample,
        now: u64,
    ) -> Result<SceneUpdate, SceneError> {
        let out = self.pointer(sample, now)?;
        self.presented(now)?;
        Ok(out)
    }
    fn shown_close(&mut self, choice: UiChoice, now: u64) -> Result<SceneUpdate, SceneError> {
        let out = self.close_trusted_ui(choice, now)?;
        self.presented(now)?;
        Ok(out)
    }
    fn shown_lost(&mut self, now: u64) -> Result<SceneUpdate, SceneError> {
        let out = self.lost(now)?;
        self.presented(now)?;
        Ok(out)
    }
    fn shown_move(
        &mut self,
        target: WindowTarget,
        geometry: WindowGeometry,
        now: u64,
    ) -> Result<SceneUpdate, SceneError> {
        let out = self.move_window(target, geometry, now)?;
        self.presented(now)?;
        Ok(out)
    }
}
