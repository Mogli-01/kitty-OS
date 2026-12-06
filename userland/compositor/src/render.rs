//! Dirty-region composition into a private backbuffer. No native DISPLAY I/O.
use super::*;
use kitty_gfx::{
    Canvas, Color, Cursor, Damage, Surface,
    font::{BitmapFont, Glyph, Psf2Font},
    window_protocol::TEXT_ACCENTS,
};

const PADDING: u32 = 4;
const COPY_BYTES: usize = 512;
pub const MAX_RENDER_BYTES: usize = 64 * 1024 * 1024;
const BACKGROUND: Color = Color::rgb(0x16, 0x1b, 0x27);
const WINDOW: Color = Color::rgb(0x25, 0x38, 0x4f);
const TEXT: Color = Color::rgb(0xf4, 0xed, 0xe7);
const FOCUS: Color = Color::rgb(0xf3, 0xb4, 0x77);
const ATTENTION: Color = Color::rgb(0xd8, 0x7f, 0x94);

mod cursor;

/// Copy exactly the requested bytes into compositor-owned storage or return
/// an error. The native backend must implement defined reads under concurrent
/// application writes. Do not construct an immutable Rust slice over memory
/// that another process can modify. Pixels are never interpreted as metadata.
pub trait PixelSource {
    fn read_pixels(&self, offset: usize, output: &mut [u8]) -> Result<(), Error>;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RenderError {
    Dimensions,
    NoMemory,
    NotRendered,
    InvalidLabel,
    MissingGlyph,
    FontCharacterLimit,
    LabelDoesNotFit,
    InvalidGeometry,
    Graphics(kitty_gfx::Error),
    Read { target: WindowTarget, error: Error },
    TrustedUiRequired,
}

/// Complete private image plus the effective display regions. A fresh or
/// invalidated cache needs a full copy even if the scene damage was partial.
/// Both views borrow the renderer, preventing reuse across a subsequent draw.
pub struct RenderedFrame<'a> {
    surface: Surface<'a>,
    regions: &'a [Rect],
}
impl<'a> RenderedFrame<'a> {
    pub fn surface(&self) -> Surface<'a> {
        self.surface
    }
    pub fn regions(&self) -> &[Rect] {
        self.regions
    }
}

/// Private, fallibly allocated once. Rendering does not allocate. The font
/// comes from trusted compositor configuration and must have Unicode aliases.
/// A successful render is NOT presentation; copy the returned surface to
/// DISPLAY before returning Ok from WindowServer::present_with.
pub struct SceneRenderer<'font> {
    font: CachedFont<'font>,
    pixels: Vec<u8>,
    width: u32,
    height: u32,
    pitch: usize,
    valid: bool,
    damage: Damage,
    cursor: Cursor<'static>,
    cursor_visible: bool,
}

impl<'font> SceneRenderer<'font> {
    pub fn new(font: Psf2Font<'font>, width: u32, height: u32) -> Result<Self, RenderError> {
        if width == 0 || height == 0 || width > i32::MAX as u32 || height > i32::MAX as u32 {
            return Err(RenderError::Dimensions);
        }
        let pitch = (width as usize)
            .checked_mul(4)
            .ok_or(RenderError::Dimensions)?;
        let len = pitch
            .checked_mul(height as usize)
            .filter(|&n| n <= MAX_RENDER_BYTES)
            .ok_or(RenderError::Dimensions)?;
        let font = CachedFont::new(font)?;
        let mut pixels = Vec::new();
        pixels
            .try_reserve_exact(len)
            .map_err(|_| RenderError::NoMemory)?;
        pixels.resize(len, 0);
        Ok(Self {
            font,
            pixels,
            width,
            height,
            pitch,
            valid: false,
            damage: Damage::new(width, height).map_err(RenderError::Graphics)?,
            cursor: cursor::new().map_err(RenderError::Graphics)?,
            cursor_visible: false,
        })
    }

