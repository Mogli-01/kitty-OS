//! The optional Pantufa boot screen, using the shared boot framebuffer.

use alloc::vec::Vec;
use kitty_pantufa::{BootSplash, Canvas, SCENE_HEIGHT, SCENE_WIDTH, Target, present_bgra};

use crate::arch::x86_64::cpu;
use crate::console::{self, FramebufferLease, PixelFormat};
use crate::sync::SpinLock;
use crate::{bootstage, time};

const SCENE_PIXELS: usize = SCENE_WIDTH * SCENE_HEIGHT;
#[cfg(not(feature = "selftest-pantufa-overrun"))]
const FRAME_MS: u64 = 40;
#[cfg(feature = "selftest-pantufa-overrun")]
const FRAME_MS: u64 = 0;

// The renderer's scratch state is larger than a comfortable stack local.
static SPLASH: SpinLock<BootSplash> = SpinLock::new(BootSplash::new());

pub(super) fn show() {
    #[cfg(feature = "selftest-pantufa-overrun")]
    console::debug_print(format_args!("[pantufa] overrun pacing self-test enabled\n"));
    if time::tick_rate().is_none() {
        return;
    }
    let Some(mut fb) = console::lend_framebuffer() else {
        return;
    };
    if fb.format() != PixelFormat::Bgra8888
        || fb.width() < SCENE_WIDTH
        || fb.height() < SCENE_HEIGHT
    {
        return;
    }
    let rendered = play(&mut fb);
    drop(fb);
    if let Some((frames, max_cycles)) = rendered {
        crate::kprintln!(
            "[pantufa] animation complete ({frames} frames, max {max_cycles} TSC cycles/frame)"
        );
    }
}

fn play(fb: &mut FramebufferLease) -> Option<(u64, u64)> {
    let mut scene = Vec::new();
    scene.try_reserve_exact(SCENE_PIXELS).ok()?;
    scene.resize(SCENE_PIXELS, 0);
    let mut canvas = Canvas::new(SCENE_WIDTH, SCENE_HEIGHT, &mut scene)?;
    let target = Target {
        width: fb.width(),
        height: fb.height(),
        pitch: fb.pitch(),
    };
    let start = time::monotonic_ms()?;
    let mut frames = 0;
    let mut max_cycles = 0;
    let mut previous_input = None;
    loop {
        let now = time::monotonic_ms()?;
        let elapsed = u32::try_from(now.saturating_sub(start)).unwrap_or(u32::MAX);
        let (stages, ready) = bootstage::progress();
        // A yield can come back before the next timer tick. Progress
        // changes still take effect immediately, even in the same tick.
        let input = (elapsed, stages, ready);
        if previous_input != Some(input) {
            let before = cpu::rdtsc();
            let frame = SPLASH.lock().draw(&mut canvas, elapsed, stages, ready);
            fb.with_pixels_mut(|pixels| present_bgra(&canvas, frame.brightness, pixels, target))
                .ok()?;
            frames += 1;
            max_cycles = max_cycles.max(cpu::rdtsc().wrapping_sub(before));
            if frame.finished {
                return Some((frames, max_cycles));
            }
            previous_input = Some(input);
        }
        // Drawing holds preemption guards. When a frame overruns its
        // budget, sleep_ms(0) does not yield; a busy renderer could then
        // starve the boot thread waiting to mark the animation ready.
        crate::sched::yield_now();
        let next_frame = now.saturating_add(FRAME_MS);
        if !time::sleep_ms(next_frame.saturating_sub(time::monotonic_ms()?)) {
            return None;
        }
    }
}
