//! Kernel console: fans text out to every available output.
//!
//! Built-in outputs: the early COM1 serial port and a text console drawn on
//! the Limine framebuffer. Drivers add more with [`register`] (needs the
//! heap; see docs/INTERFACES.md).
//!
//! Security note: never print kernel addresses through this console once user
//! space exists — it would defeat KASLR (docs/SECURITY.md).

mod font;
mod framebuffer;

use alloc::boxed::Box;
use alloc::collections::VecDeque;
use alloc::vec::Vec;
use core::fmt::{self, Write};

use crate::arch::x86_64::serial::SerialPort;
use crate::boot_info::FrameBuffer;
use crate::sync::IrqSpinLock;
use framebuffer::FbConsole;

/// A text output device. Implemented by kernel consoles and, later, by
/// console drivers from `drivers/`.
pub trait Console: Send {
    /// Writes UTF-8 text. Characters the device cannot show are replaced.
    fn write_str(&mut self, s: &str);
}

impl Console for SerialPort {
    fn write_str(&mut self, s: &str) {
        // Serial writes cannot fail (bytes are dropped on timeout).
        let _ = Write::write_str(self, s);
    }
}

struct Consoles {
    serial: Option<SerialPort>,
    fb: Option<FbConsole>,
    /// Whether the framebuffer can be mapped into a user address space.
    display_available: bool,
    /// Whether the framebuffer is lent out (`lend_framebuffer`).
    lent: bool,
    /// Text written while the framebuffer was lent, replayed on return
    /// (bounded: the oldest text is dropped first).
    pending: VecDeque<(char, bool)>,
    /// The user text stream is at the start of a line (serial prefix).
    user_at_line_start: bool,
    /// Consoles registered at runtime (drivers, Phase 4+).
    extra: Vec<Box<dyn Console>>,
}

impl Write for Consoles {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        if let Some(serial) = self.serial.as_mut() {
            Console::write_str(serial, s);
        }
        if let Some(fb) = self.fb.as_mut() {
            fb.write_str(s);
            crate::arch::x86_64::cpu::finish_wc_writes();
        } else if self.lent {
            self.remember_framebuffer_text(s, false);
        }
        for c in self.extra.iter_mut() {
            c.write_str(s);
        }
        Ok(())
    }
}

/// Most text kept while the framebuffer is lent.
const PENDING_CHARS: usize = 16 * 1024 / core::mem::size_of::<(char, bool)>();

static CONSOLES: IrqSpinLock<Consoles> = IrqSpinLock::new(Consoles {
    serial: None,
    fb: None,
    display_available: false,
    lent: false,
    pending: VecDeque::new(),
    user_at_line_start: true,
    extra: Vec::new(),
});

/// Adds a console that will receive all kernel output from now on.
/// Needs the heap (Phase 3+). Never pass a console that is visible to user
/// space *and* not meant to show kernel logs.
pub fn register(console: Box<dyn Console>) {
    CONSOLES.lock().extra.push(console);
}

/// Brings up the serial port and, if present, the framebuffer console.
pub fn init(framebuffer: Option<FrameBuffer>) {
    let mut consoles = CONSOLES.lock();
    consoles.serial = SerialPort::init_com1();
    consoles.display_available = framebuffer
        .as_ref()
        .is_some_and(|fb| fb.display_region().is_some());
    consoles.fb = framebuffer.map(FbConsole::new);
    crate::arch::x86_64::cpu::finish_wc_writes();
}

/// Pixel layout of the lent framebuffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    /// 32 bits per pixel, bytes in memory B, G, R, unused (red at bit 16,
    /// green at 8, blue at 0, 8 bits each): what Limine gives on QEMU and
    /// on almost every UEFI GOP.
    Bgra8888,
    /// Any other 32-bpp layout; use `FramebufferLease::channels`.
    Other,
}

