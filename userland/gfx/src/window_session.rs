//! Per-client handshake and window table for the D-077 compositor protocol.

use crate::window_protocol::{Event, Message, Request};

pub mod buffers;
mod events;
pub mod geometry;
pub use events::QueueError;
use events::{FrameEvents, OrderedEvents};

pub const MAX_WINDOWS_PER_CLIENT: usize = 4;
pub const MAX_BUFFERS_PER_CLIENT: usize = 4;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SessionError {
    HelloRequired,
    DuplicateHello,
    Closed,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Phase {
    AwaitingHello,
    Active,
    Closed,
}

struct WindowSlot<T> {
    /// A slot is retired when its 16-bit generation can no longer advance.
    generation: Option<u16>,
    window: Option<T>,
    events: FrameEvents,
}

impl<T> WindowSlot<T> {
    fn id(&self, index: usize) -> Option<u32> {
        self.generation
            .map(|generation| (u32::from(generation) << 16) | index as u32)
    }
}

/// One application's protocol session. Window IDs are interpreted only in
/// this table. The compositor owns the transport, surfaces and resource cleanup.
pub struct ClientSession<T> {
    phase: Phase,
    windows: [WindowSlot<T>; MAX_WINDOWS_PER_CLIENT],
    ordered: OrderedEvents,
}

impl<T> Default for ClientSession<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> ClientSession<T> {
    pub fn new() -> Self {
        Self {
            phase: Phase::AwaitingHello,
            windows: core::array::from_fn(|_| WindowSlot {
                generation: Some(0),
                window: None,
                events: FrameEvents::default(),
            }),
            ordered: OrderedEvents::new(),
        }
    }

    /// Checks the order of decoded requests. The first HELLO produces a
    /// WELCOME reply. After a successful handshake, `Ok(None)` means the
    /// compositor should dispatch the request. An error closes the session.
    pub fn accept(
        &mut self,
        message: Message<Request<'_>>,
    ) -> Result<Option<Message<Event>>, SessionError> {
        match (self.phase, message.body) {
            (Phase::AwaitingHello, Request::Hello) => {
                self.phase = Phase::Active;
                Ok(Some(Message {
                    serial: message.serial,
                    body: Event::Welcome {
                        max_windows: MAX_WINDOWS_PER_CLIENT as u32,
                        max_buffers: MAX_BUFFERS_PER_CLIENT as u32,
                    },
                }))
            }
            (Phase::AwaitingHello, _) => {
                self.phase = Phase::Closed;
                Err(SessionError::HelloRequired)
            }
            (Phase::Active, Request::Hello) => {
                self.phase = Phase::Closed;
                Err(SessionError::DuplicateHello)
            }
            (Phase::Active, _) => Ok(None),
            (Phase::Closed, _) => Err(SessionError::Closed),
        }
    }

    /// Registers a new window for this client. Returns it unchanged if the
    /// session is inactive or its window table has no reusable slot.
    pub fn insert_window(&mut self, window: T) -> Result<u32, T> {
        if self.phase != Phase::Active {
            return Err(window);
        }
        for (index, slot) in self.windows.iter_mut().enumerate() {
            if let Some(id) = slot.id(index)
                && slot.window.is_none()
            {
                slot.window = Some(window);
                return Ok(id);
            }
        }
        Err(window)
    }

    pub fn window(&self, id: u32) -> Option<&T> {
        self.windows[self.slot_for_id(id)?].window.as_ref()
    }

    pub fn window_mut(&mut self, id: u32) -> Option<&mut T> {
        let index = self.slot_for_id(id)?;
        self.windows[index].window.as_mut()
    }

    /// Returns ownership of the window and makes its old ID stale.
    pub fn remove_window(&mut self, id: u32) -> Option<T> {
        let index = self.slot_for_id(id)?;
        let slot = &mut self.windows[index];
        let window = slot.window.take()?;
        slot.events = FrameEvents::default();
        slot.generation = slot
            .generation
            .and_then(|generation| generation.checked_add(1));
        Some(window)
    }

    /// Consumes the session so its owner can clean up every remaining window.
    pub fn into_windows(self) -> impl Iterator<Item = T> {
        self.windows.into_iter().filter_map(|slot| slot.window)
    }

    fn slot_for_id(&self, id: u32) -> Option<usize> {
        if self.phase != Phase::Active {
            return None;
        }
        let index = id as u16 as usize;
        let slot = self.windows.get(index)?;
        (slot.window.is_some() && slot.id(index) == Some(id)).then_some(index)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELLO: Message<Request<'_>> = Message {
        serial: 29,
        body: Request::Hello,
    };
    const CREATE: Message<Request<'_>> = Message {
        serial: 30,
        body: Request::CreateWindow {
            width: 640,
            height: 480,
            title: "",
        },
    };

    fn connected<T>() -> ClientSession<T> {
        let mut session = ClientSession::new();
        assert_eq!(
            session.accept(HELLO),
            Ok(Some(Message {
                serial: 29,
                body: Event::Welcome {
                    max_windows: 4,
                    max_buffers: 4
                },
            }))
        );
        session
    }

    #[test]
    fn handshake_order_is_enforced_and_violations_close_the_session() {
        let mut session = ClientSession::<u8>::new();
        assert_eq!(session.insert_window(10), Err(10));
        assert_eq!(session.accept(CREATE), Err(SessionError::HelloRequired));
        assert_eq!(session.accept(HELLO), Err(SessionError::Closed));

        let mut session = connected();
        assert_eq!(session.accept(CREATE), Ok(None));
        let id = session.insert_window(42).unwrap();
        assert_eq!(session.accept(HELLO), Err(SessionError::DuplicateHello));
        assert_eq!(session.accept(CREATE), Err(SessionError::Closed));
        assert_eq!(session.window(id), None);
        assert_eq!(session.into_windows().next(), Some(42));
    }

    #[test]
    fn window_ids_are_local_to_a_session_and_advance_on_reuse() {
        let mut first = connected();
        let mut second = connected();
        let first_id = first.insert_window(1).unwrap();
        let second_id = second.insert_window(2).unwrap();
        assert_eq!(first_id, second_id);
        assert_eq!(second.window(first_id), Some(&2));
        assert_eq!(first.remove_window(first_id), Some(1));

        let new_id = first.insert_window(3).unwrap();
        assert_eq!(new_id ^ first_id, 1 << 16);
        assert_eq!(first.remove_window(first_id), None);
        assert_eq!(first.window(u32::MAX), None);
        *first.window_mut(new_id).unwrap() = 4;
        assert_eq!(first.window(new_id), Some(&4));
        assert_eq!(second.window(new_id), None);
    }

    #[test]
    fn full_and_exhausted_slots_do_not_overwrite_windows_or_reissue_ids() {
        let mut session = connected();
        session.windows[0].generation = Some(u16::MAX);
        let ids = [0, 1, 2, 3].map(|window| session.insert_window(window).unwrap());
        assert_eq!(session.insert_window(4), Err(4));
        assert_eq!(session.remove_window(ids[0]), Some(0));
        assert_eq!(session.insert_window(4), Err(4));
        assert_eq!(session.remove_window(ids[1]), Some(1));

        let replacement = session.insert_window(4).unwrap();
        assert_eq!(replacement & 0xffff, 1);
        assert_eq!(session.window(ids[0]), None);
        assert_eq!(session.window(ids[1]), None);
        assert!(session.into_windows().eq([4, 2, 3]));
    }
}
