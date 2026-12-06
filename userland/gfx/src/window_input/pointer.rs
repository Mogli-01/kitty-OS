//! Rectangle hit-testing, click protection and pointer capture for D-077.
use crate::window_session::geometry::WindowGeometry;
use crate::{Point, Rect};

pub const CLICK_GUARD_NS: u64 = 500_000_000;
pub const MAX_POINTER_WINDOWS: usize = crate::MAX_WINDOWS;

/// Trusted scene metadata, ordered bottom to top. Identity includes the client
/// and window generation. Set presented=false on appearance/move/uncover or
/// non-click raise; only a completed presentation can set it true and stamp
/// changed_at_ns. A user-click raise alone must not restart the guard.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PointerWindow<T> {
    pub target: T,
    pub geometry: WindowGeometry,
    pub changed_at_ns: u64,
    /// False until the trusted presenter confirms this geometry/exposure.
    pub presented: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PointerSample {
    pub position: Point,
    pub buttons: u32,
    pub time_ns: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PointerDelivery<T> {
    pub target: T,
    pub local: Point,
    pub buttons: u32,
    pub time_ns: u64,
    /// False permits motion coalescing; true requires the ordered event queue.
    pub button_transition: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TrustedArea<T> {
    TopBar,
    Decoration(T),
    Overlay,
}
/// Deliver leave first, apply a requested focus through trusted policy, then
/// deliver pointer/trusted input. Queue failure disconnects the recipient;
/// never retry this event against a different window. Position is clamped.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct PointerRouting<T> {
    pub position: Point,
    pub leave: Option<T>,
    pub focus: Option<T>,
    pub pointer: Option<PointerDelivery<T>>,
    pub trusted: Option<TrustedArea<T>>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PointerError {
    InvalidDisplay,
    TooManyWindows,
    DuplicateTarget,
    InvalidGeometry,
    TimeWentBackwards,
}
#[derive(Clone, Copy)]
enum Capture<T> {
    None,
    Muted,
    Application(T),
    Trusted(TrustedArea<T>),
}
/// No allocation, pixels, IPC or client-controlled geometry. Pass a complete
/// scene snapshot on every sample so destroyed/recycled targets cannot retain
/// capture. Call cancel on focus/SAK transitions even between pointer samples.
/// Call lost on KIND_LOST; errors leave state untouched and require resync.
pub struct PointerRouter<T> {
    width: u32,
    height: u32,
    bar_height: u32,
    position: Point,
    focused: Option<T>,
    trusted_ui: bool,
    hover: Option<T>,
    buttons: u32,
    last_time: Option<u64>,
    capture: Capture<T>,
}
impl<T: Copy + Eq> PointerRouter<T> {
    pub fn new(width: u32, height: u32, bar_height: u32) -> Result<Self, PointerError> {
        if width == 0
            || width > i32::MAX as u32
            || height > i32::MAX as u32
            || bar_height == 0
            || bar_height >= height
        {
            return Err(PointerError::InvalidDisplay);
        }
        Ok(Self {
            width,
            height,
            bar_height,
            position: Point { x: 0, y: 0 },
            focused: None,
            trusted_ui: false,
            hover: None,
            buttons: 0,
            last_time: None,
            capture: Capture::None,
        })
    }
    fn empty(&self) -> PointerRouting<T> {
        PointerRouting {
            position: self.position,
            leave: None,
            focus: None,
            pointer: None,
            trusted: None,
        }
    }
    /// Cancel capture, retaining a mute until all known held buttons are up.
    pub fn cancel(&mut self) -> PointerRouting<T> {
        let mut out = self.empty();
        out.leave = self.hover.take();
        self.capture = if self.buttons != 0 || matches!(self.capture, Capture::Muted) {
            Capture::Muted
        } else {
            Capture::None
        };
        out
    }
    /// Remove only this target's hover/capture, leaving unrelated gestures live.
    pub fn retire(&mut self, target: T) -> PointerRouting<T> {
        let mut out = self.empty();
        if self.hover == Some(target) {
            out.leave = self.hover.take();
        }
        if matches!(self.capture, Capture::Application(t) | Capture::Trusted(TrustedArea::Decoration(t)) if t == target)
        {
            self.capture = if self.buttons != 0 {
                Capture::Muted
            } else {
                Capture::None
            };
        }
        out
    }
    /// The full next neutral button mask re-arms delivery. Its release sample
    /// is swallowed, since the applications never received a matching press.
    pub fn lost(&mut self) -> PointerRouting<T> {
        let out = self.cancel();
        self.capture = Capture::Muted;
        self.last_time = None;
        out
    }
    pub fn push(
        &mut self,
        sample: PointerSample,
        windows: &[PointerWindow<T>],
        focused: Option<T>,
        trusted_ui: bool,
    ) -> Result<PointerRouting<T>, PointerError> {
        self.validate(sample.time_ns, windows)?;
        let mut out = if self.focused != focused || self.trusted_ui != trusted_ui {
            self.cancel()
        } else {
            self.empty()
        };
        self.focused = focused;
        self.trusted_ui = trusted_ui;
        let previous_buttons = self.buttons;
        self.buttons = sample.buttons;
        self.last_time = Some(sample.time_ns);
        self.position = Point {
            x: sample.position.x.clamp(0, self.width as i32 - 1),
            y: sample.position.y.clamp(0, self.height as i32 - 1),
        };
        out.position = self.position;
        if trusted_ui {
            out.leave = out.leave.or(self.hover.take());
            if matches!(self.capture, Capture::Muted) {
                if self.buttons == 0 {
                    self.capture = Capture::None;
                }
                return Ok(out);
            }
            self.capture = if self.buttons != 0 {
                Capture::Trusted(TrustedArea::Overlay)
            } else {
                Capture::None
            };
            out.trusted = Some(TrustedArea::Overlay);
            return Ok(out);
        }
        match self.capture {
            Capture::Muted => {
                if self.buttons == 0 {
                    self.capture = Capture::None;
                }
                return Ok(out);
            }
            Capture::Trusted(area) => {
                let missing = match area {
                    TrustedArea::Decoration(target) => windows
                        .iter()
                        .find(|w| w.target == target)
                        .is_none_or(|window| {
                            self.buttons & !previous_buttons != 0 && recent(window, sample.time_ns)
                        }),
                    _ => false,
                };
                if missing {
                    self.mute(&mut out);
                    return Ok(out);
                }
                out.trusted = Some(area);
                if self.buttons == 0 {
                    self.capture = Capture::None;
                }
                return Ok(out);
            }
            Capture::Application(target) => {
                let Some(window) = windows.iter().find(|w| w.target == target) else {
                    self.mute(&mut out);
                    return Ok(out);
                };
                if !window.presented
                    || self.buttons & !previous_buttons != 0 && recent(window, sample.time_ns)
                {
                    self.mute(&mut out);
                    return Ok(out);
                }
                self.track_hover(
                    contains(window.geometry.content(), self.position).then_some(target),
                    &mut out,
                );
                out.pointer = Some(self.delivery(window, sample.time_ns, previous_buttons));
                if self.buttons == 0 {
                    self.capture = Capture::None;
                }
                return Ok(out);
            }
            Capture::None => {}
        }
        if self.position.y < self.bar_height as i32 {
            self.track_hover(None, &mut out);
            out.trusted = Some(TrustedArea::TopBar);
            if self.buttons != 0 {
                self.capture = Capture::Trusted(TrustedArea::TopBar);
            }
            return Ok(out);
        }
        let hit = windows
            .iter()
            .rev()
            .find(|w| contains(w.geometry.frame(), self.position));
        let Some(window) = hit else {
            self.track_hover(None, &mut out);
            if self.buttons != 0 {
                self.mute(&mut out);
            }
            return Ok(out);
        };
        if !window.presented {
            self.mute(&mut out);
            return Ok(out);
        }
        if self.buttons != 0 {
            if recent(window, sample.time_ns) {
                self.mute(&mut out);
                return Ok(out);
            }
            if focused != Some(window.target) {
                out.focus = Some(window.target);
                self.mute(&mut out);
                return Ok(out);
            }
        }
        if contains(window.geometry.content(), self.position) {
            self.track_hover(Some(window.target), &mut out);
            out.pointer = Some(self.delivery(window, sample.time_ns, previous_buttons));
            if self.buttons != 0 {
                self.capture = Capture::Application(window.target);
            }
        } else {
            self.track_hover(None, &mut out);
            out.trusted = Some(TrustedArea::Decoration(window.target));
            if self.buttons != 0 {
                self.capture = Capture::Trusted(TrustedArea::Decoration(window.target));
            }
        }
        Ok(out)
    }
    fn mute(&mut self, out: &mut PointerRouting<T>) {
        self.track_hover(None, out);
        self.capture = if self.buttons != 0 {
            Capture::Muted
        } else {
            Capture::None
        };
    }
    fn track_hover(&mut self, target: Option<T>, out: &mut PointerRouting<T>) {
        if self.hover != target {
            out.leave = out.leave.or(self.hover);
            self.hover = target;
        }
    }
    fn delivery(
        &self,
        window: &PointerWindow<T>,
        time_ns: u64,
        previous_buttons: u32,
    ) -> PointerDelivery<T> {
        let origin = window.geometry.content().origin;
        PointerDelivery {
            target: window.target,
            local: Point {
                x: self.position.x - origin.x,
                y: self.position.y - origin.y,
            },
            buttons: self.buttons,
            time_ns,
            button_transition: previous_buttons != self.buttons,
        }
    }
    fn validate(&self, time_ns: u64, windows: &[PointerWindow<T>]) -> Result<(), PointerError> {
        if windows.len() > MAX_POINTER_WINDOWS {
            return Err(PointerError::TooManyWindows);
        }
        if self.last_time.is_some_and(|last| time_ns < last) {
            return Err(PointerError::TimeWentBackwards);
        }
        let workspace = Rect {
            origin: Point {
                x: 0,
                y: self.bar_height as i32,
            },
            width: self.width,
            height: self.height - self.bar_height,
        };
        for (index, window) in windows.iter().enumerate() {
            if windows[..index].iter().any(|w| w.target == window.target) {
                return Err(PointerError::DuplicateTarget);
            }
            let frame = window.geometry.frame();
            if workspace.intersection(frame) != Some(frame) {
                return Err(PointerError::InvalidGeometry);
            }
        }
        Ok(())
    }
}
fn recent<T>(window: &PointerWindow<T>, now: u64) -> bool {
    !window.presented
        || now
            .checked_sub(window.changed_at_ns)
            .is_none_or(|age| age < CLICK_GUARD_NS)
}
fn contains(rect: Rect, at: Point) -> bool {
    let x = i64::from(at.x) - i64::from(rect.origin.x);
    let y = i64::from(at.y) - i64::from(rect.origin.y);
    x >= 0 && y >= 0 && x < i64::from(rect.width) && y < i64::from(rect.height)
}
#[cfg(test)]
mod tests;
