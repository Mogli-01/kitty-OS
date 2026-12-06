//! Version 1 messages for the window protocol in docs/INTERFACES.md.
//!
//! Decoding checks wire format and the number of received handles. The
//! compositor still owns connection state and must check handle types and
//! rights, window ownership, and buffer dimensions before applying a request.

use core::str;

mod encode;
mod event;

pub use encode::{EncodeError, encode_control, encode_request};
pub use event::{Event, KeyState, Rejection, decode_event, encode_event};

pub const MAX_MESSAGE_BYTES: usize = 512;
pub const MAX_DAMAGE_RECTS: usize = 16;
/// Non-ASCII scalars accepted in D-077 labels/titles, in addition to ASCII space..~.
pub const TEXT_ACCENTS: &str = "ÁÀÂÃÉÊÍÓÔÕÚÜÇáàâãéêíóôõúüç";

const HEADER_BYTES: usize = 8;
const RECT_BYTES: usize = 16;
const VERSION: u32 = 1;
const MAX_LABEL_BYTES: usize = 32;
const MAX_TITLE_BYTES: usize = 64;

const NEW_CLIENT: u16 = 0x40;
const HELLO: u16 = 0x01;
const CREATE_WINDOW: u16 = 0x02;
const ATTACH_BUFFER: u16 = 0x03;
const COMMIT: u16 = 0x04;
const SET_TITLE: u16 = 0x05;
const DESTROY_WINDOW: u16 = 0x06;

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
    Field,
    Serial,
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
#[repr(u32)]
pub enum BufferSlot {
    First = 0,
    Second = 1,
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

/// Borrowed rectangles for a COMMIT. An empty list means the whole window.
#[derive(Clone, Copy, Debug)]
pub struct DamageRects<'a>(Rects<'a>);

#[derive(Clone, Copy, Debug)]
enum Rects<'a> {
    Wire(&'a [[u8; RECT_BYTES]]),
    Native(&'a [DamageRect]),
}

impl<'a> DamageRects<'a> {
    pub const fn from_slice(rectangles: &'a [DamageRect]) -> Self {
        Self(Rects::Native(rectangles))
    }

    fn len(self) -> usize {
        match self.0 {
            Rects::Wire(rects) => rects.len(),
            Rects::Native(rects) => rects.len(),
        }
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = DamageRect> + '_ {
        (0..self.len()).map(|index| match self.0 {
            Rects::Native(rects) => rects[index],
            Rects::Wire(rects) => {
                let (fields, _) = rects[index].as_chunks::<4>();
                DamageRect {
                    x: u32::from_le_bytes(fields[0]),
                    y: u32::from_le_bytes(fields[1]),
                    width: u32::from_le_bytes(fields[2]),
                    height: u32::from_le_bytes(fields[3]),
                }
            }
        })
    }
}

impl PartialEq for DamageRects<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.iter().eq(other.iter())
    }
}

impl Eq for DamageRects<'_> {}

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
        if op != NEW_CLIENT {
            return Err(DecodeError::Operation);
        }
        check_handles(handles, 1)?;
        let label = reader.text(1, MAX_LABEL_BYTES)?;
        Ok(Control::NewClient { label })
    })
}

pub fn decode_request(bytes: &[u8], handles: usize) -> Result<Message<Request<'_>>, DecodeError> {
    decode(bytes, |op, reader| {
        if !(HELLO..=DESTROY_WINDOW).contains(&op) {
            return Err(DecodeError::Operation);
        }
        check_handles(handles, usize::from(op == ATTACH_BUFFER))?;

        Ok(match op {
            HELLO => {
                if reader.u32()? != VERSION {
                    return Err(DecodeError::Version);
                }
                Request::Hello
            }
            CREATE_WINDOW => Request::CreateWindow {
                width: reader.u32()?,
                height: reader.u32()?,
                title: reader.text(0, MAX_TITLE_BYTES)?,
            },
            ATTACH_BUFFER => Request::AttachBuffer {
                window: reader.u32()?,
                slot: reader.u32()?.try_into()?,
            },
            COMMIT => {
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
                    damage: DamageRects(Rects::Wire(rects)),
                }
            }
            SET_TITLE => Request::SetTitle {
                window: reader.u32()?,
                title: reader.text(0, MAX_TITLE_BYTES)?,
            },
            DESTROY_WINDOW => Request::DestroyWindow {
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
    (' '..='~').contains(&character) || TEXT_ACCENTS.contains(character)
}

#[cfg(test)]
mod tests;
