extern crate std;

use self::std::vec::Vec;
use super::*;
use crate::font::truetype::tests::{bmp_table, sfnt_with_glyph};

fn glyph(ends: &[u16], points: &[(i16, i16, bool)]) -> Vec<u8> {
    let mut bytes = (ends.len() as i16).to_be_bytes().to_vec();
    bytes.extend([0; 8]); // The rasterizer determines bounds from the edges.
    bytes.extend(ends.iter().flat_map(|end| end.to_be_bytes()));
    bytes.extend([0; 2]); // No instructions.
    bytes.extend(points.iter().map(|&(_, _, on_curve)| u8::from(on_curve)));
    for axis in 0..2 {
        let mut previous = 0;
        for &(x, y, _) in points {
            let at = [x, y][axis];
            bytes.extend((at - previous).to_be_bytes());
            previous = at;
        }
    }
    bytes
}

const RED: Color = Color::rgb(255, 0, 0);
const BACKGROUND: Color = Color::rgba(0, 0, 0, 0);

#[test]
fn fills_contours_using_winding_and_preserves_a_hole_and_row_padding() {
    let outline = glyph(
        &[3, 7],
        &[
            (0, 0, true),
            (4, 0, true),
            (4, 4, true),
            (0, 4, true),
            (1, 1, true),
            (1, 3, true),
            (3, 3, true),
            (3, 1, true),
        ],
    );
    let file = sfnt_with_glyph(&bmp_table(), true, &outline);
    let font = TrueTypeFont::parse(&file).unwrap();
    let mut buffer = [0; 6 * 28];
    for line in buffer.as_chunks_mut::<28>().0 {
        line[24..].fill(42);
    }
    let mut canvas = Canvas::new(&mut buffer, 6, 6, 28).unwrap();
    let mut renderer = TrueTypeRasterizer::<16, 16>::new();
    renderer
        .draw(&mut canvas, font, 1, Point { x: 1, y: 5 }, 2048, RED)
        .unwrap();

    let result = canvas.as_surface();
    for y in 0..6 {
        for x in 0..6 {
            let inside = (2..4).contains(&x) && (2..4).contains(&y);
            let outer = (1..5).contains(&x) && (1..5).contains(&y);
            assert_eq!(
                result.pixel(Point { x, y }),
                Some(if outer && !inside { RED } else { BACKGROUND })
            );
        }
    }
    assert!(
        buffer
            .as_chunks::<28>()
            .0
            .iter()
            .all(|line| line[24..] == [42; 4])
    );
}

#[test]
fn draws_implied_quadratic_midpoints_and_clips_at_the_canvas() {
    let outline = glyph(
        &[3],
        &[(0, 0, false), (0, 4, false), (4, 4, false), (4, 0, false)],
    );
    let file = sfnt_with_glyph(&bmp_table(), true, &outline);
    let font = TrueTypeFont::parse(&file).unwrap();
    let mut buffer = [0; 8 * 8 * 4];
    let mut canvas = Canvas::new(&mut buffer, 8, 8, 32).unwrap();
    let mut renderer = TrueTypeRasterizer::<4, 128>::new();
    renderer
        .draw(&mut canvas, font, 1, Point { x: -1, y: 8 }, 4096, RED)
        .unwrap();
    let result = canvas.as_surface();
    assert_eq!(result.pixel(Point { x: 2, y: 4 }), Some(RED));
    assert_eq!(result.pixel(Point { x: 6, y: 0 }), Some(BACKGROUND));
    assert_eq!(result.pixel(Point { x: 7, y: 4 }), Some(BACKGROUND));

    renderer
        .draw(
            &mut canvas,
            font,
            1,
            Point {
                x: i32::MIN,
                y: i32::MAX,
            },
            4096,
            RED,
        )
        .unwrap();
    assert_eq!(
        canvas.as_surface().pixel(Point { x: 7, y: 7 }),
        Some(BACKGROUND)
    );
}

#[test]
fn invalid_or_over_budget_outlines_never_change_pixels() {
    let outline = glyph(
        &[3],
        &[(0, 0, false), (0, 4, false), (4, 4, false), (4, 0, false)],
    );
    let file = sfnt_with_glyph(&bmp_table(), true, &outline);
    let font = TrueTypeFont::parse(&file).unwrap();
    let mut buffer = [0; 16 * 4];
    let mut canvas = Canvas::new(&mut buffer, 4, 4, 16).unwrap();
    let mut renderer = TrueTypeRasterizer::<4, 1>::new();
    let baseline = Point { x: 0, y: 4 };
    assert_eq!(
        renderer.draw(&mut canvas, font, 1, baseline, 2048, RED),
        Err(RasterError::ScratchTooSmall)
    );
    assert_eq!(
        renderer.draw(&mut canvas, font, 1, baseline, 0, RED),
        Err(RasterError::InvalidSize)
    );
    assert_eq!(
        renderer.draw(&mut canvas, font, 3, baseline, 2048, RED),
        Err(RasterError::InvalidGlyph)
    );
    assert_eq!(
        renderer.draw(&mut canvas, font, 0, baseline, 2048, RED),
        Ok(())
    );

    let mut malformed = outline;
    malformed[14..16].copy_from_slice(&[0x08, 0xff]);
    let file = sfnt_with_glyph(&bmp_table(), true, &malformed);
    let font = TrueTypeFont::parse(&file).unwrap();
    assert_eq!(
        renderer.draw(&mut canvas, font, 1, baseline, 2048, RED),
        Err(RasterError::InvalidOutline)
    );
    assert_eq!(buffer, [0; 16 * 4]);
}

