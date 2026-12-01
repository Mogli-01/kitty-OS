//! Buffer ownership and presentation state for D-077 windows.

use super::{ClientSession, MAX_BUFFERS_PER_CLIENT};
use crate::window_protocol::{BufferSlot, DamageRects, MAX_DAMAGE_RECTS, Rejection};
use crate::{Damage, Error, PIXEL_BYTES, Point, Rect};

const PAGE_SIZE: u64 = 4096;
pub(super) const MAX_BUFFER_PIXELS: u64 = 16 * 1024 * 1024 / PIXEL_BYTES as u64;

struct Slot<T> {
    mapping: Option<T>,
    damage: Damage,
    committed: bool,
}

impl<T> Slot<T> {
    fn clear_commit(&mut self) {
        self.committed = false;
        self.damage.clear();
    }
}

/// A window's two read-only mappings. The owner supplies a mapping type
/// whose destructor unmaps the memory and closes its handle.
pub struct WindowBuffers<T> {
    size: u64,
    slots: [Slot<T>; 2],
    displayed: Option<BufferSlot>,
    pending: Option<BufferSlot>,
}

/// A submitted buffer and the window-local regions to redraw.
pub struct BufferFrame<'a, T> {
    pub mapping: &'a T,
    pub damage: &'a [Rect],
}

impl<T> WindowBuffers<T> {
    /// Uses the actual size reported in WINDOW, excluding decorations.
    pub fn new(width: u32, height: u32) -> Result<Self, Error> {
        let pixels = u64::from(width) * u64::from(height);
        if pixels == 0 || pixels > MAX_BUFFER_PIXELS {
            return Err(Error::InvalidDimensions);
        }
        let bytes = pixels * PIXEL_BYTES as u64;
        let damage = Damage::new(width, height)?;
        Ok(Self {
            size: bytes.next_multiple_of(PAGE_SIZE),
            slots: [damage, Damage::new(width, height)?].map(|damage| Slot {
                mapping: None,
                damage,
                committed: false,
            }),
            displayed: None,
            pending: None,
        })
    }

    /// Records a submission. Repeated commits accumulate damage. If both
    /// slots are submitted before the first frame, present them in order.
    pub fn commit(&mut self, slot: BufferSlot, regions: DamageRects<'_>) -> Result<(), Rejection> {
        let index = slot as usize;
        if self.slots[index].mapping.is_none() {
            return Err(Rejection::InvalidBuffer);
        }
        let rectangles = regions.iter();
        if rectangles.len() > MAX_DAMAGE_RECTS {
            return Err(Rejection::InvalidArgument);
        }

        let submitted = &mut self.slots[index];
        submitted.committed = true;
        if rectangles.len() == 0 || self.displayed.is_none() {
            submitted.damage.invalidate_all();
        } else {
            let (width, height) = submitted.damage.dimensions();
            for rect in rectangles {
                if rect.x < width && rect.y < height {
                    submitted.damage.record(Rect {
                        origin: Point {
                            x: rect.x as i32,
                            y: rect.y as i32,
                        },
                        width: rect.width,
                        height: rect.height,
                    });
                }
            }
        }

        if self.displayed != Some(slot) && self.pending.is_none() {
            self.pending = Some(slot);
        }
        if let (Some(displayed), Some(pending)) = (self.displayed, self.pending)
            && self.slots[displayed as usize].committed
        {
            // A newer buffer supersedes an unpresented update to the old one.
            // Repaint fully so both sets of updates are covered.
            self.slots[pending as usize].damage.invalidate_all();
        }
        Ok(())
    }

    /// Returns the next submission without changing which buffer is displayed.
    pub fn frame(&self) -> Option<BufferFrame<'_, T>> {
        let slot = &self.slots[self.pending.or(self.displayed)? as usize];
        if !slot.committed {
            return None;
        }
        Some(BufferFrame {
            mapping: slot.mapping.as_ref()?,
            damage: slot.damage.regions(),
        })
    }

    /// Supplies the current buffer for redraws unrelated to a new submission.
    pub fn displayed(&self) -> Option<&T> {
        self.slots[self.displayed? as usize].mapping.as_ref()
    }

    /// Call only after presenting the frame. Returns the previous slot, if
    /// any, for RELEASE. Repainting the same slot never releases it.
    pub fn finish_frame(&mut self) -> Option<BufferSlot> {
        if let Some(pending) = self.pending.take() {
            self.slots[pending as usize].clear_commit();
            let released = self.displayed.replace(pending);
            if let Some(released) = released {
                self.slots[released as usize].clear_commit();
            } else {
                let other = match pending {
                    BufferSlot::First => BufferSlot::Second,
                    BufferSlot::Second => BufferSlot::First,
                };
                if self.slots[other as usize].committed {
                    self.pending = Some(other);
                }
            }
            released
        } else {
            let displayed = self.displayed?;
            self.slots[displayed as usize].clear_commit();
            None
        }
    }
}

impl<T> ClientSession<WindowBuffers<T>> {
    /// Attaches a mapping after the transport has checked the handle type
    /// and exact READ|MAP rights and queried the size from the kernel.
    ///
    /// The closure owns the incoming handle and maps it read-only when
    /// called. On rejection it is dropped without running. Replacement
    /// drops the old mapping before attempting the new one; a mapping
    /// failure therefore leaves the slot empty.
    pub fn attach_buffer(
        &mut self,
        window: u32,
        slot: BufferSlot,
        memory_size: u64,
        map_read_only: impl FnOnce() -> Option<T>,
    ) -> Result<(), Rejection> {
        let count = self
            .windows
            .iter()
            .filter_map(|slot| slot.window.as_ref())
            .flat_map(|window| &window.slots)
            .filter(|slot| slot.mapping.is_some())
            .count();
        let window = self.window_mut(window).ok_or(Rejection::UnknownWindow)?;
        let entry = &mut window.slots[slot as usize];
        if window.displayed == Some(slot) || entry.committed {
            return Err(Rejection::InvalidArgument);
        }
        if memory_size != window.size {
            return Err(Rejection::InvalidBuffer);
        }
        if entry.mapping.is_none() && count >= MAX_BUFFERS_PER_CLIENT {
            return Err(Rejection::LimitReached);
        }
        drop(entry.mapping.take());
        entry.mapping = Some(map_read_only().ok_or(Rejection::InvalidBuffer)?);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
