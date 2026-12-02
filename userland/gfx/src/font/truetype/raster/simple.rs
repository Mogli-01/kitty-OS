//! Coordinate decoding for simple, unhinted TrueType glyphs.

use super::RasterError;
use crate::font::truetype::u16_at;

const ON_CURVE: u8 = 0x01;
const REPEAT: u8 = 0x08;
const SHORT: [u8; 2] = [0x02, 0x04];
const SAME_OR_POSITIVE: [u8; 2] = [0x10, 0x20];

#[derive(Clone, Copy, Default)]
pub(super) struct GlyphPoint {
    pub(super) xy: [i16; 2],
    flags: u8,
}

impl GlyphPoint {
    pub(super) const ZERO: Self = Self {
        xy: [0; 2],
        flags: 0,
    };

    pub(super) fn on_curve(self) -> bool {
        self.flags & ON_CURVE != 0
    }
}

pub(super) fn decode<'a, 'b>(
    data: &'a [u8],
    contour_count: usize,
    scratch: &'b mut [GlyphPoint],
) -> Result<(&'a [[u8; 2]], &'b [GlyphPoint]), RasterError> {
    let (ends, rest) = data
        .split_at_checked(2 * contour_count)
        .ok_or(RasterError::InvalidOutline)?;
    let ends = ends.as_chunks::<2>().0;
    let mut count = 0;
    for &end in ends {
        let next = usize::from(u16::from_be_bytes(end)) + 1;
        if next <= count {
            return Err(RasterError::InvalidOutline);
        }
        count = next;
    }
    let instructions = usize::from(u16_at(rest, 0).ok_or(RasterError::InvalidOutline)?);
    let mut bytes = rest
        .get(2 + instructions..)
        .ok_or(RasterError::InvalidOutline)?;
    let points = scratch
        .get_mut(..count)
        .ok_or(RasterError::ScratchTooSmall)?;
    let mut remaining = &mut points[..];
    while !remaining.is_empty() {
        let flags = take_byte(&mut bytes)?;
        let repeat = if flags & REPEAT == 0 {
            0
        } else {
            take_byte(&mut bytes)?
        };
        let (run, rest) = remaining
            .split_at_mut_checked(usize::from(repeat) + 1)
            .ok_or(RasterError::InvalidOutline)?;
        run.fill(GlyphPoint { xy: [0; 2], flags });
        remaining = rest;
    }
    for axis in 0..2 {
        let mut coordinate = 0i32;
        for point in &mut *points {
            let positive = point.flags & SAME_OR_POSITIVE[axis] != 0;
            let delta = if point.flags & SHORT[axis] != 0 {
                let magnitude = i16::from(take_byte(&mut bytes)?);
                if positive { magnitude } else { -magnitude }
            } else if positive {
                0
            } else {
                let (word, rest) = bytes
                    .split_first_chunk()
                    .ok_or(RasterError::InvalidOutline)?;
                bytes = rest;
                i16::from_be_bytes(*word)
            };
            coordinate += i32::from(delta);
            point.xy[axis] = i16::try_from(coordinate).map_err(|_| RasterError::InvalidOutline)?;
        }
    }
    Ok((ends, points))
}

fn take_byte(bytes: &mut &[u8]) -> Result<u8, RasterError> {
    let (&byte, rest) = bytes.split_first().ok_or(RasterError::InvalidOutline)?;
    *bytes = rest;
    Ok(byte)
}
