//! Bounded outgoing messages for one D-077 client.

use super::{ClientSession, Phase};
use crate::window_protocol::{BufferSlot, Event, Message};

const QUEUE_CAPACITY: usize = 32;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum QueueError {
    Inactive,
    UnknownWindow,
    Full,
}

#[derive(Clone, Copy)]
struct Queued {
    message: Message<Event>,
    motion: bool,
}

impl Queued {
    fn is_reply(self) -> bool {
        matches!(
            self.message.body,
            Event::Welcome { .. } | Event::Window { .. } | Event::Error { .. }
        )
    }

    fn motion_target(self) -> Option<(u32, u32)> {
        match self.message.body {
            Event::Pointer {
                window, buttons, ..
            } if self.motion => Some((window, buttons)),
            _ => None,
        }
    }
}

pub(super) struct OrderedEvents {
    items: [Option<Queued>; QUEUE_CAPACITY],
    head: usize,
    len: usize,
    replies: usize,
}

impl OrderedEvents {
    pub(super) const fn new() -> Self {
        Self {
            items: [None; QUEUE_CAPACITY],
            head: 0,
            len: 0,
            replies: 0,
        }
    }

    fn push(&mut self, item: Queued) -> Result<(), QueueError> {
        let end = (self.head + self.len) % QUEUE_CAPACITY;
        let last = (end + QUEUE_CAPACITY - 1) % QUEUE_CAPACITY;
        if self.len > 0
            && let Some(target) = item.motion_target()
            && self.items[last].and_then(Queued::motion_target) == Some(target)
        {
            self.items[last] = Some(item);
            return Ok(());
        }
        if self.len == QUEUE_CAPACITY {
            return Err(QueueError::Full);
        }
        self.items[end] = Some(item);
        self.len += 1;
        self.replies += usize::from(item.is_reply());
        Ok(())
    }

    fn pop(&mut self, item: Queued) {
        self.items[self.head] = None;
        self.head = (self.head + 1) % QUEUE_CAPACITY;
        self.len -= 1;
        self.replies -= usize::from(item.is_reply());
    }
}

#[derive(Default)]
pub(super) struct FrameEvents {
    releases: u8,
    frame_done: Option<u64>,
}

impl<T> ClientSession<T> {
    /// Queue a reply or event. Button transitions go through this path,
    /// which preserves their position in the ordered queue.
    pub fn enqueue(&mut self, message: Message<Event>) -> Result<(), QueueError> {
        if self.phase != Phase::Active {
            return Err(QueueError::Inactive);
        }
        match message.body {
            Event::Release { window, slot } => {
                let index = self.slot_for_id(window).ok_or(QueueError::UnknownWindow)?;
                self.windows[index].events.releases |= 1 << (slot as u32);
            }
            Event::FrameDone { window, time_ns } => {
                let index = self.slot_for_id(window).ok_or(QueueError::UnknownWindow)?;
                self.windows[index].events.frame_done = Some(time_ns);
            }
            _ => self.enqueue_ordered(Queued {
                message,
                motion: false,
            })?,
        }
        Ok(())
    }

    /// Queue motion without a button transition. Coalesces only adjacent
    /// moves with the same window and button mask.
    pub fn enqueue_pointer_motion(
        &mut self,
        window: u32,
        x: i32,
        y: i32,
        buttons: u32,
        time_ns: u64,
    ) -> Result<(), QueueError> {
        if self.phase != Phase::Active {
            return Err(QueueError::Inactive);
        }
        self.enqueue_ordered(Queued {
            message: Message {
                serial: 0,
                body: Event::Pointer {
                    window,
                    x,
                    y,
                    buttons,
                    time_ns,
                },
            },
            motion: true,
        })
    }

    /// The transport may read another request only after outstanding
    /// replies have been sent. Queue a request's reply before polling again.
    pub fn can_read_requests(&self) -> bool {
        self.phase != Phase::Closed && self.ordered.replies == 0
    }

    /// Tries one nonblocking send. A failed send leaves the message queued
    /// for retry. The transport disconnects on fatal send errors.
    pub fn send_next<E>(
        &mut self,
        send: impl FnOnce(Message<Event>) -> Result<(), E>,
    ) -> Result<bool, E> {
        if self.phase != Phase::Active {
            return Ok(false);
        }
        if let Some(item) = self.ordered.items[self.ordered.head] {
            send(item.message)?;
            self.ordered.pop(item);
            return Ok(true);
        }
        for (index, slot) in self.windows.iter_mut().enumerate() {
            if slot.window.is_none() {
                continue;
            }
            let Some(window) = slot.id(index) else {
                continue;
            };
            let events = &mut slot.events;
            if events.releases != 0 {
                let released = if events.releases & 1 == 0 {
                    BufferSlot::Second
                } else {
                    BufferSlot::First
                };
                send(Message {
                    serial: 0,
                    body: Event::Release {
                        window,
                        slot: released,
                    },
                })?;
                events.releases &= !(1 << (released as u32));
                return Ok(true);
            }
            if let Some(time_ns) = events.frame_done {
                send(Message {
                    serial: 0,
                    body: Event::FrameDone { window, time_ns },
                })?;
                events.frame_done = None;
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn enqueue_ordered(&mut self, item: Queued) -> Result<(), QueueError> {
        self.ordered.push(item).inspect_err(|_| {
            self.phase = Phase::Closed;
        })
    }
}

#[cfg(test)]
mod tests;
