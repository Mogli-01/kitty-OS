use super::*;
use crate::{PresentError, PresentReport};
use kitty_gfx::{Canvas, Color, DoubleBuffer};

fn submitted() -> (
    WindowServer<Channel>,
    Rc<RefCell<Wire>>,
    WindowTarget,
    Cell<u64>,
    Log,
) {
    let log = Log::default();
    let mut s = server();
    let time = Cell::new(0);
    let (id, w) = connect(&mut s, &time);
    let t = create(&mut s, &w, &time, id);
    attach(&w, t, BufferSlot::First, memory(1, &log));
    commit(&w, t, BufferSlot::First);
    round(&mut s, &time);
    (s, w, t, time, log)
}
fn show(s: &mut WindowServer<Channel>, t: WindowTarget, time: &Cell<u64>) -> PresentReport {
    s.present_with(
        |f| {
            assert!(f.buffer(t).is_some());
            Ok::<_, Error>(())
        },
        || {
            time.set(time.get() + 1);
            Ok(time.get())
        },
    )
    .unwrap()
}
fn acknowledgements(w: &Rc<RefCell<Wire>>) -> Vec<Event> {
    w.borrow()
        .tx
        .iter()
        .filter_map(|m| {
            matches!(m.body, Event::Release { .. } | Event::FrameDone { .. }).then_some(m.body)
        })
        .collect()
}

#[test]
fn failed_presentation_keeps_submissions_mappings_and_events_then_forces_full_redraw() {
    let (mut s, w, t, time, log) = submitted();
    let error = s.present_with(
        |f| {
            assert_eq!(f.buffer(t).unwrap().0.id, 1);
            Err(Error::IO)
        },
        || Ok(100),
    );
    assert_eq!(error, Err(PresentError::Backend(Error::IO)));
    assert_eq!(s.pending_frame(t).unwrap().mapping.0.id, 1);
    assert!(s.displayed(t).is_none());
    assert_eq!(*log.borrow(), [(1, "map")]);
    assert_eq!(
        s.scene().damage().regions(),
        [Rect {
            origin: Point { x: 0, y: 0 },
            width: 600,
            height: 400
        }]
    );
    time.set(100);
    round(&mut s, &time);
    assert!(acknowledgements(&w).is_empty());
    assert_eq!(
        show(&mut s, t, &time),
        PresentReport {
            adopted: 1,
            closed: 0,
            pending: 0
        }
    );
    assert_eq!(s.displayed(t).unwrap().0.id, 1);
    assert!(!s.has_pending_frames());
    assert!(s.scene().damage().regions().is_empty());
}

#[test]
fn partial_damage_is_expanded_to_the_whole_display_after_backend_failure() {
    let (mut s, w, t, time, _) = submitted();
    show(&mut s, t, &time);
    round(&mut s, &time);
    let content = s.scene().window(t).unwrap().metadata.geometry.content();
    request(
        &w,
        Request::Commit {
            window: t.window,
            slot: BufferSlot::First,
            damage: DamageRects::from_slice(&[kitty_gfx::window_protocol::DamageRect {
                x: 3,
                y: 2,
                width: 1,
                height: 1,
            }]),
        },
    );
    round(&mut s, &time);
    assert_eq!(
        s.scene().damage().regions(),
        [Rect {
            origin: Point {
                x: content.origin.x + 3,
                y: content.origin.y + 2
            },
            width: 1,
            height: 1
        }]
    );
    assert_eq!(
        s.present_with(
            |f| {
                assert!(f.buffer(t).is_some());
                Err(Error::IO)
            },
            || {
                time.set(time.get() + 1);
                Ok(time.get())
            }
        ),
        Err(PresentError::Backend(Error::IO))
    );
    assert_eq!(
        s.scene().damage().regions(),
        [Rect {
            origin: Point { x: 0, y: 0 },
            width: 600,
            height: 400
        }]
    );
    assert!(s.pending_frame(t).is_some());
}

