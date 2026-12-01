#![no_main]

use kitty_gfx::font::TrueTypeFont;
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
});
