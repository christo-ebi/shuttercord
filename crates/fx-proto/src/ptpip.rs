//! PTP/IP packet framing (CIPA DC-005). Only the generic framing lives here for now;
//! Fuji's variant of the init handshake goes in once Phase 3 captures confirm it.

use crate::codec::{DecodeError, Reader, Writer};

pub mod packet_type {
    pub const INIT_COMMAND_REQUEST: u32 = 1;
    pub const INIT_COMMAND_ACK: u32 = 2;
    pub const INIT_EVENT_REQUEST: u32 = 3;
    pub const INIT_EVENT_ACK: u32 = 4;
    pub const INIT_FAIL: u32 = 5;
    pub const OPERATION_REQUEST: u32 = 6;
    pub const OPERATION_RESPONSE: u32 = 7;
    pub const EVENT: u32 = 8;
    pub const START_DATA: u32 = 9;
    pub const DATA: u32 = 10;
    pub const CANCEL: u32 = 11;
    pub const END_DATA: u32 = 12;
    pub const PROBE_REQUEST: u32 = 13;
    pub const PROBE_RESPONSE: u32 = 14;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Packet {
    pub kind: u32,
    pub payload: Vec<u8>,
}

impl Packet {
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.u32(8 + self.payload.len() as u32)
            .u32(self.kind)
            .bytes(&self.payload);
        w.finish()
    }

    /// Decode one packet from the front of `buf`; returns it and the bytes consumed,
    /// or `Ok(None)` if more data is needed.
    pub fn decode(buf: &[u8]) -> Result<Option<(Self, usize)>, DecodeError> {
        if buf.len() < 8 {
            return Ok(None);
        }
        let mut r = Reader::new(buf);
        let len = r.u32()? as usize;
        let kind = r.u32()?;
        if len < 8 {
            return Err(DecodeError::Invalid {
                what: "PTP/IP length",
                detail: format!("{len}"),
            });
        }
        if buf.len() < len {
            return Ok(None);
        }
        Ok(Some((
            Self {
                kind,
                payload: buf[8..len].to_vec(),
            },
            len,
        )))
    }
}

/// CIPA Init Command Request payload: GUID, friendly name, protocol version.
pub fn init_command_request(guid: [u8; 16], name: &str, version: u32) -> Packet {
    let mut w = Writer::new();
    w.bytes(&guid);
    // Friendly name is a NUL-terminated UTF-16LE string without a length prefix.
    for u in name.encode_utf16().chain(std::iter::once(0)) {
        w.u16(u);
    }
    w.u32(version);
    Packet {
        kind: packet_type::INIT_COMMAND_REQUEST,
        payload: w.finish(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn framing_round_trip_and_partial() {
        let p = init_command_request([7; 16], "fxctl", 0x0001_0000);
        let bytes = p.encode();
        assert_eq!(Packet::decode(&bytes[..10]).unwrap(), None);
        let (q, used) = Packet::decode(&bytes).unwrap().unwrap();
        assert_eq!((q, used), (p, bytes.len()));
    }
}