#[test]
fn completion_timestamp_and_events_follow_the_actual_software_frame_copy() {
    let mut s = WindowServer::new(64, 64, 4, 4).unwrap();
    let time = Cell::new(0);
    let (id, w) = connect(&mut s, &time);
    let t = create(&mut s, &w, &time, id);
    let log = Log::default();
    attach(&w, t, BufferSlot::First, memory(1, &log));
    commit(&w, t, BufferSlot::First);
    round(&mut s, &time);
    let copied = Cell::new(false);
    let reads = Cell::new(0);
    let mut front = vec![0; 64 * 64 * 4];
    let mut back = front.clone();
    let color = Color::rgb(10, 20, 30);
    let report = s
        .present_with(
            |f| {
                assert!(acknowledgements(&w).is_empty());
                assert_eq!(f.trusted_label(id), Some("Editor"));
                assert_eq!(f.title(t), Some("notes"));
                assert!(!f.damage().regions().is_empty());
                let content = f.scene().window(t).unwrap().metadata.geometry.content();
                {
                    let front_canvas = Canvas::new(&mut front, 64, 64, 64 * 4).unwrap();
                    let back_canvas = Canvas::new(&mut back, 64, 64, 64 * 4).unwrap();
                    let mut buffers = DoubleBuffer::new(front_canvas, back_canvas).unwrap();
                    assert_eq!(f.buffer(t).unwrap().0.id, 1);
                    buffers.draw().fill_rect(content, color);
                    buffers.present();
                }
                let offset = (content.origin.y as usize * 64 + content.origin.x as usize) * 4;
                assert_eq!(&front[offset..offset + 4], color.to_bgra());
                assert!(acknowledgements(&w).is_empty());
                copied.set(true);
                Ok::<_, Error>(())
            },
            || {
                reads.set(reads.get() + 1);
                if reads.get() == 1 {
                    Ok(100)
                } else {
                    assert!(copied.get());
                    Ok(200)
                }
            },
        )
        .unwrap();
    assert_eq!(report.adopted, 1);
    time.set(200);
    round(&mut s, &time);
    assert_eq!(
        acknowledgements(&w),
        [Event::FrameDone {
            window: t.window,
            time_ns: 200
        }]
    );
}

#[test]
fn both_initial_slots_are_presented_in_order_and_release_precedes_completion() {
    let (mut s, w, t, time, log) = submitted();
    attach(&w, t, BufferSlot::Second, memory(2, &log));
    commit(&w, t, BufferSlot::Second);
    round(&mut s, &time);
    let first = show(&mut s, t, &time);
    assert_eq!((first.adopted, first.pending), (1, 1));
    assert_eq!(s.displayed(t).unwrap().0.id, 1);
    assert_eq!(s.pending_frame(t).unwrap().mapping.0.id, 2);
    assert!(!s.scene().damage().regions().is_empty());
    round(&mut s, &time);
    assert_eq!(acknowledgements(&w).len(), 1);
    show(&mut s, t, &time);
    let completed = time.get();
    round(&mut s, &time);
    let events = acknowledgements(&w);
    assert_eq!(
        &events[1..],
        [
            Event::Release {
                window: t.window,
                slot: BufferSlot::First
            },
            Event::FrameDone {
                window: t.window,
                time_ns: completed
            }
        ]
    );
    assert_eq!(s.displayed(t).unwrap().0.id, 2);
    assert!(!s.has_pending_frames());
    assert_eq!(*log.borrow(), [(1, "map"), (2, "map")]); // RELEASE does not unmap the attached slot.
    attach(&w, t, BufferSlot::First, memory(3, &log));
    round(&mut s, &time);
    assert!(
        log.borrow()
            .ends_with(&[(1, "unmap"), (1, "close"), (3, "map")])
    );
}

#[test]
fn rereading_one_submission_is_idempotent_and_same_slot_updates_never_release_it() {
    let (mut s, w, t, time, _) = submitted();
    let report = s
        .present_with(
            |f| {
                assert_eq!(f.buffer(t).unwrap().0.id, f.buffer(t).unwrap().0.id);
                Ok::<_, Error>(())
            },
            || Ok(100),
        )
        .unwrap();
    assert_eq!(report.adopted, 1);
    time.set(100);
    round(&mut s, &time);
    commit(&w, t, BufferSlot::First);
    round(&mut s, &time);
    assert_eq!(show(&mut s, t, &time).adopted, 1);
    round(&mut s, &time);
    let events = acknowledgements(&w);
    assert_eq!(events.len(), 2);
    assert!(events.iter().all(|e| matches!(e, Event::FrameDone { .. })));
    assert_eq!(s.displayed(t).unwrap().0.id, 1);
    assert_eq!(show(&mut s, t, &time).adopted, 0); // Redraw, no new submission.
    round(&mut s, &time);
    assert_eq!(acknowledgements(&w).len(), 2);
}

