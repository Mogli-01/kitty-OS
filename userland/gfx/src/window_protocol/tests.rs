extern crate std;

use self::std::vec::Vec;
use super::*;

const SERIAL: u32 = 0x1234_5678;

fn frame(op: u16, body: &[u8]) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend(op.to_le_bytes());
    bytes.extend(((HEADER_BYTES + body.len()) as u16).to_le_bytes());
    bytes.extend(SERIAL.to_le_bytes());
    bytes.extend(body);
    bytes
}

fn commit_body(count: u16, reserved: u16) -> Vec<u8> {
    let mut bytes = Vec::new();
    bytes.extend(7_u32.to_le_bytes());
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend(count.to_le_bytes());
    bytes.extend(reserved.to_le_bytes());
    bytes
}

#[test]
fn control_and_client_operations_are_disjoint() {
    let client = frame(0x40, &[4, 0, b'I', b'n', b'i', b't']);
    assert_eq!(
        decode_control(&client, 1),
        Ok(Message {
            serial: SERIAL,
            body: Control::NewClient { label: "Init" },
        })
    );
    assert_eq!(decode_control(&client, 0), Err(DecodeError::HandleCount));
    assert_eq!(decode_request(&client, 1), Err(DecodeError::Operation));

    let hello = frame(1, &1_u32.to_le_bytes());
    assert_eq!(decode_control(&hello, 0), Err(DecodeError::Operation));
    assert_eq!(
        decode_request(&hello, 0),
        Ok(Message {
            serial: SERIAL,
            body: Request::Hello,
        })
    );
    assert_eq!(
        decode_request(&frame(1, &2_u32.to_le_bytes()), 0),
        Err(DecodeError::Version)
    );
}

#[test]
fn requests_preserve_little_endian_fields_and_handle_counts() {
    let create = frame(2, &[0x80, 2, 0, 0, 0xe0, 1, 0, 0, 2, 0, 0xc3, 0xa9]);
    assert_eq!(
        decode_request(&create, 0).unwrap().body,
        Request::CreateWindow {
            width: 640,
            height: 480,
            title: "é",
        }
    );
    assert_eq!(decode_request(&create, 1), Err(DecodeError::HandleCount));

    let window = 0x5555_6666_u32;
    let [a, b, c, d] = window.to_le_bytes();
    let attach = frame(3, &[a, b, c, d, 1, 0, 0, 0]);
    assert_eq!(
        decode_request(&attach, 1).unwrap().body,
        Request::AttachBuffer {
            window,
            slot: BufferSlot::Second,
        }
    );
    for handles in [0, 2] {
        assert_eq!(
            decode_request(&attach, handles),
            Err(DecodeError::HandleCount)
        );
    }
    assert_eq!(
        decode_request(&frame(3, &[a, b, c, d, 2, 0, 0, 0]), 1),
        Err(DecodeError::Slot)
    );
    assert_eq!(
        decode_request(&frame(5, &[a, b, c, d, 0, 0]), 0)
            .unwrap()
            .body,
        Request::SetTitle { window, title: "" }
    );
    assert_eq!(
        decode_request(&frame(6, &[a, b, c, d]), 0).unwrap().body,
        Request::DestroyWindow { window }
    );
}

#[test]
fn commit_decodes_empty_and_full_rectangle_lists() {
    for count in [0, MAX_DAMAGE_RECTS as u16] {
        let mut body = commit_body(count, 0);
        for x in 0..u32::from(count) {
            for field in [x, u32::MAX, 3, 4] {
                body.extend(field.to_le_bytes());
            }
        }
        let message = frame(4, &body);
        let Request::Commit {
            window,
            slot,
            damage,
        } = decode_request(&message, 0).unwrap().body
        else {
            panic!("expected COMMIT");
        };
        assert_eq!(window, 7);
        assert_eq!(slot, BufferSlot::Second);
        assert_eq!(damage.iter().len(), usize::from(count));
        for (x, rectangle) in damage.iter().enumerate() {
            assert_eq!(
                rectangle,
                DamageRect {
                    x: x as u32,
                    y: u32::MAX,
                    width: 3,
                    height: 4
                }
            );
        }
    }
    assert_eq!(
        decode_request(&frame(4, &commit_body(17, 0)), 0),
        Err(DecodeError::DamageCount)
    );
    assert_eq!(
        decode_request(&frame(4, &commit_body(0, 1)), 0),
        Err(DecodeError::Reserved)
    );
    assert_eq!(
        decode_request(&frame(4, &commit_body(1, 0)), 0),
        Err(DecodeError::Length)
    );
}

