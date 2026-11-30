//! Optional six-second boot animation driven by the scheduler clock.

use crate::console::{self, FramebufferLease};
use crate::time;

const WIDTH: usize = 640;
const HEIGHT: usize = 400;
const PALETTE_BYTES: usize = 128 * 3;
const ART: &[u8] = include_bytes!("../../../assets/boot/kitty-welcome.rle");
const FRAMES: usize = 30;
const FRAME_MS: u64 = 200;

pub(super) fn show() {
    if time::tick_rate().is_none() {
        return;
    }
    let Some(mut fb) = console::lend_framebuffer() else {
        return;
    };
    if fb.width() < WIDTH || fb.height() < HEIGHT {
        return;
    }
    let elapsed = play(&mut fb);
    drop(fb);
    if let Some(elapsed) = elapsed {
        crate::kprintln!("[splash] animation complete ({elapsed} ms)");
    }
}

fn play(fb: &mut FramebufferLease) -> Option<u64> {
    let x = (fb.width() - WIDTH) / 2;
    let y = (fb.height() - HEIGHT) / 2;
    fb.fill_rect(0, 0, fb.width(), fb.height(), fb.color(22, 27, 39));
    if !paint_art(fb, x, y) {
        return None;
    }

    let track = fb.color(48, 57, 74);
    let accent = fb.color(243, 180, 119);
    fb.fill_rect(x + 278, y + 328, 84, 4, track);
    let start = time::monotonic_ms()?;
    for frame in 0..FRAMES {
        let blink = matches!(frame, 8 | 22);
        if blink || matches!(frame, 9 | 23) {
            paint_eyes(fb, x, y, blink);
        }
        fb.fill_rect(x + 278, y + 328, 84 * (frame + 1) / FRAMES, 4, accent);
        // A late frame still gives foreground boot work a turn.
        crate::sched::yield_now();
        let deadline = start.saturating_add(FRAME_MS * (frame + 1) as u64);
        if !time::sleep_ms(deadline.saturating_sub(time::monotonic_ms()?)) {
            return None;
        }
    }
    Some(time::monotonic_ms()?.saturating_sub(start))
}

fn paint_art(fb: &mut FramebufferLease, left: usize, top: usize) -> bool {
    let Some((palette, runs)) = ART.split_at_checked(PALETTE_BYTES) else {
        return false;
    };
    let mut palette_values = [0; PALETTE_BYTES / 3];
    for (value, &[red, green, blue]) in palette_values.iter_mut().zip(palette.as_chunks::<3>().0) {
        *value = fb.color(red, green, blue);
    }
    let mut x = 0;
    let mut y = 0;
    let (runs, remainder) = runs.as_chunks::<2>();
    for &[count, index] in runs {
        let count = usize::from(count);
        let Some(&colour) = palette_values.get(usize::from(index)) else {
            return false;
        };
        if count == 0 || y >= HEIGHT || x + count > WIDTH {
            return false;
        }
        fb.fill_rect(left + x, top + y, count, 1, colour);
        x += count;
        if x == WIDTH {
            x = 0;
            y += 1;
        }
    }
    remainder.is_empty() && y == HEIGHT
}

fn paint_eyes(fb: &mut FramebufferLease, x: usize, y: usize, blink: bool) {
    let ink = fb.color(22, 27, 39);
    let fur = fb.color(243, 180, 119);
    if blink {
        for eye in [280, 344] {
            fb.fill_rect(x + eye, y + 85, 16, 16, fur);
            fb.fill_rect(x + eye, y + 92, 16, 4, ink);
        }
    } else {
        let shine = fb.color(244, 237, 231);
        for eye in [280, 344] {
            fb.fill_rect(x + eye, y + 85, 16, 16, ink);
        }
        fb.fill_rect(x + 288, y + 93, 8, 8, shine);
        fb.fill_rect(x + 344, y + 93, 8, 8, shine);
    }
}
