//! Compositor-owned placement and buffer sizing for D-077 windows.

use super::ClientSession;
use super::buffers::{MAX_BUFFER_PIXELS, WindowBuffers};
use crate::window_protocol::{Event, Message, Rejection};
use crate::{Error, Point, Rect};

/// The display and the space reserved for the trusted top bar and decorations.
pub struct Workspace {
    width: u32,
    height: u32,
    bar_height: u32,
    decoration_height: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct WindowGeometry {
    decoration: Rect,
    content: Rect,
}

impl Workspace {
    pub fn new(
        width: u32,
        height: u32,
        bar_height: u32,
        decoration_height: u32,
    ) -> Result<Self, Error> {
        if width == 0
            || width > i32::MAX as u32
            || height > i32::MAX as u32
            || bar_height == 0
            || decoration_height == 0
            || height.saturating_sub(bar_height) <= decoration_height
        {
            return Err(Error::InvalidDimensions);
        }
        Ok(Self {
            width,
            height,
            bar_height,
            decoration_height,
        })
    }

    /// Fits the requested content beneath the trusted top bar. The compositor
    /// supplies the preferred origin and the measured width of the trusted
    /// label, including its padding. The client supplies only the dimensions.
    pub fn place_window(
        &self,
        requested: (u32, u32),
        preferred: Point,
        trusted_label_width: u32,
    ) -> Result<WindowGeometry, Rejection> {
        let (width, height) = requested;
        let width_limit = self.width.min(MAX_BUFFER_PIXELS as u32);
        if width == 0 || height == 0 || trusted_label_width > width_limit {
            return Err(Rejection::InvalidArgument);
        }

        let width = width.max(trusted_label_width).min(width_limit);
        let height_limit = self.height - self.bar_height - self.decoration_height;
        let height = height
            .min(height_limit)
            .min((MAX_BUFFER_PIXELS / u64::from(width)) as u32);
        let frame_height = height + self.decoration_height;
        let x = preferred.x.clamp(0, (self.width - width) as i32);
        let y = preferred
            .y
            .clamp(self.bar_height as i32, (self.height - frame_height) as i32);
        Ok(WindowGeometry {
            decoration: Rect {
                origin: Point { x, y },
                width,
                height: self.decoration_height,
            },
            content: Rect {
                origin: Point {
                    x,
                    y: y + self.decoration_height as i32,
                },
                width,
                height,
            },
        })
    }
}

impl WindowGeometry {
    pub const fn decoration(self) -> Rect {
        self.decoration
    }

    pub const fn content(self) -> Rect {
        self.content
    }

    /// Bounds used for stacking and hit-testing, including the decoration.
    pub const fn frame(self) -> Rect {
        Rect {
            height: self.decoration.height + self.content.height,
            ..self.decoration
        }
    }
}

impl<T> ClientSession<WindowBuffers<T>> {
    /// Registers a fitted window and reports its actual buffer dimensions.
    /// Call after accepting CREATE_WINDOW on the client session.
    pub fn create_window(
        &mut self,
        serial: u32,
        geometry: WindowGeometry,
    ) -> Result<Message<Event>, Rejection> {
        let Rect { width, height, .. } = geometry.content();
        let buffers = WindowBuffers::new(width, height).map_err(|_| Rejection::InvalidArgument)?;
        let window = self
            .insert_window(buffers)
            .map_err(|_| Rejection::LimitReached)?;
        Ok(Message {
            serial,
            body: Event::Window {
                window,
                width,
                height,
            },
        })
    }
}

#[cfg(test)]
mod tests;
