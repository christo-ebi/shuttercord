//! Fujifilm PTP over Wi-Fi: Fuji's init handshake on TCP 55740, then USB-style PTP
//! containers on the same socket (spec/wifi.md). Implements [`PtpTransport`], so
//! `fx_session::PtpSession` runs over it exactly as over USB.

use std::{net::Ipv4Addr, time::Duration};

use fx_proto::ptpip::fuji::{self, InitAck, InitReply};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
};

use crate::{PtpTransport, TransportError};

/// Camera address on its own access point (spec/wifi.md).
pub const CAMERA_IP: Ipv4Addr = Ipv4Addr::new(192, 168, 0, 1);

pub struct PtpIpTransport {
    stream: TcpStream,
    timeout: Duration,
    label: String,
}

impl PtpIpTransport {
    /// Connect to the camera's command port and perform Fuji's init handshake.
    /// `client_name` should be the name registered over BLE. The camera allows one
    /// attempt per BLE function request: after a rejection it needs a new request.
    pub async fn connect(
        ip: Ipv4Addr,
        route: &crate::tcp::NetRoute,
        client_name: &str,
    ) -> Result<(Self, InitAck), TransportError> {
        let stream =
            crate::tcp::connect(ip, fuji::COMMAND_PORT, route, Duration::from_secs(5)).await?;
        Self::handshake(stream, client_name, &ip.to_string()).await
    }

    /// Fuji's init exchange on an already-connected command socket.
    async fn handshake(
        mut stream: TcpStream,
        client_name: &str,
        peer: &str,
    ) -> Result<(Self, InitAck), TransportError> {
        stream.write_all(&fuji::init_request(client_name)).await?;
        let mut buf = Vec::new();
        let reply = loop {
            if let Some((reply, _)) =
                fuji::decode_init_reply(&buf).map_err(|e| TransportError::Usb(e.to_string()))?
            {
                break reply;
            }
            let mut chunk = [0u8; 256];
            let n = tokio::time::timeout(Duration::from_secs(10), stream.read(&mut chunk))
                .await
                .map_err(|_| TransportError::Timeout)??;
            if n == 0 {
                return Err(TransportError::Disconnected);
            }
            buf.extend_from_slice(&chunk[..n]);
        };
        match reply {
            InitReply::Ack(ack) => {
                // libfuji waits at least 50 ms before OpenSession; observed working.
                tokio::time::sleep(Duration::from_millis(50)).await;
                let label = format!("Wi-Fi {} ({peer})", ack.camera_name);
                Ok((
                    Self {
                        stream,
                        timeout: Duration::from_secs(15),
                        label,
                    },
                    ack,
                ))
            }
            InitReply::Fail(reason) => Err(TransportError::InitRejected(reason)),
        }
    }

    pub fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }
}

impl PtpTransport for PtpIpTransport {
    async fn send(&mut self, data: &[u8]) -> Result<(), TransportError> {
        tracing::trace!(len = data.len(), "send {}", hex_head(data));
        tokio::time::timeout(self.timeout, self.stream.write_all(data))
            .await
            .map_err(|_| TransportError::Timeout)??;
        Ok(())
    }

    async fn recv(&mut self) -> Result<Vec<u8>, TransportError> {
        let mut buf = Vec::new();
        self.recv_into(&mut buf).await?;
        Ok(buf)
    }

    /// Reads straight into `out`'s spare room: no zeroed buffer per read, which
    /// costs a phone noticeable CPU at Wi-Fi's few-KB reads (about a fifth of the
    /// receive time on an emulator).
    async fn recv_into(&mut self, out: &mut Vec<u8>) -> Result<(), TransportError> {
        out.reserve(RECV_ROOM);
        let start = out.len();
        let n = tokio::time::timeout(self.timeout, self.stream.read_buf(out))
            .await
            .map_err(|_| TransportError::Timeout)??;
        if n == 0 {
            return Err(TransportError::Disconnected);
        }
        tracing::trace!(len = n, "recv {}", hex_head(&out[start..]));
        Ok(())
    }

    fn set_timeout(&mut self, timeout: Duration) {
        self.timeout = timeout;
    }

    async fn shutdown(&mut self) {
        if let Err(e) = crate::tcp::shutdown(&self.stream) {
            tracing::debug!("TCP shutdown: {e}");
        }
    }

    fn describe(&self) -> String {
        self.label.clone()
    }
}

/// Room made for each read: one camera data packet's worth on a good link.
const RECV_ROOM: usize = 256 * 1024;

