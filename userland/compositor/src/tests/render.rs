use super::*;
use crate::{
    PresentError,
    render::{MAX_RENDER_BYTES, PixelSource, RenderError, SceneRenderer},
};
use kitty_gfx::{Canvas, Color, Surface, font::Psf2Font};
use kitty_ps2::KeyCode as K;

mod cursor;

const WIDTH: u32 = 96;
const HEIGHT: u32 = 64;
const PITCH: usize = WIDTH as usize * 4;
const LENGTH: usize = PITCH * HEIGHT as usize;
const BACKGROUND: Color = Color::rgb(0x16, 0x1b, 0x27);
const BADGE: Color = Color::rgb(0xf3, 0xb4, 0x77);
const TEXT: Color = Color::rgb(0xf4, 0xed, 0xe7);

impl PixelSource for Mapped {
    fn read_pixels(&self, offset: usize, output: &mut [u8]) -> Result<(), Error> {
        self.0.log.borrow_mut().push((self.0.id, "read"));
        if self.0.id == 99 {
            return Err(Error::IO);
        }
        assert_eq!(offset % 4, 0);
        assert_eq!(output.len() % 4, 0);
        assert!(output.len() <= 512);
        let length = self.0.read_limit.unwrap_or(self.0.size? as usize);
        if offset
            .checked_add(output.len())
            .is_none_or(|end| end > length)
        {
            return Err(Error::FAULT);
        }
        let color = self.0.color.get();
        for pixel in output.as_chunks_mut::<4>().0 {
            *pixel = color;
        }
        Ok(())
    }
}

// Synthetic test font, with an explicit Unicode alias for every supplied
// scalar. Its patterns are fixture data, not a bundled product font.
fn font(portuguese: bool) -> Vec<u8> {
    let mut chars: Vec<_> = (' '..='~').collect();
    if portuguese {
        chars.extend("ÁÀÂÃÉÊÍÓÔÕÚÜÇáàâãéêíóôõúüç".chars());
    }
    let mut data = vec![0; 32];
    for (offset, value) in [
        (0, 0x864ab572u32),
        (8, 32),
        (12, 1),
        (16, chars.len() as u32),
        (20, 7),
        (24, 7),
        (28, 5),
    ] {
        data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }
    for (index, &ch) in chars.iter().enumerate() {
        for row in 0..7 {
            data.push(if ch == ' ' {
                0
            } else if index & (1 << row) != 0 {
                0xf8
            } else {
                0x20
            });
        }
    }
    for ch in chars {
        let mut bytes = [0; 4];
        data.extend_from_slice(ch.encode_utf8(&mut bytes).as_bytes());
        data.push(0xff);
    }
    data
}
fn renderer(font: &[u8]) -> SceneRenderer<'_> {
    SceneRenderer::new(Psf2Font::parse(font).unwrap(), WIDTH, HEIGHT).unwrap()
}
struct ClientFixture {
    target: WindowTarget,
    wire: Rc<RefCell<Wire>>,
    color: Rc<Cell<[u8; 4]>>,
}
struct RequestFixture<'a> {
    label: &'a str,
    title: &'a str,
    width: u32,
    declared_label: Option<u32>,
    memory: Option<(u32, Color)>,
}
fn open(
    s: &mut WindowServer<Channel>,
    renderer: &SceneRenderer<'_>,
    spec: RequestFixture<'_>,
    time: &Cell<u64>,
    log: &Log,
) -> ClientFixture {
    let (c, w) = channel();
    let measured = match spec.declared_label {
        Some(width) => width,
        None => renderer.label_width(spec.label).unwrap(),
    };
    let id = s.admit(spec.label, measured, c).unwrap();
    request(&w, Request::Hello);
    round(s, time);
    round(s, time);
    request(
        &w,
        Request::CreateWindow {
            width: spec.width,
            height: 16,
            title: spec.title,
        },
    );
    round(s, time);
    round(s, time);
    let t = s
        .scene()
        .windows()
        .find(|w| w.metadata.target.client == id)
        .unwrap()
        .metadata
        .target;
    let content = s.scene().window(t).unwrap().metadata.geometry.content();
    let color = Rc::new(Cell::new([0; 4]));
    if let Some((number, value)) = spec.memory {
        color.set(value.to_bgra());
        let len = content.width as usize * content.height as usize * 4;
        let mut m = memory(number, log);
        m.size = Ok(len.next_multiple_of(4096) as u64);
        m.read_limit = Some(len);
        m.color = color.clone();
        attach(&w, t, BufferSlot::First, m);
        commit(&w, t, BufferSlot::First);
        round(s, time);
    }
    ClientFixture {
        target: t,
        wire: w,
        color,
    }
}
fn spec(memory: Option<(u32, Color)>) -> RequestFixture<'static> {
    RequestFixture {
        label: "Editor",
        title: "notes",
        width: 16,
        declared_label: None,
        memory,
    }
}
fn service() -> WindowServer<Channel> {
    WindowServer::new(WIDTH, HEIGHT, 16, 16).unwrap()
}
fn present(
    s: &mut WindowServer<Channel>,
    renderer: &mut SceneRenderer<'_>,
    display: &mut [u8],
    time: &Cell<u64>,
) -> Result<crate::PresentReport, PresentError<RenderError>> {
    s.present_with(
        |frame| {
            let rendered = renderer.render(frame)?;
            let source = rendered.surface();
            let mut target =
                Canvas::new(display, WIDTH, HEIGHT, PITCH).map_err(RenderError::Graphics)?;
            for &region in rendered.regions() {
                target.blit(source, region, region.origin);
            }
            Ok(())
        },
        || {
            time.set(time.get() + 1);
            Ok(time.get())
        },
    )
}
fn pixel(bytes: &[u8], at: Point) -> Color {
    Surface::new(bytes, WIDTH, HEIGHT, PITCH)
        .unwrap()
        .pixel(at)
        .unwrap()
}