    /// Use this same full width when admitting the trusted init label.
    pub fn label_width(&self, label: &str) -> Result<u32, RenderError> {
        let mut scratch = [0; MAX_MESSAGE_BYTES];
        encode_control(
            Message {
                serial: 0,
                body: Control::NewClient { label },
            },
            &mut scratch,
        )
        .map_err(|_| RenderError::InvalidLabel)?;
        text_width(&self.font, label).map(|w| w + 2 * PADDING)
    }

    pub fn surface(&self) -> Result<Surface<'_>, RenderError> {
        if !self.valid {
            return Err(RenderError::NotRendered);
        }
        Surface::new(&self.pixels, self.width, self.height, self.pitch)
            .map_err(RenderError::Graphics)
    }

    /// Includes cursor-only changes, which do not dirty application content.
    /// Also schedule presentation when the server has pending submissions.
    pub fn needs_render(&self, scene: &WindowScene) -> bool {
        !self.valid
            || scene.dimensions() != (self.width, self.height)
            || !scene.damage().regions().is_empty()
            || scene.pointer_position() != self.cursor_visible.then(|| self.cursor.position())
    }

    pub fn render<C: ClientChannel>(
        &mut self,
        frame: &Frame<'_, C>,
    ) -> Result<RenderedFrame<'_>, RenderError>
    where
        Mapping<C>: PixelSource,
    {
        let scene = frame.scene();
        if scene.dimensions() != (self.width, self.height) {
            return Err(RenderError::Dimensions);
        }
        if scene.trusted_ui_active() {
            return Err(RenderError::TrustedUiRequired);
        }
        let font = &self.font;
        let font_height = u32::from(font.bitmap().dimensions().1);
        if scene.top_bar().height < font_height.max(7) + 2 * PADDING {
            return Err(RenderError::InvalidGeometry);
        }
        // Validate every trusted name before touching the backbuffer. Never
        // silently crop it, substitute '?', or rely on the caller's width.
        for window in scene.windows() {
            let t = window.metadata.target;
            let label = frame
                .trusted_label(t.client)
                .ok_or(RenderError::InvalidLabel)?;
            let decoration = window.metadata.geometry.decoration();
            if self.label_width(label)? > decoration.width {
                return Err(RenderError::LabelDoesNotFit);
            }
            if decoration.height < font_height + 2 * PADDING {
                return Err(RenderError::InvalidGeometry);
            }
        }
        if let Some(target) = scene.focused() {
            let label = frame
                .trusted_label(target.client)
                .ok_or(RenderError::InvalidLabel)?;
            if self.label_width(label)? > self.width {
                return Err(RenderError::LabelDoesNotFit);
            }
        }
        // Adoption is independent of dirty/visible pixels. A fully occluded
        // submission can become the current image for later uncover/redraw;
        // a no-op COMMIT still completes without pretending to change pixels.
        for window in scene.windows() {
            let _ = frame.buffer(window.metadata.target);
        }
        self.damage.clear();
        if self.valid {
            for &region in frame.damage().regions() {
                self.damage.record(region);
            }
        } else {
            self.damage.invalidate_all();
        }
        match scene.pointer_position() {
            Some(position) => {
                self.cursor.move_to(position, &mut self.damage);
                if !self.cursor_visible {
                    self.damage.record(self.cursor.bounds());
                }
                self.cursor_visible = true;
            }
            None => {
                if self.cursor_visible {
                    self.damage.record(self.cursor.bounds());
                }
                self.cursor_visible = false;
            }
        }
        self.valid = false;
        for &region in self.damage.regions() {
            let offset = region.origin.y as usize * self.pitch + region.origin.x as usize * 4;
            let bytes = self
                .pixels
                .get_mut(offset..)
                .ok_or(RenderError::InvalidGeometry)?;
            let mut canvas = Canvas::new(bytes, region.width, region.height, self.pitch)
                .map_err(RenderError::Graphics)?;
            canvas.fill_rect(local(region, region), BACKGROUND);
            for window in scene.windows() {
                let t = window.metadata.target;
                let geometry = window.metadata.geometry;
                if let Some(content) = geometry.content().intersection(region)
                    && let Some(source) = frame.buffer(t)
                {
                    compose(&mut canvas, source, t, geometry.content(), content, region)?;
                }
                if geometry.decoration().intersection(region).is_some() {
                    let label = frame
                        .trusted_label(t.client)
                        .ok_or(RenderError::InvalidLabel)?;
                    decoration(
                        &mut canvas,
                        font,
                        window,
                        region,
                        label,
                        frame.title(t).unwrap_or(""),
                        scene.focused() == Some(t),
                    )?;
                }
            }
            let bar = scene.top_bar();
            if bar.intersection(region).is_some() {
                canvas.fill_rect(local(bar, region), WINDOW);
                if let Some(target) = scene.focused() {
                    let label = frame
                        .trusted_label(target.client)
                        .ok_or(RenderError::InvalidLabel)?;
                    let badge = Rect {
                        width: text_width(font, label)? + 2 * PADDING,
                        ..bar
                    };
                    canvas.fill_rect(local(badge, region), FOCUS);
                    draw_text(
                        &mut canvas,
                        font,
                        inset(bar, region),
                        label,
                        BACKGROUND,
                        u32::MAX,
                        TextKind::Trusted,
                    )?;
                } else {
                    canvas.draw_ascii(inset(bar, region), "kittyOS", TEXT);
                }
            }
            if self.cursor_visible {
                self.cursor.draw_in_local(&mut canvas, region);
            }
        }
        self.valid = true;
        Ok(RenderedFrame {
            surface: self.surface()?,
            regions: self.damage.regions(),
        })
    }
}