#[test]
fn selection_is_per_client_and_skipped_windows_retain_their_dirty_submission() {
    let (mut s, aw, at, time, log) = submitted();
    let (b, bw) = connect(&mut s, &time);
    let bt = create(&mut s, &bw, &time, b);
    assert_eq!(at.window, bt.window);
    attach(&bw, bt, BufferSlot::First, memory(2, &log));
    commit(&bw, bt, BufferSlot::First);
    round(&mut s, &time);
    assert_eq!(
        show(&mut s, at, &time),
        PresentReport {
            adopted: 1,
            closed: 0,
            pending: 1
        }
    );
    assert_eq!(s.pending_frame(bt).unwrap().mapping.0.id, 2);
    assert!(s.displayed(bt).is_none());
    let content = s.scene().window(bt).unwrap().metadata.geometry.content();
    assert!(
        s.scene()
            .damage()
            .regions()
            .iter()
            .any(|r| r.intersection(content) == Some(content))
    );
    round(&mut s, &time);
    assert_eq!(acknowledgements(&aw).len(), 1);
    assert!(acknowledgements(&bw).is_empty());
    assert_eq!(show(&mut s, bt, &time).pending, 0);
    assert!(s.scene().damage().regions().is_empty());
}

#[test]
fn metadata_or_old_image_inspection_does_not_consume_a_new_submission() {
    let (mut s, w, t, time, log) = submitted();
    show(&mut s, t, &time);
    round(&mut s, &time);
    attach(&w, t, BufferSlot::Second, memory(2, &log));
    commit(&w, t, BufferSlot::Second);
    round(&mut s, &time);
    let report = s
        .present_with(
            |f| {
                assert!(f.scene().window(t).is_some());
                assert_eq!(f.displayed(t).unwrap().0.id, 1);
                assert_eq!(f.title(t), Some("notes"));
                Ok::<_, Error>(())
            },
            || {
                time.set(time.get() + 1);
                Ok(time.get())
            },
        )
        .unwrap();
    assert_eq!((report.adopted, report.pending), (0, 1));
    assert_eq!(s.displayed(t).unwrap().0.id, 1);
    assert_eq!(s.pending_frame(t).unwrap().mapping.0.id, 2);
    round(&mut s, &time);
    assert_eq!(acknowledgements(&w).len(), 1);
}

#[test]
fn post_presentation_clock_failure_closes_resources_without_acknowledging() {
    let (mut s, w, t, _, log) = submitted();
    let presented = Cell::new(false);
    let mut clock = [Ok(100), Err(Error::IO)].into_iter();
    assert_eq!(
        s.present_with(
            |f| {
                assert_eq!(f.buffer(t).unwrap().0.id, 1);
                presented.set(true);
                Ok::<_, Error>(())
            },
            || clock.next().unwrap()
        ),
        Err(PresentError::Service(ServiceError::Clock(Error::IO)))
    );
    assert!(presented.get());
    assert!(s.poisoned());
    assert!(w.borrow().closed);
    assert!(acknowledgements(&w).is_empty());
    assert_eq!(*log.borrow(), [(1, "map"), (1, "unmap"), (1, "close")]);
    assert_eq!(
        s.present_with(
            |_| -> Result<(), Error> { panic!("poisoned server called presenter") },
            || Ok(200)
        ),
        Err(PresentError::Service(ServiceError::Poisoned))
    );
}

#[test]
fn stale_generation_and_missing_buffer_never_create_a_receipt() {
    let (mut s, w, t, time, _) = submitted();
    request(&w, Request::DestroyWindow { window: t.window });
    round(&mut s, &time);
    let next = create(&mut s, &w, &time, t.client);
    let report = s
        .present_with(
            |f| {
                assert!(f.buffer(t).is_none());
                assert!(f.buffer(next).is_none());
                Ok::<_, Error>(())
            },
            || {
                time.set(time.get() + 1);
                Ok(time.get())
            },
        )
        .unwrap();
    assert_eq!(report, PresentReport::default());
    round(&mut s, &time);
    assert!(acknowledgements(&w).is_empty());
}

#[test]
fn failed_new_frame_preserves_the_previous_frames_unsent_acknowledgement() {
    let (mut s, w, t, time, log) = submitted();
    attach(&w, t, BufferSlot::Second, memory(2, &log));
    commit(&w, t, BufferSlot::Second);
    round(&mut s, &time);
    show(&mut s, t, &time); // FRAME_DONE is queued, not sent yet.
    let completed = time.get();
    let result = s.present_with(
        |f| {
            assert_eq!(f.buffer(t).unwrap().0.id, 2);
            Err(Error::IO)
        },
        || {
            time.set(time.get() + 1);
            Ok(time.get())
        },
    );
    assert_eq!(result, Err(PresentError::Backend(Error::IO)));
    round(&mut s, &time);
    assert_eq!(
        acknowledgements(&w),
        [Event::FrameDone {
            window: t.window,
            time_ns: completed
        }]
    );
    assert_eq!(s.displayed(t).unwrap().0.id, 1);
    assert_eq!(s.pending_frame(t).unwrap().mapping.0.id, 2);
}