#[test]
fn measures_unicode_scalars_and_refuses_missing_or_invalid_trusted_names() {
    let file = font(true);
    let r = renderer(&file);
    assert_eq!(r.label_width("á"), Ok(13));
    assert_eq!(r.label_width("AB"), Ok(19));
    assert_eq!(r.label_width("Editor"), Ok(43));
    assert_eq!(r.label_width(""), Err(RenderError::InvalidLabel));
    assert_eq!(r.label_width("bad\nname"), Err(RenderError::InvalidLabel));
    let ascii = font(false);
    let r = renderer(&ascii);
    assert_eq!(r.label_width("á"), Err(RenderError::MissingGlyph));
}

#[test]
fn dimensions_and_allocation_size_are_bounded_before_allocating() {
    let file = font(true);
    let psf = Psf2Font::parse(&file).unwrap();
    for (w, h) in [
        (0, 1),
        (1, 0),
        (u32::MAX, 1),
        (4096, 4097),
        (i32::MAX as u32, i32::MAX as u32),
    ] {
        assert!(matches!(
            SceneRenderer::new(psf, w, h),
            Err(RenderError::Dimensions)
        ));
    }
    assert_eq!(MAX_RENDER_BYTES, 64 * 1024 * 1024);
}

#[test]
fn application_pixels_are_copied_only_into_content_and_never_cover_trusted_badges() {
    let file = font(true);
    let mut r = renderer(&file);
    let mut s = service();
    let time = Cell::new(0);
    let log = Log::default();
    let red = Color::rgb(200, 20, 30);
    let c = open(&mut s, &r, spec(Some((1, red))), &time, &log);
    let geometry = s.scene().window(c.target).unwrap().metadata.geometry;
    let mut display = vec![0; LENGTH];
    assert_eq!(
        present(&mut s, &mut r, &mut display, &time)
            .unwrap()
            .adopted,
        1
    );
    assert_eq!(pixel(&display, geometry.content().origin), red);
    for rect in [
        Rect {
            width: 43,
            ..geometry.decoration()
        },
        Rect {
            origin: Point { x: 0, y: 0 },
            width: 43,
            height: 16,
        },
    ] {
        for y in rect.origin.y..rect.origin.y + rect.height as i32 {
            for x in rect.origin.x..rect.origin.x + rect.width as i32 {
                assert!(
                    matches!(pixel(&display, Point { x, y }), c if c == BADGE || c == BACKGROUND)
                );
            }
        }
    }
    assert!(s.scene().window(c.target).unwrap().metadata.presented);
    assert!(log.borrow().contains(&(1, "read")));
    round(&mut s, &time);
    assert!(
        c.wire
            .borrow()
            .tx
            .iter()
            .any(|m| matches!(m.body, Event::FrameDone { .. }))
    );
}