#[test]
fn decodes_repeated_flags_short_deltas_and_ignored_instructions() {
    let bytes = [0, 2, 0, 1, 255, 0x3f, 2, 1, 2, 3, 4, 5, 6];
    let mut scratch = [GlyphPoint::ZERO; 3];
    let (ends, points) = simple::decode(&bytes, 1, &mut scratch).unwrap();
    assert_eq!(ends, &[[0, 2]]);
    assert!(points.iter().all(|point| point.on_curve()));
    assert!(
        points
            .iter()
            .map(|point| point.xy)
            .eq([[1, 4], [3, 9], [6, 15]])
    );
    for len in 0..bytes.len() {
        assert!(simple::decode(&bytes[..len], 1, &mut scratch).is_err());
    }
}

fn compound(records: &[u8]) -> Vec<u8> {
    let mut glyph = [0xff, 0xff, 0, 0, 0, 0, 0, 0, 0, 0].to_vec();
    glyph.extend_from_slice(records);
    glyph
}

#[test]
fn fills_multiple_components_and_scales_the_component_offset() {
    use crate::font::truetype::tests::sfnt_with_glyphs;
    let base = glyph(
        &[3],
        &[(0, 0, true), (4, 0, true), (4, 4, true), (0, 4, true)],
    );
    let joined = compound(&[
        0x00, 0x22, 0, 1, 0, 0, // Base square with byte offsets.
        0x08, 0x0b, 0, 1, 0, 12, 0, 12, 0x20, 0, // Half scale on glyph and offset.
    ]);
    let file = sfnt_with_glyphs(&bmp_table(), true, &[&[], &base, &joined]);
    let font = TrueTypeFont::parse(&file).unwrap();
    let mut buffer = [0; 10 * 10 * 4];
    let mut canvas = Canvas::new(&mut buffer, 10, 10, 40).unwrap();
    let mut renderer = TrueTypeRasterizer::<8, 16>::new();
    renderer
        .draw(&mut canvas, font, 2, Point { x: 1, y: 9 }, 2048, RED)
        .unwrap();
    let surface = canvas.as_surface();
    for y in 0..10 {
        for x in 0..10 {
            let square = (1..5).contains(&x) && (5..9).contains(&y);
            let scaled = (7..9).contains(&x) && (1..3).contains(&y);
            assert_eq!(
                surface.pixel(Point { x, y }),
                Some(if square || scaled { RED } else { BACKGROUND })
            );
        }
    }
}

#[test]
fn parses_matrix_columns_and_rejects_truncated_instructions() {
    let bytes = [0, 0x82, 0, 1, 2, 0, 0, 0, 0x40, 0, 0xc0, 0, 0, 0];
    let mut components = Components::new(&bytes);
    let component = components.next().unwrap().unwrap();
    assert_eq!(
        component.transform.map([2, 3]),
        [-COORDINATE_SCALE, 2 * COORDINATE_SCALE],
    );
    assert!(components.next().unwrap().is_none());

    let bytes = [1, 2, 0, 1, 0, 0, 0, 2, 0x22];
    assert!(matches!(
        Components::new(&bytes).next(),
        Err(RasterError::InvalidOutline)
    ));
}

#[test]
fn refuses_cyclic_and_point_attached_components_without_drawing() {
    let mut buffer = [0; 4 * 4 * 4];
    let mut canvas = Canvas::new(&mut buffer, 4, 4, 16).unwrap();
    let mut renderer = TrueTypeRasterizer::<4, 4>::new();
    for (record, expected) in [
        ([0, 2, 0, 1, 0, 0], RasterError::ComponentLimit),
        ([0, 0, 0, 1, 0, 0], RasterError::PointAttachedComponent),
        ([0, 2, 0, 9, 0, 0], RasterError::InvalidGlyph),
    ] {
        let file = sfnt_with_glyph(&bmp_table(), true, &compound(&record));
        let font = TrueTypeFont::parse(&file).unwrap();
        assert_eq!(
            renderer.draw(&mut canvas, font, 1, Point { x: 0, y: 4 }, 2048, RED),
            Err(expected)
        );
    }
    assert_eq!(buffer, [0; 4 * 4 * 4]);
}
