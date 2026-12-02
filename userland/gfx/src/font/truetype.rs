//! Borrowed TrueType outline table views for standalone sfnt fonts.

mod cmap;
mod raster;

pub use raster::{RasterError, TrueTypeRasterizer};

use cmap::UnicodeMap;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TrueTypeError {
    UnsupportedFormat,
    Directory,
    Metrics,
    GlyphOffsets,
    UnicodeMap,
}

/// A standalone TrueType font with a Unicode character map.
#[derive(Clone, Copy)]
pub struct TrueTypeFont<'a> {
    units_per_em: u16,
    offsets: &'a [u8],
    offset_width: usize,
    outlines: &'a [u8],
    unicode: UnicodeMap<'a>,
    horizontal: Option<HorizontalTable<'a>>,
}

/// Unscaled values from the font's hmtx table.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TrueTypeHorizontalMetrics {
    pub advance_width: u16,
    pub left_side_bearing: i16,
}

#[derive(Clone, Copy)]
struct HorizontalTable<'a> {
    bytes: &'a [u8],
    long_count: usize,
}

/// The bounding box and outline record of a nonempty glyph. A negative
/// contour count identifies a composite glyph. The outline retains the
/// font's original coordinates and encoding.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TrueTypeOutline<'a> {
    pub contour_count: i16,
    pub bounds: [i16; 4],
    pub data: &'a [u8],
}

impl<'a> TrueTypeFont<'a> {
    pub fn parse(file: &'a [u8]) -> Result<Self, TrueTypeError> {
        if u32_at(file, 0) != Some(0x0001_0000) {
            return Err(TrueTypeError::UnsupportedFormat);
        }
        let count = usize::from(u16_at(file, 4).ok_or(TrueTypeError::Directory)?);
        let directory = file
            .get(12..12 + 16 * count)
            .ok_or(TrueTypeError::Directory)?;

        let mut tables = [None; 7];
        for entry in directory.as_chunks::<16>().0 {
            let index = match &entry[..4] {
                b"head" => 0,
                b"maxp" => 1,
                b"loca" => 2,
                b"glyf" => 3,
                b"cmap" => 4,
                b"hhea" => 5,
                b"hmtx" => 6,
                _ => continue,
            };
            let start = u32_at(entry, 8).ok_or(TrueTypeError::Directory)? as usize;
            let length = u32_at(entry, 12).ok_or(TrueTypeError::Directory)? as usize;
            let table = file
                .get(start..)
                .and_then(|tail| tail.get(..length))
                .filter(|_| start >= 12 + directory.len())
                .ok_or(TrueTypeError::Directory)?;
            if tables[index].replace(table).is_some() {
                return Err(TrueTypeError::Directory);
            }
        }
        let [
            Some(head),
            Some(maxp),
            Some(offsets),
            Some(outlines),
            Some(cmap),
            hhea,
            hmtx,
        ] = tables
        else {
            return Err(TrueTypeError::Directory);
        };
        let units_per_em = u16_at(head, 18)
            .filter(|units| (16..=16_384).contains(units))
            .ok_or(TrueTypeError::Metrics)?;
        if head.len() < 54
            || u32_at(head, 12) != Some(0x5f0f_3cf5)
            || u32_at(maxp, 0) != Some(0x0001_0000)
            || maxp.len() < 32
        {
            return Err(TrueTypeError::Metrics);
        }
        let count = usize::from(
            u16_at(maxp, 4)
                .filter(|&count| count != 0)
                .ok_or(TrueTypeError::Metrics)?,
        );
        let offset_width = match u16_at(head, 50) {
            Some(0) => 2,
            Some(1) => 4,
            _ => return Err(TrueTypeError::GlyphOffsets),
        };
        let offsets = offsets
            .get(..(count + 1) * offset_width)
            .ok_or(TrueTypeError::GlyphOffsets)?;
        let mut previous = 0;
        for entry in offsets.chunks_exact(offset_width) {
            let offset = glyph_offset(entry).ok_or(TrueTypeError::GlyphOffsets)?;
            if offset < previous || offset > outlines.len() {
                return Err(TrueTypeError::GlyphOffsets);
            }
            previous = offset;
        }
        let unicode = UnicodeMap::parse(cmap).ok_or(TrueTypeError::UnicodeMap)?;
        let horizontal = match (hhea, hmtx) {
            (Some(header), Some(metrics)) => {
                let long_count = usize::from(u16_at(header, 34).ok_or(TrueTypeError::Metrics)?);
                if long_count == 0
                    || long_count > count
                    || metrics.len() < 4 * long_count + 2 * (count - long_count)
                {
                    return Err(TrueTypeError::Metrics);
                }
                Some(HorizontalTable {
                    bytes: metrics,
                    long_count,
                })
            }
            (None, None) => None,
            _ => return Err(TrueTypeError::Metrics),
        };
        Ok(Self {
            units_per_em,
            offsets,
            offset_width,
            outlines,
            unicode,
            horizontal,
        })
    }

