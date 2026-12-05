use super::*;

fn sak(s: &mut WindowServer<Channel>, time: &Cell<u64>) {
    for state in [KeyState::Pressed, KeyState::Released] {
        for key in [K::LeftControl, K::LeftAlt, K::Delete] {
            time.set(time.get() + 1);
            s.key(key as u16, state, time.get(), || Ok(time.get()))
                .unwrap();
        }
    }
    assert!(s.scene().trusted_ui_active());
}
fn mouse(s: &mut WindowServer<Channel>, time: &Cell<u64>, at: Point, buttons: u32) {
    time.set(time.get() + 10);
    s.pointer(
        PointerSample {
            position: at,
            buttons,
            time_ns: time.get(),
        },
        || Ok(time.get()),
    )
    .unwrap();
}
fn neutral(s: &mut WindowServer<Channel>, time: &Cell<u64>, at: Point) {
    // The scene router and UI controller each require neutral input after
    // a visibility boundary; neither inherits a held application gesture.
    mouse(s, time, at, 0);
    mouse(s, time, at, 0);
}
fn click(s: &mut WindowServer<Channel>, time: &Cell<u64>, at: Point) {
    neutral(s, time, at);
    mouse(s, time, at, 1);
    mouse(s, time, at, 0);
}
fn row() -> Point {
    Point { x: 10, y: 20 }
}
fn next() -> Point {
    Point {
        x: 76,
        y: HEIGHT as i32 - 10,
    }
}

#[test]
fn chooser_covers_all_app_pixels_without_reading_or_adopting_bad_memory() {
    let file = font(true);
    let mut r = renderer(&file);
    let mut s = service();
    let time = Cell::new(0);
    let log = Log::default();
    let app = open(
        &mut s,
        &r,
        spec(Some((99, Color::rgb(3, 5, 7)))),
        &time,
        &log,
    );
    sak(&mut s, &time);
    log.borrow_mut().clear();
    let mut front = vec![0; LENGTH];
    let result = present(&mut s, &mut r, &mut front, &time).unwrap();
    assert_eq!(result.adopted, 0);
    assert!(s.pending_frame(app.target).is_some());
    assert!(s.displayed(app.target).is_none());
    assert!(!s.needs_presentation(&r));
    assert!(!log.borrow().iter().any(|(_, event)| *event == "read"));
    for y in 0..HEIGHT as i32 {
        for x in 0..WIDTH as i32 {
            assert!(
                [BACKGROUND, BADGE, TEXT, Color::rgb(0x25, 0x38, 0x4f)]
                    .contains(&pixel(&front, Point { x, y }))
            );
        }
    }
    click(&mut s, &time, row());
    assert!(!s.scene().trusted_ui_active());
    assert_eq!(s.scene().focused(), Some(app.target));
    assert!(s.scene().input_awaiting_presentation());
}

#[test]
fn controls_require_a_completed_render_and_fresh_gesture() {
    let file = font(true);
    let mut r = renderer(&file);
    let mut s = service();
    let time = Cell::new(0);
    let log = Log::default();
    let app = open(&mut s, &r, spec(None), &time, &log);
    sak(&mut s, &time);
    click(&mut s, &time, row());
    assert!(s.scene().trusted_ui_active());
    // A generic presenter cannot manufacture the private UI layout candidate.
    s.present_with(|_| Ok::<(), ()>(()), || Ok(time.get()))
        .unwrap();
    assert!(s.needs_presentation(&r));
    click(&mut s, &time, row());
    assert!(s.scene().trusted_ui_active());
    let result = s.present_with(
        |frame| {
            r.render(frame).unwrap();
            Err::<(), _>(Error::IO)
        },
        || Ok(time.get()),
    );
    assert!(matches!(result, Err(PresentError::Backend(Error::IO))));
    click(&mut s, &time, row());
    assert!(s.scene().trusted_ui_active());
    let mut front = vec![0; LENGTH];
    present(&mut s, &mut r, &mut front, &time).unwrap();
    neutral(&mut s, &time, row());
    mouse(&mut s, &time, row(), 1);
    mouse(&mut s, &time, row(), 3); // Extra button cancels the gesture.
    mouse(&mut s, &time, row(), 0);
    assert!(s.scene().trusted_ui_active());
    click(&mut s, &time, row());
    assert_eq!(s.scene().focused(), Some(app.target));
    assert!(!s.scene().trusted_ui_active());
}

#[test]
fn background_creation_and_repaint_do_not_retarget_a_held_row_click() {
    let file = font(true);
    let mut r = renderer(&file);
    let mut s = service();
    let time = Cell::new(0);
    let log = Log::default();
    let original = open(&mut s, &r, spec(None), &time, &log);
    sak(&mut s, &time);
    let mut front = vec![0; LENGTH];
    present(&mut s, &mut r, &mut front, &time).unwrap();
    neutral(&mut s, &time, row());
    mouse(&mut s, &time, row(), 1);
    let other = open(&mut s, &r, spec(None), &time, &log);
    present(&mut s, &mut r, &mut front, &time).unwrap();
    mouse(&mut s, &time, row(), 0);
    assert_eq!(s.scene().focused(), Some(original.target));
    assert_ne!(s.scene().focused(), Some(other.target));
    assert!(!s.scene().trusted_ui_active());
}