#[test]
fn lengths_must_match_both_the_frame_and_the_body() {
    let good = frame(1, &1_u32.to_le_bytes());
    for end in 0..good.len() {
        assert_eq!(decode_request(&good[..end], 0), Err(DecodeError::Length));
    }
    assert_eq!(
        decode_request(&frame(1, &[1, 0, 0, 0, 0]), 0),
        Err(DecodeError::Length)
    );
    assert_eq!(
        decode_request(&frame(1, &[0; MAX_MESSAGE_BYTES]), 0),
        Err(DecodeError::Length)
    );
    assert_eq!(
        decode_control(&frame(0x40, &[2, 0, b'A']), 1),
        Err(DecodeError::Length)
    );
}

#[test]
fn text_checks_utf8_glyphs_and_byte_limits() {
    let mut label = Vec::from([32, 0]);
    for _ in 0..16 {
        label.extend("Ã".as_bytes());
    }
    assert!(decode_control(&frame(0x40, &label), 1).is_ok());
    label[0] = 33;
    label.push(b'A');
    assert_eq!(
        decode_control(&frame(0x40, &label), 1),
        Err(DecodeError::Text)
    );

    for bad in ["", "\t", "\u{202e}", "e\u{301}", "😀"] {
        let mut body = Vec::from((bad.len() as u16).to_le_bytes());
        body.extend(bad.as_bytes());
        assert_eq!(
            decode_control(&frame(0x40, &body), 1),
            Err(DecodeError::Text)
        );
    }
    assert_eq!(
        decode_control(&frame(0x40, &[1, 0, 0xff]), 1),
        Err(DecodeError::Text)
    );

    let mut title = Vec::from([0, 0, 0, 0, 64, 0]);
    title.extend([b'A'; 64]);
    assert!(decode_request(&frame(5, &title), 0).is_ok());
    title[4] += 1;
    title.push(b'A');
    assert_eq!(decode_request(&frame(5, &title), 0), Err(DecodeError::Text));
}

#[test]
fn encoders_round_trip_control_and_every_client_request() {
    let control = Message {
        serial: SERIAL,
        body: Control::NewClient {
            label: "Kitty Edição",
        },
    };
    let mut out = [0xa5; MAX_MESSAGE_BYTES];
    let length = encode_control(control, &mut out).unwrap();
    assert_eq!(decode_control(&out[..length], 1), Ok(control));
    assert_eq!(&out[..4], &[0x40, 0, length as u8, 0]);
    assert!(out[length..].iter().all(|&byte| byte == 0xa5));

    let rects = [DamageRect {
        x: 2,
        y: 3,
        width: 4,
        height: 5,
    }; MAX_DAMAGE_RECTS];
    let requests = [
        (Request::Hello, 0),
        (
            Request::CreateWindow {
                width: 640,
                height: 480,
                title: "Música",
            },
            0,
        ),
        (
            Request::AttachBuffer {
                window: 4,
                slot: BufferSlot::Second,
            },
            1,
        ),
        (
            Request::Commit {
                window: 8,
                slot: BufferSlot::First,
                damage: DamageRects::from_slice(&rects),
            },
            0,
        ),
        (
            Request::Commit {
                window: 9,
                slot: BufferSlot::Second,
                damage: DamageRects::from_slice(&[]),
            },
            0,
        ),
        (
            Request::SetTitle {
                window: 9,
                title: "",
            },
            0,
        ),
        (Request::DestroyWindow { window: 9 }, 0),
    ];
    for (body, handles) in requests {
        let message = Message {
            serial: SERIAL,
            body,
        };
        let length = encode_request(message, &mut out).unwrap();
        assert_eq!(decode_request(&out[..length], handles), Ok(message));
        assert_eq!(
            encode_request(message, &mut out[..length - 1]),
            Err(EncodeError::BufferTooSmall)
        );
    }
    assert_eq!(
        encode_control(
            Message {
                serial: 0,
                body: Control::NewClient { label: "" }
            },
            &mut out
        ),
        Err(EncodeError::Text)
    );
    assert_eq!(
        encode_request(
            Message {
                serial: 1,
                body: Request::SetTitle {
                    window: 2,
                    title: "A\nB"
                }
            },
            &mut out
        ),
        Err(EncodeError::Text)
    );
    let too_many = [rects[0]; MAX_DAMAGE_RECTS + 1];
    let body = Request::Commit {
        window: 8,
        slot: BufferSlot::First,
        damage: DamageRects::from_slice(&too_many),
    };
    assert_eq!(
        encode_request(Message { serial: 3, body }, &mut out),
        Err(EncodeError::DamageCount)
    );
}