const CACHE_GLYPHS: usize = 128;
struct CachedFont<'a> {
    source: Psf2Font<'a>,
    indices: [u32; CACHE_GLYPHS],
}
impl<'a> CachedFont<'a> {
    fn new(source: Psf2Font<'a>) -> Result<Self, RenderError> {
        let mut indices = [u32::MAX; CACHE_GLYPHS];
        if 95 + TEXT_ACCENTS.chars().count() > CACHE_GLYPHS {
            return Err(RenderError::FontCharacterLimit);
        }
        for (ch, glyph) in source.unicode_aliases() {
            let Some(index) = cache_index(ch) else {
                continue;
            };
            let entry = indices
                .get_mut(index)
                .ok_or(RenderError::FontCharacterLimit)?;
            if *entry == u32::MAX {
                *entry = u32::try_from(glyph).map_err(|_| RenderError::Dimensions)?;
            }
        }
        let font = Self { source, indices };
        if font.glyph_for_char('?').is_none() {
            return Err(RenderError::MissingGlyph);
        }
        Ok(font)
    }
    fn bitmap(&self) -> BitmapFont<'a> {
        self.source.bitmap()
    }
    fn glyph_for_char(&self, ch: char) -> Option<Glyph<'a>> {
        let index = cache_index(ch)?;
        let glyph = *self.indices.get(index)?;
        if glyph == u32::MAX {
            None
        } else {
            self.source.bitmap().glyph(glyph as usize)
        }
    }
}

fn cache_index(ch: char) -> Option<usize> {
    if (' '..='~').contains(&ch) {
        Some((ch as u32 - u32::from(b' ')) as usize)
    } else {
        TEXT_ACCENTS
            .chars()
            .position(|candidate| candidate == ch)
            .map(|index| 95 + index)
    }
}

fn text_width(font: &CachedFont<'_>, text: &str) -> Result<u32, RenderError> {
    let advance = u32::from(font.bitmap().dimensions().0) + 1;
    let mut width = 0u32;
    for ch in text.chars() {
        if font.glyph_for_char(ch).is_none() {
            return Err(RenderError::MissingGlyph);
        }
        width = width.checked_add(advance).ok_or(RenderError::Dimensions)?;
    }
    Ok(width.saturating_sub(1))
}

