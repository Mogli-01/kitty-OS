use super::{
    ATTACH_BUFFER, COMMIT, CREATE_WINDOW, Control, DESTROY_WINDOW, HEADER_BYTES, HELLO,
    MAX_DAMAGE_RECTS, MAX_LABEL_BYTES, MAX_MESSAGE_BYTES, MAX_TITLE_BYTES, Message, NEW_CLIENT,
    Request, SET_TITLE, VERSION, is_allowed_char,
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EncodeError {
    BufferTooSmall,
    DamageCount,
    Text,
    Field,
    Serial,
}

/// Encodes one control frame. Send exactly the returned number of bytes and
/// attach the channel identified by the control operation.
pub fn encode_control(message: Message<Control<'_>>, out: &mut [u8]) -> Result<usize, EncodeError> {
    encode(message.serial, out, |writer| match message.body {
        Control::NewClient { label } => {
            writer.text(label, 1, MAX_LABEL_BYTES)?;
            Ok(NEW_CLIENT)
        }
    })
}

/// Encodes one request. The transport must attach the matching handles.
/// If encoding fails, discard the output buffer contents.
pub fn encode_request(message: Message<Request<'_>>, out: &mut [u8]) -> Result<usize, EncodeError> {
    encode(message.serial, out, |writer| {
        let op = match message.body {
            Request::Hello => {
                writer.u32(VERSION)?;
                HELLO
            }
            Request::CreateWindow {
                width,
                height,
                title,
            } => {
                writer.u32(width)?;
                writer.u32(height)?;
                writer.text(title, 0, MAX_TITLE_BYTES)?;
                CREATE_WINDOW
            }
            Request::AttachBuffer { window, slot } => {
                writer.u32(window)?;
                writer.u32(slot as u32)?;
                ATTACH_BUFFER
            }
            Request::Commit {
                window,
                slot,
                damage,
            } => {
                let count = damage.len();
                if count > MAX_DAMAGE_RECTS {
                    return Err(EncodeError::DamageCount);
                }
                writer.u32(window)?;
                writer.u32(slot as u32)?;
                writer.u16(count as u16)?;
                writer.u16(0)?;
                for rectangle in damage.iter() {
                    writer.u32(rectangle.x)?;
                    writer.u32(rectangle.y)?;
                    writer.u32(rectangle.width)?;
                    writer.u32(rectangle.height)?;
                }
                COMMIT
            }
            Request::SetTitle { window, title } => {
                writer.u32(window)?;
                writer.text(title, 0, MAX_TITLE_BYTES)?;
                SET_TITLE
            }
            Request::DestroyWindow { window } => {
                writer.u32(window)?;
                DESTROY_WINDOW
            }
        };
        Ok(op)
    })
}

pub(super) fn encode(
    serial: u32,
    out: &mut [u8],
    body: impl FnOnce(&mut Writer<'_>) -> Result<u16, EncodeError>,
) -> Result<usize, EncodeError> {
    if out.len() < HEADER_BYTES {
        return Err(EncodeError::BufferTooSmall);
    }
    let limit = out.len().min(MAX_MESSAGE_BYTES);
    let mut writer = Writer {
        out: &mut out[..limit],
        used: HEADER_BYTES,
    };
    let op = body(&mut writer)?;
    let length = writer.used;
    out[..2].copy_from_slice(&op.to_le_bytes());
    out[2..4].copy_from_slice(&(length as u16).to_le_bytes());
    out[4..8].copy_from_slice(&serial.to_le_bytes());
    Ok(length)
}

pub(super) struct Writer<'a> {
    out: &'a mut [u8],
    used: usize,
}

impl Writer<'_> {
    fn bytes(&mut self, value: &[u8]) -> Result<(), EncodeError> {
        let end = self.used + value.len();
        self.out
            .get_mut(self.used..end)
            .ok_or(EncodeError::BufferTooSmall)?
            .copy_from_slice(value);
        self.used = end;
        Ok(())
    }

    pub(super) fn u16(&mut self, value: u16) -> Result<(), EncodeError> {
        self.bytes(&value.to_le_bytes())
    }

    pub(super) fn u32(&mut self, value: u32) -> Result<(), EncodeError> {
        self.bytes(&value.to_le_bytes())
    }

    pub(super) fn i32(&mut self, value: i32) -> Result<(), EncodeError> {
        self.bytes(&value.to_le_bytes())
    }

    pub(super) fn u64(&mut self, value: u64) -> Result<(), EncodeError> {
        self.bytes(&value.to_le_bytes())
    }

    fn text(&mut self, value: &str, min: usize, max: usize) -> Result<(), EncodeError> {
        if !(min..=max).contains(&value.len()) || !value.chars().all(is_allowed_char) {
            return Err(EncodeError::Text);
        }
        self.u16(value.len() as u16)?;
        self.bytes(value.as_bytes())
    }
}
