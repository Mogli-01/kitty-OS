//! Bounded D-077 dispatch and resource ownership. No drawing or native syscalls.
#![no_std]
#![forbid(unsafe_code)]
extern crate alloc;
use alloc::vec::Vec;
use kitty_gfx::window_input::pointer::{PointerSample, TrustedArea};
use kitty_gfx::window_protocol::KeyState;
use kitty_gfx::window_protocol::{
    Control, Event, MAX_MESSAGE_BYTES, Message, Rejection, encode_control, encode_event,
};
use kitty_gfx::window_scene::{
    ClientId, MAX_CLIENTS, SceneError, SceneUpdate, UiChoice, WindowScene, WindowTarget,
};
use kitty_gfx::window_session::ClientSession;
use kitty_gfx::window_session::buffers::{BufferFrame, WindowBuffers as Buffers};
use kitty_gfx::window_session::geometry::Workspace;
use kitty_gfx::{Point, Rect};
use kitty_syscall::{CHANNEL_KIND, Error, HandleInfo, Rights};
mod dispatch;
mod events;
mod presentation;
mod trusted_ui;
pub use presentation::{Frame, PresentError, PresentReport};
pub mod render;

pub const ROUND_BUDGET: usize = 16;
/// Own the handle and close it on every rejected/unmapped path. A successful
/// mapping must retain it; dropping that mapping unmaps before closing it.
/// Metadata is queried from the kernel, never from client message fields.
pub trait MemoryHandle: Sized {
    type Mapping;
    fn info(&self) -> Result<HandleInfo, Error>;
    fn byte_len(&self) -> Result<u64, Error>;
    fn map_read_only(self) -> Result<Self::Mapping, Error>;
}
/// Owned endpoint; Drop closes it. Both calls must be nonblocking. Receive
/// fills only the handles actually delivered; every populated slot transfers
/// ownership, even if the implementation subsequently returns an error.
pub trait ClientChannel {
    type Handle: MemoryHandle;
    fn info(&self) -> Result<HandleInfo, Error>;
    fn try_receive(
        &mut self,
        bytes: &mut [u8; MAX_MESSAGE_BYTES],
        handles: &mut [Option<Self::Handle>; 8],
    ) -> Result<usize, Error>;
    fn try_send(&mut self, bytes: &[u8]) -> Result<(), Error>;
}
type Mapping<C> = <<C as ClientChannel>::Handle as MemoryHandle>::Mapping;
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ServiceError {
    Scene(SceneError),
    NoMemory,
    Clock(Error),
    ClockWentBackwards,
    Poisoned,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AdmissionError {
    Service(ServiceError),
    InvalidLabel,
    InvalidChannel,
    Resource(Error),
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RoundReport {
    pub received: usize,
    pub sent: usize,
    pub closed: usize,
    /// A pending send could not progress. Retry with a bounded timer.
    pub stalled: bool,
    /// A client used its entire send/receive budget; poll again before sleeping.
    pub budget_exhausted: bool,
}
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct InputOutcome {
    pub position: Option<Point>,
    pub trusted: Option<TrustedArea<WindowTarget>>,
    pub trusted_ui_changed: Option<bool>,
    pub interrupted: bool,
}
struct Text<const N: usize> {
    bytes: [u8; N],
    len: usize,
}
impl<const N: usize> Text<N> {
    fn new(text: &str) -> Option<Self> {
        let mut bytes = [0; N];
        bytes
            .get_mut(..text.len())?
            .copy_from_slice(text.as_bytes());
        Some(Self {
            bytes,
            len: text.len(),
        })
    }
    fn as_str(&self) -> Option<&str> {
        core::str::from_utf8(&self.bytes[..self.len]).ok()
    }
}
struct Title {
    id: u32,
    text: Text<64>,
}
struct Client<C: ClientChannel> {
    id: ClientId,
    // Field order releases mappings before the owned channel.
    session: ClientSession<Buffers<Mapping<C>>>,
    titles: [Option<Title>; 4],
    label: Text<32>,
    label_width: u32,
    channel: C,
}
/// Reserves the bounded client table once, fallibly. No per-message allocation.
/// Retain the server in compositor-owned heap/static storage; mappings and
/// channels remain backend-owned RAII objects. No mutable scene/session access
/// escapes, so dispatch cannot bypass ownership or input policy.
pub struct WindowServer<C: ClientChannel> {
    scene: WindowScene,
    ui: trusted_ui::Chooser,
    clients: Vec<Client<C>>,
    workspace: Workspace,
    width: u32,
    bar: u32,
    cascade: u8,
    now: u64,
    poisoned: bool,
}
impl<C: ClientChannel> WindowServer<C> {
    pub fn new(width: u32, height: u32, bar: u32, decoration: u32) -> Result<Self, ServiceError> {
        let scene =
            WindowScene::new(width, height, bar, decoration).map_err(ServiceError::Scene)?;
        let workspace = Workspace::new(width, height, bar, decoration)
            .map_err(|e| ServiceError::Scene(SceneError::Graphics(e)))?;
        let mut clients = Vec::new();
        clients
            .try_reserve_exact(MAX_CLIENTS)
            .map_err(|_| ServiceError::NoMemory)?;
        Ok(Self {
            scene,
            ui: trusted_ui::Chooser::new(),
            clients,
            workspace,
            width,
            bar,
            cascade: 0,
            now: 0,
            poisoned: false,
        })
    }
    /// Call only for the init's authenticated NEW_CLIENT. Width includes the
    /// full trusted label and decoration padding, measured by the real font.
    pub fn admit(
        &mut self,
        label: &str,
        label_width: u32,
        channel: C,
    ) -> Result<ClientId, AdmissionError> {
        if self.poisoned {
            return Err(AdmissionError::Service(ServiceError::Poisoned));
        }
        let mut scratch = [0; MAX_MESSAGE_BYTES];
        if label_width == 0
            || label_width > self.width
            || encode_control(
                Message {
                    serial: 0,
                    body: Control::NewClient { label },
                },
                &mut scratch,
            )
            .is_err()
        {
            return Err(AdmissionError::InvalidLabel);
        }
        let label = Text::new(label).ok_or(AdmissionError::InvalidLabel)?;
        let info = channel.info().map_err(AdmissionError::Resource)?;
        if info.kind != CHANNEL_KIND || info.rights != Rights::READ.union(Rights::WRITE) {
            return Err(AdmissionError::InvalidChannel);
        }
        let id = self
            .scene
            .register_client()
            .map_err(|e| AdmissionError::Service(ServiceError::Scene(e)))?;
        self.clients.push(Client {
            id,
            session: ClientSession::new(),
            titles: core::array::from_fn(|_| None),
            label,
            label_width,
            channel,
        });
        Ok(id)
    }
    /// Read interests for object_wait. Omit channels with outstanding replies;
    /// the native loop must retry blocked sends with a bounded timer instead.
    pub fn readable_channels(&self) -> impl Iterator<Item = (ClientId, &C)> {
        self.clients
            .iter()
            .filter(|c| c.session.can_read_requests())
            .map(|c| (c.id, &c.channel))
    }
    pub fn scene(&self) -> &WindowScene {
        &self.scene
    }
    pub fn client_count(&self) -> usize {
        self.clients.len()
    }
    pub fn poisoned(&self) -> bool {
        self.poisoned
    }
    pub fn trusted_label(&self, id: ClientId) -> Option<&str> {
        self.clients.get(self.index(id)?)?.label.as_str()
    }
    pub fn title(&self, target: WindowTarget) -> Option<&str> {
        let client = &self.clients[self.index(target.client)?];
        client.session.window(target.window)?;
        let title = client
            .titles
            .get(usize::from(target.window as u16))?
            .as_ref()?;
        if title.id != target.window {
            return None;
        }
        title.text.as_str()
    }
    pub fn pending_frame(&self, target: WindowTarget) -> Option<BufferFrame<'_, Mapping<C>>> {
        self.clients
            .get(self.index(target.client)?)?
            .session
            .window(target.window)?
            .frame()
    }
    pub fn displayed(&self, target: WindowTarget) -> Option<&Mapping<C>> {
        self.clients
            .get(self.index(target.client)?)?
            .session
            .window(target.window)?
            .displayed()
    }
    pub fn has_pending_frames(&self) -> bool {
        self.scene
            .windows()
            .any(|w| self.pending_frame(w.metadata.target).is_some())
    }
    /// Scheduling hint for the matching renderer. Hidden application buffers
    /// remain pending during SAK UI without causing a perpetual redraw loop.
    pub fn needs_presentation(&self, renderer: &render::SceneRenderer<'_>) -> bool {
        renderer.needs_render(&self.scene)
            || if self.scene.trusted_ui_active() {
                !self.ui.has_layout()
            } else {
                self.has_pending_frames()
            }
    }
    /// At most 16 sends and 16 receives per client. Clock is queried at each
    /// scene mutation, not once for the whole round: queued input must not be
    /// classified against a timestamp older than the actual focus change.
    pub fn poll_round(
        &mut self,
        mut clock: impl FnMut() -> Result<u64, Error>,
    ) -> Result<RoundReport, ServiceError> {
        if self.poisoned {
            return Err(ServiceError::Poisoned);
        }
        self.time(&mut clock)?;
        let before = self.clients.len();
        let mut report = RoundReport::default();
        let mut ids = [None; MAX_CLIENTS];
        for (slot, client) in ids.iter_mut().zip(&self.clients) {
            *slot = Some(client.id);
        }
        for id in ids.into_iter().flatten() {
            for attempt in 0..ROUND_BUDGET {
                let Some(index) = self.index(id) else {
                    break;
                };
                let Client {
                    session, channel, ..
                } = &mut self.clients[index];
                let mut bytes = [0; MAX_MESSAGE_BYTES];
                let sent = session.send_next(|message| {
                    let len = encode_event(message, &mut bytes).map_err(|_| Error::INVALID)?;
                    channel.try_send(&bytes[..len])
                });
                match sent {
                    Ok(true) => {
                        report.sent += 1;
                        report.budget_exhausted |= attempt + 1 == ROUND_BUDGET;
                    }
                    Ok(false) => break,
                    Err(Error::AGAIN) => {
                        report.stalled = true;
                        break;
                    }
                    Err(Error::NO_MEMORY) => {
                        report.stalled = true;
                        break;
                    }
                    Err(_) => {
                        let now = self.time(&mut clock)?;
                        let update = self.remove_client(id, now)?;
                        self.emit(update, now)?;
                        break;
                    }
                }
            }
            for attempt in 0..ROUND_BUDGET {
                let Some(index) = self.index(id) else {
                    break;
                };
                if !self.clients[index].session.can_read_requests() {
                    break;
                }
                let mut bytes = [0; MAX_MESSAGE_BYTES];
                let mut handles = core::array::from_fn(|_| None);
                let received = self.clients[index]
                    .channel
                    .try_receive(&mut bytes, &mut handles);
                match received {
                    Ok(len) => {
                        report.received += 1;
                        report.budget_exhausted |= attempt + 1 == ROUND_BUDGET;
                        let now = self.time(&mut clock)?;
                        let effect = bytes
                            .get(..len)
                            .ok_or(())
                            .and_then(|bytes| self.dispatch(id, bytes, handles, now));
                        match effect {
                            Ok(effect) => {
                                if let Some(reply) = effect.reply {
                                    self.queue_reply(id, reply, now)?;
                                }
                                // Retain leave/focus effects even when a reply overflow closed the client.
                                if let Some(update) = effect.update {
                                    let now = self.seal(update, &mut clock)?;
                                    self.emit(update, now)?;
                                }
                            }
                            Err(()) => {
                                let update = self.remove_client(id, now)?;
                                self.emit(update, now)?;
                            }
                        }
                    }
                    Err(Error::AGAIN) => break,
                    Err(_) => {
                        let now = self.time(&mut clock)?;
                        let update = self.remove_client(id, now)?;
                        self.emit(update, now)?;
                        break;
                    }
                }
            }
        }
        report.closed = before - self.clients.len();
        Ok(report)
    }
    pub fn disconnect(
        &mut self,
        id: ClientId,
        mut clock: impl FnMut() -> Result<u64, Error>,
    ) -> Result<bool, ServiceError> {
        let now = self.time(&mut clock)?;
        if self.index(id).is_none() {
            return Ok(false);
        }
        let update = self.remove_client(id, now)?;
        self.emit(update, now)?;
        Ok(true)
    }
    pub fn key(
        &mut self,
        code: u16,
        state: KeyState,
        event_ns: u64,
        mut clock: impl FnMut() -> Result<u64, Error>,
    ) -> Result<InputOutcome, ServiceError> {
        let now = self.time(&mut clock)?;
        let update = self
            .scene
            .key(code, state, event_ns, now)
            .map_err(ServiceError::Scene)?;
        let now = self.seal(update, &mut clock)?;
        self.input_result(update, now)
    }
    pub fn pointer(
        &mut self,
        sample: PointerSample,
        mut clock: impl FnMut() -> Result<u64, Error>,
    ) -> Result<InputOutcome, ServiceError> {
        let now = self.time(&mut clock)?;
        let update = self
            .scene
            .pointer(sample, now)
            .map_err(ServiceError::Scene)?;
        let now = self.seal(update, &mut clock)?;
        let outcome = self.input_result(update, now)?;
        if self.scene.trusted_ui_active() {
            let action = self.ui.pointer(
                update.position.unwrap_or(sample.position),
                sample.buttons,
                sample.time_ns,
                update.trusted == Some(TrustedArea::Overlay) && !outcome.interrupted,
            );
            match action {
                Some(trusted_ui::Action::Cancel) => {
                    return self.close_trusted_ui(UiChoice::Restore, clock);
                }
                Some(trusted_ui::Action::Select(target)) => {
                    if self.scene.window(target).is_some() {
                        return self.close_trusted_ui(UiChoice::Select(Some(target)), clock);
                    }
                    self.scene.damage_mut().invalidate_all();
                }
                Some(trusted_ui::Action::Previous | trusted_ui::Action::Next) => {
                    self.ui.turn_page(action);
                    self.scene.damage_mut().invalidate_all();
                }
                None => {}
            }
        }
        Ok(outcome)
    }
    pub fn lost(
        &mut self,
        mut clock: impl FnMut() -> Result<u64, Error>,
    ) -> Result<InputOutcome, ServiceError> {
        let now = self.time(&mut clock)?;
        let update = self.scene.lost(now).map_err(ServiceError::Scene)?;
        self.ui.invalidate();
        let now = self.time(&mut clock)?;
        self.scene
            .seal_focus_boundary(now)
            .map_err(ServiceError::Scene)?;
        self.input_result(update, now)
    }
    pub fn close_trusted_ui(
        &mut self,
        choice: UiChoice,
        mut clock: impl FnMut() -> Result<u64, Error>,
    ) -> Result<InputOutcome, ServiceError> {
        let now = self.time(&mut clock)?;
        let update = self
            .scene
            .close_trusted_ui(choice, now)
            .map_err(ServiceError::Scene)?;
        let now = self.seal(update, &mut clock)?;
        self.input_result(update, now)
    }
    fn seal(
        &mut self,
        update: SceneUpdate,
        clock: &mut impl FnMut() -> Result<u64, Error>,
    ) -> Result<u64, ServiceError> {
        if update.lost.is_some() || update.gained.is_some() || update.trusted_ui_changed.is_some() {
            let now = self.time(clock)?;
            self.scene
                .seal_focus_boundary(now)
                .map_err(ServiceError::Scene)?;
        }
        Ok(self.now)
    }
    fn input_result(
        &mut self,
        update: SceneUpdate,
        now: u64,
    ) -> Result<InputOutcome, ServiceError> {
        let interrupted = self.emit(update, now)?;
        Ok(InputOutcome {
            position: update.position,
            trusted: if interrupted { None } else { update.trusted },
            trusted_ui_changed: update.trusted_ui_changed,
            interrupted,
        })
    }
    fn index(&self, id: ClientId) -> Option<usize> {
        self.clients.iter().position(|c| c.id == id)
    }
    fn time(
        &mut self,
        clock: &mut impl FnMut() -> Result<u64, Error>,
    ) -> Result<u64, ServiceError> {
        if self.poisoned {
            return Err(ServiceError::Poisoned);
        }
        match clock() {
            Ok(now) if now >= self.now => {
                self.now = now;
                Ok(now)
            }
            Ok(_) => {
                self.shutdown();
                Err(ServiceError::ClockWentBackwards)
            }
            Err(e) => {
                self.shutdown();
                Err(ServiceError::Clock(e))
            }
        }
    }
    fn shutdown(&mut self) {
        self.poisoned = true;
        while let Some(client) = self.clients.pop() {
            let _ = self.scene.disconnect(client.id, self.now);
            drop(client);
        }
    }
    fn remove_client(&mut self, id: ClientId, now: u64) -> Result<SceneUpdate, ServiceError> {
        let Some(index) = self.index(id) else {
            return Ok(SceneUpdate::default());
        };
        let update = match self.scene.disconnect(id, now) {
            Ok(update) => update,
            Err(e) => {
                self.shutdown();
                return Err(ServiceError::Scene(e));
            }
        };
        drop(self.clients.swap_remove(index));
        Ok(update)
    }
}
#[cfg(test)]
mod tests;
