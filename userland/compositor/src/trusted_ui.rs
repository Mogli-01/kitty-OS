//! Frozen, generation-bound SAK roster and last-presented pointer controls.
use super::*;
use kitty_gfx::MAX_WINDOWS;

pub(crate) const LINE: u32 = 15;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Action {
    Select(WindowTarget),
    Cancel,
    Previous,
    Next,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct Layout {
    pub width: u32,
    pub height: u32,
    pub row_height: u32,
    pub page: usize,
    pub per_page: usize,
    pub count: usize,
    pub titles: bool,
}
impl Layout {
    pub fn new(
        width: u32,
        height: u32,
        font_height: u32,
        page: usize,
        count: usize,
    ) -> Option<Self> {
        let body = height.checked_sub(2 * LINE)?;
        if width < 92
            || width > i32::MAX as u32
            || height > i32::MAX as u32
            || font_height == 0
            || count > MAX_WINDOWS
        {
            return None;
        }
        let detailed_height = font_height.checked_mul(2)?.checked_add(12)?;
        let titles = body >= detailed_height;
        let row_height = if titles {
            detailed_height
        } else {
            font_height.checked_add(8)?
        };
        let per_page = (body / row_height) as usize;
        if per_page == 0 {
            return None;
        }
        Some(Self {
            width,
            height,
            row_height,
            page: page.min(count.saturating_sub(1) / per_page),
            per_page,
            count,
            titles,
        })
    }
    pub fn start(self) -> usize {
        self.page * self.per_page
    }
    pub fn end(self) -> usize {
        (self.start() + self.per_page).min(self.count)
    }
    pub fn row(self, index: usize) -> Rect {
        Rect {
            origin: Point {
                x: 0,
                y: (LINE + (index - self.start()) as u32 * self.row_height) as i32,
            },
            width: self.width,
            height: self.row_height,
        }
    }
    pub fn cancel(self) -> Rect {
        self.button(4, 44)
    }
    pub fn previous(self) -> Rect {
        self.button(52, 16)
    }
    pub fn next(self) -> Rect {
        self.button(72, 16)
    }
    fn button(self, x: i32, width: u32) -> Rect {
        Rect {
            origin: Point {
                x,
                y: (self.height - LINE) as i32,
            },
            width,
            height: LINE,
        }
    }
    pub fn has_previous(self) -> bool {
        self.page != 0
    }
    pub fn has_next(self) -> bool {
        self.end() < self.count
    }
}

fn contains(rect: Rect, at: Point) -> bool {
    i64::from(at.x) >= i64::from(rect.origin.x)
        && i64::from(at.y) >= i64::from(rect.origin.y)
        && i64::from(at.x) < i64::from(rect.origin.x) + i64::from(rect.width)
        && i64::from(at.y) < i64::from(rect.origin.y) + i64::from(rect.height)
}

pub(crate) struct Chooser {
    targets: [Option<WindowTarget>; MAX_WINDOWS],
    count: usize,
    page: usize,
    shown: Option<(Layout, u64)>,
    buttons: u32,
    muted: bool,
    pressed: Option<Action>,
}
impl Chooser {
    pub fn new() -> Self {
        Self {
            targets: [None; MAX_WINDOWS],
            count: 0,
            page: 0,
            shown: None,
            buttons: 0,
            muted: true,
            pressed: None,
        }
    }
    pub fn open(&mut self, scene: &WindowScene) {
        *self = Self::new();
        for window in scene.windows().rev() {
            self.targets[self.count] = Some(window.metadata.target);
            self.count += 1;
        }
    }
    pub fn layout(&self, scene: &WindowScene, font_height: u32) -> Option<Layout> {
        let (width, height) = scene.dimensions();
        Layout::new(width, height, font_height, self.page, self.count)
    }
    pub fn target(&self, index: usize) -> Option<WindowTarget> {
        self.targets.get(index).copied().flatten()
    }
    pub fn has_layout(&self) -> bool {
        self.shown.is_some()
    }
    pub fn invalidate(&mut self) {
        self.shown = None;
        self.muted = true;
        self.pressed = None;
    }
    pub fn presented(&mut self, layout: Option<Layout>, now: u64) {
        if let Some(layout) = layout {
            self.page = layout.page;
        }
        if self.shown.map(|(old, _)| old) != layout {
            self.invalidate();
            self.shown = layout.map(|layout| (layout, now));
        }
    }
    fn hit(&self, layout: Layout, at: Point) -> Option<Action> {
        if contains(layout.cancel(), at) {
            return Some(Action::Cancel);
        }
        if layout.has_previous() && contains(layout.previous(), at) {
            return Some(Action::Previous);
        }
        if layout.has_next() && contains(layout.next(), at) {
            return Some(Action::Next);
        }
        for index in layout.start()..layout.end() {
            if contains(layout.row(index), at) {
                return self.target(index).map(Action::Select);
            }
        }
        None
    }
    pub fn pointer(&mut self, at: Point, buttons: u32, time: u64, trusted: bool) -> Option<Action> {
        let previous = self.buttons;
        self.buttons = buttons;
        let Some((layout, shown_at)) = self.shown else {
            self.muted = true;
            return None;
        };
        if !trusted || time <= shown_at || buttons & !1 != 0 {
            self.muted = true;
            self.pressed = None;
            return None;
        }
        if self.muted {
            if buttons == 0 {
                self.muted = false;
            }
            return None;
        }
        let hit = self.hit(layout, at);
        if previous == 0 && buttons == 1 {
            self.pressed = hit;
        }
        if previous == 1 && buttons == 0 {
            let pressed = self.pressed.take();
            return pressed.filter(|action| Some(*action) == hit);
        }
        None
    }
    pub fn turn_page(&mut self, action: Option<Action>) {
        if let Some((layout, _)) = self.shown {
            match action {
                Some(Action::Previous) if layout.has_previous() => self.page -= 1,
                Some(Action::Next) if layout.has_next() => self.page += 1,
                _ => return,
            }
            self.invalidate();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const BACK: Point = Point { x: 8, y: 58 };
    #[test]
    fn layout_is_bounded_and_can_omit_titles_without_cropping_names() {
        for (w, h, font, count) in [
            (0, 64, 7, 0),
            (91, 64, 7, 0),
            (96, 30, 7, 1),
            (96, 44, 7, 1),
            (96, 64, u32::MAX, 0),
            (96, 64, 7, 97),
        ] {
            assert!(Layout::new(w, h, font, 0, count).is_none());
        }
        let compact = Layout::new(96, 45, 7, 0, 96).unwrap();
        assert!(!compact.titles);
        assert_eq!(compact.per_page, 1);
        let last = Layout::new(96, 64, 7, usize::MAX, 96).unwrap();
        assert_eq!((last.start(), last.end()), (95, 96));
        assert!(!last.has_next());
        let large = Layout::new(640, 480, 7, 0, 96).unwrap();
        for index in large.start()..large.end() {
            let r = large.row(index);
            assert!(r.origin.y >= LINE as i32);
            assert!(r.origin.y as u32 + r.height <= large.height - LINE);
        }
    }
    #[test]
    fn layout_boundary_drops_queued_presses_and_releases_until_neutral() {
        let mut ui = Chooser::new();
        let layout = Layout::new(96, 64, 7, 0, 0).unwrap();
        ui.presented(Some(layout), 100);
        assert_eq!(ui.pointer(BACK, 0, 101, true), None);
        assert_eq!(ui.pointer(BACK, 1, 100, true), None);
        assert_eq!(ui.pointer(BACK, 0, 102, true), None);
        assert_eq!(ui.pointer(BACK, 1, 103, true), None);
        assert_eq!(ui.pointer(BACK, 0, 104, true), Some(Action::Cancel));
    }
    #[test]
    fn identical_repaints_preserve_a_gesture_and_its_original_time_boundary() {
        let mut ui = Chooser::new();
        let layout = Layout::new(96, 64, 7, 0, 0).unwrap();
        ui.presented(Some(layout), 100);
        ui.pointer(BACK, 0, 101, true);
        ui.pointer(BACK, 1, 102, true);
        ui.presented(Some(layout), 200);
        assert_eq!(ui.pointer(BACK, 0, 103, true), Some(Action::Cancel));
    }
    #[test]
    fn changed_or_missing_layout_cannot_reuse_a_held_control() {
        let mut ui = Chooser::new();
        let layout = Layout::new(96, 64, 7, 0, 0).unwrap();
        ui.presented(Some(layout), 100);
        ui.pointer(BACK, 0, 101, true);
        ui.pointer(BACK, 1, 102, true);
        ui.presented(
            Some(Layout {
                height: 65,
                ..layout
            }),
            103,
        );
        assert_eq!(ui.pointer(BACK, 0, 104, true), None);
        ui.pointer(BACK, 1, 105, true);
        ui.presented(None, 106);
        assert_eq!(ui.pointer(BACK, 0, 107, true), None);
    }
}
