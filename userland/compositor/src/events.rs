use super::*;
impl<C: ClientChannel> WindowServer<C> {
    pub(super) fn queue_reply(
        &mut self,
        id: ClientId,
        reply: Message<Event>,
        now: u64,
    ) -> Result<bool, ServiceError> {
        let Some(index) = self.index(id) else {
            return Ok(false);
        };
        if self.clients[index].session.enqueue(reply).is_err() {
            let removed = self.remove_client(id, now)?;
            self.emit(removed, now)?;
            return Ok(true);
        }
        Ok(false)
    }
    pub(super) fn queue(
        &mut self,
        target: WindowTarget,
        event: Event,
        motion: bool,
        now: u64,
    ) -> Result<bool, ServiceError> {
        if self.scene.window(target).is_none() {
            return Ok(false);
        }
        let Some(index) = self.index(target.client) else {
            return Ok(false);
        };
        if self.clients[index].session.window(target.window).is_none() {
            return Ok(false);
        }
        let result = if motion {
            if let Event::Pointer {
                window,
                x,
                y,
                buttons,
                time_ns,
            } = event
            {
                self.clients[index]
                    .session
                    .enqueue_pointer_motion(window, x, y, buttons, time_ns)
            } else {
                self.clients[index].session.enqueue(Message {
                    serial: 0,
                    body: event,
                })
            }
        } else {
            self.clients[index].session.enqueue(Message {
                serial: 0,
                body: event,
            })
        };
        if result.is_err() {
            let removed = self.remove_client(target.client, now)?;
            // Every recursion removes a client before further deliveries: depth <= 24.
            self.emit(removed, now)?;
            return Ok(true);
        }
        Ok(false)
    }
    pub(super) fn emit(&mut self, update: SceneUpdate, now: u64) -> Result<bool, ServiceError> {
        match update.trusted_ui_changed {
            Some(true) => self.ui.open(&self.scene),
            Some(false) => self.ui = trusted_ui::Chooser::new(),
            None => {}
        }
        let mut changed = false;
        if let Some(t) = update.leave {
            changed |= self.queue(t, Event::PointerLeave { window: t.window }, false, now)?;
        }
        if let Some(t) = update.lost {
            changed |= self.queue(
                t,
                Event::Focus {
                    window: t.window,
                    focused: false,
                },
                false,
                now,
            )?;
        }
        if let Some(t) = update.gained
            && self.scene.focused() == Some(t)
        {
            changed |= self.queue(
                t,
                Event::Focus {
                    window: t.window,
                    focused: true,
                },
                false,
                now,
            )?;
        }
        if !changed && !self.scene.trusted_ui_active() {
            if let Some(key) = update.key
                && self.scene.focused() == Some(key.target)
            {
                // Character production awaits the per-destination layout adapter.
                changed |= self.queue(
                    key.target,
                    Event::Key {
                        window: key.target.window,
                        code: key.code,
                        state: key.state,
                        modifiers: key.modifiers,
                        character: None,
                        time_ns: key.time_ns,
                    },
                    false,
                    now,
                )?;
            }
            if !changed && let Some(p) = update.pointer {
                changed |= self.queue(
                    p.target,
                    Event::Pointer {
                        window: p.target.window,
                        x: p.local.x,
                        y: p.local.y,
                        buttons: p.buttons,
                        time_ns: p.time_ns,
                    },
                    !p.button_transition,
                    now,
                )?;
            }
        }
        Ok(changed)
    }
}
