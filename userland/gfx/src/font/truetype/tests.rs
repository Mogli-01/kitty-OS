extern crate std;

use self::std::vec::Vec;
use super::*;

fn sfnt(cmap: &[u8], long_offsets: bool) -> Vec<u8> {
    sfnt_with_glyph(cmap, long_offsets, &[0, 1, 0xff, 0xfe, 0, 2, 0, 8, 0, 9])
}

pub(super) fn sfnt_with_glyph(cmap: &[u8], long_offsets: bool, glyf: &[u8]) -> Vec<u8> {
    sfnt_with_glyphs(cmap, long_offsets, &[&[], glyf, &[]])
}

pub(super) fn sfnt_with_glyphs(cmap: &[u8], long_offsets: bool, glyphs: &[&[u8]]) -> Vec<u8> {
    sfnt_with_tables(cmap, long_offsets, glyphs, &[])
}

fn sfnt_with_tables(
    cmap: &[u8],
    long_offsets: bool,
    glyphs: &[&[u8]],
    extra: &[(&[u8; 4], &[u8])],
) -> Vec<u8> {
    let mut head = [0; 54];
    head[12..16].copy_from_slice(&0x5f0f_3cf5_u32.to_be_bytes());
    head[18..20].copy_from_slice(&2048_u16.to_be_bytes());
    head[51] = u8::from(long_offsets);
    let mut maxp = [0; 32];
    maxp[1] = 1;
    maxp[4..6].copy_from_slice(&(glyphs.len() as u16).to_be_bytes());
    let mut loca = Vec::new();
    let mut glyf = Vec::new();
    for bytes in glyphs.iter().copied().chain([&[][..]]) {
        let offset = glyf.len();
        glyf.extend_from_slice(bytes);
        if long_offsets {
            loca.extend_from_slice(&(offset as u32).to_be_bytes());
        } else {
            assert!(offset.is_multiple_of(2));
            loca.extend_from_slice(&((offset / 2) as u16).to_be_bytes());
        }
    }
    let tables: [(&[u8; 4], &[u8]); 5] = [
        (b"head", &head),
        (b"maxp", &maxp),
        (b"loca", &loca),
        (b"glyf", &glyf),
        (b"cmap", cmap),
    ];
    let count = tables.len() + extra.len();
    let mut offset = 12 + 16 * count;
    let mut file = [0, 1, 0, 0, 0, count as u8, 0, 0, 0, 0, 0, 0].to_vec();
    for (tag, table) in tables.into_iter().chain(extra.iter().copied()) {
        file.extend_from_slice(tag);
        file.extend_from_slice(&[0; 4]);
        file.extend_from_slice(&(offset as u32).to_be_bytes());
        file.extend_from_slice(&(table.len() as u32).to_be_bytes());
        offset += table.len();
    }
    for (_, table) in tables.into_iter().chain(extra.iter().copied()) {
        file.extend_from_slice(table);
    }
    file
}

pub(super) fn bmp_table() -> Vec<u8> {
    let words: [u16; 23] = [
        4,
        46,
        0,
        6,
        4,
        1,
        2, // format, length, language, search metadata
        0x41,
        0xe9,
        0xffff, // endCode
        0,      // reservedPad
        0x41,
        0xe7,
        0xffff, // startCode
        1_u16.wrapping_sub(0x41),
        1,
        1, // idDelta
        0,
        4,
        0, // idRangeOffset
        1,
        0,
        2, // glyphIdArray (out-of-range glyph 3 after adding delta)
    ];
    let mut bytes = [0, 0, 0, 1, 0, 3, 0, 1, 0, 0, 0, 12].to_vec();
    bytes.extend(words.into_iter().flat_map(u16::to_be_bytes));
    bytes
}

