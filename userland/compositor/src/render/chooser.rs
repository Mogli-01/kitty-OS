//! Opaque SAK UI: metadata only, never reads or adopts application pixels.
use super::*;
use crate::trusted_ui::LINE;

impl SceneRenderer<'_> {
    pub(super) fn render_chooser<C: ClientChannel>(
        &mut self,
        frame: &Frame<'_, C>,
    ) -> Result<RenderedFrame<'_>, RenderError> {
        let chooser = frame.chooser();
        let font_height = u32::from(self.font.bitmap().dimensions().1);
        let layout = chooser
            .layout(frame.scene(), font_height)
            .ok_or(RenderError::InvalidGeometry)?;
        // Full trusted names must fit and be drawable before touching pixels.
        for index in layout.start()..layout.end() {
            if let Some(target) = chooser.target(index)
                && frame.scene().window(target).is_some()
            {
                let name = frame
                    .trusted_label(target.client)
                    .ok_or(RenderError::InvalidLabel)?;
                if self.label_width(name)? > self.width {
                    return Err(RenderError::LabelDoesNotFit);
                }
            }
        }
        self.valid = false;
        self.damage.invalidate_all();
        let mut canvas = Canvas::new(&mut self.pixels, self.width, self.height, self.pitch)
            .map_err(RenderError::Graphics)?;
        let full = Rect {
            origin: Point { x: 0, y: 0 },
            width: self.width,
            height: self.height,
        };
        canvas.fill_rect(full, BACKGROUND);
        canvas.fill_rect(
            Rect {
                height: LINE,
                ..full
            },
            WINDOW,
        );
        canvas.draw_ascii(Point { x: 4, y: 4 }, "kittyOS", TEXT);
        canvas.draw_ascii(
            Point {
                x: self.width as i32 - 21,
                y: 4,
            },
            "SAK",
            FOCUS,
        );
        if layout.count == 0 {
            canvas.draw_ascii(
                Point {
                    x: 4,
                    y: LINE as i32 + 4,
                },
                "Sem janelas",
                TEXT,
            );
        }
        for index in layout.start()..layout.end() {
            let Some(target) = chooser.target(index) else {
                continue;
            };
            let rect = layout.row(index);
            canvas.fill_rect(rect, WINDOW);
            if frame.scene().window(target).is_none() {
                canvas.draw_ascii(
                    Point {
                        x: 4,
                        y: rect.origin.y + 4,
                    },
                    "Fechada",
                    TEXT,
                );
                continue;
            }
            let name = frame
                .trusted_label(target.client)
                .ok_or(RenderError::InvalidLabel)?;
            let badge = Rect {
                width: text_width(&self.font, name)? + 2 * PADDING,
                height: font_height + 2 * PADDING,
                ..rect
            };
            canvas.fill_rect(badge, FOCUS);
            draw_text(
                &mut canvas,
                &self.font,
                Point {
                    x: 4,
                    y: rect.origin.y + 4,
                },
                name,
                BACKGROUND,
                u32::MAX,
                TextKind::Trusted,
            )?;
            if layout.titles {
                draw_text(
                    &mut canvas,
                    &self.font,
                    Point {
                        x: 4,
                        y: rect.origin.y + font_height as i32 + 8,
                    },
                    frame.title(target).unwrap_or(""),
                    TEXT,
                    self.width.saturating_sub(8),
                    TextKind::Title,
                )?;
            }
        }
        button(&mut canvas, layout.cancel(), "Voltar", true);
        button(&mut canvas, layout.previous(), "<", layout.has_previous());
        button(&mut canvas, layout.next(), ">", layout.has_next());
        if let Some(at) = frame.scene().pointer_position() {
            self.cursor.move_to(at, &mut self.damage);
            self.cursor.draw_in(&mut canvas, full);
            self.cursor_visible = true;
        } else {
            self.cursor_visible = false;
        }
        self.valid = true;
        // This private candidate cannot activate controls until DISPLAY and
        // the post-presentation clock both succeed in present_with.
        frame.ui_layout.set(Some(layout));
        Ok(RenderedFrame {
            surface: self.surface()?,
            regions: self.damage.regions(),
        })
    }
}
fn button(canvas: &mut Canvas<'_>, rect: Rect, text: &str, enabled: bool) {
    canvas.fill_rect(rect, if enabled { FOCUS } else { WINDOW });
    canvas.draw_ascii(
        Point {
            x: rect.origin.x + 4,
            y: rect.origin.y + 4,
        },
        text,
        if enabled { BACKGROUND } else { TEXT },
    );
}