fn local(rect: Rect, region: Rect) -> Rect {
    Rect {
        origin: Point {
            x: rect.origin.x - region.origin.x,
            y: rect.origin.y - region.origin.y,
        },
        ..rect
    }
}
fn inset(rect: Rect, region: Rect) -> Point {
    Point {
        x: rect.origin.x - region.origin.x + PADDING as i32,
        y: rect.origin.y - region.origin.y + PADDING as i32,
    }
}
enum TextKind {
    Trusted,
    Title,
}

fn draw_text(
    canvas: &mut Canvas<'_>,
    font: &CachedFont<'_>,
    at: Point,
    text: &str,
    color: Color,
    available: u32,
    kind: TextKind,
) -> Result<(), RenderError> {
    let (width, _) = font.bitmap().dimensions();
    let advance = u32::from(width) + 1;
    let mut used = 0u32;
    for ch in text.chars() {
        if used + u32::from(width) > available {
            break;
        }
        let glyph = font
            .glyph_for_char(ch)
            .or_else(|| match kind {
                TextKind::Trusted => None,
                TextKind::Title => font.glyph_for_char('?'),
            })
            .ok_or(RenderError::MissingGlyph)?;
        canvas.draw_glyph(
            Point {
                x: at.x + used as i32,
                y: at.y,
            },
            glyph,
            color,
        );
        used += advance;
    }
    Ok(())
}

fn decoration(
    canvas: &mut Canvas<'_>,
    font: &CachedFont<'_>,
    window: kitty_gfx::window_scene::WindowInfo,
    region: Rect,
    label: &str,
    title: &str,
    focused: bool,
) -> Result<(), RenderError> {
    let rect = window.metadata.geometry.decoration();
    canvas.fill_rect(local(rect, region), WINDOW);
    let label_width = text_width(font, label)? + 2 * PADDING;
    let badge = Rect {
        width: label_width,
        ..rect
    };
    canvas.fill_rect(
        local(badge, region),
        if window.attention { ATTENTION } else { FOCUS },
    );
    draw_text(
        canvas,
        font,
        inset(badge, region),
        label,
        BACKGROUND,
        u32::MAX,
        TextKind::Trusted,
    )?;
    let available = rect.width.saturating_sub(label_width + 2 * PADDING);
    draw_text(
        canvas,
        font,
        Point {
            x: inset(rect, region).x + label_width as i32,
            y: inset(rect, region).y,
        },
        title,
        TEXT,
        available,
        TextKind::Title,
    )?;
    if focused {
        let top = Rect { height: 1, ..rect };
        let bottom = Rect {
            origin: Point {
                x: rect.origin.x,
                y: rect.origin.y + rect.height as i32 - 1,
            },
            height: 1,
            ..rect
        };
        canvas.fill_rect(local(top, region), FOCUS);
        canvas.fill_rect(local(bottom, region), FOCUS);
    }
    Ok(())
}

fn compose<S: PixelSource>(
    canvas: &mut Canvas<'_>,
    source: &S,
    target: WindowTarget,
    content: Rect,
    clip: Rect,
    region: Rect,
) -> Result<(), RenderError> {
    let mut copied = [0; COPY_BYTES];
    for y in 0..clip.height {
        let source_y = (clip.origin.y - content.origin.y) as usize + y as usize;
        let mut x = 0u32;
        while x < clip.width {
            let count = (clip.width - x).min((COPY_BYTES / 4) as u32);
            let source_x = (clip.origin.x - content.origin.x) as usize + x as usize;
            let offset = (source_y * content.width as usize + source_x) * 4;
            let bytes = &mut copied[..count as usize * 4];
            source
                .read_pixels(offset, bytes)
                .map_err(|error| RenderError::Read { target, error })?;
            let row = Surface::new(bytes, count, 1, bytes.len()).map_err(RenderError::Graphics)?;
            canvas.blend(
                row,
                Rect {
                    origin: Point { x: 0, y: 0 },
                    width: count,
                    height: 1,
                },
                Point {
                    x: clip.origin.x - region.origin.x + x as i32,
                    y: clip.origin.y - region.origin.y + y as i32,
                },
            );
            x += count;
        }
    }
    Ok(())
}
