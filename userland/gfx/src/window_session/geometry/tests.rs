use super::*;
use crate::window_protocol::{BufferSlot, Request};

#[test]
fn fits_decorated_windows_inside_the_visible_workspace() {
    let workspace = Workspace::new(1920, 1080, 20, 25).unwrap();
    let geometry = workspace
        .place_window(
            (u32::MAX, u32::MAX),
            Point {
                x: i32::MAX,
                y: i32::MIN,
            },
            50,
        )
        .unwrap();
    assert_eq!(
        geometry.frame(),
        Rect {
            origin: Point { x: 0, y: 20 },
            width: 1920,
            height: 1060
        }
    );
    assert_eq!(
        geometry.content(),
        Rect {
            origin: Point { x: 0, y: 45 },
            width: 1920,
            height: 1035
        }
    );
    assert_eq!(geometry.decoration().height, 25);
}

#[test]
fn expands_for_the_trusted_label_before_clamping_the_origin() {
    let workspace = Workspace::new(64, 64, 8, 8).unwrap();
    let geometry = workspace
        .place_window(
            (8, 4),
            Point {
                x: i32::MAX,
                y: i32::MAX,
            },
            40,
        )
        .unwrap();
    assert_eq!(
        geometry.decoration(),
        Rect {
            origin: Point { x: 24, y: 52 },
            width: 40,
            height: 8
        }
    );
    assert_eq!(geometry.content().origin, Point { x: 24, y: 60 });

    for (request, label) in [((0, 4), 40), ((8, 0), 40), ((8, 4), 65)] {
        assert_eq!(
            workspace.place_window(request, Point { x: 0, y: 0 }, label),
            Err(Rejection::InvalidArgument)
        );
    }
    assert!(Workspace::new(64, 16, 8, 8).is_err());
    assert!(Workspace::new(64, 64, 0, 8).is_err());
    assert!(Workspace::new(64, 64, 8, u32::MAX).is_err());
}

#[test]
fn window_reply_and_attach_use_the_same_geometry_at_the_buffer_limit() {
    let workspace = Workspace::new(2048, 4096, 8, 8).unwrap();
    let geometry = workspace
        .place_window((1024, 4096), Point { x: 0, y: 0 }, 2048)
        .unwrap();
    let mut session = ClientSession::new();
    session
        .accept(Message {
            serial: 1,
            body: Request::Hello,
        })
        .unwrap();

    let Message { serial, body } = session.create_window(2, geometry).unwrap();
    let Event::Window {
        window,
        width,
        height,
    } = body
    else {
        panic!("expected WINDOW");
    };
    assert_eq!((serial, width, height), (2, 2048, 2048));
    assert_eq!(
        session.attach_buffer(window, BufferSlot::First, 16 * 1024 * 1024, || Some(())),
        Ok(())
    );
    assert_eq!(
        session.attach_buffer(
            window,
            BufferSlot::Second,
            16 * 1024 * 1024 + 4096,
            || unreachable!()
        ),
        Err(Rejection::InvalidBuffer)
    );
    for serial in 3..6 {
        assert!(session.create_window(serial, geometry).is_ok());
    }
    assert_eq!(
        session.create_window(6, geometry),
        Err(Rejection::LimitReached)
    );
}