#[test]
fn long_untrusted_title_is_clipped_after_the_complete_trusted_name() {
    let file = font(true);
    let mut r = renderer(&file);
    let mut s = service();
    let time = Cell::new(0);
    let log = Log::default();
    let c = open(
        &mut s,
        &r,
        RequestFixture {
            width: 80,
            title: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
            ..spec(None)
        },
        &time,
        &log,
    );
    let decoration = s
        .scene()
        .window(c.target)
        .unwrap()
        .metadata
        .geometry
        .decoration();
    let mut display = vec![0; LENGTH];
    present(&mut s, &mut r, &mut display, &time).unwrap();
    for y in decoration.origin.y..decoration.origin.y + decoration.height as i32 {
        for x in decoration.origin.x..decoration.origin.x + 43 {
            assert_ne!(pixel(&display, Point { x, y }), TEXT);
        }
    }
    let mut title_pixels = 0;
    for y in decoration.origin.y..decoration.origin.y + decoration.height as i32 {
        for x in decoration.origin.x + 43..decoration.origin.x + decoration.width as i32 {
            title_pixels += usize::from(pixel(&display, Point { x, y }) == TEXT);
        }
    }
    assert!(title_pixels > 0);
}

#[test]
fn wrong_admission_width_or_missing_glyph_fails_before_backbuffer_changes() {
    for label in ["Editor", "á"] {
        let file = font(false);
        let mut r = renderer(&file);
        let mut s = service();
        let time = Cell::new(0);
        let log = Log::default();
        let c = open(
            &mut s,
            &r,
            RequestFixture {
                label,
                declared_label: Some(1),
                ..spec(None)
            },
            &time,
            &log,
        );
        let mut display = vec![0; LENGTH];
        let expected = if label == "Editor" {
            RenderError::LabelDoesNotFit
        } else {
            RenderError::MissingGlyph
        };
        assert_eq!(
            present(&mut s, &mut r, &mut display, &time),
            Err(PresentError::Backend(expected))
        );
        assert!(display.iter().all(|&b| b == 0));
        assert!(matches!(r.surface(), Err(RenderError::NotRendered)));
        assert!(!s.scene().window(c.target).unwrap().metadata.presented);
    }
}

#[test]
fn transparent_content_composes_in_scene_order_across_clients() {
    let file = font(true);
    let mut r = renderer(&file);
    let mut s = service();
    let time = Cell::new(0);
    let log = Log::default();
    let a = open(
        &mut s,
        &r,
        spec(Some((1, Color::rgba(200, 0, 0, 128)))),
        &time,
        &log,
    );
    let b = open(
        &mut s,
        &r,
        spec(Some((2, Color::rgb(0, 0, 100)))),
        &time,
        &log,
    );
    let ar = s
        .scene()
        .window(a.target)
        .unwrap()
        .metadata
        .geometry
        .content();
    let br = s
        .scene()
        .window(b.target)
        .unwrap()
        .metadata
        .geometry
        .content();
    let overlap = ar.intersection(br).unwrap().origin;
    let mut display = vec![0; LENGTH];
    present(&mut s, &mut r, &mut display, &time).unwrap();
    assert_eq!(pixel(&display, overlap), Color::rgb(100, 0, 50));
    assert_eq!(
        pixel(
            &display,
            Point {
                x: br.origin.x + br.width as i32 - 1,
                y: br.origin.y
            }
        ),
        Color::rgb(0, 0, 100)
    );
    assert_eq!(s.scene().focused(), Some(a.target));
}