/// The camera's live view socket (TCP 55742), opened after InitiateOpenCapture.
pub struct LiveViewStream {
    stream: TcpStream,
}

/// One live view frame: the camera's 18-byte header and the JPEG that follows.
pub struct LiveViewFrame {
    pub header: [u8; fuji::LIVEVIEW_HEADER_LEN],
    pub jpeg: Vec<u8>,
}

impl LiveViewStream {
    pub async fn connect(
        ip: Ipv4Addr,
        route: &crate::tcp::NetRoute,
    ) -> Result<Self, TransportError> {
        let stream =
            crate::tcp::connect(ip, fuji::LIVEVIEW_PORT, route, Duration::from_secs(5)).await?;
        Ok(Self { stream })
    }

    pub async fn next_frame(&mut self, timeout: Duration) -> Result<LiveViewFrame, TransportError> {
        let mut header = [0u8; fuji::LIVEVIEW_HEADER_LEN];
        tokio::time::timeout(timeout, self.stream.read_exact(&mut header))
            .await
            .map_err(|_| TransportError::Timeout)??;
        let total = fuji::liveview_frame_len(&header) as usize;
        if !(fuji::LIVEVIEW_HEADER_LEN..=16 * 1024 * 1024).contains(&total) {
            return Err(TransportError::Usb(format!(
                "implausible live view frame length {total}"
            )));
        }
        let mut jpeg = vec![0u8; total - fuji::LIVEVIEW_HEADER_LEN];
        tokio::time::timeout(timeout, self.stream.read_exact(&mut jpeg))
            .await
            .map_err(|_| TransportError::Timeout)??;
        Ok(LiveViewFrame { header, jpeg })
    }
}

/// The camera's event socket (TCP 55741). Kept open and drained while live view
/// runs; its content is logged until it is understood.
pub struct EventStream {
    stream: TcpStream,
}

impl EventStream {
    pub async fn connect(
        ip: Ipv4Addr,
        route: &crate::tcp::NetRoute,
    ) -> Result<Self, TransportError> {
        let stream =
            crate::tcp::connect(ip, fuji::EVENT_PORT, route, Duration::from_secs(5)).await?;
        Ok(Self { stream })
    }

    /// Whatever has arrived, waiting at most `timeout` (empty if nothing came).
    pub async fn read_available(&mut self, timeout: Duration) -> Result<Vec<u8>, TransportError> {
        let mut buf = vec![0u8; 64 * 1024];
        match tokio::time::timeout(timeout, self.stream.read(&mut buf)).await {
            Err(_) => Ok(Vec::new()),
            Ok(Ok(0)) => Err(TransportError::Disconnected),
            Ok(Ok(n)) => {
                buf.truncate(n);
                Ok(buf)
            }
            Ok(Err(e)) => Err(e.into()),
        }
    }
}

