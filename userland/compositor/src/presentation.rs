//! A trusted, synchronous presentation transaction. No native DISPLAY access.
use super::*;
use core::cell::Cell;
use kitty_gfx::{Damage, MAX_WINDOWS};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PresentError<E> {
    Service(ServiceError),
    Backend(E),
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PresentReport {
    /// Submitted buffers adopted after successful presentation.
    pub adopted: usize,
    pub closed: usize,
    /// Windows with submissions still waiting for a later frame.
    pub pending: usize,
}

/// Immutable view of a single frame. Selection bits are local to the callback;
/// they cannot acknowledge anything until the trusted presenter succeeds.
/// No receipt or mutable server state escapes this view.
pub struct Frame<'a, C: ClientChannel> {
    server: &'a WindowServer<C>,
    selected: [Cell<bool>; MAX_WINDOWS],
    pub(crate) ui_layout: Cell<Option<trusted_ui::Layout>>,
}

impl<C: ClientChannel> Frame<'_, C> {
    pub(crate) fn chooser(&self) -> &trusted_ui::Chooser {
        &self.server.ui
    }
    pub fn scene(&self) -> &WindowScene {
        &self.server.scene
    }
    pub fn damage(&self) -> &Damage {
        self.server.scene.damage()
    }
    pub fn trusted_label(&self, id: ClientId) -> Option<&str> {
        self.server.trusted_label(id)
    }
    pub fn title(&self, target: WindowTarget) -> Option<&str> {
        self.server.title(target)
    }
    /// Selects the next submission for this window, or its displayed buffer
    /// when there is no submission. Repeated selection consumes at most once.
    /// A presenter may skip occluded windows; their submissions stay pending.
    /// Merely inspecting scene metadata never consumes a buffer.
    pub fn buffer(&self, target: WindowTarget) -> Option<&Mapping<C>> {
        let index = self
            .server
            .scene
            .windows()
            .position(|w| w.metadata.target == target)?;
        if let Some(frame) = self.server.pending_frame(target) {
            self.selected[index].set(true);
            Some(frame.mapping)
        } else {
            self.server.displayed(target)
        }
    }
    /// Inspect/redraw the old image without selecting a new submission.
    pub fn displayed(&self, target: WindowTarget) -> Option<&Mapping<C>> {
        self.server.displayed(target)
    }
}

impl<C: ClientChannel> WindowServer<C> {
    /// The callback is trusted compositor code, never a client request. It
    /// must render the scene/damage and complete DISPLAY presentation before
    /// returning Ok. Selected mappings are read-only, untrusted pixel data;
    /// a native mapping must provide safe reads under concurrent app writes.
    ///
    /// On backend failure, submissions, mappings and queued events remain
    /// unchanged, and the next frame is fully invalidated. The callback must
    /// redraw that frame before retry; a partial hardware write cannot be undone.
    /// On success, finish only selected submissions, enqueue RELEASE before
    /// FRAME_DONE, then restore damage for remaining submissions. Clock is
    /// sampled after presentation for the completion timestamp.
    pub fn present_with<E>(
        &mut self,
        present: impl FnOnce(&Frame<'_, C>) -> Result<(), E>,
        mut clock: impl FnMut() -> Result<u64, Error>,
    ) -> Result<PresentReport, PresentError<E>> {
        self.time(&mut clock).map_err(PresentError::Service)?;
        let mut targets = [None; MAX_WINDOWS];
        for (slot, window) in targets.iter_mut().zip(self.scene.windows()) {
            *slot = Some(window.metadata.target);
        }
        let (result, selected, ui_layout) = {
            let frame = Frame {
                server: self,
                selected: core::array::from_fn(|_| Cell::new(false)),
                ui_layout: Cell::new(None),
            };
            let result = present(&frame);
            (
                result,
                frame.selected.map(Cell::into_inner),
                frame.ui_layout.get(),
            )
        };
        if let Err(error) = result {
            self.ui.invalidate();
            self.scene.damage_mut().invalidate_all();
            return Err(PresentError::Backend(error));
        }
        // A failed post-presentation clock closes all resources and queues no
        // new acknowledgements, rather than inventing a completion timestamp.
        let now = self.time(&mut clock).map_err(PresentError::Service)?;
        if let Err(error) = self.scene.presented(now) {
            self.shutdown();
            return Err(PresentError::Service(ServiceError::Scene(error)));
        }
        self.ui.presented(ui_layout, now);
        let before = self.clients.len();
        let mut report = PresentReport::default();
        self.scene.damage_mut().clear();
        for (target, selected) in targets.iter().copied().zip(selected) {
            let Some(target) = target.filter(|_| selected) else {
                continue;
            };
            let Some(index) = self.index(target.client) else {
                continue;
            };
            let Some(buffers) = self.clients[index].session.window_mut(target.window) else {
                continue;
            };
            if buffers.frame().is_none() {
                continue;
            }
            let released = buffers.finish_frame();
            report.adopted += 1;
            if let Some(slot) = released {
                self.queue(
                    target,
                    Event::Release {
                        window: target.window,
                        slot,
                    },
                    false,
                    now,
                )
                .map_err(PresentError::Service)?;
            }
            self.queue(
                target,
                Event::FrameDone {
                    window: target.window,
                    time_ns: now,
                },
                false,
                now,
            )
            .map_err(PresentError::Service)?;
        }
        // Some windows were skipped, or submitted both slots before their
        // first frame. Their next submission must remain dirty. Disconnect
        // damage recorded during event delivery must also survive.
        for target in targets.iter().copied().flatten() {
            if self.scene.window(target).is_some() {
                if let Err(error) = self.record_pending_damage(target) {
                    self.shutdown();
                    return Err(PresentError::Service(ServiceError::Scene(error)));
                }
                report.pending += usize::from(self.pending_frame(target).is_some());
            }
        }
        report.closed = before - self.clients.len();
        Ok(report)
    }

    pub(super) fn record_pending_damage(&mut self, target: WindowTarget) -> Result<(), SceneError> {
        if self.scene.trusted_ui_active() {
            return Ok(());
        }
        let index = self.index(target.client).ok_or(SceneError::UnknownClient)?;
        let content = self
            .scene
            .window(target)
            .ok_or(SceneError::UnknownWindow)?
            .metadata
            .geometry
            .content();
        let buffers = self.clients[index]
            .session
            .window(target.window)
            .ok_or(SceneError::UnknownWindow)?;
        if let Some(frame) = buffers.frame() {
            for rect in frame.damage {
                // Fitted content and clipped local damage share the i32-sized display.
                self.scene.damage_mut().record(Rect {
                    origin: Point {
                        x: content.origin.x + rect.origin.x,
                        y: content.origin.y + rect.origin.y,
                    },
                    width: rect.width,
                    height: rect.height,
                });
            }
        }
        Ok(())
    }
}