#[test]
fn all_compositor_messages_round_trip_with_their_serial_rules() {
    let window = 0x3344_5566;
    let time_ns = 0x0102_0304_0506_0708;
    let events = [
        (
            SERIAL,
            Event::Welcome {
                max_windows: 4,
                max_buffers: 4,
            },
        ),
        (
            SERIAL,
            Event::Window {
                window,
                width: 320,
                height: 240,
            },
        ),
        (
            0,
            Event::Release {
                window,
                slot: BufferSlot::Second,
            },
        ),
        (0, Event::FrameDone { window, time_ns }),
        (
            0,
            Event::Focus {
                window,
                focused: true,
            },
        ),
        (
            0,
            Event::Key {
                window,
                code: 11,
                state: KeyState::Repeated,
                modifiers: 5,
                character: Some('á'),
                time_ns,
            },
        ),
        (
            0,
            Event::Pointer {
                window,
                x: -14,
                y: i32::MAX,
                buttons: 3,
                time_ns,
            },
        ),
        (0, Event::PointerLeave { window }),
        (0, Event::CloseRequest { window }),
        (
            SERIAL,
            Event::Error {
                code: Rejection::InvalidBuffer,
            },
        ),
    ];
    let mut out = [0; MAX_MESSAGE_BYTES];
    for (serial, body) in events {
        let message = Message { serial, body };
        let length = encode_event(message, &mut out).unwrap();
        assert_eq!(decode_event(&out[..length], 0), Ok(message));
        assert_eq!(
            decode_event(&out[..length], 1),
            Err(DecodeError::HandleCount)
        );
        let body = &out[8..length];
        assert_eq!(
            u16::from_le_bytes([out[2], out[3]]) as usize,
            8 + body.len()
        );
    }

    let message = Message {
        serial: 0,
        body: Event::FrameDone { window, time_ns },
    };
    let length = encode_event(message, &mut out).unwrap();
    assert_eq!(
        &out[..length],
        &[
            0x85, 0, 24, 0, 0, 0, 0, 0, 0x66, 0x55, 0x44, 0x33, 0, 0, 0, 0, 8, 7, 6, 5, 4, 3, 2, 1
        ]
    );
}

#[test]
fn event_decoder_rejects_bad_fields_and_messages_from_other_directions() {
    let mut out = [0; MAX_MESSAGE_BYTES];
    let message = Message {
        serial: 0,
        body: Event::FrameDone {
            window: 6,
            time_ns: 240,
        },
    };
    let length = encode_event(message, &mut out).unwrap();
    out[12] = 1;
    assert_eq!(decode_event(&out[..length], 0), Err(DecodeError::Reserved));
    out[12] = 0;
    out[4] = 1;
    assert_eq!(decode_event(&out[..length], 0), Err(DecodeError::Serial));
    let message = Message {
        serial: 1,
        ..message
    };
    assert_eq!(encode_event(message, &mut out), Err(EncodeError::Serial));
    assert_eq!(
        decode_event(&frame(HELLO, &[1, 0, 0, 0]), 0),
        Err(DecodeError::Operation)
    );
    assert_eq!(
        decode_event(&frame(0x86, &[0, 0, 0, 0, 2, 0, 0, 0]), 0),
        Err(DecodeError::Field)
    );
    assert_eq!(
        decode_event(&frame(0xff, &0_u32.to_le_bytes()), 0),
        Err(DecodeError::Field)
    );

    let mut key = [0; 24];
    key[6..8].copy_from_slice(&3_u16.to_le_bytes());
    assert_eq!(decode_event(&frame(0x87, &key), 0), Err(DecodeError::Field));
    key[6..8].copy_from_slice(&1_u16.to_le_bytes());
    key[12..16].copy_from_slice(&0xd800_u32.to_le_bytes());
    assert_eq!(decode_event(&frame(0x87, &key), 0), Err(DecodeError::Field));
    let character = Some('\0');
    let body = Event::Key {
        window: 5,
        code: 1,
        state: KeyState::Pressed,
        modifiers: 0,
        character,
        time_ns: 0,
    };
    assert_eq!(
        encode_event(Message { serial: 0, body }, &mut out),
        Err(EncodeError::Field)
    );
}
