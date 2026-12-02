use core::cell::Cell;

use super::*;
use crate::window_protocol::DamageRect;
use crate::window_protocol::{Message, Request};

const WHOLE: DamageRects<'_> = DamageRects::from_slice(&[]);
const FIRST: BufferSlot = BufferSlot::First;
const SECOND: BufferSlot = BufferSlot::Second;

fn connected<T>() -> ClientSession<WindowBuffers<T>> {
    let mut session = ClientSession::new();
    session
        .accept(Message {
            serial: 1,
            body: Request::Hello,
        })
        .unwrap();
    session
}

fn add_window<T>(session: &mut ClientSession<WindowBuffers<T>>) -> u32 {
    session
        .insert_window(WindowBuffers::new(32, 33).unwrap())
        .ok()
        .unwrap()
}

#[test]
fn checks_the_rounded_size_and_counts_mappings_across_windows() {
    assert!(WindowBuffers::<()>::new(2048, 2048).is_ok());
    assert!(WindowBuffers::<()>::new(2048, 2049).is_err());
    assert!(WindowBuffers::<()>::new(0, 2048).is_err());
    assert!(WindowBuffers::<()>::new(u32::MAX, u32::MAX).is_err());

    let mut session = connected();
    let a = add_window(&mut session);
    let b = add_window(&mut session);
    let c = add_window(&mut session);
    assert_eq!(
        session.attach_buffer(a, FIRST, 4096, || unreachable!()),
        Err(Rejection::InvalidBuffer)
    );
    for window in [a, b] {
        for slot in [FIRST, SECOND] {
            assert_eq!(
                session.attach_buffer(window, slot, 8192, || Some(())),
                Ok(())
            );
        }
    }
    assert_eq!(
        session.attach_buffer(c, FIRST, 8192, || unreachable!()),
        Err(Rejection::LimitReached)
    );
    assert_eq!(session.attach_buffer(a, FIRST, 8192, || Some(())), Ok(()));
    assert!(session.remove_window(b).is_some());
    assert_eq!(
        session.attach_buffer(b, FIRST, 8192, || unreachable!()),
        Err(Rejection::UnknownWindow)
    );
    assert_eq!(session.attach_buffer(c, FIRST, 8192, || Some(())), Ok(()));
}

#[test]
fn replacement_drops_the_old_mapping_before_mapping_and_failure_frees_the_slot() {
    struct Mapping<'a>(&'a Cell<u32>);

    impl Drop for Mapping<'_> {
        fn drop(&mut self) {
            self.0.set(self.0.get() + 1);
        }
    }

    let drops = Cell::new(0);
    let mut session = connected();
    let id = add_window(&mut session);
    assert_eq!(
        session.attach_buffer(id, FIRST, 8192, || Some(Mapping(&drops))),
        Ok(())
    );

    let incoming = Mapping(&drops);
    assert_eq!(
        session.attach_buffer(id, FIRST, 4096, move || Some(incoming)),
        Err(Rejection::InvalidBuffer)
    );
    assert_eq!(drops.get(), 1);
    assert_eq!(
        session.attach_buffer(id, FIRST, 8192, || {
            assert_eq!(drops.get(), 2);
            None
        }),
        Err(Rejection::InvalidBuffer)
    );
    assert_eq!(
        session.window_mut(id).unwrap().commit(FIRST, WHOLE),
        Err(Rejection::InvalidBuffer)
    );
    assert_eq!(
        session.attach_buffer(id, FIRST, 8192, || Some(Mapping(&drops))),
        Ok(())
    );
    drop(session);
    assert_eq!(drops.get(), 3);
}

#[test]
fn releases_the_previous_buffer_only_after_presentation() {
    let mut session = connected();
    let id = add_window(&mut session);
    assert_eq!(session.attach_buffer(id, FIRST, 8192, || Some(1)), Ok(()));
    assert_eq!(session.attach_buffer(id, SECOND, 8192, || Some(2)), Ok(()));

    let buffers = session.window_mut(id).unwrap();
    assert!(buffers.frame().is_none());
    assert!(buffers.displayed().is_none());
    // Both slots can be submitted before the first display refresh.
    assert_eq!(buffers.commit(SECOND, WHOLE), Ok(()));
    assert_eq!(buffers.commit(FIRST, WHOLE), Ok(()));
    assert_eq!(*buffers.frame().unwrap().mapping, 2);
    for slot in [FIRST, SECOND] {
        assert_eq!(
            session.attach_buffer(id, slot, 8192, || unreachable!()),
            Err(Rejection::InvalidArgument)
        );
    }

    let buffers = session.window_mut(id).unwrap();
    assert_eq!(buffers.displayed(), None);
    assert_eq!(buffers.finish_frame(), None);
    assert_eq!(buffers.displayed(), Some(&2));
    assert_eq!(*buffers.frame().unwrap().mapping, 1);
    assert_eq!(buffers.finish_frame(), Some(SECOND));
    assert_eq!(buffers.displayed(), Some(&1));
    assert!(buffers.frame().is_none());

    assert_eq!(session.attach_buffer(id, SECOND, 8192, || Some(3)), Ok(()));
    assert_eq!(
        session.attach_buffer(id, FIRST, 8192, || unreachable!()),
        Err(Rejection::InvalidArgument)
    );
}

#[test]
fn clips_and_accumulates_damage_without_releasing_an_in_place_update() {
    let mut session = connected();
    let id = add_window(&mut session);
    assert_eq!(session.attach_buffer(id, FIRST, 8192, || Some(1)), Ok(()));
    assert_eq!(session.attach_buffer(id, SECOND, 8192, || Some(2)), Ok(()));

    let buffers = session.window_mut(id).unwrap();
    assert_eq!(buffers.commit(FIRST, WHOLE), Ok(()));
    assert_eq!(buffers.finish_frame(), None);

    let visible = DamageRect {
        x: 30,
        y: 29,
        width: u32::MAX,
        height: u32::MAX,
    };
    let outside = DamageRect {
        x: u32::MAX,
        ..visible
    };
    let corner = DamageRect {
        x: 0,
        y: 0,
        width: 1,
        height: 1,
    };
    assert_eq!(
        buffers.commit(FIRST, DamageRects::from_slice(&[outside, visible])),
        Ok(())
    );
    assert_eq!(
        buffers.commit(FIRST, DamageRects::from_slice(&[corner])),
        Ok(())
    );
    let frame = buffers.frame().unwrap();
    assert_eq!(*frame.mapping, 1);
    assert_eq!(
        frame.damage,
        &[
            Rect {
                origin: Point { x: 30, y: 29 },
                width: 2,
                height: 4
            },
            Rect {
                origin: Point { x: 0, y: 0 },
                width: 1,
                height: 1
            },
        ]
    );
    assert_eq!(buffers.finish_frame(), None);
    assert!(buffers.frame().is_none());

    assert_eq!(
        buffers.commit(SECOND, DamageRects::from_slice(&[corner])),
        Ok(())
    );
    assert_eq!(
        buffers.commit(SECOND, DamageRects::from_slice(&[visible])),
        Ok(())
    );
    assert_eq!(buffers.frame().unwrap().damage.len(), 2);
    assert_eq!(
        buffers.commit(FIRST, DamageRects::from_slice(&[corner])),
        Ok(())
    );
    assert_eq!(
        buffers.frame().unwrap().damage,
        &[Rect {
            origin: Point { x: 0, y: 0 },
            width: 32,
            height: 33
        }]
    );
    assert_eq!(buffers.finish_frame(), Some(FIRST));
    assert!(buffers.frame().is_none());
}
