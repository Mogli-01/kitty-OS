use super::*;

fn present_regions(
    s: &mut WindowServer<Channel>,
    r: &mut SceneRenderer<'_>,
    front: &mut [u8],
    time: &Cell<u64>,
) -> Vec<Rect> {
    let mut regions = Vec::new();
    s.present_with(
        |frame| {
            let rendered = r.render(frame)?;
            regions.extend_from_slice(rendered.regions());
            let mut canvas = Canvas::new(front, WIDTH, HEIGHT, PITCH).unwrap();
            for &region in rendered.regions() {
                canvas.blit(rendered.surface(), region, region.origin);
            }
            Ok::<(), RenderError>(())
        },
        || {
            time.set(time.get() + 1);
            Ok(time.get())
        },
    )
    .unwrap();
    regions
}

fn move_pointer(s: &mut WindowServer<Channel>, at: Point, time: &Cell<u64>) {
    time.set(time.get() + 10);
    s.pointer(
        PointerSample {
            position: at,
            buttons: 0,
            time_ns: time.get(),
        },
        || Ok(time.get()),
    )
    .unwrap();
}

#[test]
fn cursor_only_motion_schedules_partial_repaint_and_leaves_no_trail() {
    let file = font(true);
    let mut r = renderer(&file);
    let mut s = service();
    let time = Cell::new(0);
    let mut front = vec![0; LENGTH];
    assert!(r.needs_render(s.scene()));
    present(&mut s, &mut r, &mut front, &time).unwrap();
    assert!(!r.needs_render(s.scene()));
    let base = front.clone();
    for (x, y) in [(12, 30), (55, 39), (12, 30)] {
        move_pointer(&mut s, Point { x, y }, &time);
        assert!(s.scene().damage().regions().is_empty());
        assert!(r.needs_render(s.scene()));
        let regions = present_regions(&mut s, &mut r, &mut front, &time);
        assert!(!r.needs_render(s.scene()));
        assert_eq!(pixel(&front, Point { x: x + 1, y: y + 2 }), TEXT);
        for at in [Point { x: 13, y: 32 }, Point { x: 56, y: 41 }] {
            if at != (Point { x: x + 1, y: y + 2 }) {
                assert_eq!(pixel(&front, at), pixel(&base, at));
            }
        }
        assert!(regions.iter().all(|rect| rect.width <= 16));
    }
    // An unchanged pointer position does not schedule another redraw.
    let before = front.clone();
    move_pointer(&mut s, Point { x: 12, y: 30 }, &time);
    assert!(!r.needs_render(s.scene()));
    let regions = present_regions(&mut s, &mut r, &mut front, &time);
    assert_eq!(front, before);
    assert!(regions.is_empty());
}

#[test]
fn cursor_is_above_app_pixels_and_bar_and_restores_both_on_loss() {
    let file = font(true);
    let mut r = renderer(&file);
    let mut s = service();
    let time = Cell::new(0);
    let log = Log::default();
    let app = open(
        &mut s,
        &r,
        spec(Some((1, Color::rgb(3, 5, 7)))),
        &time,
        &log,
    );
    let mut front = vec![0; LENGTH];
    present(&mut s, &mut r, &mut front, &time).unwrap();
    let content = s
        .scene()
        .window(app.target)
        .unwrap()
        .metadata
        .geometry
        .content();
    for at in [content.origin, Point { x: 60, y: 1 }] {
        move_pointer(&mut s, at, &time);
        present(&mut s, &mut r, &mut front, &time).unwrap();
        assert_eq!(
            pixel(
                &front,
                Point {
                    x: at.x + 1,
                    y: at.y + 2
                }
            ),
            TEXT
        );
        time.set(time.get() + 1);
        s.lost(|| Ok(time.get())).unwrap();
        assert_eq!(s.scene().pointer_position(), None);
        assert!(r.needs_render(s.scene()));
        present(&mut s, &mut r, &mut front, &time).unwrap();
        // Loss also clears focus, so compare to a complete render of that
        // resulting scene rather than the earlier focused decoration/bar.
        let mut reference = renderer(&file);
        let mut expected = vec![0; LENGTH];
        present(&mut s, &mut reference, &mut expected, &time).unwrap();
        assert!(
            front == expected,
            "cursor removal must match full recomposition"
        );
        assert!(!r.needs_render(s.scene()));
    }
}

