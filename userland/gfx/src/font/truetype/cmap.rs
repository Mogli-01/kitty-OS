//! Unicode cmap formats 4 (BMP) and 12 (full repertoire).

use super::{u16_at, u32_at};

#[derive(Clone, Copy)]
pub(super) enum UnicodeMap<'a> {
    Bmp { table: &'a [u8], segments: usize },
    Full(&'a [[u8; 12]]),
}

impl<'a> UnicodeMap<'a> {
    pub(super) fn parse(bytes: &'a [u8]) -> Option<Self> {
        if u16_at(bytes, 0)? != 0 {
            return None;
        }
        let count = usize::from(u16_at(bytes, 2)?);
        let records = bytes.get(4..4 + 8 * count)?;
        let (mut bmp, mut full) = (None, None);
        for record in records.as_chunks::<8>().0 {
            let platform = u16_at(record, 0)?;
            let encoding = u16_at(record, 2)?;
            if !matches!((platform, encoding), (0, _) | (3, 1 | 10)) {
                continue;
            }
            let offset = u32_at(record, 4)? as usize;
            let Some(table) = bytes.get(offset..) else {
                continue;
            };
            if offset < 4 + records.len() {
                continue;
            }
            match u16_at(table, 0) {
                Some(4) if bmp.is_none() => bmp = Some(table),
                Some(12) if full.is_none() => full = Some(table),
                _ => {}
            }
        }
        full.and_then(Self::format_twelve)
            .or_else(|| bmp.and_then(Self::format_four))
    }

    fn format_four(bytes: &'a [u8]) -> Option<Self> {
        let length = usize::from(u16_at(bytes, 2)?);
        let table = bytes.get(..length)?;
        let twice = usize::from(u16_at(table, 6)?);
        let segments = twice / 2;
        if segments == 0 || !twice.is_multiple_of(2) || table.len() < 16 + 8 * segments {
            return None;
        }
        let start_codes = 16 + 2 * segments;
        let range_offsets = 16 + 6 * segments;
        let mut previous = None;
        for index in 0..segments {
            let start = u16_at(table, start_codes + 2 * index)?;
            let end = u16_at(table, 14 + 2 * index)?;
            if start > end || previous.is_some_and(|last| start <= last) {
                return None;
            }
            previous = Some(end);
            let word = range_offsets + 2 * index;
            let relative = usize::from(u16_at(table, word)?);
            if relative != 0 {
                let first = word + relative;
                let last = first + 2 * usize::from(end - start);
                if !relative.is_multiple_of(2) || first < 16 + 8 * segments || last + 2 > length {
                    return None;
                }
            }
        }
        Some(Self::Bmp { table, segments })
    }

    fn format_twelve(bytes: &'a [u8]) -> Option<Self> {
        let length = u32_at(bytes, 4)? as usize;
        let table = bytes.get(..length)?;
        let count = u32_at(table, 12)? as usize;
        let size = count.checked_mul(12)?;
        let groups = table
            .get(16..16_usize.checked_add(size)?)?
            .as_chunks::<12>()
            .0;
        let mut previous = None;
        for group in groups {
            let start = u32_at(group, 0)?;
            let end = u32_at(group, 4)?;
            let first = u32_at(group, 8)?;
            if start > end
                || end > 0x10ffff
                || previous.is_some_and(|last| start <= last)
                || first.checked_add(end - start)? > u32::from(u16::MAX)
            {
                return None;
            }
            previous = Some(end);
        }
        Some(Self::Full(groups))
    }

    pub(super) fn glyph(self, character: char) -> Option<u16> {
        match self {
            Self::Bmp { table, segments } => {
                let code = u16::try_from(u32::from(character)).ok()?;
                let ends = table[14..14 + 2 * segments].as_chunks::<2>().0;
                let index = ends.partition_point(|&end| u16::from_be_bytes(end) < code);
                if index == segments {
                    return None;
                }
                let start = u16_at(table, 16 + 2 * (segments + index))?;
                let advance = code.checked_sub(start)?;
                let delta = u16_at(table, 16 + 2 * (2 * segments + index))?;
                let word = 16 + 2 * (3 * segments + index);
                let relative = usize::from(u16_at(table, word)?);
                if relative == 0 {
                    Some(code.wrapping_add(delta))
                } else {
                    let glyph = u16_at(table, word + relative + 2 * usize::from(advance))?;
                    (glyph != 0).then_some(glyph.wrapping_add(delta))
                }
            }
            Self::Full(groups) => {
                let code = u32::from(character);
                let index = groups.partition_point(|group| {
                    u32::from_be_bytes(group.as_chunks::<4>().0[1]) < code
                });
                let group = groups.get(index)?;
                let advance = code.checked_sub(u32_at(group, 0)?)?;
                u16::try_from(u32_at(group, 8)? + advance).ok()
            }
        }
    }
}
