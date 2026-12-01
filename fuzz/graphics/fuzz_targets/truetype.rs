#![no_main]

use kitty_gfx::font::{TrueTypeFont, TrueTypeRasterizer};
use kitty_gfx::{Canvas, Color, Point};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    let Ok(font) = TrueTypeFont::parse(bytes) else {
        return;
    };
    for character in ['A', 'ç', '€', '😀'] {
        if let Some(index) = font.glyph_index(character) {
            assert!(usize::from(index) < font.glyph_count());
            if let Some(outline) = font.outline(index) {
                assert!(outline.data.len() <= bytes.len());
            }
        }
    }
    let arbitrary = u16::from_be_bytes([bytes[4], bytes[5]]);
    let _ = font.outline(arbitrary);
    let character = if bytes.last().is_some_and(|byte| byte & 1 == 0) {
        'A'
    } else {
        'ç'
    };
    if let Some(index) = font.glyph_index(character) {
        let mut pixels = [0; 32 * 32 * 4];
        let mut canvas = Canvas::new(&mut pixels, 32, 32, 32 * 4).unwrap();
        let mut raster = TrueTypeRasterizer::<128, 256>::new();
        let result = raster.draw(
            &mut canvas,
            font,
            index,
            Point { x: 0, y: 24 },
            24,
            Color::rgb(255, 255, 255),
        );
        if result.is_err() {
            assert!(pixels.iter().all(|&pixel| pixel == 0));
        }
    }
});
