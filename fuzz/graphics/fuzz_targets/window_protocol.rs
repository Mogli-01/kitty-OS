#![no_main]

use kitty_gfx::window_protocol::{
    MAX_DAMAGE_RECTS, MAX_MESSAGE_BYTES, Request, decode_control, decode_request,
};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| {
    let Some((&selector, payload)) = input.split_first() else {
        return;
    };
    let handles = usize::from(selector >> 4);
    let _ = decode_request(payload, handles);
    let _ = decode_control(payload, handles);

    // Supply a valid outer header so small inputs also reach each body parser.
    let op = [1_u16, 2, 3, 4, 5, 6, 0x40][usize::from(selector) % 7];
    let mut frame = [0_u8; MAX_MESSAGE_BYTES];
    let body = &payload[..payload.len().min(frame.len() - 8)];
    let length = 8 + body.len();
    frame[..2].copy_from_slice(&op.to_le_bytes());
    frame[2..4].copy_from_slice(&(length as u16).to_le_bytes());
    frame[8..length].copy_from_slice(body);

    if let Ok(message) = decode_request(&frame[..length], usize::from(op == 3))
        && let Request::Commit { damage, .. } = message.body
    {
        assert!(damage.iter().len() <= MAX_DAMAGE_RECTS);
        assert_eq!(damage.iter().count() * 16 + 12, body.len());
    }
    let _ = decode_control(&frame[..length], 1);
});