/// The first 64 bytes as hex, for trace logs.
fn hex_head(b: &[u8]) -> String {
    let head: Vec<String> = b.iter().take(64).map(|x| format!("{x:02x}")).collect();
    let more = if b.len() > 64 { " …" } else { "" };
    format!("{}{more}", head.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    /// Minimal stand-in for the camera's command port.
    async fn fake_camera(accept: bool) -> (u16, tokio::task::JoinHandle<Vec<u8>>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let task = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut init = [0u8; 82];
            s.read_exact(&mut init).await.unwrap();
            if !accept {
                s.write_all(&[0x0c, 0, 0, 0, 5, 0, 0, 0, 0x1d, 0x20, 0, 0])
                    .await
                    .unwrap();
                return init.to_vec();
            }
            let mut ack = vec![0x44, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0];
            ack.extend_from_slice(&[0x22; 16]);
            let mut name: Vec<u8> = "X-T200".encode_utf16().flat_map(u16::to_le_bytes).collect();
            name.resize(40, 0);
            ack.extend_from_slice(&name);
            // Split the ack to exercise reassembly.
            s.write_all(&ack[..10]).await.unwrap();
            s.write_all(&ack[10..]).await.unwrap();
            // Answer one OpenSession container with OK.
            let mut cmd = [0u8; 16];
            s.read_exact(&mut cmd).await.unwrap();
            s.write_all(&[
                0x0c, 0, 0, 0, 3, 0, 0x01, 0x20, cmd[8], cmd[9], cmd[10], cmd[11],
            ])
            .await
            .unwrap();
            init.to_vec()
        });
        (port, task)
    }

    async fn connect_local(port: u16) -> Result<(PtpIpTransport, InitAck), TransportError> {
        let stream = crate::tcp::connect(
            Ipv4Addr::LOCALHOST,
            port,
            &crate::tcp::NetRoute::System,
            Duration::from_secs(2),
        )
        .await?;
        PtpIpTransport::handshake(stream, "laptop", "loopback").await
    }

    #[tokio::test]
    async fn handshake_then_containers() {
        let (port, cam) = fake_camera(true).await;
        let (mut t, ack) = connect_local(port).await.unwrap();
        assert_eq!(ack.camera_name, "X-T200");
        let open = fx_proto::Container::command(0x1002, 1, &[1]).encode();
        t.send(&open).await.unwrap();
        let resp = fx_proto::Container::decode(&t.recv().await.unwrap()).unwrap();
        assert_eq!((resp.code, resp.transaction_id), (0x2001, 1));
        assert_eq!(cam.await.unwrap(), fuji::init_request("laptop"));
    }

    #[tokio::test]
    async fn liveview_frames_are_split_by_header_length() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            for jpeg in [&b"\xff\xd8one\xff\xd9"[..], &b"\xff\xd8second\xff\xd9"[..]] {
                let mut header = [0u8; 18];
                header[..4].copy_from_slice(&((18 + jpeg.len()) as u32).to_le_bytes());
                header[16] = 0xfe;
                s.write_all(&header).await.unwrap();
                s.write_all(&jpeg[..3]).await.unwrap();
                s.write_all(&jpeg[3..]).await.unwrap();
            }
        });
        let stream = crate::tcp::connect(
            Ipv4Addr::LOCALHOST,
            port,
            &crate::tcp::NetRoute::System,
            Duration::from_secs(2),
        )
        .await
        .unwrap();
        let mut lv = LiveViewStream { stream };
        let a = lv.next_frame(Duration::from_secs(2)).await.unwrap();
        let b = lv.next_frame(Duration::from_secs(2)).await.unwrap();
        assert_eq!(a.jpeg, b"\xff\xd8one\xff\xd9");
        assert_eq!(b.jpeg, b"\xff\xd8second\xff\xd9");
        assert_eq!(a.header[16], 0xfe);
    }

    #[tokio::test]
    async fn shutdown_ends_the_connection_for_the_peer() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let peer = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut rest = Vec::new();
            s.read_to_end(&mut rest).await.unwrap();
            rest
        });
        let stream = crate::tcp::connect(
            Ipv4Addr::LOCALHOST,
            port,
            &crate::tcp::NetRoute::System,
            Duration::from_secs(2),
        )
        .await
        .unwrap();
        let mut t = PtpIpTransport {
            stream,
            timeout: Duration::from_secs(2),
            label: "loopback".into(),
        };
        t.send(b"bye").await.unwrap();
        t.shutdown().await;
        let rest = tokio::time::timeout(Duration::from_secs(2), peer)
            .await
            .expect("peer saw EOF")
            .unwrap();
        assert_eq!(rest, b"bye");
        assert!(t.send(b"more").await.is_err());
    }

    /// A download arrives in pieces of whatever size; `recv_into` appends each.
    #[tokio::test]
    async fn recv_into_appends_every_piece() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let data: Vec<u8> = (0..3_000_017u32).map(|i| (i * 7 % 251) as u8).collect();
        let sent = data.clone();
        tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            for piece in sent.chunks(1_461) {
                s.write_all(piece).await.unwrap();
            }
        });
        let stream = crate::tcp::connect(
            Ipv4Addr::LOCALHOST,
            port,
            &crate::tcp::NetRoute::System,
            Duration::from_secs(2),
        )
        .await
        .unwrap();
        let mut t = PtpIpTransport {
            stream,
            timeout: Duration::from_secs(2),
            label: "loopback".into(),
        };
        let mut got = b"before".to_vec();
        while got.len() < 6 + data.len() {
            t.recv_into(&mut got).await.unwrap();
        }
        assert_eq!(&got[..6], b"before");
        assert!(got[6..] == data[..]);
        assert!(matches!(
            t.recv_into(&mut got).await,
            Err(TransportError::Disconnected)
        ));
    }

    #[tokio::test]
    async fn rejected_init_is_reported() {
        let (port, _cam) = fake_camera(false).await;
        assert!(matches!(
            connect_local(port).await,
            Err(TransportError::InitRejected(0x201D))
        ));
    }
}