/// Temporary, exclusive use of the boot framebuffer (issue #87, D-062).
///
/// While a lease exists the text console does not draw: kernel messages
/// and user text still go to the serial port and are kept (in the 16 KiB buffer) to be shown when
/// the lease ends. Dropping the lease gives the screen back to the console,
/// which clears it and replays those messages.
///
/// The lease hands out the pixel memory as a plain `&mut [u8]` with a
/// validated geometry, never a pointer: code using it stays safe Rust and
/// cannot write outside the visible framebuffer.
///
/// Limits: during a lease a kernel panic is reported on the serial port
/// only (the panic path cannot take the screen from the lease holder).
pub struct FramebufferLease {
    fb: Option<FrameBuffer>,
}

impl FramebufferLease {
    /// Width in pixels.
    pub fn width(&self) -> usize {
        self.fb.as_ref().map_or(0, FrameBuffer::width)
    }

    /// Height in pixels.
    pub fn height(&self) -> usize {
        self.fb.as_ref().map_or(0, FrameBuffer::height)
    }

    /// Bytes per row (at least `width * 4`).
    pub fn pitch(&self) -> usize {
        self.fb.as_ref().map_or(0, FrameBuffer::pitch)
    }

    /// Pixel layout.
    pub fn format(&self) -> PixelFormat {
        let Some(fb) = self.fb.as_ref() else {
            return PixelFormat::Other;
        };
        let (r, g, b) = fb.channels();
        if (r.shift, r.size, g.shift, g.size, b.shift, b.size) == (16, 8, 8, 8, 0, 8) {
            PixelFormat::Bgra8888
        } else {
            PixelFormat::Other
        }
    }

    /// Channel layout (for [`PixelFormat::Other`]).
    pub fn channels(
        &self,
    ) -> Option<(
        crate::boot_info::ChannelMask,
        crate::boot_info::ChannelMask,
        crate::boot_info::ChannelMask,
    )> {
        self.fb.as_ref().map(FrameBuffer::channels)
    }

    /// Converts RGB to the framebuffer's native pixel value.
    pub fn color(&self, red: u8, green: u8, blue: u8) -> u32 {
        self.fb.as_ref().map_or(0, |fb| fb.color(red, green, blue))
    }

    /// Draws a rectangle, clipped to the visible framebuffer.
    pub fn fill_rect(&mut self, x: usize, y: usize, width: usize, height: usize, pixel: u32) {
        if let Some(fb) = self.fb.as_mut() {
            crate::sync::without_preemption(|| {
                fb.fill_rect(x, y, width, height, pixel);
                crate::arch::x86_64::cpu::finish_wc_writes();
            });
        }
    }

    /// Borrows the visible pixels until the closure returns. The closure
    /// must not sleep or yield. Outstanding WC stores are ordered before
    /// this thread can migrate.
    pub fn with_pixels_mut<R>(&mut self, f: impl FnOnce(&mut [u8]) -> R) -> R {
        crate::sync::without_preemption(|| {
            let pixels = self
                .fb
                .as_mut()
                .map_or(&mut [][..], FrameBuffer::pixels_mut);
            let result = f(pixels);
            crate::arch::x86_64::cpu::finish_wc_writes();
            result
        })
    }

    pub(crate) fn display_region(&self) -> Option<crate::arch::x86_64::boot::FramebufferRegion> {
        self.fb.as_ref()?.display_region()
    }

    pub(crate) fn scrub_for_display(&mut self) -> bool {
        crate::sync::without_preemption(|| {
            self.fb.as_mut().is_some_and(FrameBuffer::scrub_for_display)
        })
    }
}

