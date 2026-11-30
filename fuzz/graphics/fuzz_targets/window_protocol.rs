#![no_main]

use kitty_gfx::window_protocol::{
    MAX_MESSAGE_BYTES, decode_control, decode_event, decode_request, encode_control, encode_event,
    encode_request,
};
use libfuzzer_sys::fuzz_target;

fn check_round_trips(frame: &[u8], handles: usize) {
    let mut out = [0_u8; MAX_MESSAGE_BYTES];
    if let Ok(message) = decode_control(frame, handles) {
        let length = encode_control(message, &mut out).unwrap();
        assert_eq!(&out[..length], frame);
    }
    if let Ok(message) = decode_request(frame, handles) {
        let length = encode_request(message, &mut out).unwrap();
        assert_eq!(&out[..length], frame);
    }
    if let Ok(message) = decode_event(frame, handles) {
        let length = encode_event(message, &mut out).unwrap();
        assert_eq!(&out[..length], frame);
    }
}

fuzz_target!(|input: &[u8]| {
    let Some((&selector, payload)) = input.split_first() else {
        return;
    };
    check_round_trips(payload, usize::from(selector >> 4));

    // Supply a valid header so small inputs can reach each body parser.
    let operations = [
        1_u16, 2, 3, 4, 5, 6, 0x40, 0x81, 0x82, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89, 0x8a, 0xff,
    ];
    let op = operations[usize::from(selector) % operations.len()];
    let mut frame = [0_u8; MAX_MESSAGE_BYTES];
    let body = &payload[..payload.len().min(frame.len() - 8)];
    let length = 8 + body.len();
    frame[..2].copy_from_slice(&op.to_le_bytes());
    frame[2..4].copy_from_slice(&(length as u16).to_le_bytes());
    frame[8..length].copy_from_slice(body);
    check_round_trips(&frame[..length], usize::from(op == 3 || op == 0x40));
});
