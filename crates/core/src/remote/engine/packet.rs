//! File bytes stay binary. Only the small envelope is JSON.
use super::*;

pub(super) struct TransferPacket {
    pub meta: Value,
    pub data: Vec<u8>,
}

impl TransferPacket {
    pub fn json(meta: Value) -> Self {
        Self { meta, data: vec![] }
    }

    pub fn encode(self, kind: u32) -> Result<Message> {
        if !matches!(kind, wire::FILE_WRITE | wire::FILE_DATA) {
            if !self.data.is_empty() {
                return Err(Error::Protocol);
            }
            return Message::json(kind, &self.meta);
        }
        let head = serde_json::to_vec(&self.meta)?;
        if head.len() > wire::FILE_METADATA || self.data.len() > files::CHUNK {
            return Err(Error::Invalid("remote_invalid_file_chunk"));
        }
        let mut body = Vec::with_capacity(2 + head.len() + self.data.len());
        body.extend_from_slice(&(head.len() as u16).to_be_bytes());
        body.extend_from_slice(&head);
        body.extend_from_slice(&self.data);
        Ok(Message { kind, body })
    }

    fn decode(message: Message) -> Result<Self> {
        if !matches!(message.kind, wire::FILE_WRITE | wire::FILE_DATA) {
            return Ok(Self::json(message.value()?));
        }
        let mut body = message.body;
        let header = body.first_chunk::<2>().ok_or(Error::Protocol)?;
        let length = usize::from(u16::from_be_bytes(*header));
        let start = length + 2;
        if length > wire::FILE_METADATA || start > body.len() || body.len() - start > files::CHUNK {
            return Err(Error::Invalid("remote_invalid_file_chunk"));
        }
        let meta = serde_json::from_slice(&body[2..start])?;
        body.drain(..start);
        Ok(Self { meta, data: body })
    }

    pub fn request(message: Message) -> Result<Self> {
        let binary = message.kind == wire::FILE_WRITE;
        let packet = Self::decode(message)?;
        if binary != (packet.meta["action"] == "file.write") {
            return Err(Error::Protocol);
        }
        Ok(packet)
    }

    pub fn response(message: Message) -> Result<Self> {
        Self::decode(message)
    }
}
