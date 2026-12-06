//! Authoritative D-077 scene policy, independent of buffers and transport.
use crate::window_input::pointer::{
    PointerDelivery, PointerError, PointerRouter, PointerSample, PointerWindow, TrustedArea,
};
use crate::window_input::{InputError, KeyRoute, KeyboardFocus};
use crate::window_protocol::KeyState;
use crate::window_session::{
    MAX_WINDOWS_PER_CLIENT,
    geometry::{WindowGeometry, Workspace},
};
use crate::{Damage, Error, MAX_WINDOWS, Point, Rect};
use core::sync::atomic::{AtomicU64, Ordering};

pub const MAX_CLIENTS: usize = 24;
static NEXT_CLIENT: AtomicU64 = AtomicU64::new(1);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ClientId(u64);
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WindowTarget {
    pub client: ClientId,
    pub window: u32,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WindowInfo {
    pub metadata: PointerWindow<WindowTarget>,
    pub attention: bool,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RoutedKey {
    pub target: WindowTarget,
    pub code: u16,
    pub state: KeyState,
    pub modifiers: u32,
    pub time_ns: u64,
}
/// Deliver leave, FOCUS 0 (lost), FOCUS 1 (gained), then input. Lost and gained
/// may be the same target: Alt+Tab must still clear its old key/layout state.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SceneUpdate {
    pub leave: Option<WindowTarget>,
    pub lost: Option<WindowTarget>,
    pub gained: Option<WindowTarget>,
    pub key: Option<RoutedKey>,
    pub pointer: Option<PointerDelivery<WindowTarget>>,
    pub trusted: Option<TrustedArea<WindowTarget>>,
    pub position: Option<Point>,
    pub trusted_ui_changed: Option<bool>,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UiChoice {
    Restore,
    Select(Option<WindowTarget>),
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SceneError {
    UnknownClient,
    ClientLimit,
    IdentityExhausted,
    UnknownWindow,
    InvalidWindowId,
    StaleWindow,
    WindowSlotBusy,
    WindowLimit,
    InvalidGeometry,
    ResizeUnsupported,
    TimeWentBackwards,
    FutureInput,
    PresentationPending,
    Input(InputError),
    Pointer(PointerError),
    Graphics(Error),
}
#[derive(Clone, Copy)]
struct Client {
    id: Option<ClientId>,
    generations: [Option<u16>; MAX_WINDOWS_PER_CLIENT],
}
impl Client {
    const EMPTY: Self = Self {
        id: None,
        generations: [None; MAX_WINDOWS_PER_CLIENT],
    };
}
fn client_id(counter: &AtomicU64) -> Result<ClientId, SceneError> {
    counter
        .try_update(Ordering::Relaxed, Ordering::Relaxed, |id| {
            id.checked_add(1).filter(|_| id != 0)
        })
        .map(ClientId)
        .map_err(|_| SceneError::IdentityExhausted)
}
/// Fixed storage; retain in compositor-owned static/heap storage.
/// Client IDs are minted here; use the ID bound to the authenticated channel,
/// never a wire field. Window IDs come from that client's ClientSession.
/// Register session buffers before insert, rolling them back on rejection.
pub struct WindowScene {
    windows: [PointerWindow<WindowTarget>; MAX_WINDOWS],
    attention: [bool; MAX_WINDOWS],
    len: usize,
    clients: [Client; MAX_CLIENTS],
    keyboard: KeyboardFocus<WindowTarget>,
    pointer: PointerRouter<WindowTarget>,
    pointer_position: Option<Point>,
    damage: Damage,
    workspace: Rect,
    bar: Rect,
    ever_existed: bool,
    now: u64,
    last_input: Option<u64>,
    focus_at: Option<u64>,
    input_awaiting_presentation: bool,
    saved_focus: Option<WindowTarget>,
}
impl WindowScene {
    pub fn new(width: u32, height: u32, bar: u32, decoration: u32) -> Result<Self, SceneError> {
        let geometry = Workspace::new(width, height, bar, decoration)
            .map_err(SceneError::Graphics)?
            .place_window(
                (1, 1),
                Point {
                    x: 0,
                    y: bar as i32,
                },
                0,
            )
            .map_err(|_| SceneError::InvalidGeometry)?;
        let empty = PointerWindow {
            target: WindowTarget {
                client: ClientId(0),
                window: 0,
            },
            geometry,
            changed_at_ns: 0,
            presented: false,
        };
        let mut damage = Damage::new(width, height).map_err(SceneError::Graphics)?;
        damage.invalidate_all();
        Ok(Self {
            windows: [empty; MAX_WINDOWS],
            attention: [false; MAX_WINDOWS],
            len: 0,
            clients: [Client::EMPTY; MAX_CLIENTS],
            keyboard: KeyboardFocus::new(),
            pointer: PointerRouter::new(width, height, bar).map_err(SceneError::Pointer)?,
            pointer_position: None,
            damage,
            workspace: Rect {
                origin: Point {
                    x: 0,
                    y: bar as i32,
                },
                width,
                height: height - bar,
            },
            bar: Rect {
                origin: Point { x: 0, y: 0 },
                width,
                height: bar,
            },
            ever_existed: false,
            now: 0,
            last_input: None,
            focus_at: None,
            input_awaiting_presentation: true,
            saved_focus: None,
        })
    }
    /// Seal a completed focus/UI transition using a fresh clock reading taken
    /// after the mutation. Do not call for unrelated background requests.
    pub fn seal_focus_boundary(&mut self, now: u64) -> Result<(), SceneError> {
        self.time(now)?;
        if self.focus_at.is_some() {
            self.focus_at = Some(now);
        }
        self.now = now;
        Ok(())
    }
    /// Confirm only after the trusted presenter completed the scene/damage.
    /// Unchanged windows keep their old click-guard timestamp. Selection of
    /// pixel buffers is independent: occluded geometry is still part of the
    /// scene, and a later uncover will require another presentation.
    pub fn presented(&mut self, now: u64) -> Result<(), SceneError> {
        self.time(now)?;
        for window in &mut self.windows[..self.len] {
            if !window.presented {
                window.presented = true;
                window.changed_at_ns = now;
            }
        }
        if self.input_awaiting_presentation {
            self.focus_at = Some(now);
        }
        self.input_awaiting_presentation = false;
        self.now = now;
        Ok(())
    }
    pub fn input_awaiting_presentation(&self) -> bool {
        self.input_awaiting_presentation
    }
    pub fn register_client(&mut self) -> Result<ClientId, SceneError> {
        let slot = self
            .clients
            .iter_mut()
            .find(|c| c.id.is_none())
            .ok_or(SceneError::ClientLimit)?;
        let id = client_id(&NEXT_CLIENT)?;
        *slot = Client {
            id: Some(id),
            ..Client::EMPTY
        };
        Ok(id)
    }
    pub fn windows(&self) -> impl DoubleEndedIterator<Item = WindowInfo> + ExactSizeIterator + '_ {
        self.windows[..self.len]
            .iter()
            .zip(&self.attention[..self.len])
            .map(|(metadata, attention)| WindowInfo {
                metadata: *metadata,
                attention: *attention,
            })
    }
    pub fn window(&self, target: WindowTarget) -> Option<WindowInfo> {
        let index = self.index(target)?;
        Some(WindowInfo {
            metadata: self.windows[index],
            attention: self.attention[index],
        })
    }
    pub fn focused(&self) -> Option<WindowTarget> {
        self.keyboard.focused()
    }
    pub fn trusted_ui_active(&self) -> bool {
        self.keyboard.trusted_ui_active()
    }
    pub fn damage(&self) -> &Damage {
        &self.damage
    }
    pub fn dimensions(&self) -> (u32, u32) {
        (self.bar.width, self.bar.height + self.workspace.height)
    }
    pub fn top_bar(&self) -> Rect {
        self.bar
    }
    /// Last accepted, clamped input position. Hidden until a pointer sample
    /// arrives, and hidden again after input loss until resynchronization.
    pub fn pointer_position(&self) -> Option<Point> {
        self.pointer_position
    }
    pub fn damage_mut(&mut self) -> &mut Damage {
        &mut self.damage
    }

    pub fn insert(
        &mut self,
        target: WindowTarget,
        geometry: WindowGeometry,
        now: u64,
    ) -> Result<SceneUpdate, SceneError> {
        self.time(now)?;
        self.geometry(geometry)?;
        let client = self.client(target.client)?;
        let slot = usize::from(target.window as u16);
        if slot >= MAX_WINDOWS_PER_CLIENT {
            return Err(SceneError::InvalidWindowId);
        }
        let generation = (target.window >> 16) as u16;
        if self.clients[client].generations[slot].is_some_and(|last| generation <= last) {
            return Err(SceneError::StaleWindow);
        }
        if self.windows[..self.len].iter().any(|w| {
            w.target.client == target.client && w.target.window as u16 == target.window as u16
        }) {
            return Err(SceneError::WindowSlotBusy);
        }
        if self.len == MAX_WINDOWS {
            return Err(SceneError::WindowLimit);
        }
        let focus = !self.trusted_ui_active()
            && (!self.ever_existed || self.focused().is_some_and(|t| t.client == target.client));
        let index = if focus {
            self.len
        } else {
            self.windows.copy_within(0..self.len, 1);
            self.attention.copy_within(0..self.len, 1);
            0
        };
        self.windows[index] = PointerWindow {
            target,
            geometry,
            changed_at_ns: now,
            presented: false,
        };
        self.attention[index] = !focus;
        self.len += 1;
        self.clients[client].generations[slot] = Some(generation);
        self.ever_existed = true;
        self.now = now;
        self.damage.record(geometry.frame());
        let mut out = SceneUpdate::default();
        if focus {
            self.focus(target.into(), now, false, &mut out)?;
        }
        Ok(out)
    }
    pub fn move_window(
        &mut self,
        target: WindowTarget,
        geometry: WindowGeometry,
        now: u64,
    ) -> Result<SceneUpdate, SceneError> {
        self.time(now)?;
        self.geometry(geometry)?;
        let index = self.index(target).ok_or(SceneError::UnknownWindow)?;
        let old = self.windows[index].geometry;
        if (
            old.content().width,
            old.content().height,
            old.frame().width,
            old.frame().height,
        ) != (
            geometry.content().width,
            geometry.content().height,
            geometry.frame().width,
            geometry.frame().height,
        ) {
            return Err(SceneError::ResizeUnsupported);
        }
        self.now = now;
        if old != geometry {
            self.expose_below(index, old.frame(), now);
            self.damage.record(old.frame());
            self.damage.record(geometry.frame());
            self.windows[index].geometry = geometry;
            self.windows[index].changed_at_ns = now;
            self.windows[index].presented = false;
        }
        Ok(SceneUpdate::default())
    }
    pub fn remove(&mut self, target: WindowTarget, now: u64) -> Result<SceneUpdate, SceneError> {
        self.time(now)?;
        let index = self.index(target).ok_or(SceneError::UnknownWindow)?;
        self.now = now;
        self.remove_at(index, now, true)
    }
    pub fn disconnect(&mut self, client: ClientId, now: u64) -> Result<SceneUpdate, SceneError> {
        self.time(now)?;
        let slot = self.client(client)?;
        self.now = now;
        if self.saved_focus.is_some_and(|t| t.client == client) {
            self.saved_focus = None;
        }
        let mut out = SceneUpdate::default();
        while let Some(index) = self.windows[..self.len]
            .iter()
            .position(|w| w.target.client == client)
        {
            let removed = self.remove_at(index, now, false)?;
            out.leave = out.leave.or(removed.leave);
            out.lost = out.lost.or(removed.lost);
        }
        self.clients[slot] = Client::EMPTY;
        Ok(out)
    }
    pub fn key(
        &mut self,
        code: u16,
        state: KeyState,
        time_ns: u64,
        now: u64,
    ) -> Result<SceneUpdate, SceneError> {
        self.input_time(time_ns, now)?;
        if code >= 256 {
            return Err(SceneError::Input(InputError::CodeOutOfRange));
        }
        let route =
            if self.input_awaiting_presentation || self.focus_at.is_some_and(|at| time_ns <= at) {
                self.keyboard.push_before_focus(code, state)
            } else {
                self.keyboard.push(code, state)
            }
            .map_err(SceneError::Input)?;
        self.now = now;
        self.last_input = Some(time_ns);
        let mut out = SceneUpdate::default();
        match route {
            KeyRoute::Ignored => {}
            KeyRoute::Application {
                target,
                code,
                state,
                modifiers,
            } => {
                out.key = Some(RoutedKey {
                    target,
                    code,
                    state,
                    modifiers,
                    time_ns,
                });
            }
            KeyRoute::NextWindow { previous } => {
                out.leave = self.pointer.cancel().leave;
                out.lost = previous;
                self.focus_at = Some(now);
                self.input_awaiting_presentation = true;
                let selected = if self.len == 0 {
                    None
                } else {
                    let index = previous
                        .and_then(|t| self.index(t))
                        .and_then(|i| i.checked_sub(1))
                        .unwrap_or(self.len - 1);
                    Some(self.windows[index].target)
                };
                self.focus(selected, now, false, &mut out)?;
            }
            KeyRoute::SecureAttention { previous } => {
                self.saved_focus = previous;
                self.focus_at = Some(now);
                self.input_awaiting_presentation = true;
                out.leave = self.pointer.cancel().leave;
                out.lost = previous;
                out.trusted_ui_changed = Some(true);
                self.damage.invalidate_all();
            }
        }
        Ok(out)
    }
    pub fn pointer(&mut self, sample: PointerSample, now: u64) -> Result<SceneUpdate, SceneError> {
        self.input_time(sample.time_ns, now)?;
        let mut out = SceneUpdate::default();
        if self.input_awaiting_presentation || self.focus_at.is_some_and(|at| sample.time_ns <= at)
        {
            out.leave = self.pointer.lost().leave;
        }
        let routed = self
            .pointer
            .push(
                sample,
                &self.windows[..self.len],
                self.focused(),
                self.trusted_ui_active(),
            )
            .map_err(SceneError::Pointer)?;
        self.now = now;
        self.last_input = Some(sample.time_ns);
        self.pointer_position = Some(routed.position);
        out.leave = out.leave.or(routed.leave);
        out.position = Some(routed.position);
        out.pointer = routed.pointer;
        out.trusted = routed.trusted;
        if let Some(target) = routed.focus {
            self.focus(Some(target), now, true, &mut out)?;
        }
        Ok(out)
    }
    pub fn lost(&mut self, now: u64) -> Result<SceneUpdate, SceneError> {
        self.time(now)?;
        let change = self.keyboard.lost();
        let leave = self.pointer.lost().leave;
        self.pointer_position = None;
        self.now = now;
        self.last_input = None;
        self.focus_at = Some(now);
        self.input_awaiting_presentation = true;
        self.damage.record(self.bar);
        if let Some(old) = change.previous {
            self.decor_damage(old);
        }
        Ok(SceneUpdate {
            lost: change.previous,
            leave,
            ..SceneUpdate::default()
        })
    }
    pub fn close_trusted_ui(
        &mut self,
        choice: UiChoice,
        now: u64,
    ) -> Result<SceneUpdate, SceneError> {
        self.time(now)?;
        if !self.trusted_ui_active() {
            return Err(SceneError::Input(InputError::TrustedUiInactive));
        }
        if self.input_awaiting_presentation {
            return Err(SceneError::PresentationPending);
        }
        let target = match choice {
            UiChoice::Restore => self.saved_focus,
            UiChoice::Select(target) => target,
        };
        if target.is_some_and(|t| self.index(t).is_none()) {
            return Err(SceneError::UnknownWindow);
        }
        self.keyboard
            .close_trusted_ui(target)
            .map_err(SceneError::Input)?;
        let mut out = SceneUpdate {
            leave: self.pointer.cancel().leave,
            gained: target,
            trusted_ui_changed: Some(false),
            ..SceneUpdate::default()
        };
        self.now = now;
        self.focus_at = Some(now);
        self.input_awaiting_presentation = true;
        self.saved_focus = None;
        if let Some(target) = target {
            self.raise(target, now, false);
        }
        // Removing the overlay uncovers the application scene, including
        // background windows that did not move while the overlay was open.
        for window in &mut self.windows[..self.len] {
            window.presented = false;
            window.changed_at_ns = now;
        }
        self.damage.invalidate_all();
        out.lost = None;
        Ok(out)
    }
    fn remove_at(
        &mut self,
        index: usize,
        now: u64,
        fallback: bool,
    ) -> Result<SceneUpdate, SceneError> {
        let old = self.windows[index];
        let mut out = SceneUpdate {
            leave: self.pointer.retire(old.target).leave,
            ..SceneUpdate::default()
        };
        self.expose_below(index, old.geometry.frame(), now);
        self.damage.record(old.geometry.frame());
        self.windows.copy_within(index + 1..self.len, index);
        self.attention.copy_within(index + 1..self.len, index);
        self.len -= 1;
        let replacement = self.windows[..self.len]
            .iter()
            .rev()
            .find(|w| w.target.client == old.target.client)
            .map(|w| w.target);
        if self.saved_focus == Some(old.target) {
            self.saved_focus = if fallback { replacement } else { None };
        }
        if self.focused() == Some(old.target) {
            self.focus(
                if fallback { replacement } else { None },
                now,
                false,
                &mut out,
            )?;
        }
        Ok(out)
    }
    fn focus(
        &mut self,
        target: Option<WindowTarget>,
        now: u64,
        click: bool,
        out: &mut SceneUpdate,
    ) -> Result<(), SceneError> {
        let old = self.focused();
        if old == target {
            return Ok(());
        }
        // UI ownership is private. All callers preclude transitions while open.
        self.keyboard.set_focus(target).map_err(SceneError::Input)?;
        out.leave = out.leave.or(self.pointer.cancel().leave);
        out.lost = out.lost.or(old);
        out.gained = target;
        self.focus_at = Some(now);
        self.input_awaiting_presentation = true;
        if let Some(old) = old {
            self.decor_damage(old);
        }
        if let Some(target) = target {
            self.raise(target, now, click);
        }
        self.damage.record(self.bar);
        Ok(())
    }
    fn raise(&mut self, target: WindowTarget, now: u64, click: bool) {
        if let Some(index) = self.index(target) {
            let bounds = self.windows[index].geometry.frame();
            for w in &self.windows[index + 1..self.len] {
                if let Some(rect) = bounds.intersection(w.geometry.frame()) {
                    self.damage.record(rect);
                }
            }
            self.windows[index..self.len].rotate_left(1);
            self.attention[index..self.len].rotate_left(1);
            self.attention[self.len - 1] = false;
            if !click {
                self.windows[self.len - 1].changed_at_ns = now;
                self.windows[self.len - 1].presented = false;
            }
            self.decor_damage(target);
        }
    }
    fn expose_below(&mut self, index: usize, bounds: Rect, now: u64) {
        for w in &mut self.windows[..index] {
            if w.geometry.frame().intersection(bounds).is_some() {
                w.changed_at_ns = now;
                w.presented = false;
            }
        }
    }
    fn decor_damage(&mut self, target: WindowTarget) {
        if let Some(index) = self.index(target) {
            self.damage
                .record(self.windows[index].geometry.decoration());
        }
    }
    fn index(&self, target: WindowTarget) -> Option<usize> {
        self.windows[..self.len]
            .iter()
            .position(|w| w.target == target)
    }
    fn client(&self, id: ClientId) -> Result<usize, SceneError> {
        self.clients
            .iter()
            .position(|c| c.id == Some(id))
            .ok_or(SceneError::UnknownClient)
    }
    fn geometry(&self, geometry: WindowGeometry) -> Result<(), SceneError> {
        if self.workspace.intersection(geometry.frame()) != Some(geometry.frame()) {
            return Err(SceneError::InvalidGeometry);
        }
        Ok(())
    }
    fn time(&self, now: u64) -> Result<(), SceneError> {
        if now < self.now {
            Err(SceneError::TimeWentBackwards)
        } else {
            Ok(())
        }
    }
    fn input_time(&self, event: u64, now: u64) -> Result<(), SceneError> {
        self.time(now)?;
        if event > now {
            return Err(SceneError::FutureInput);
        }
        if self.last_input.is_some_and(|last| event < last) {
            return Err(SceneError::TimeWentBackwards);
        }
        Ok(())
    }
}
#[cfg(test)]
mod tests;