#[test]
fn dirty_rendering_preserves_pixels_outside_the_announced_region() {
    let file = font(true);
    let mut r = renderer(&file);
    let mut s = service();
    let time = Cell::new(0);
    let log = Log::default();
    let red = Color::rgb(200, 20, 30);
    let green = Color::rgb(0, 200, 0);
    let c = open(&mut s, &r, spec(Some((1, red))), &time, &log);
    let rect = s
        .scene()
        .window(c.target)
        .unwrap()
        .metadata
        .geometry
        .content();
    let mut display = vec![0; LENGTH];
    present(&mut s, &mut r, &mut display, &time).unwrap();
    c.color.set(green.to_bgra());
    request(
        &c.wire,
        Request::Commit {
            window: c.target.window,
            slot: BufferSlot::First,
            damage: DamageRects::from_slice(&[kitty_gfx::window_protocol::DamageRect {
                x: 1,
                y: 1,
                width: 1,
                height: 1,
            }]),
        },
    );
    round(&mut s, &time);
    present(&mut s, &mut r, &mut display, &time).unwrap();
    assert_eq!(pixel(&display, rect.origin), red);
    assert_eq!(
        pixel(
            &display,
            Point {
                x: rect.origin.x + 1,
                y: rect.origin.y + 1
            }
        ),
        green
    );
    assert_eq!(r.surface().unwrap().pixel(rect.origin), Some(red));
}

#[test]
fn failed_pixel_read_never_copies_a_partial_frame_or_acknowledges_the_buffer() {
    let file = font(true);
    let mut r = renderer(&file);
    let mut s = service();
    let time = Cell::new(0);
    let log = Log::default();
    let c = open(
        &mut s,
        &r,
        spec(Some((99, Color::rgb(200, 0, 0)))),
        &time,
        &log,
    );
    let mut display = vec![0x7f; LENGTH];
    assert_eq!(
        present(&mut s, &mut r, &mut display, &time),
        Err(PresentError::Backend(RenderError::Read {
            target: c.target,
            error: Error::IO
        }))
    );
    assert!(display.iter().all(|&b| b == 0x7f));
    assert!(s.pending_frame(c.target).is_some());
    assert!(s.scene().input_awaiting_presentation());
    round(&mut s, &time);
    assert!(
        !c.wire
            .borrow()
            .tx
            .iter()
            .any(|m| matches!(m.body, Event::FrameDone { .. } | Event::Release { .. }))
    );
    s.disconnect(c.target.client, || {
        time.set(time.get() + 1);
        Ok(time.get())
    })
    .unwrap();
    present(&mut s, &mut r, &mut display, &time).unwrap();
    assert_eq!(s.client_count(), 0);
}

#[test]
fn no_buffer_draws_only_decoration_and_no_op_commit_can_still_complete() {
    let file = font(true);
    let mut r = renderer(&file);
    let mut s = service();
    let time = Cell::new(0);
    let log = Log::default();
    let c = open(&mut s, &r, spec(None), &time, &log);
    let content = s
        .scene()
        .window(c.target)
        .unwrap()
        .metadata
        .geometry
        .content();
    let mut display = vec![0; LENGTH];
    assert_eq!(
        present(&mut s, &mut r, &mut display, &time)
            .unwrap()
            .adopted,
        0
    );
    assert_eq!(pixel(&display, content.origin), BACKGROUND);
    let len = content.width as usize * content.height as usize * 4;
    let mut m = memory(1, &log);
    m.size = Ok(len.next_multiple_of(4096) as u64);
    attach(&c.wire, c.target, BufferSlot::First, m);
    commit(&c.wire, c.target, BufferSlot::First);
    round(&mut s, &time);
    present(&mut s, &mut r, &mut display, &time).unwrap();
    request(
        &c.wire,
        Request::Commit {
            window: c.target.window,
            slot: BufferSlot::First,
            damage: DamageRects::from_slice(&[kitty_gfx::window_protocol::DamageRect {
                x: u32::MAX,
                y: 0,
                width: 1,
                height: 1,
            }]),
        },
    );
    round(&mut s, &time);
    assert!(s.scene().damage().regions().is_empty());
    assert_eq!(
        present(&mut s, &mut r, &mut display, &time)
            .unwrap()
            .adopted,
        1
    );
}