    pub const fn units_per_em(self) -> u16 {
        self.units_per_em
    }

    pub fn glyph_count(self) -> usize {
        self.offsets.len() / self.offset_width - 1
    }

    /// Returns horizontal layout values in font design units, if present.
    pub fn horizontal_metrics(self, index: u16) -> Option<TrueTypeHorizontalMetrics> {
        let table = self.horizontal?;
        let index = usize::from(index);
        if index >= self.glyph_count() {
            return None;
        }
        let advance = 4 * index.min(table.long_count - 1);
        let bearing = if index < table.long_count {
            4 * index + 2
        } else {
            4 * table.long_count + 2 * (index - table.long_count)
        };
        Some(TrueTypeHorizontalMetrics {
            advance_width: u16_at(table.bytes, advance)?,
            left_side_bearing: u16_at(table.bytes, bearing)? as i16,
        })
    }

    /// Glyph zero is the font's missing-glyph fallback.
    pub fn glyph_index(self, character: char) -> Option<u16> {
        let index = self.unicode.glyph(character)?;
        (index != 0 && usize::from(index) < self.glyph_count()).then_some(index)
    }

    /// Returns the header and outline bytes for a nonempty glyph.
    pub fn outline(self, index: u16) -> Option<TrueTypeOutline<'a>> {
        let data = self.glyph_bytes(index)?;
        let (_, outline) = data.split_at_checked(10)?;
        let contour_count = u16_at(data, 0)? as i16;
        let bounds = [
            u16_at(data, 2)? as i16,
            u16_at(data, 4)? as i16,
            u16_at(data, 6)? as i16,
            u16_at(data, 8)? as i16,
        ];
        Some(TrueTypeOutline {
            contour_count,
            bounds,
            data: outline,
        })
    }

    fn glyph_bytes(self, index: u16) -> Option<&'a [u8]> {
        let width = self.offset_width;
        let offset = usize::from(index) * width;
        let start = glyph_offset(self.offsets.get(offset..offset + width)?)?;
        let end = glyph_offset(self.offsets.get(offset + width..offset + 2 * width)?)?;
        self.outlines.get(start..end)
    }
}

fn glyph_offset(entry: &[u8]) -> Option<usize> {
    if entry.len() == 2 {
        Some(usize::from(u16_at(entry, 0)?) * 2)
    } else {
        Some(u32_at(entry, 0)? as usize)
    }
}

fn u16_at(bytes: &[u8], offset: usize) -> Option<u16> {
    Some(u16::from_be_bytes(*bytes.get(offset..)?.first_chunk()?))
}

fn u32_at(bytes: &[u8], offset: usize) -> Option<u32> {
    Some(u32::from_be_bytes(*bytes.get(offset..)?.first_chunk()?))
}

#[cfg(test)]
mod tests;