#[test]
fn cursor_survives_repaint_underneath_and_keeps_transparent_pixels_clear() {
    let file = font(true);
    let mut r = renderer(&file);
    let mut s = service();
    let time = Cell::new(0);
    let log = Log::default();
    let app = open(
        &mut s,
        &r,
        spec(Some((1, Color::rgb(3, 5, 7)))),
        &time,
        &log,
    );
    let mut front = vec![0; LENGTH];
    present(&mut s, &mut r, &mut front, &time).unwrap();
    let at = s
        .scene()
        .window(app.target)
        .unwrap()
        .metadata
        .geometry
        .content()
        .origin;
    move_pointer(&mut s, at, &time);
    present(&mut s, &mut r, &mut front, &time).unwrap();
    let before = front.clone();
    for _ in 0..3 {
        commit(&app.wire, app.target, BufferSlot::First);
        round(&mut s, &time);
        present(&mut s, &mut r, &mut front, &time).unwrap();
        round(&mut s, &time);
        assert_eq!(front, before);
    }
    app.color.set(Color::rgb(20, 40, 60).to_bgra());
    commit(&app.wire, app.target, BufferSlot::First);
    round(&mut s, &time);
    present(&mut s, &mut r, &mut front, &time).unwrap();
    assert_eq!(
        pixel(
            &front,
            Point {
                x: at.x + 1,
                y: at.y + 2
            }
        ),
        TEXT
    );
    // Transparent sprite pixels reveal the newly submitted application.
    assert_eq!(
        pixel(
            &front,
            Point {
                x: at.x + 12,
                y: at.y + 2
            }
        ),
        Color::rgb(20, 40, 60)
    );
}

#[test]
fn failed_display_copy_retries_a_full_frame_with_the_latest_cursor() {
    let file = font(true);
    let mut r = renderer(&file);
    let mut s = service();
    let time = Cell::new(0);
    let mut front = vec![0; LENGTH];
    present(&mut s, &mut r, &mut front, &time).unwrap();
    move_pointer(&mut s, Point { x: 12, y: 30 }, &time);
    let result = s.present_with(
        |frame| {
            let rendered = r.render(frame).unwrap();
            // Model a display that writes part of the image before failing.
            let mut canvas = Canvas::new(&mut front, WIDTH, HEIGHT, PITCH).unwrap();
            canvas.blit(
                rendered.surface(),
                Rect {
                    origin: Point { x: 0, y: 0 },
                    width: WIDTH,
                    height: 40,
                },
                Point { x: 0, y: 0 },
            );
            Err::<(), _>(Error::IO)
        },
        || Ok(time.get()),
    );
    assert!(matches!(result, Err(PresentError::Backend(Error::IO))));
    assert!(r.needs_render(s.scene()));
    move_pointer(&mut s, Point { x: 60, y: 40 }, &time);
    let regions = present_regions(&mut s, &mut r, &mut front, &time);
    assert_eq!(
        regions,
        &[Rect {
            origin: Point { x: 0, y: 0 },
            width: WIDTH,
            height: HEIGHT,
        }]
    );
    assert_eq!(pixel(&front, Point { x: 13, y: 32 }), BACKGROUND);
    assert_eq!(pixel(&front, Point { x: 61, y: 42 }), TEXT);
}

#[test]
fn cursor_clamps_extreme_input_and_does_not_follow_rejected_events() {
    let file = font(true);
    let mut r = renderer(&file);
    let mut s = service();
    let time = Cell::new(0);
    let mut front = vec![0; LENGTH];
    for raw in [
        Point {
            x: i32::MAX,
            y: i32::MAX,
        },
        Point {
            x: i32::MIN,
            y: i32::MIN,
        },
    ] {
        move_pointer(&mut s, raw, &time);
        let at = Point {
            x: raw.x.clamp(0, WIDTH as i32 - 1),
            y: raw.y.clamp(0, HEIGHT as i32 - 1),
        };
        assert_eq!(s.scene().pointer_position(), Some(at));
        present(&mut s, &mut r, &mut front, &time).unwrap();
        assert_eq!(pixel(&front, at), BACKGROUND);
    }
    assert!(
        s.pointer(
            PointerSample {
                position: Point { x: 40, y: 40 },
                buttons: 0,
                time_ns: time.get() + 100,
            },
            || Ok(time.get())
        )
        .is_err()
    );
    assert_eq!(s.scene().pointer_position(), Some(Point { x: 0, y: 0 }));
    assert!(!r.needs_render(s.scene()));
}
