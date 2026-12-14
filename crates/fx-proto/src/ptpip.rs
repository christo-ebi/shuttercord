//! PTP/IP packet framing (CIPA DC-005) and Fujifilm's variant of the init handshake.
//!
//! On the X-T200 only the init exchange uses CIPA packet framing; after the ack, the
//! command socket carries USB-style PTP containers (spec/wifi.md).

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

/// Fujifilm's init handshake on TCP 55740 (spec/wifi.md, cap-wifi-20261017-init).
/// Layout from libfuji (MIT, see THIRD_PARTY.md), confirmed on an X-T200.
pub mod fuji {
    use crate::codec::{DecodeError, Reader};

    pub const COMMAND_PORT: u16 = 55740;
    /// Event channel, opened by the camera after InitiateOpenCapture (libfuji hint).
    pub const EVENT_PORT: u16 = 55741;
    /// Live view channel, opened by the camera after InitiateOpenCapture (libfuji hint).
    pub const LIVEVIEW_PORT: u16 = 55742;
    /// Each live view frame: an 18-byte header whose first u32 is the total length
    /// (header included), then a JPEG (libfuji hint).
    pub const LIVEVIEW_HEADER_LEN: usize = 18;

    /// Total frame length (header + JPEG) from a live view header.
    pub fn liveview_frame_len(header: &[u8; LIVEVIEW_HEADER_LEN]) -> u32 {
        u32::from_le_bytes([header[0], header[1], header[2], header[3]])
    }

    /// Frame counter (bytes 8..12, +1 per frame; observed on the X-T200, spec/wifi.md).
    pub fn liveview_sequence(header: &[u8; LIVEVIEW_HEADER_LEN]) -> u32 {
        u32::from_le_bytes([header[8], header[9], header[10], header[11]])
    }

    /// True if the bytes seen as zero on the X-T200 (4..8 and 12..18) are zero.
    pub fn liveview_reserved_zero(header: &[u8; LIVEVIEW_HEADER_LEN]) -> bool {
        header[4..8].iter().chain(&header[12..]).all(|&b| b == 0)
    }
    /// Sent first in the init request, where CIPA puts the GUID.
    pub const PROTOCOL_VERSION: u32 = 0x8F53_E4F2;
    /// Client GUID the camera requires: a random GUID gets `InitFail 0x201D`.
    pub const CLIENT_GUID: [u8; 16] = [
        0xad, 0xa5, 0x48, 0x5d, 0x87, 0xb2, 0x7f, 0x0b, 0xd3, 0xd5, 0xde, 0xd0, 0, 0, 0, 0,
    ];
    /// Fixed UTF-16LE name field: 26 characters + NUL.
    pub const NAME_FIELD: usize = 54;
    const INIT_LEN: u32 = 8 + 4 + 16 + NAME_FIELD as u32;

