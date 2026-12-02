//! Coordinate-based components from the OpenType glyf table.

use super::RasterError;

const WORDS: u16 = 0x0001;
const XY_VALUES: u16 = 0x0002;
const SCALE: u16 = 0x0008;
const MORE: u16 = 0x0020;
const SEPARATE_SCALES: u16 = 0x0040;
const MATRIX: u16 = 0x0080;
const INSTRUCTIONS: u16 = 0x0100;
const SCALED_OFFSET: u16 = 0x0800;
const UNSCALED_OFFSET: u16 = 0x1000;

pub(super) const COORDINATE_SCALE: i64 = 1 << 14;

/// An affine map in F2Dot14 units. Columns follow the glyf encoding.
#[derive(Clone, Copy)]
pub(super) struct Transform {
    columns: [[i64; 2]; 2],
    offset: [i64; 2],
}

impl Transform {
    pub(super) const IDENTITY: Self = Self {
        columns: [[COORDINATE_SCALE, 0], [0, COORDINATE_SCALE]],
        offset: [0; 2],
    };

    // The caller limits the depth of compositions. Each component's
    // coefficients have magnitude at most 2, supplied as signed F2Dot14.
    pub(super) fn compose(self, child: Self) -> Self {
        let offset = self.direction(child.offset);
        Self {
            columns: child.columns.map(|column| self.direction(column)),
            offset: [self.offset[0] + offset[0], self.offset[1] + offset[1]],
        }
    }

    pub(super) fn map(self, [x, y]: [i16; 2]) -> [i64; 2] {
        core::array::from_fn(|axis| {
            self.columns[0][axis] * i64::from(x)
                + self.columns[1][axis] * i64::from(y)
                + self.offset[axis]
        })
    }

    fn direction(self, [x, y]: [i64; 2]) -> [i64; 2] {
        core::array::from_fn(|axis| {
            let value = i128::from(self.columns[0][axis]) * i128::from(x)
                + i128::from(self.columns[1][axis]) * i128::from(y);
            value.div_euclid(i128::from(COORDINATE_SCALE)) as i64
        })
    }
}

pub(super) struct Component {
    pub(super) glyph: u16,
    pub(super) transform: Transform,
}

pub(super) struct Components<'a> {
    remaining: &'a [u8],
    more: bool,
    instructions: bool,
}

impl<'a> Components<'a> {
    pub(super) fn new(data: &'a [u8]) -> Self {
        Self {
            remaining: data,
            more: true,
            instructions: false,
        }
    }

    pub(super) fn next(&mut self) -> Result<Option<Component>, RasterError> {
        if !self.more {
            return Ok(None);
        }
        let flags = u16::from_be_bytes(self.take()?);
        let glyph = u16::from_be_bytes(self.take()?);
        if flags & XY_VALUES == 0 {
            return Err(RasterError::PointAttachedComponent);
        }
        let offset = if flags & WORDS != 0 {
            [self.word()?, self.word()?]
        } else {
            self.take::<2>()?.map(|byte| i64::from(byte as i8))
        };
        let mut transform = Transform::IDENTITY;
        transform.columns = match flags & (SCALE | SEPARATE_SCALES | MATRIX) {
            0 => transform.columns,
            SCALE => {
                let scale = self.word()?;
                [[scale, 0], [0, scale]]
            }
            SEPARATE_SCALES => [[self.word()?, 0], [0, self.word()?]],
            MATRIX => [[self.word()?, self.word()?], [self.word()?, self.word()?]],
            _ => return Err(RasterError::InvalidOutline),
        };
        let offset = offset.map(|coordinate| coordinate * COORDINATE_SCALE);
        // Fonts with neither flag (or conflicting flags) use an unscaled
        // offset, as recommended by OpenType. Grid fitting is omitted.
        transform.offset = if flags & (SCALED_OFFSET | UNSCALED_OFFSET) == SCALED_OFFSET {
            transform.direction(offset)
        } else {
            offset
        };
        self.more = flags & MORE != 0;
        self.instructions |= flags & INSTRUCTIONS != 0;
        if !self.more && self.instructions {
            let length = usize::from(u16::from_be_bytes(self.take()?));
            self.remaining
                .get(..length)
                .ok_or(RasterError::InvalidOutline)?;
        }
        Ok(Some(Component { glyph, transform }))
    }

    fn word(&mut self) -> Result<i64, RasterError> {
        Ok(i64::from(i16::from_be_bytes(self.take()?)))
    }

    fn take<const N: usize>(&mut self) -> Result<[u8; N], RasterError> {
        let (bytes, rest) = self
            .remaining
            .split_first_chunk()
            .ok_or(RasterError::InvalidOutline)?;
        self.remaining = rest;
        Ok(*bytes)
    }
}