impl Drop for FramebufferLease {
    fn drop(&mut self) {
        let Some(fb) = self.fb.take() else { return };
        // Clearing the screen and redrawing text is slow (WC memory): do it
        // *outside* the console lock, which disables interrupts (security
        // review: a long replay under it lost timer ticks and keystrokes).
        // 1. Take what was printed so far; keep collecting into a fresh
        //    buffer while we redraw.
        let mut fresh = VecDeque::new();
        let _ = fresh.try_reserve_exact(PENDING_CHARS);
        let earlier = core::mem::replace(&mut CONSOLES.lock().pending, fresh);
        // 2. Redraw without the lock: only the last screenful of text, so
        //    there is no scrolling.
        let mut console = crate::sync::without_preemption(|| {
            let console = FbConsole::new(fb);
            crate::arch::x86_64::cpu::finish_wc_writes();
            console
        });
        let skip = earlier
            .iter()
            .enumerate()
            .rev()
            .skip(usize::from(
                earlier.back().is_some_and(|(ch, _)| *ch == '\n'),
            ))
            .filter(|&(_, &(ch, _))| ch == '\n')
            .nth(console.rows().saturating_sub(1))
            .map_or(0, |(i, _)| i + 1);
        crate::sync::without_preemption(|| {
            replay(&mut console, earlier.iter().skip(skip));
            crate::arch::x86_64::cpu::finish_wc_writes();
        });
        drop(earlier);
        // 3. Under the lock: the little that arrived meanwhile, then hand
        //    the screen back.
        let mut consoles = CONSOLES.lock();
        let late = core::mem::take(&mut consoles.pending);
        // Cap the amount drawn with interrupts disabled, even if a user
        // process printed continuously during the unlocked redraw.
        replay(
            &mut console,
            late.iter()
                .skip(late.len().saturating_sub(USER_CHARS_PER_LOCK)),
        );
        crate::arch::x86_64::cpu::finish_wc_writes();
        consoles.fb = Some(console);
        consoles.lent = false;
        drop(consoles);
        drop(late);
    }
}

fn replay<'a>(console: &mut FbConsole, output: impl Iterator<Item = &'a (char, bool)>) {
    let mut utf8 = [0; 4];
    for &(ch, user) in output {
        let text = ch.encode_utf8(&mut utf8);
        if user {
            console.write_user_str(text);
        } else {
            console.write_str(text);
        }
    }
}

/// Whether Limine supplied a framebuffer whose rounded pages can be lent
/// to Ring 3, even if the boot animation currently holds the lease.
pub(crate) fn display_available() -> bool {
    CONSOLES.lock().display_available
}

/// Whether the framebuffer is currently lent out.
pub fn framebuffer_lent() -> bool {
    CONSOLES.lock().lent
}

/// Takes the framebuffer away from the text console until the returned
/// lease is dropped. `None` if there is no framebuffer or it is already
/// lent. Thread context only (it allocates); never from a registered
/// `Console`'s `write_str` (the console lock is not re-entrant).
pub fn lend_framebuffer() -> Option<FramebufferLease> {
    let mut consoles = CONSOLES.lock();
    consoles.fb.as_ref()?;
    let mut pending = VecDeque::new();
    // Best effort: without memory the messages only go to the serial port.
    let _ = pending.try_reserve_exact(PENDING_CHARS);
    consoles.pending = pending;
    let fb = consoles.fb.take()?.into_framebuffer();
    consoles.lent = true;
    Some(FramebufferLease { fb: Some(fb) })
}

/// Implementation detail of [`kprint!`]/[`kprintln!`].
#[doc(hidden)]
pub fn _print(args: fmt::Arguments<'_>) {
    let _ = CONSOLES.lock().write_fmt(args);
}

/// Last-resort output used by the panic handler.
///
/// It must never deadlock: if the panic happened *while* the console lock
/// was held, `lock()` would spin forever. So we only try for a while and
/// then fall back to a freshly initialised serial port, which needs no lock.
pub fn emergency_print(args: fmt::Arguments<'_>) {
    const ATTEMPTS: u32 = 1_000_000;
    for _ in 0..ATTEMPTS {
        if let Some(mut consoles) = CONSOLES.try_lock() {
            let _ = consoles.write_fmt(args);
            return;
        }
        core::hint::spin_loop();
    }
    if let Some(mut serial) = SerialPort::init_com1() {
        let _ = serial.write_fmt(args);
    }
}