#[test]
fn trusted_ui_is_never_certified_by_the_base_scene_renderer() {
    let file = font(true);
    let mut r = renderer(&file);
    let mut s = service();
    let time = Cell::new(0);
    let log = Log::default();
    let c = open(&mut s, &r, spec(None), &time, &log);
    let mut display = vec![0; LENGTH];
    present(&mut s, &mut r, &mut display, &time).unwrap();
    let previous = display.clone();
    for key in [K::LeftControl, K::LeftAlt, K::Delete] {
        time.set(time.get() + 1);
        s.key(key as u16, KeyState::Pressed, time.get(), || Ok(time.get()))
            .unwrap();
    }
    assert_eq!(
        present(&mut s, &mut r, &mut display, &time),
        Err(PresentError::Backend(RenderError::TrustedUiRequired))
    );
    assert_eq!(display, previous);
    assert!(s.scene().trusted_ui_active());
    assert!(s.scene().input_awaiting_presentation());
    assert!(s.scene().window(c.target).is_some());
}

#[test]
fn untrusted_title_missing_glyph_uses_replacement_without_blocking_the_frame() {
    let file = font(false);
    let mut r = renderer(&file);
    let mut s = service();
    let time = Cell::new(0);
    let log = Log::default();
    let c = open(
        &mut s,
        &r,
        RequestFixture {
            width: 80,
            title: "áá",
            ..spec(None)
        },
        &time,
        &log,
    );
    let mut display = vec![0; LENGTH];
    present(&mut s, &mut r, &mut display, &time).unwrap();
    assert!(s.scene().window(c.target).unwrap().metadata.presented);
    assert!(!s.scene().input_awaiting_presentation());
}

#[test]
fn font_without_a_title_replacement_is_rejected_before_rendering() {
    let mut file = font(false);
    let trailer = &mut file[32 + 95 * 7..];
    *trailer.iter_mut().find(|byte| **byte == b'?').unwrap() = b'!';
    let psf = Psf2Font::parse(&file).unwrap();
    assert!(matches!(
        SceneRenderer::new(psf, WIDTH, HEIGHT),
        Err(RenderError::MissingGlyph)
    ));
}

#[test]
fn fresh_renderer_rebuilds_its_whole_private_image_even_for_a_partial_dirty_frame() {
    let file = font(true);
    let mut r = renderer(&file);
    let mut s = service();
    let time = Cell::new(0);
    let log = Log::default();
    let red = Color::rgb(200, 20, 30);
    let green = Color::rgb(0, 200, 0);
    let c = open(&mut s, &r, spec(Some((1, red))), &time, &log);
    let content = s
        .scene()
        .window(c.target)
        .unwrap()
        .metadata
        .geometry
        .content();
    let mut display = vec![0; LENGTH];
    present(&mut s, &mut r, &mut display, &time).unwrap();
    c.color.set(green.to_bgra());
    request(
        &c.wire,
        Request::Commit {
            window: c.target.window,
            slot: BufferSlot::First,
            damage: DamageRects::from_slice(&[kitty_gfx::window_protocol::DamageRect {
                x: 1,
                y: 1,
                width: 1,
                height: 1,
            }]),
        },
    );
    round(&mut s, &time);
    let mut replacement = renderer(&file);
    assert!(matches!(
        replacement.surface(),
        Err(RenderError::NotRendered)
    ));
    present(&mut s, &mut replacement, &mut display, &time).unwrap();
    assert_eq!(pixel(&display, content.origin), green); // Replacement requests a full display copy.
    assert_eq!(
        replacement.surface().unwrap().pixel(content.origin),
        Some(green)
    );
    assert_eq!(
        replacement.surface().unwrap().pixel(Point { x: 0, y: 0 }),
        Some(BADGE)
    );
}

