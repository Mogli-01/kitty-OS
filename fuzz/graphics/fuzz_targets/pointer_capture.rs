#![no_main]
use kitty_gfx::window_input::pointer::{
    CLICK_GUARD_NS, PointerRouter, PointerSample, PointerWindow,
};
use kitty_gfx::window_session::geometry::Workspace;
use kitty_gfx::{Point, Rect};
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
    let workspace = Workspace::new(600, 400, 20, 16).unwrap();
    let mut router = PointerRouter::<u32>::new(600, 400, 20).unwrap();
    let mut windows: [Option<PointerWindow<u32>>; 4] = [None; 4];
    let mut generation = 0u32;
    let mut time = 0u64;
    let mut focus = None;
    let mut trusted_ui = false;
    let mut previous_mask = 0u32;
    let mut sequence_target = None;
    for chunk in data.as_chunks::<8>().0.iter().take(1024) {
        let slot = usize::from(chunk[1] % 4);
        time = time.saturating_add(u64::from(chunk[6]) * 10_000_000);
        match chunk[0] % 8 {
            0 | 1 => {
                if let Some(old) = windows[slot]
                    && sequence_target == Some(old.target)
                {
                    sequence_target = None;
                }
                generation += 1; // At most 1024 commands, below the shift bound.
                windows[slot] = (chunk[0] % 8 == 1).then(|| PointerWindow {
                    target: (generation << 2) | slot as u32,
                    geometry: workspace
                        .place_window(
                            (100, 100),
                            Point {
                                x: i32::from(chunk[2]) * 2,
                                y: i32::from(chunk[3]),
                            },
                            0,
                        )
                        .unwrap(),
                    changed_at_ns: time,
                    presented: true,
                });
            }
            2 => {
                if let Some(w) = &mut windows[slot] {
                    w.geometry = workspace
                        .place_window(
                            (100, 100),
                            Point {
                                x: i32::from(chunk[2]) * 2,
                                y: i32::from(chunk[3]),
                            },
                            0,
                        )
                        .unwrap();
                    w.changed_at_ns = time;
                }
            }
            3 => {
                let selected = windows[slot].map(|w| w.target);
                if selected != focus {
                    router.cancel();
                    sequence_target = None;
                }
                focus = selected;
            }
            4 => {
                trusted_ui = !trusted_ui;
                router.cancel();
                sequence_target = None;
            }
            5 => {
                router.lost();
                focus = None;
                sequence_target = None;
                previous_mask = u32::MAX; // Unknown until a complete neutral sample.
            }
            _ => {
                let buttons = u32::from(chunk[7] & 7) | (u32::from(chunk[7] >> 7) << 31);
                let sample = PointerSample {
                    position: Point {
                        x: i32::from(i16::from_le_bytes([chunk[2], chunk[3]])),
                        y: i32::from(i16::from_le_bytes([chunk[4], chunk[5]])),
                    },
                    buttons,
                    time_ns: time,
                };
                let snapshot: Vec<_> = windows.iter().flatten().copied().collect();
                let out = router.push(sample, &snapshot, focus, trusted_ui).unwrap();
                assert_eq!(out.position.x, sample.position.x.clamp(0, 599));
                assert_eq!(out.position.y, sample.position.y.clamp(0, 399));
                if previous_mask == 0 && buttons != 0 {
                    sequence_target = None;
                }
                if trusted_ui {
                    assert!(out.pointer.is_none());
                    assert!(out.focus.is_none());
                }
                if let Some(pointer) = out.pointer {
                    assert!(!trusted_ui);
                    let window = snapshot
                        .iter()
                        .find(|w| w.target == pointer.target)
                        .unwrap();
                    assert_eq!(pointer.buttons, buttons);
                    assert_eq!(pointer.time_ns, time);
                    assert_eq!(pointer.button_transition, previous_mask != buttons);
                    assert_eq!(
                        pointer.local,
                        Point {
                            x: out.position.x - window.geometry.content().origin.x,
                            y: out.position.y - window.geometry.content().origin.y,
                        }
                    );
                    if previous_mask != 0 {
                        assert_eq!(sequence_target, Some(pointer.target));
                    } else {
                        let top = snapshot
                            .iter()
                            .rev()
                            .find(|w| contains(w.geometry.frame(), out.position))
                            .unwrap();
                        assert_eq!(top.target, pointer.target);
                        assert!(contains(top.geometry.content(), out.position));
                        if buttons != 0 {
                            assert!(time - top.changed_at_ns >= CLICK_GUARD_NS);
                            sequence_target = Some(pointer.target);
                        }
                    }
                    if buttons != 0 {
                        assert_eq!(Some(pointer.target), focus);
                    }
                } else if previous_mask != 0 && buttons != 0 {
                    sequence_target = None;
                }
                if let Some(target) = out.focus {
                    assert_eq!(previous_mask, 0);
                    assert_ne!(buttons, 0);
                    assert_ne!(focus, Some(target));
                    assert!(out.pointer.is_none() && out.trusted.is_none());
                    let top = snapshot
                        .iter()
                        .rev()
                        .find(|w| contains(w.geometry.frame(), out.position))
                        .unwrap();
                    assert_eq!(top.target, target);
                    assert!(time - top.changed_at_ns >= CLICK_GUARD_NS);
                    focus = Some(target); // Apply the trusted user-click transition.
                    router.cancel();
                    sequence_target = None;
                }
                previous_mask = buttons;
                if buttons == 0 {
                    sequence_target = None;
                }
            }
        }
    }
});
