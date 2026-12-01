//! Replies and unsolicited events from the compositor to one client.

use super::encode::{EncodeError, encode};
use super::{BufferSlot, DecodeError, Message, VERSION, check_handles, decode};

const WELCOME: u16 = 0x81;
const WINDOW: u16 = 0x82;
const RELEASE: u16 = 0x84;
const FRAME_DONE: u16 = 0x85;
const FOCUS: u16 = 0x86;
const KEY: u16 = 0x87;
const POINTER: u16 = 0x88;
const POINTER_LEAVE: u16 = 0x89;
const CLOSE_REQUEST: u16 = 0x8a;
const ERROR: u16 = 0xff;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u16)]
pub enum KeyState {
    Released = 0,
    Pressed = 1,
    Repeated = 2,
}

impl KeyState {
    fn decode(value: u16) -> Result<Self, DecodeError> {
        match value {
            0 => Ok(Self::Released),
            1 => Ok(Self::Pressed),
            2 => Ok(Self::Repeated),
            _ => Err(DecodeError::Field),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum Rejection {
    InvalidArgument = 1,
    UnknownWindow = 2,
    LimitReached = 3,
    InvalidBuffer = 4,
}

impl Rejection {
    fn decode(value: u32) -> Result<Self, DecodeError> {
        match value {
            1 => Ok(Self::InvalidArgument),
            2 => Ok(Self::UnknownWindow),
            3 => Ok(Self::LimitReached),
            4 => Ok(Self::InvalidBuffer),
            _ => Err(DecodeError::Field),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    Welcome {
        max_windows: u32,
        max_buffers: u32,
    },
    Window {
        window: u32,
        width: u32,
        height: u32,
    },
    Release {
        window: u32,
        slot: BufferSlot,
    },
    FrameDone {
        window: u32,
        time_ns: u64,
    },
    Focus {
        window: u32,
        focused: bool,
    },
    Key {
        window: u32,
        code: u16,
        state: KeyState,
        modifiers: u32,
        character: Option<char>,
        time_ns: u64,
    },
    Pointer {
        window: u32,
        x: i32,
        y: i32,
        buttons: u32,
        time_ns: u64,
    },
    PointerLeave {
        window: u32,
    },
    CloseRequest {
        window: u32,
    },
    Error {
        code: Rejection,
    },
}

impl Event {
    fn accepts_serial(self, serial: u32) -> bool {
        serial == 0
            || matches!(
                self,
                Self::Welcome { .. } | Self::Window { .. } | Self::Error { .. }
            )
    }
}

/// Decodes a compositor message. No reply or event carries handles.
pub fn decode_event(bytes: &[u8], handles: usize) -> Result<Message<Event>, DecodeError> {
    let message = decode(bytes, |op, reader| {
        check_handles(handles, 0)?;
        Ok(match op {
            WELCOME => {
                if reader.u32()? != VERSION {
                    return Err(DecodeError::Version);
                }
                Event::Welcome {
                    max_windows: reader.u32()?,
                    max_buffers: reader.u32()?,
                }
            }
            WINDOW => Event::Window {
                window: reader.u32()?,
                width: reader.u32()?,
                height: reader.u32()?,
            },
            RELEASE => Event::Release {
                window: reader.u32()?,
                slot: reader.u32()?.try_into()?,
            },
            FRAME_DONE => {
                let window = reader.u32()?;
                if reader.u32()? != 0 {
                    return Err(DecodeError::Reserved);
                }
                Event::FrameDone {
                    window,
                    time_ns: u64::from_le_bytes(reader.field()?),
                }
            }
            FOCUS => {
                let window = reader.u32()?;
                let focused = match reader.u32()? {
                    0 => false,
                    1 => true,
                    _ => return Err(DecodeError::Field),
                };
                Event::Focus { window, focused }
            }
            KEY => {
                let window = reader.u32()?;
                let code = reader.u16()?;
                let state = KeyState::decode(reader.u16()?)?;
                let modifiers = reader.u32()?;
                let character = match reader.u32()? {
                    0 => None,
                    scalar => Some(char::from_u32(scalar).ok_or(DecodeError::Field)?),
                };
                Event::Key {
                    window,
                    code,
                    state,
                    modifiers,
                    character,
                    time_ns: u64::from_le_bytes(reader.field()?),
                }
            }
            POINTER => Event::Pointer {
                window: reader.u32()?,
                x: i32::from_le_bytes(reader.field()?),
                y: i32::from_le_bytes(reader.field()?),
                buttons: reader.u32()?,
                time_ns: u64::from_le_bytes(reader.field()?),
            },
            POINTER_LEAVE => Event::PointerLeave {
                window: reader.u32()?,
            },
            CLOSE_REQUEST => Event::CloseRequest {
                window: reader.u32()?,
            },
            ERROR => Event::Error {
                code: Rejection::decode(reader.u32()?)?,
            },
            _ => return Err(DecodeError::Operation),
        })
    })?;
    if !message.body.accepts_serial(message.serial) {
        return Err(DecodeError::Serial);
    }
    Ok(message)
}

/// Encodes a compositor reply or event. Send exactly the returned bytes.
pub fn encode_event(message: Message<Event>, out: &mut [u8]) -> Result<usize, EncodeError> {
    if !message.body.accepts_serial(message.serial) {
        return Err(EncodeError::Serial);
    }
    encode(message.serial, out, |writer| {
        let op = match message.body {
            Event::Welcome {
                max_windows,
                max_buffers,
            } => {
                writer.u32(VERSION)?;
                writer.u32(max_windows)?;
                writer.u32(max_buffers)?;
                WELCOME
            }
            Event::Window {
                window,
                width,
                height,
            } => {
                writer.u32(window)?;
                writer.u32(width)?;
                writer.u32(height)?;
                WINDOW
            }
            Event::Release { window, slot } => {
                writer.u32(window)?;
                writer.u32(slot as u32)?;
                RELEASE
            }
            Event::FrameDone { window, time_ns } => {
                writer.u32(window)?;
                writer.u32(0)?;
                writer.u64(time_ns)?;
                FRAME_DONE
            }
            Event::Focus { window, focused } => {
                writer.u32(window)?;
                writer.u32(u32::from(focused))?;
                FOCUS
            }
            Event::Key {
                window,
                code,
                state,
                modifiers,
                character,
                time_ns,
            } => {
                if character == Some('\0') {
                    return Err(EncodeError::Field);
                }
                writer.u32(window)?;
                writer.u16(code)?;
                writer.u16(state as u16)?;
                writer.u32(modifiers)?;
                writer.u32(character.map_or(0, u32::from))?;
                writer.u64(time_ns)?;
                KEY
            }
            Event::Pointer {
                window,
                x,
                y,
                buttons,
                time_ns,
            } => {
                writer.u32(window)?;
                writer.i32(x)?;
                writer.i32(y)?;
                writer.u32(buttons)?;
                writer.u64(time_ns)?;
                POINTER
            }
            Event::PointerLeave { window } => {
                writer.u32(window)?;
                POINTER_LEAVE
            }
            Event::CloseRequest { window } => {
                writer.u32(window)?;
                CLOSE_REQUEST
            }
            Event::Error { code } => {
                writer.u32(code as u32)?;
                ERROR
            }
        };
        Ok(op)
    })
}
