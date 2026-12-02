use super::*;
use crate::window_protocol::{Rejection, Request};

fn connected() -> (ClientSession<()>, Message<Event>, u32) {
    let mut session = ClientSession::new();
    let welcome = session
        .accept(Message {
            serial: 7,
            body: Request::Hello,
        })
        .unwrap()
        .unwrap();
    let window = session.insert_window(()).unwrap();
    (session, welcome, window)
}

fn event(body: Event) -> Message<Event> {
    Message { serial: 0, body }
}

fn next(session: &mut ClientSession<()>) -> Option<Message<Event>> {
    let mut output = None;
    assert_eq!(
        session.send_next(|message| {
            output = Some(message);
            Ok::<_, ()>(())
        }),
        Ok(output.is_some())
    );
    output
}

#[test]
fn sends_replies_in_order_and_keeps_them_under_backpressure() {
    let (mut session, welcome, window) = connected();
    let close = event(Event::CloseRequest { window });
    let error = Message {
        serial: 8,
        body: Event::Error {
            code: Rejection::InvalidArgument,
        },
    };
    for message in [welcome, close, error] {
        assert_eq!(session.enqueue(message), Ok(()));
    }

    assert!(!session.can_read_requests());
    assert_eq!(
        session.send_next(|message| {
            assert_eq!(message, welcome);
            Err("channel full")
        }),
        Err("channel full")
    );
    assert_eq!(next(&mut session), Some(welcome));
    assert_eq!(next(&mut session), Some(close));
    assert!(!session.can_read_requests());
    assert_eq!(next(&mut session), Some(error));
    assert!(session.can_read_requests());
    assert_eq!(next(&mut session), None);
}

#[test]
fn motion_coalesces_without_crossing_button_transitions_or_other_events() {
    let (mut session, _, window) = connected();
    let pointer = |x, buttons| {
        event(Event::Pointer {
            window,
            x,
            y: 1,
            buttons,
            time_ns: 2,
        })
    };
    let leave = event(Event::PointerLeave { window });
    session.enqueue(pointer(0, 1)).unwrap();
    session.enqueue_pointer_motion(window, 1, 1, 1, 2).unwrap();
    session.enqueue_pointer_motion(window, 2, 1, 1, 2).unwrap();
    session.enqueue(leave).unwrap();
    session.enqueue_pointer_motion(window, 3, 1, 1, 2).unwrap();
    session.enqueue(pointer(4, 0)).unwrap();

    for expected in [
        pointer(0, 1),
        pointer(2, 1),
        leave,
        pointer(3, 1),
        pointer(4, 0),
    ] {
        assert_eq!(next(&mut session), Some(expected));
    }
    assert_eq!(next(&mut session), None);
}

#[test]
fn frame_events_wait_for_ordered_messages_and_expire_with_the_window() {
    let (mut session, welcome, window) = connected();
    let frame = |window, time_ns| event(Event::FrameDone { window, time_ns });
    let release = |window, slot| event(Event::Release { window, slot });
    for message in [
        frame(window, 2),
        release(window, BufferSlot::Second),
        release(window, BufferSlot::First),
        release(window, BufferSlot::Second),
        frame(window, 4),
        welcome,
    ] {
        session.enqueue(message).unwrap();
    }

    assert_eq!(next(&mut session), Some(welcome));
    assert!(session.can_read_requests());
    assert_eq!(
        session.send_next(|_| Err("channel full")),
        Err("channel full")
    );
    assert_eq!(next(&mut session), Some(release(window, BufferSlot::First)));
    assert_eq!(
        next(&mut session),
        Some(release(window, BufferSlot::Second))
    );
    assert_eq!(next(&mut session), Some(frame(window, 4)));

    session.enqueue(frame(window, 8)).unwrap();
    session.enqueue(release(window, BufferSlot::First)).unwrap();
    session.remove_window(window).unwrap();
    let replacement = session.insert_window(()).unwrap();
    assert_eq!(
        session.enqueue(frame(window, 9)),
        Err(QueueError::UnknownWindow)
    );
    assert_eq!(next(&mut session), None);
    session.enqueue(frame(replacement, 10)).unwrap();
    assert_eq!(next(&mut session), Some(frame(replacement, 10)));
    assert_eq!(next(&mut session), None);
}

#[test]
fn the_ring_wraps_and_overflow_closes_the_client() {
    let (mut session, _, window) = connected();
    let error = |serial| Message {
        serial,
        body: Event::Error {
            code: Rejection::LimitReached,
        },
    };
    for i in 0..31 {
        session.enqueue(error(i)).unwrap();
        assert_eq!(next(&mut session), Some(error(i)));
    }
    for i in 0..QUEUE_CAPACITY as u32 - 1 {
        session.enqueue(error(i)).unwrap();
    }
    session.enqueue_pointer_motion(window, 1, 0, 0, 0).unwrap();
    assert_eq!(session.enqueue_pointer_motion(window, 2, 0, 0, 0), Ok(()));
    assert_eq!(next(&mut session), Some(error(0)));
    session.enqueue(error(99)).unwrap();
    assert_eq!(session.enqueue(error(100)), Err(QueueError::Full));
    assert!(!session.can_read_requests());
    assert_eq!(next(&mut session), None);
    assert_eq!(session.into_windows().count(), 1);
}