#[test]
fn removed_row_and_recycled_window_slot_never_select_the_replacement() {
    let file = font(true);
    let mut r = renderer(&file);
    let mut s = service();
    let time = Cell::new(0);
    let log = Log::default();
    let original = open(&mut s, &r, spec(None), &time, &log);
    sak(&mut s, &time);
    let mut front = vec![0; LENGTH];
    present(&mut s, &mut r, &mut front, &time).unwrap();
    neutral(&mut s, &time, row());
    mouse(&mut s, &time, row(), 1);
    request(
        &original.wire,
        Request::DestroyWindow {
            window: original.target.window,
        },
    );
    round(&mut s, &time);
    request(
        &original.wire,
        Request::CreateWindow {
            width: 16,
            height: 16,
            title: "replacement",
        },
    );
    round(&mut s, &time);
    round(&mut s, &time);
    assert!(s.scene().window(original.target).is_none());
    assert_eq!(s.scene().windows().len(), 1);
    present(&mut s, &mut r, &mut front, &time).unwrap();
    mouse(&mut s, &time, row(), 0);
    assert!(s.scene().trusted_ui_active());
    click(&mut s, &time, row());
    assert!(s.scene().trusted_ui_active());
    assert_eq!(s.scene().focused(), None);
}

#[test]
fn pagination_requires_paint_and_does_not_inherit_the_button_gesture() {
    let file = font(true);
    let mut r = renderer(&file);
    let mut s = service();
    let time = Cell::new(0);
    let log = Log::default();
    let _a = open(&mut s, &r, spec(None), &time, &log);
    let _b = open(&mut s, &r, spec(None), &time, &log);
    let targets: Vec<_> = s
        .scene()
        .windows()
        .rev()
        .map(|w| w.metadata.target)
        .collect();
    sak(&mut s, &time);
    let mut front = vec![0; LENGTH];
    present(&mut s, &mut r, &mut front, &time).unwrap();
    click(&mut s, &time, next());
    click(&mut s, &time, row()); // Page two is not presented yet.
    assert!(s.scene().trusted_ui_active());
    present(&mut s, &mut r, &mut front, &time).unwrap();
    // Release of a press older than the new layout cannot select its row.
    mouse(&mut s, &time, row(), 0);
    assert!(s.scene().trusted_ui_active());
    click(&mut s, &time, row());
    assert_eq!(s.scene().focused(), Some(targets[1]));
    assert!(!s.scene().trusted_ui_active());
}

#[test]
fn input_loss_and_drag_to_another_control_cannot_activate_a_row() {
    let file = font(true);
    let mut r = renderer(&file);
    let mut s = service();
    let time = Cell::new(0);
    let mut front = vec![0; LENGTH];
    sak(&mut s, &time);
    present(&mut s, &mut r, &mut front, &time).unwrap();
    let back = Point {
        x: 10,
        y: HEIGHT as i32 - 10,
    };
    neutral(&mut s, &time, back);
    mouse(&mut s, &time, back, 1);
    mouse(&mut s, &time, row(), 0);
    assert!(s.scene().trusted_ui_active());
    neutral(&mut s, &time, back);
    mouse(&mut s, &time, back, 1);
    time.set(time.get() + 1);
    s.lost(|| Ok(time.get())).unwrap();
    present(&mut s, &mut r, &mut front, &time).unwrap();
    mouse(&mut s, &time, back, 0);
    assert!(s.scene().trusted_ui_active());
    click(&mut s, &time, back);
    assert!(!s.scene().trusted_ui_active());
    assert_eq!(s.scene().focused(), None);
}

#[test]
fn chooser_does_not_publish_controls_when_the_completion_clock_fails() {
    let file = font(true);
    let mut r = renderer(&file);
    let mut s = service();
    let time = Cell::new(0);
    sak(&mut s, &time);
    let calls = Cell::new(0);
    let result = s.present_with(
        |frame| {
            r.render(frame).unwrap();
            Ok::<(), ()>(())
        },
        || {
            calls.set(calls.get() + 1);
            if calls.get() == 1 {
                Ok(time.get())
            } else {
                Err(Error::IO)
            }
        },
    );
    assert!(matches!(
        result,
        Err(PresentError::Service(ServiceError::Clock(Error::IO)))
    ));
    assert!(s.poisoned());
    assert!(!s.ui.has_layout());
}

#[test]
fn chooser_preserves_accented_trusted_name_glyphs_above_the_untrusted_title() {
    let file = font(true);
    let mut r = renderer(&file);
    let mut s = service();
    let time = Cell::new(0);
    let log = Log::default();
    open(
        &mut s,
        &r,
        RequestFixture {
            label: "Aá",
            title: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
            ..spec(None)
        },
        &time,
        &log,
    );
    sak(&mut s, &time);
    let mut front = vec![0; LENGTH];
    present(&mut s, &mut r, &mut front, &time).unwrap();
    let mut bytes = vec![0; 5 * 7 * 4];
    let mut canvas = Canvas::new(&mut bytes, 5, 7, 20).unwrap();
    canvas.fill_rect(
        Rect {
            origin: Point { x: 0, y: 0 },
            width: 5,
            height: 7,
        },
        BADGE,
    );
    canvas.draw_glyph(
        Point { x: 0, y: 0 },
        Psf2Font::parse(&file).unwrap().glyph_for_char('á').unwrap(),
        BACKGROUND,
    );
    for y in 0..7 {
        for x in 0..5 {
            assert_eq!(
                pixel(
                    &front,
                    Point {
                        x: 10 + x,
                        y: 19 + y
                    }
                ),
                canvas.as_surface().pixel(Point { x, y }).unwrap()
            );
        }
    }
}