    /// The 82-byte init request. `client_name` should be the name registered over BLE.
    pub fn init_request(client_name: &str) -> Vec<u8> {
        let mut out = Vec::with_capacity(INIT_LEN as usize);
        out.extend_from_slice(&INIT_LEN.to_le_bytes());
        out.extend_from_slice(&super::packet_type::INIT_COMMAND_REQUEST.to_le_bytes());
        out.extend_from_slice(&PROTOCOL_VERSION.to_le_bytes());
        out.extend_from_slice(&CLIENT_GUID);
        let mut name: Vec<u8> = client_name
            .encode_utf16()
            .take(NAME_FIELD / 2 - 1)
            .flat_map(u16::to_le_bytes)
            .collect();
        name.resize(NAME_FIELD, 0);
        out.extend_from_slice(&name);
        out
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct InitAck {
        pub connection: u32,
        pub camera_guid: [u8; 16],
        pub camera_name: String,
    }

    #[derive(Debug, Clone, PartialEq, Eq)]
    pub enum InitReply {
        Ack(InitAck),
        /// CIPA InitFail with its reason (0x201D seen for a wrong GUID or a stale session).
        Fail(u32),
    }

    /// Decode the reply to [`init_request`]; `Ok(None)` if more bytes are needed.
    pub fn decode_init_reply(buf: &[u8]) -> Result<Option<(InitReply, usize)>, DecodeError> {
        let Some((p, used)) = super::Packet::decode(buf)? else {
            return Ok(None);
        };
        let mut r = Reader::new(&p.payload);
        let reply = match p.kind {
            super::packet_type::INIT_COMMAND_ACK => {
                let connection = r.u32()?;
                let camera_guid: [u8; 16] = r.bytes(16)?.try_into().unwrap();
                let units: Vec<u16> = r
                    .remaining()
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_le_bytes(*c))
                    .take_while(|&u| u != 0)
                    .collect();
                InitReply::Ack(InitAck {
                    connection,
                    camera_guid,
                    camera_name: String::from_utf16_lossy(&units),
                })
            }
            super::packet_type::INIT_FAIL => InitReply::Fail(r.u32()?),
            other => {
                return Err(DecodeError::Invalid {
                    what: "init reply type",
                    detail: other.to_string(),
                });
            }
        };
        Ok(Some((reply, used)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuji_init_matches_capture_layout() {
        let req = fuji::init_request("laptop");
        assert_eq!(req.len(), 82);
        assert_eq!(
            &req[..12],
            &[0x52, 0, 0, 0, 1, 0, 0, 0, 0xf2, 0xe4, 0x53, 0x8f]
        );
        assert_eq!(&req[12..28], &fuji::CLIENT_GUID);
        assert_eq!(&req[28..42], b"l\0a\0p\0t\0o\0p\0\0\0");
        assert!(req[42..].iter().all(|&b| b == 0));
        // Long names keep the terminating NUL inside the 54-byte field.
        let long = fuji::init_request(&"x".repeat(40));
        assert_eq!((long.len(), &long[80..]), (82, &[0u8, 0][..]));
    }

    #[test]
    fn liveview_header_fields() {
        // First header seen on the X-T200 (cap-wifi-20261018-live).
        let h = [
            0x3c, 0x4a, 0, 0, 0, 0, 0, 0, 0x04, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        assert_eq!(fuji::liveview_frame_len(&h), 0x4a3c);
        assert_eq!(fuji::liveview_sequence(&h), 4);
        assert!(fuji::liveview_reserved_zero(&h));
        let mut odd = h;
        odd[16] = 0xfe;
        assert!(!fuji::liveview_reserved_zero(&odd));
    }

    #[test]
    fn fuji_init_replies() {
        // Same shape as the camera's 68-byte ack (synthetic GUID).
        let mut ack = vec![0x44, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0];
        ack.extend_from_slice(&[0x11; 16]);
        let mut name: Vec<u8> = "X-T200".encode_utf16().flat_map(u16::to_le_bytes).collect();
        name.resize(40, 0);
        ack.extend_from_slice(&name);
        assert_eq!(ack.len(), 68);
        let (reply, used) = fuji::decode_init_reply(&ack).unwrap().unwrap();
        assert_eq!(used, 68);
        assert_eq!(
            reply,
            fuji::InitReply::Ack(fuji::InitAck {
                connection: 0,
                camera_guid: [0x11; 16],
                camera_name: "X-T200".into()
            })
        );
        let fail = [0x0c, 0, 0, 0, 5, 0, 0, 0, 0x1d, 0x20, 0, 0];
        assert_eq!(
            fuji::decode_init_reply(&fail).unwrap().unwrap().0,
            fuji::InitReply::Fail(0x201D)
        );
        assert_eq!(fuji::decode_init_reply(&fail[..6]).unwrap(), None);
    }

    #[test]
    fn framing_round_trip_and_partial() {
        let p = init_command_request([7; 16], "fxctl", 0x0001_0000);
        let bytes = p.encode();
        assert_eq!(Packet::decode(&bytes[..10]).unwrap(), None);
        let (q, used) = Packet::decode(&bytes).unwrap().unwrap();
        assert_eq!((q, used), (p, bytes.len()));
    }
}