#[test]
fn looks_up_bmp_codes_with_direct_delta_and_range_offsets() {
    let file = sfnt(&bmp_table(), false);
    let font = TrueTypeFont::parse(&file).unwrap();
    assert_eq!(font.units_per_em(), 2048);
    assert_eq!(font.glyph_count(), 3);
    assert_eq!(font.glyph_index('A'), Some(1));
    assert_eq!(font.glyph_index('ç'), Some(2));
    assert_eq!(font.glyph_index('è'), None);
    assert_eq!(font.glyph_index('é'), None);
    assert_eq!(font.glyph_index('B'), None);
    assert_eq!(font.glyph_index('😀'), None);
    assert_eq!(font.outline(0), None);
    assert_eq!(font.outline(2), None);
    assert_eq!(font.outline(u16::MAX), None);
    assert_eq!(
        font.outline(1),
        Some(TrueTypeOutline {
            contour_count: 1,
            bounds: [-2, 2, 8, 9],
            data: &[]
        })
    );
}

#[test]
fn looks_up_supplementary_characters_and_long_glyph_offsets() {
    let mut cmap = [0, 0, 0, 1, 0, 3, 0, 10, 0, 0, 0, 12].to_vec();
    for word in [
        0x000c_0000_u32,
        40,
        0,
        2,
        0x41,
        0x41,
        1,
        0x1f600,
        0x1f601,
        1,
    ] {
        cmap.extend_from_slice(&word.to_be_bytes());
    }
    let file = sfnt(&cmap, true);
    let font = TrueTypeFont::parse(&file).unwrap();
    assert_eq!(font.glyph_index('A'), Some(1));
    assert_eq!(font.glyph_index('😀'), Some(1));
    assert_eq!(font.glyph_index('😁'), Some(2));
    assert_eq!(font.glyph_index('😂'), None);
    assert_eq!(font.outline(1).unwrap().bounds, [-2, 2, 8, 9]);
}

#[test]
fn rejects_truncated_tables_and_invalid_offsets() {
    let valid = sfnt(&bmp_table(), false);
    for size in 0..valid.len() {
        assert!(TrueTypeFont::parse(&valid[..size]).is_err());
    }
    let mut duplicate = valid.clone();
    duplicate[28..32].copy_from_slice(b"head");
    assert!(matches!(
        TrueTypeFont::parse(&duplicate),
        Err(TrueTypeError::Directory)
    ));

    let mut offsets = valid.clone();
    let loca = u32_at(&offsets, 12 + 2 * 16 + 8).unwrap() as usize;
    offsets[loca + 5] = 6;
    assert!(matches!(
        TrueTypeFont::parse(&offsets),
        Err(TrueTypeError::GlyphOffsets)
    ));

    let mut cmap = bmp_table();
    cmap[12 + 38 + 1] = 0xff;
    assert!(matches!(
        TrueTypeFont::parse(&sfnt(&cmap, false)),
        Err(TrueTypeError::UnicodeMap)
    ));
}

#[test]
fn finds_signed_bearings_and_inherits_the_final_advance_width() {
    let mut hhea = [0; 36];
    hhea[35] = 2;
    let hmtx = [0, 30, 0, 3, 0, 50, 0xff, 0xfe, 0, 5];
    let write = |metrics: &[u8]| {
        sfnt_with_tables(
            &bmp_table(),
            true,
            &[&[], &[], &[]],
            &[(b"hhea", &hhea), (b"hmtx", metrics)],
        )
    };
    let file = write(&hmtx);
    let font = TrueTypeFont::parse(&file).unwrap();
    for (index, advance_width, left_side_bearing) in [(0, 30, 3), (1, 50, -2), (2, 50, 5)] {
        assert_eq!(
            font.horizontal_metrics(index),
            Some(TrueTypeHorizontalMetrics {
                advance_width,
                left_side_bearing
            }),
        );
    }
    assert_eq!(font.horizontal_metrics(3), None);
    assert!(matches!(
        TrueTypeFont::parse(&write(&hmtx[..9])),
        Err(TrueTypeError::Metrics)
    ));
    assert_eq!(
        TrueTypeFont::parse(&sfnt(&bmp_table(), false))
            .unwrap()
            .horizontal_metrics(0),
        None
    );
}
