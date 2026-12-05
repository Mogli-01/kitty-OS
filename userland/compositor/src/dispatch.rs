use super::*;
use kitty_gfx::window_protocol::{Request, decode_request};
use kitty_syscall::MEMORY_KIND;
pub(super) struct Effect {
    pub reply: Option<Message<Event>>,
    pub update: Option<SceneUpdate>,
}
impl Effect {
    fn empty() -> Self {
        Self {
            reply: None,
            update: None,
        }
    }
    fn error(serial: u32, code: Rejection) -> Self {
        Self {
            reply: Some(Message {
                serial,
                body: Event::Error { code },
            }),
            update: None,
        }
    }
}
impl<C: ClientChannel> WindowServer<C> {
    pub(super) fn dispatch(
        &mut self,
        id: ClientId,
        bytes: &[u8],
        handles: [Option<C::Handle>; 8],
        now: u64,
    ) -> Result<Effect, ()> {
        let count = handles.iter().flatten().count();
        let message = decode_request(bytes, count).map_err(|_| ())?;
        let index = self.index(id).ok_or(())?;
        if let Some(reply) = self.clients[index]
            .session
            .accept(message)
            .map_err(|_| ())?
        {
            return Ok(Effect {
                reply: Some(reply),
                update: None,
            });
        }
        let serial = message.serial;
        match message.body {
            Request::Hello => Err(()),
            Request::CreateWindow {
                width,
                height,
                title,
            } => {
                let title = Text::new(title).ok_or(())?;
                let preferred = Point {
                    x: 32 + i32::from(self.cascade) * 24,
                    y: (u64::from(self.bar) + 16 + u64::from(self.cascade) * 24)
                        .min(i32::MAX as u64) as i32,
                };
                let geometry = match self.workspace.place_window(
                    (width, height),
                    preferred,
                    self.clients[index].label_width,
                ) {
                    Ok(g) => g,
                    Err(e) => return Ok(Effect::error(serial, e)),
                };
                let reply = match self.clients[index].session.create_window(serial, geometry) {
                    Ok(reply) => reply,
                    Err(e) => return Ok(Effect::error(serial, e)),
                };
                let Event::Window { window, .. } = reply.body else {
                    return Err(());
                };
                let target = WindowTarget { client: id, window };
                let update = match self.scene.insert(target, geometry, now) {
                    Ok(update) => update,
                    Err(_) => {
                        drop(self.clients[index].session.remove_window(window));
                        return Err(()); // A scene/session disagreement is fatal, never left half-registered.
                    }
                };
                let entry = self.clients[index]
                    .titles
                    .get_mut(usize::from(window as u16))
                    .ok_or(())?;
                *entry = Some(Title {
                    id: window,
                    text: title,
                });
                self.cascade = (self.cascade + 1) % 8;
                Ok(Effect {
                    reply: Some(reply),
                    update: Some(update),
                })
            }
            Request::AttachBuffer { window, slot } => {
                let incoming = handles.into_iter().flatten().next().ok_or(())?;
                if self.clients[index].session.window(window).is_none() {
                    return Ok(Effect::error(serial, Rejection::UnknownWindow));
                }
                let valid = incoming.info().is_ok_and(|info| {
                    info.kind == MEMORY_KIND && info.rights == Rights::READ.union(Rights::MAP)
                });
                if !valid {
                    return Ok(Effect::error(serial, Rejection::InvalidBuffer));
                }
                let size = match incoming.byte_len() {
                    Ok(size) => size,
                    Err(_) => return Ok(Effect::error(serial, Rejection::InvalidBuffer)),
                };
                match self.clients[index]
                    .session
                    .attach_buffer(window, slot, size, move || incoming.map_read_only().ok())
                {
                    Ok(()) => Ok(Effect::empty()),
                    Err(code) => Ok(Effect::error(serial, code)),
                }
            }
            Request::Commit {
                window,
                slot,
                damage,
            } => {
                let Some(buffers) = self.clients[index].session.window_mut(window) else {
                    return Ok(Effect::error(serial, Rejection::UnknownWindow));
                };
                if let Err(code) = buffers.commit(slot, damage) {
                    return Ok(Effect::error(serial, code));
                }
                let target = WindowTarget { client: id, window };
                let content = self
                    .scene
                    .window(target)
                    .ok_or(())?
                    .metadata
                    .geometry
                    .content();
                if let Some(frame) = self.clients[index]
                    .session
                    .window(window)
                    .and_then(|b| b.frame())
                {
                    for rect in frame.damage {
                        // Both rectangles are fitted/clipped within the same i32-sized display.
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
                Ok(Effect::empty())
            }
            Request::SetTitle { window, title } => {
                if self.clients[index].session.window(window).is_none() {
                    return Ok(Effect::error(serial, Rejection::UnknownWindow));
                }
                let text = Text::new(title).ok_or(())?;
                let target = WindowTarget { client: id, window };
                let decoration = self
                    .scene
                    .window(target)
                    .ok_or(())?
                    .metadata
                    .geometry
                    .decoration();
                let entry = self.clients[index]
                    .titles
                    .get_mut(usize::from(window as u16))
                    .ok_or(())?;
                *entry = Some(Title { id: window, text });
                self.scene.damage_mut().record(decoration);
                Ok(Effect::empty())
            }
            Request::DestroyWindow { window } => {
                if self.clients[index].session.window(window).is_none() {
                    return Ok(Effect::error(serial, Rejection::UnknownWindow));
                }
                let update = self
                    .scene
                    .remove(WindowTarget { client: id, window }, now)
                    .map_err(|_| ())?;
                drop(
                    self.clients[index]
                        .session
                        .remove_window(window)
                        .ok_or(())?,
                );
                *self.clients[index]
                    .titles
                    .get_mut(usize::from(window as u16))
                    .ok_or(())? = None;
                Ok(Effect {
                    reply: None,
                    update: Some(update),
                })
            }
        }
    }
}