#[test]
fn read_fault_invalidates_a_previous_cache_and_can_be_attributed_to_one_client() {
    let file = font(true);
    let mut r = renderer(&file);
    let mut s = service();
    let time = Cell::new(0);
    let log = Log::default();
    let a = open(
        &mut s,
        &r,
        spec(Some((1, Color::rgb(200, 0, 0)))),
        &time,
        &log,
    );
    let mut display = vec![0; LENGTH];
    present(&mut s, &mut r, &mut display, &time).unwrap();
    let previous = display.clone();
    let b = open(
        &mut s,
        &r,
        spec(Some((99, Color::rgb(0, 0, 200)))),
        &time,
        &log,
    );
    assert_eq!(
        present(&mut s, &mut r, &mut display, &time),
        Err(PresentError::Backend(RenderError::Read {
            target: b.target,
            error: Error::IO
        }))
    );
    assert!(matches!(r.surface(), Err(RenderError::NotRendered)));
    assert_eq!(display, previous);
    s.disconnect(b.target.client, || {
        time.set(time.get() + 1);
        Ok(time.get())
    })
    .unwrap();
    present(&mut s, &mut r, &mut display, &time).unwrap();
    assert_eq!(s.scene().focused(), Some(a.target));
    assert!(r.surface().is_ok());
}

#[test]
fn glyph_indices_and_renderer_cache_cover_the_protocol_charset() {
    let file = font(true);
    let r = renderer(&file);
    let psf = Psf2Font::parse(&file).unwrap();
    for (index, ch) in (' '..='~')
        .chain(kitty_gfx::window_protocol::TEXT_ACCENTS.chars())
        .enumerate()
    {
        assert_eq!(psf.glyph_index_for_char(ch), Some(index));
        let mut bytes = [0; 4];
        assert_eq!(r.label_width(ch.encode_utf8(&mut bytes)), Ok(13));
    }
}

#[test]
fn accented_trusted_name_draws_the_unicode_glyph_without_byte_indexed_cropping() {
    let file = font(true);
    let mut r = renderer(&file);
    let mut s = service();
    let time = Cell::new(0);
    let log = Log::default();
    let c = open(
        &mut s,
        &r,
        RequestFixture {
            label: "Aá",
            ..spec(None)
        },
        &time,
        &log,
    );
    let decoration = s
        .scene()
        .window(c.target)
        .unwrap()
        .metadata
        .geometry
        .decoration();
    let mut display = vec![0; LENGTH];
    present(&mut s, &mut r, &mut display, &time).unwrap();
    let mut expected = vec![0; 5 * 7 * 4];
    let mut glyph_canvas = Canvas::new(&mut expected, 5, 7, 5 * 4).unwrap();
    glyph_canvas.fill_rect(
        Rect {
            origin: Point { x: 0, y: 0 },
            width: 5,
            height: 7,
        },
        BADGE,
    );
    glyph_canvas.draw_glyph(
        Point { x: 0, y: 0 },
        Psf2Font::parse(&file).unwrap().glyph_for_char('á').unwrap(),
        BACKGROUND,
    );
    let expected = glyph_canvas.as_surface();
    for y in 0..7 {
        for x in 0..5 {
            assert_eq!(
                pixel(
                    &display,
                    Point {
                        x: decoration.origin.x + 10 + x,
                        y: decoration.origin.y + 4 + y
                    }
                ),
                expected.pixel(Point { x, y }).unwrap()
            );
        }
    }
}