/// Debug output that goes **only** to the serial port, never to the screen.
///
/// Use it for anything containing kernel addresses (crash reports): the
/// serial port is the developer's debug channel and will never be exposed to
/// user space, while the screen will be. Never blocks on the console lock.
pub fn debug_print(args: fmt::Arguments<'_>) {
    const ATTEMPTS: u32 = 1_000_000;
    for _ in 0..ATTEMPTS {
        if let Some(mut consoles) = CONSOLES.try_lock() {
            if let Some(serial) = consoles.serial.as_mut() {
                let _ = serial.write_fmt(args);
            }
            return;
        }
        core::hint::spin_loop();
    }
    if let Some(mut serial) = SerialPort::init_com1() {
        let _ = serial.write_fmt(args);
    }
}

/// Prints to every kernel console.
#[macro_export]
macro_rules! kprint {
    ($($arg:tt)*) => ($crate::console::_print(format_args!($($arg)*)));
}

/// Prints to every kernel console, followed by a newline.
#[macro_export]
macro_rules! kprintln {
    () => ($crate::kprint!("\n"));
    ($($arg:tt)*) => ($crate::console::_print(format_args!("{}\n", format_args!($($arg)*))));
}

// ------------------------------------------------- user-space console (6c) ---

/// Unicode characters that are invisible or reorder text (format chars,
/// line/paragraph separators): bidi overrides and isolates ("Trojan
/// Source"), zero-width characters, BOM, tag characters.
fn is_invisible_or_bidi(c: char) -> bool {
    matches!(
        c as u32,
        0x00AD
            | 0x0600..=0x0605
            | 0x061C
            | 0x06DD
            | 0x070F
            | 0x180E
            | 0x200B..=0x200F
            | 0x2028..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x206F
            | 0xFEFF
            | 0xFFF9..=0xFFFB
            | 0xE0001
            | 0xE0020..=0xE007F
    )
}

/// How many characters of user text are drawn per hold of the console
/// lock (which disables interrupts): bounds the interrupt latency a
/// program can cause, whatever it writes (security review: 4096 newlines
/// under one hold meant thousands of full-screen scrolls with IF=0).
const USER_CHARS_PER_LOCK: usize = 64;

/// Text written by user programs (`console_write`, D-052, D-063).
///
/// User bytes are untrusted:
/// - invalid UTF-8 becomes `?`, and so does every control character except
///   `\n` and `\t` (C0, DEL, C1 incl. ESC and the 8-bit CSI) and every
///   invisible or bidi-reordering character: a program can neither drive
///   the terminal reading the serial port nor hide or reorder text;
/// - on the serial port every user line starts with `[u] `, and on screen
///   user text has its own colour: a program can print `\n` but cannot
///   produce a line that looks like a kernel message.
pub fn write_user_text(bytes: &[u8]) {
    let mut pending = [0u8; USER_CHARS_PER_LOCK * 4];
    let mut used = 0;
    let mut count = 0;
    let flush = |buf: &[u8]| {
        if let Ok(text) = core::str::from_utf8(buf) {
            CONSOLES.lock().write_user(text);
        }
    };
    for chunk in bytes.utf8_chunks() {
        let chars = chunk
            .valid()
            .chars()
            .map(|c| {
                if (c.is_control() && c != '\n' && c != '\t') || is_invisible_or_bidi(c) {
                    '?'
                } else {
                    c
                }
            })
            .chain((!chunk.invalid().is_empty()).then_some('?'));
        for c in chars {
            let n = c.len_utf8();
            if count == USER_CHARS_PER_LOCK || used + n > pending.len() {
                flush(&pending[..used]);
                used = 0;
                count = 0;
            }
            c.encode_utf8(&mut pending[used..used + n]);
            used += n;
            count += 1;
        }
    }
    flush(&pending[..used]);
}

