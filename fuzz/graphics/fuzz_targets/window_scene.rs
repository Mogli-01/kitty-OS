#![no_main]
use kitty_gfx::window_input::pointer::{PointerSample, TrustedArea};
use kitty_gfx::window_protocol::KeyState;
use kitty_gfx::window_scene::{SceneError, SceneUpdate, UiChoice, WindowScene, WindowTarget};
use kitty_gfx::window_session::geometry::Workspace;
use kitty_gfx::{Point, Rect};
use kitty_ps2::KeyCode as K;
use libfuzzer_sys::fuzz_target;
fn contains(rect: Rect, at: Point) -> bool {
    rect.intersection(Rect {
        origin: at,
        width: 1,
        height: 1,
    })
    .is_some()
}
fuzz_target!(|data: &[u8]| {
    let mut scene = WindowScene::new(600, 400, 20, 16).unwrap();
    let workspace = Workspace::new(600, 400, 20, 16).unwrap();
    let mut clients = core::array::from_fn::<_, 4, _>(|_| Some(scene.register_client().unwrap()));
    let mut targets = [[None; 4]; 4];
    let mut generations = [[0u16; 4]; 4];
    let mut stale = None;
    let mut saved = None;
    let mut ever = false;
    let mut boundary = None;
    let mut seen = [false; 256];
    let mut origin = None;
    let mut mask = 0u32;
    let mut now = 0u64;
    for c in data.as_chunks::<8>().0.iter().take(1024) {
        // A confirmed frame between ordinary policy operations. Some commands
        // deliberately defer it to exercise the pending-input boundary.
        if c[7] & 64 == 0 {
            let pending = scene.input_awaiting_presentation();
            scene.presented(now).unwrap();
            if pending {
                boundary = Some(now);
            }
        }
        now += u64::from(c[6]) * 10_000_000; // Bounded by 1024 commands.
        let client = usize::from(c[1] % 4);
        let slot = usize::from(c[2] % 4);
        let before: Vec<_> = scene.windows().collect();
        let old_focus = scene.focused();
        let input_pending = scene.input_awaiting_presentation();
        let old_ui = scene.trusted_ui_active();
        let mut out = SceneUpdate::default();
        let event = if c[7] & 16 != 0 {
            now / 2
        } else if c[7] & 32 != 0 {
            now + 1
        } else {
            now
        };
        let mut pointer_sample = None;
        let result = match c[0] % 10 {
            0 => {
                if clients[client].is_none() {
                    clients[client] = Some(scene.register_client().unwrap());
                    generations[client] = [0; 4];
                }
                Ok(out)
            }
            1 => {
                if let Some(id) = clients[client] {
                    let t = WindowTarget {
                        client: id,
                        window: (u32::from(generations[client][slot]) << 16) | slot as u32,
                    };
                    let geometry = workspace
                        .place_window(
                            (100, 100),
                            Point {
                                x: i32::from(c[3]) * 2,
                                y: i32::from(c[4]),
                            },
                            0,
                        )
                        .unwrap();
                    let result = scene.insert(t, geometry, now);
                    if let Ok(update) = result {
                        let inherit =
                            !old_ui && (!ever || old_focus.is_some_and(|f| f.client == id));
                        assert_eq!(scene.focused(), if inherit { Some(t) } else { old_focus });
                        assert_eq!(scene.window(t).unwrap().attention, !inherit);
                        assert_eq!(scene.window(t).unwrap().metadata.changed_at_ns, now);
                        assert_eq!(
                            if inherit {
                                scene.windows().last()
                            } else {
                                scene.windows().next()
                            }
                            .unwrap()
                            .metadata
                            .target,
                            t
                        );
                        targets[client][slot] = Some(t);
                        ever = true;
                        Ok(update)
                    } else {
                        result
                    }
                } else {
                    Ok(out)
                }
            }
            2 => {
                if let Some(t) = targets[client][slot] {
                    let removed = scene.remove(t, now).unwrap();
                    if old_focus == Some(t) {
                        assert!(removed.gained.is_none_or(|g| g.client == t.client));
                    }
                    if saved == Some(t) {
                        saved = scene
                            .windows()
                            .rev()
                            .find(|w| w.metadata.target.client == t.client)
                            .map(|w| w.metadata.target);
                    }
                    if origin == Some(t) {
                        origin = None;
                    }
                    stale = Some(t);
                    targets[client][slot] = None;
                    generations[client][slot] += 1; // At most 1024 removals.
                    Ok(removed)
                } else {
                    Ok(out)
                }
            }
            3 => {
                if let Some(id) = clients[client] {
                    let update = scene.disconnect(id, now).unwrap();
                    assert!(update.gained.is_none());
                    if old_focus.is_some_and(|t| t.client != id) {
                        assert_eq!(scene.focused(), old_focus);
                    }
                    if saved.is_some_and(|t| t.client == id) {
                        saved = None;
                    }
                    if origin.is_some_and(|t| t.client == id) {
                        origin = None;
                    }
                    stale = targets[client].iter().flatten().copied().next().or(stale);
                    targets[client] = [None; 4];
                    clients[client] = None;
                    Ok(update)
                } else {
                    Ok(out)
                }
            }
            4 => {
                if let Some(t) = targets[client][slot] {
                    let old = scene.window(t).unwrap().metadata.geometry;
                    let geometry = workspace
                        .place_window(
                            (old.content().width, old.content().height),
                            Point {
                                x: i32::from(c[3]) * 2,
                                y: i32::from(c[4]),
                            },
                            0,
                        )
                        .unwrap();
                    scene.move_window(t, geometry, now)
                } else {
                    Ok(out)
                }
            }
            5 => {
                let code = [
                    K::LeftControl,
                    K::RightAlt,
                    K::Delete,
                    K::Tab,
                    K::A,
                    K::LeftShift,
                    K::RightControl,
                    K::LeftAlt,
                ][usize::from(c[3] % 8)] as u16;
                let state = match c[4] % 3 {
                    0 => KeyState::Released,
                    1 => KeyState::Pressed,
                    _ => KeyState::Repeated,
                };
                scene.key(code, state, event, now)
            }
            6 => {
                let sample = PointerSample {
                    position: Point {
                        x: i32::from(c[3]) * 3 - 100,
                        y: i32::from(c[4]) * 2 - 50,
                    },
                    buttons: u32::from(c[5] & 3) | (u32::from(c[5] >> 7) << 31),
                    time_ns: event,
                };
                pointer_sample = Some(sample);
                scene.pointer(sample, now)
            }
            7 => {
                seen.fill(false);
                origin = None;
                mask = u32::MAX;
                boundary = Some(now);
                scene.lost(now)
            }
            8 => {
                let choice = if c[7] & 1 == 0 {
                    UiChoice::Restore
                } else {
                    UiChoice::Select(targets[client][slot])
                };
                let update = scene.close_trusted_ui(choice, now);
                if update.is_ok() {
                    let expected = match choice {
                        UiChoice::Restore => saved,
                        UiChoice::Select(t) => t,
                    };
                    assert_eq!(scene.focused(), expected);
                    saved = None;
                }
                update
            }
            _ => {
                if let Some(t) = stale {
                    assert!(
                        scene
                            .insert(
                                t,
                                workspace
                                    .place_window((100, 100), Point { x: 0, y: 40 }, 0)
                                    .unwrap(),
                                now
                            )
                            .is_err()
                    );
                }
                Ok(out)
            }
        };
        match result {
            Ok(update) => out = update,
            Err(error) => {
                assert_eq!(scene.windows().collect::<Vec<_>>(), before);
                assert_eq!(scene.focused(), old_focus);
                assert_eq!(scene.trusted_ui_active(), old_ui);
                if c[0] % 10 == 5 || c[0] % 10 == 6 {
                    assert!(matches!(
                        error,
                        SceneError::TimeWentBackwards | SceneError::FutureInput
                    ));
                    scene.lost(now).unwrap();
                    seen.fill(false);
                    origin = None;
                    mask = u32::MAX;
                    boundary = Some(now);
                }
                continue;
            }
        }
        if let Some(sample) = pointer_sample {
            if mask == 0 && sample.buttons != 0 {
                origin = None;
            }
            if let Some(pointer) = out.pointer {
                assert!(!input_pending);
                assert!(scene.window(pointer.target).unwrap().metadata.presented);
                assert!(!scene.trusted_ui_active());
                assert!(boundary.is_none_or(|at| sample.time_ns > at));
                assert_eq!(pointer.buttons, sample.buttons);
                assert_eq!(pointer.time_ns, sample.time_ns);
                if mask != 0 {
                    assert_eq!(origin, Some(pointer.target));
                } else {
                    let p = out.position.unwrap();
                    let top = scene
                        .windows()
                        .rev()
                        .find(|w| contains(w.metadata.geometry.frame(), p))
                        .unwrap();
                    assert_eq!(top.metadata.target, pointer.target);
                    assert!(contains(top.metadata.geometry.content(), p));
                    if sample.buttons != 0 {
                        origin = Some(pointer.target);
                    }
                }
                if sample.buttons != 0 {
                    assert_eq!(scene.focused(), Some(pointer.target));
                }
            } else if mask != 0 && sample.buttons != 0 {
                origin = None;
            }
            if out.trusted.is_some() {
                assert!(!input_pending);
                assert!(boundary.is_none_or(|at| sample.time_ns > at));
            }
            if scene.trusted_ui_active() {
                assert!(out.trusted.is_none_or(|a| a == TrustedArea::Overlay));
            }
            mask = sample.buttons;
            if mask == 0 {
                origin = None;
            }
        }
        if out.lost.is_some() || out.gained.is_some() || out.trusted_ui_changed.is_some() {
            seen.fill(false);
            origin = None;
            boundary = Some(now);
        }
        if out.trusted_ui_changed == Some(true) {
            saved = old_focus;
        }
        if let Some(key) = out.key {
            assert!(!input_pending);
            assert_eq!(scene.focused(), Some(key.target));
            assert!(!scene.trusted_ui_active());
            assert!(boundary.is_none_or(|at| key.time_ns > at));
            assert_eq!(key.modifiers & !0xff, 0);
            let held = &mut seen[usize::from(key.code)];
            match key.state {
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
        let windows: Vec<_> = scene.windows().collect();
        assert!(windows.len() <= 16);
        for (index, w) in windows.iter().enumerate() {
            assert!(clients.contains(&Some(w.metadata.target.client)));
            assert!(
                !windows[..index]
                    .iter()
                    .any(|old| old.metadata.target == w.metadata.target)
            );
            assert!(
                windows
                    .iter()
                    .filter(|other| other.metadata.target.client == w.metadata.target.client)
                    .count()
                    <= 4
            );
        }
        if let Some(focus) = scene.focused() {
            assert_eq!(windows.last().unwrap().metadata.target, focus);
        }
        if scene.trusted_ui_active() {
            assert_eq!(scene.focused(), None);
        }
    }
});
