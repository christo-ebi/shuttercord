//! PTP generic containers as used on USB (ISO 15740 Annex D / USB Still Image
//! Capture Device Definition). Fuji's PTP/IP reuses the same layout after its
//! init handshake (per libfuji; unconfirmed on the X-T200).

use crate::codec::{DecodeError, Reader, Writer};

pub const HEADER_LEN: usize = 12;
/// Length value meaning "larger than 4 GiB; read until the short packet".
pub const LENGTH_UNKNOWN: u32 = 0xFFFF_FFFF;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum ContainerKind {
    Command = 1,
    Data = 2,
    Response = 3,
    Event = 4,
}

impl ContainerKind {
    pub fn from_u16(v: u16) -> Option<Self> {
        Some(match v {
            1 => Self::Command,
            2 => Self::Data,
            3 => Self::Response,
            4 => Self::Event,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ContainerHeader {
    pub length: u32,
    pub kind: ContainerKind,
    pub code: u16,
    pub transaction_id: u32,
}

impl ContainerHeader {
    pub fn decode(buf: &[u8]) -> Result<Self, DecodeError> {
        let mut r = Reader::new(buf);
        let length = r.u32()?;
        let kind_raw = r.u16()?;
        let kind = ContainerKind::from_u16(kind_raw).ok_or_else(|| DecodeError::Invalid {
            what: "container type",
            detail: format!("{kind_raw}"),
        })?;
        let code = r.u16()?;
        let transaction_id = r.u32()?;
        if length != LENGTH_UNKNOWN && (length as usize) < HEADER_LEN {
            return Err(DecodeError::Invalid {
                what: "container length",
                detail: format!("{length}"),
            });
        }
        Ok(Self {
            length,
            kind,
            code,
            transaction_id,
        })
    }

    pub fn encode(&self) -> [u8; HEADER_LEN] {
        let mut out = [0u8; HEADER_LEN];
        out[0..4].copy_from_slice(&self.length.to_le_bytes());
        out[4..6].copy_from_slice(&(self.kind as u16).to_le_bytes());
        out[6..8].copy_from_slice(&self.code.to_le_bytes());
        out[8..12].copy_from_slice(&self.transaction_id.to_le_bytes());
        out
    }

    /// Payload length, or `None` when the container announced [`LENGTH_UNKNOWN`].
    pub fn payload_len(&self) -> Option<u64> {
        (self.length != LENGTH_UNKNOWN).then(|| self.length as u64 - HEADER_LEN as u64)
    }
}

/// A complete small container (command, response or event): header + up to five u32 params.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Container {
    pub kind: ContainerKind,
    pub code: u16,
    pub transaction_id: u32,
    pub params: Vec<u32>,
}

impl Container {
    pub fn command(code: u16, transaction_id: u32, params: &[u32]) -> Self {
        assert!(params.len() <= 5, "PTP allows at most 5 parameters");
        Self {
            kind: ContainerKind::Command,
            code,
            transaction_id,
            params: params.to_vec(),
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let header = ContainerHeader {
            length: (HEADER_LEN + 4 * self.params.len()) as u32,
            kind: self.kind,
            code: self.code,
            transaction_id: self.transaction_id,
        };
        let mut w = Writer::new();
        w.bytes(&header.encode());
        for &p in &self.params {
            w.u32(p);
        }
        w.finish()
    }

    pub fn decode(buf: &[u8]) -> Result<Self, DecodeError> {
        let header = ContainerHeader::decode(buf)?;
        let len = header.length as usize;
        if header.length == LENGTH_UNKNOWN || buf.len() < len {
            return Err(DecodeError::Truncated {
                offset: 0,
                needed: len,
                have: buf.len(),
            });
        }
        let body = &buf[HEADER_LEN..len];
        if !body.len().is_multiple_of(4) || body.len() > 20 {
            return Err(DecodeError::Invalid {
                what: "parameter block",
                detail: format!("{} bytes", body.len()),
            });
        }
        let params = body
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes(c.try_into().unwrap()))
            .collect();
        Ok(Self {
            kind: header.kind,
            code: header.code,
            transaction_id: header.transaction_id,
            params,
        })
    }
}

/// Header for an outgoing data phase carrying `payload_len` bytes.
pub fn data_header(code: u16, transaction_id: u32, payload_len: usize) -> [u8; HEADER_LEN] {
    let length = (HEADER_LEN + payload_len)
        .try_into()
        .unwrap_or(LENGTH_UNKNOWN);
    ContainerHeader {
        length,
        kind: ContainerKind::Data,
        code,
        transaction_id,
    }
    .encode()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codes::operations;

    #[test]
    fn open_session_bytes() {
        let c = Container::command(operations::OPEN_SESSION, 0, &[1]);
        assert_eq!(
            c.encode(),
            [16, 0, 0, 0, 1, 0, 2, 0x10, 0, 0, 0, 0, 1, 0, 0, 0]
        );
        assert_eq!(Container::decode(&c.encode()).unwrap(), c);
    }

    #[test]
    fn rejects_bad_type_and_length() {
        assert!(ContainerHeader::decode(&[12, 0, 0, 0, 9, 0, 1, 0x20, 0, 0, 0, 0]).is_err());
        assert!(ContainerHeader::decode(&[4, 0, 0, 0, 3, 0, 1, 0x20, 0, 0, 0, 0]).is_err());
    }

    #[test]
    fn unknown_length_has_no_payload_len() {
        let h = ContainerHeader {
            length: LENGTH_UNKNOWN,
            kind: ContainerKind::Data,
            code: 0x1009,
            transaction_id: 3,
        };
        assert_eq!(
            ContainerHeader::decode(&h.encode()).unwrap().payload_len(),
            None
        );
    }
}
