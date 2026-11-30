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