impl Consoles {
    fn remember_framebuffer_text(&mut self, text: &str, user: bool) {
        let capacity = self.pending.capacity().min(PENDING_CHARS);
        if capacity == 0 {
            return;
        }
        for ch in text.chars() {
            if self.pending.len() == capacity {
                self.pending.pop_front();
            }
            self.pending.push_back((ch, user));
        }
    }

    fn write_user(&mut self, s: &str) {
        if let Some(serial) = self.serial.as_mut() {
            for piece in s.split_inclusive('\n') {
                if self.user_at_line_start {
                    Console::write_str(serial, "[u] ");
                }
                Console::write_str(serial, piece);
                self.user_at_line_start = piece.ends_with('\n');
            }
        }
        if let Some(fb) = self.fb.as_mut() {
            fb.write_user_str(s);
            crate::arch::x86_64::cpu::finish_wc_writes();
        } else if self.lent {
            self.remember_framebuffer_text(s, true);
        }
        for c in self.extra.iter_mut() {
            c.write_str(s);
        }
    }
}

/// Bytes of keyboard input kept for `console_read`.
const INPUT_CAPACITY: usize = 4096;

struct InputRing {
    bytes: [u8; INPUT_CAPACITY],
    head: usize,
    len: usize,
    /// Bytes dropped because the ring was full (diagnostics).
    dropped: u64,
}

static INPUT: IrqSpinLock<InputRing> = IrqSpinLock::new(InputRing {
    bytes: [0; INPUT_CAPACITY],
    head: 0,
    len: 0,
    dropped: 0,
});
static INPUT_WAIT: crate::sched::WaitQueue = crate::sched::WaitQueue::new();

/// Called by the keyboard driver (Codex) with already-translated bytes
/// (docs/FASE6.md §6). Safe in interrupt handlers: no heap, one short
/// lock. When the ring is full the **new** bytes are dropped and counted.
pub fn input_push(bytes: &[u8]) {
    {
        let mut ring = INPUT.lock();
        for &b in bytes {
            if ring.len == INPUT_CAPACITY {
                ring.dropped += 1;
                continue;
            }
            let tail = (ring.head + ring.len) % INPUT_CAPACITY;
            ring.bytes[tail] = b;
            ring.len += 1;
        }
    }
    // Publish first, then wake (no lost wake-up, D-046).
    INPUT_WAIT.wake_all();
}

/// Bytes waiting for `console_read` (diagnostics, tests).
pub fn input_pending() -> usize {
    INPUT.lock().len
}

/// Bytes dropped so far because nobody read the console fast enough.
pub fn input_dropped() -> u64 {
    INPUT.lock().dropped
}

/// Blocks until at least one input byte is available (or `cancel()`), then
/// moves up to `dst.len()` bytes into `dst`. Returns how many. Thread
/// context only, interrupts enabled.
pub fn input_read(dst: &mut [u8], mut cancel: impl FnMut() -> bool) -> usize {
    if dst.is_empty() {
        return 0;
    }
    loop {
        INPUT_WAIT.wait_until(|| {
            // Release the ring lock before `cancel` (it may take other
            // locks).
            let ready = INPUT.lock().len > 0;
            ready || cancel()
        });
        // A cancelled reader takes nothing (the bytes stay for others).
        if cancel() {
            return 0;
        }
        let mut ring = INPUT.lock();
        let n = ring.len.min(dst.len());
        for slot in dst.iter_mut().take(n) {
            *slot = ring.bytes[ring.head];
            ring.head = (ring.head + 1) % INPUT_CAPACITY;
            ring.len -= 1;
        }
        drop(ring);
        // Another reader may have emptied the ring between the wake-up and
        // here: wait again instead of returning 0 to a live process.
        if n > 0 {
            return n;
        }
    }
}

/// Wakes every blocked `input_read` so it can re-check its `cancel`
/// (a process being killed while it waits for a key).
pub fn wake_input_readers() {
    INPUT_WAIT.wake_all();
}
