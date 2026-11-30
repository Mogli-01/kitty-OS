//! Inbound version 1 messages for the window protocol in docs/INTERFACES.md.
//!
//! Decoding checks wire format and the number of received handles. The
//! compositor still owns connection state and must check handle types and
//! rights, window ownership, and buffer dimensions before applying a request.

use core::str;

pub const MAX_MESSAGE_BYTES: usize = 512;
pub const MAX_DAMAGE_RECTS: usize = 16;

const HEADER_BYTES: usize = 8;
const RECT_BYTES: usize = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DecodeError {
    Length,
    Operation,
    HandleCount,
    Version,
    Slot,
    Reserved,
    DamageCount,
    Text,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Message<T> {
    pub serial: u32,
    pub body: T,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Control<'a> {
    NewClient { label: &'a str },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BufferSlot {
    First,
    Second,
}

impl TryFrom<u32> for BufferSlot {
    type Error = DecodeError;

    fn try_from(value: u32) -> Result<Self, Self::Error> {
        match value {
            0 => Ok(Self::First),
            1 => Ok(Self::Second),
            _ => Err(DecodeError::Slot),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DamageRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Borrowed rectangles from a COMMIT. An empty list means the whole window.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct DamageRects<'a>(&'a [[u8; RECT_BYTES]]);

impl DamageRects<'_> {
    pub fn iter(&self) -> impl ExactSizeIterator<Item = DamageRect> + '_ {
        self.0.iter().map(|bytes| {
            let (fields, _) = bytes.as_chunks::<4>();
            DamageRect {
                x: u32::from_le_bytes(fields[0]),
                y: u32::from_le_bytes(fields[1]),
                width: u32::from_le_bytes(fields[2]),
                height: u32::from_le_bytes(fields[3]),
            }
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Request<'a> {
    Hello,
    CreateWindow {
        width: u32,
        height: u32,
        title: &'a str,
    },
    AttachBuffer {
        window: u32,
        slot: BufferSlot,
    },
    Commit {
        window: u32,
        slot: BufferSlot,
        damage: DamageRects<'a>,
    },
    SetTitle {
        window: u32,
        title: &'a str,
    },
    DestroyWindow {
        window: u32,
    },
}

pub fn decode_control(bytes: &[u8], handles: usize) -> Result<Message<Control<'_>>, DecodeError> {
    decode(bytes, |op, reader| {
        if op != 0x40 {
            return Err(DecodeError::Operation);
        }
        check_handles(handles, 1)?;
        let label = reader.text(1, 32)?;
        Ok(Control::NewClient { label })
    })
}

pub fn decode_request(bytes: &[u8], handles: usize) -> Result<Message<Request<'_>>, DecodeError> {
    decode(bytes, |op, reader| {
        if !(0x01..=0x06).contains(&op) {
            return Err(DecodeError::Operation);
        }
        check_handles(handles, usize::from(op == 0x03))?;

        Ok(match op {
            0x01 => {
                if reader.u32()? != 1 {
                    return Err(DecodeError::Version);
                }
                Request::Hello
            }
            0x02 => Request::CreateWindow {
                width: reader.u32()?,
                height: reader.u32()?,
                title: reader.text(0, 64)?,
            },
            0x03 => Request::AttachBuffer {
                window: reader.u32()?,
                slot: reader.u32()?.try_into()?,
            },
            0x04 => {
                let window = reader.u32()?;
                let slot = reader.u32()?.try_into()?;
                let count = usize::from(reader.u16()?);
                if count > MAX_DAMAGE_RECTS {
                    return Err(DecodeError::DamageCount);
                }
                if reader.u16()? != 0 {
                    return Err(DecodeError::Reserved);
                }
                let (rects, trailing) = reader.take(count * RECT_BYTES)?.as_chunks::<RECT_BYTES>();
                debug_assert!(trailing.is_empty());
                Request::Commit {
                    window,
                    slot,
                    damage: DamageRects(rects),
                }
            }
            0x05 => Request::SetTitle {
                window: reader.u32()?,
                title: reader.text(0, 64)?,
            },
            0x06 => Request::DestroyWindow {
                window: reader.u32()?,
            },
            _ => return Err(DecodeError::Operation),
        })
    })
}

fn decode<'a, T>(
    bytes: &'a [u8],
    body: impl FnOnce(u16, &mut Reader<'a>) -> Result<T, DecodeError>,
) -> Result<Message<T>, DecodeError> {
    if !(HEADER_BYTES..=MAX_MESSAGE_BYTES).contains(&bytes.len()) {
        return Err(DecodeError::Length);
    }
    let mut reader = Reader(bytes);
    let op = reader.u16()?;
    if usize::from(reader.u16()?) != bytes.len() {
        return Err(DecodeError::Length);
    }
    let serial = reader.u32()?;
    let body = body(op, &mut reader)?;
    if !reader.0.is_empty() {
        return Err(DecodeError::Length);
    }
    Ok(Message { serial, body })
}

fn check_handles(actual: usize, expected: usize) -> Result<(), DecodeError> {
    if actual != expected {
        return Err(DecodeError::HandleCount);
    }
    Ok(())
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, length: usize) -> Result<&'a [u8], DecodeError> {
        let (head, tail) = self.0.split_at_checked(length).ok_or(DecodeError::Length)?;
        self.0 = tail;
        Ok(head)
    }

    fn field<const N: usize>(&mut self) -> Result<[u8; N], DecodeError> {
        let (head, tail) = self.0.split_first_chunk::<N>().ok_or(DecodeError::Length)?;
        self.0 = tail;
        Ok(*head)
    }

    fn u16(&mut self) -> Result<u16, DecodeError> {
        self.field().map(u16::from_le_bytes)
    }

    fn u32(&mut self) -> Result<u32, DecodeError> {
        self.field().map(u32::from_le_bytes)
    }

    fn text(&mut self, min: usize, max: usize) -> Result<&'a str, DecodeError> {
        let length = usize::from(self.u16()?);
        if !(min..=max).contains(&length) {
            return Err(DecodeError::Text);
        }
        let text = str::from_utf8(self.take(length)?).map_err(|_| DecodeError::Text)?;
        if !text.chars().all(is_allowed_char) {
            return Err(DecodeError::Text);
        }
        Ok(text)
    }
}

fn is_allowed_char(character: char) -> bool {
    (' '..='~').contains(&character) || "ÁÀÂÃÉÊÍÓÔÕÚÜÇáàâãéêíóôõúüç".contains(character)
}

#[cfg(test)]
mod tests;
