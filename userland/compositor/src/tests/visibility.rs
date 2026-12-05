use super::*;
use crate::PresentError;
use kitty_gfx::window_input::pointer::CLICK_GUARD_NS;
const SECOND: u64 = 1_000_000_000;

#[test]
fn failed_frame_cannot_certify_visible_focus_and_success_uses_the_final_clock() {
    let mut s = server();
    let time = Cell::new(0);
    let (_, w) = connect(&mut s, &time);
    request(
        &w,
        Request::CreateWindow {
            width: 16,
            height: 16,
            title: "notes",
        },
    );
    round(&mut s, &time);
    round(&mut s, &time);
    let target = s.scene().focused().unwrap();
    s.key(0, KeyState::Pressed, SECOND, || Ok(SECOND)).unwrap();
    assert_eq!(
        s.present_with(
            |f| {
                assert!(!f.scene().window(target).unwrap().metadata.presented);
                Err(Error::IO)
            },
            || Ok(SECOND + 1)
        ),
        Err(PresentError::Backend(Error::IO))
    );
    assert!(s.scene().input_awaiting_presentation());
    assert!(!s.scene().window(target).unwrap().metadata.presented);
    s.key(1, KeyState::Pressed, SECOND + 2, || Ok(SECOND + 2))
        .unwrap();
    let mut clock = [2 * SECOND, 3 * SECOND].into_iter();
    s.present_with(|_| Ok::<_, Error>(()), || Ok(clock.next().unwrap()))
        .unwrap();
    assert!(!s.scene().input_awaiting_presentation());
    assert_eq!(
        s.scene().window(target).unwrap().metadata.changed_at_ns,
        3 * SECOND
    );
    s.key(2, KeyState::Pressed, 2 * SECOND + 1, || Ok(3 * SECOND + 1))
        .unwrap();
    s.key(0, KeyState::Repeated, 3 * SECOND + 2, || Ok(3 * SECOND + 2))
        .unwrap();
    s.key(0, KeyState::Released, 3 * SECOND + 3, || Ok(3 * SECOND + 3))
        .unwrap();
    s.key(0, KeyState::Pressed, 3 * SECOND + 4, || Ok(3 * SECOND + 4))
        .unwrap();
    time.set(3 * SECOND + 4);
    round(&mut s, &time);
    let events: Vec<_> = w
        .borrow()
        .tx
        .iter()
        .filter_map(|m| match m.body {
            Event::Key { time_ns, .. } => Some(time_ns),
            _ => None,
        })
        .collect();
    assert_eq!(events, [3 * SECOND + 4]);
}

#[test]
fn delayed_background_frame_does_not_accept_clicks_at_the_metadata_timestamp() {
    let mut s = server();
    let time = Cell::new(0);
    let (a, aw) = connect(&mut s, &time);
    let at = create(&mut s, &aw, &time, a);
    let (b, bw) = connect(&mut s, &time);
    request(
        &bw,
        Request::CreateWindow {
            width: 16,
            height: 16,
            title: "background",
        },
    );
    round(&mut s, &time);
    round(&mut s, &time);
    let bt = s
        .scene()
        .windows()
        .find(|w| w.metadata.target.client == b)
        .unwrap()
        .metadata
        .target;
    let p = s
        .scene()
        .window(bt)
        .unwrap()
        .metadata
        .geometry
        .content()
        .origin;
    s.pointer(
        PointerSample {
            position: p,
            buttons: 1,
            time_ns: SECOND,
        },
        || Ok(SECOND),
    )
    .unwrap();
    assert_eq!(s.scene().focused(), Some(at));
    let mut clock = [2 * SECOND, 3 * SECOND].into_iter();
    s.present_with(|_| Ok::<_, Error>(()), || Ok(clock.next().unwrap()))
        .unwrap();
    assert_eq!(
        s.scene().window(bt).unwrap().metadata.changed_at_ns,
        3 * SECOND
    );
    s.pointer(
        PointerSample {
            position: p,
            buttons: 0,
            time_ns: 3 * SECOND + 1,
        },
        || Ok(3 * SECOND + 1),
    )
    .unwrap();
    let early = 3 * SECOND + CLICK_GUARD_NS - 1;
    s.pointer(
        PointerSample {
            position: p,
            buttons: 1,
            time_ns: early,
        },
        || Ok(early),
    )
    .unwrap();
    assert_eq!(s.scene().focused(), Some(at));
    s.pointer(
        PointerSample {
            position: p,
            buttons: 0,
            time_ns: early + 1,
        },
        || Ok(early + 1),
    )
    .unwrap();
    s.pointer(
        PointerSample {
            position: p,
            buttons: 1,
            time_ns: early + 2,
        },
        || Ok(early + 2),
    )
    .unwrap();
    assert_eq!(s.scene().focused(), Some(bt));
    assert!(s.scene().input_awaiting_presentation());
    s.present_with(|_| Ok::<_, Error>(()), || Ok(early + 3))
        .unwrap();
    assert_eq!(
        s.scene().window(bt).unwrap().metadata.changed_at_ns,
        3 * SECOND
    );
}
