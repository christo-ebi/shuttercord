//! The transport seam (plan §7). Protocol and session code only ever see
//! [`PtpTransport`]; this crate supplies the Linux implementations.

pub mod ble;
pub mod ptpip;
#[cfg(feature = "sim")]
pub mod sim;
#[cfg(feature = "sim")]
pub mod sim_ble;
pub mod tcp;
pub mod usb;

use std::future::Future;

#[derive(Debug, thiserror::Error)]
pub enum TransportError {
    #[error("camera disconnected")]
    Disconnected,
    #[error("timed out waiting for the camera")]
    Timeout,
    #[error(
        "camera rejected the Wi-Fi init (reason 0x{0:04X}); it allows one attempt per request. \
         Press BACK on the camera until the shooting screen, then try again"
    )]
    InitRejected(u32),
    #[error("USB transfer failed: {0}")]
    Usb(String),
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

/// Bulk in/out to a PTP responder.
///
/// `send` writes one complete outgoing container (the implementation terminates it
/// correctly, e.g. with a zero-length packet on USB). `recv` returns the next chunk
/// of incoming bytes; chunk boundaries carry no meaning beyond "at least one byte".
/// The session layer reassembles containers from the length fields.
pub trait PtpTransport: Send {
    fn send(&mut self, data: &[u8]) -> impl Future<Output = Result<(), TransportError>> + Send;
    fn recv(&mut self) -> impl Future<Output = Result<Vec<u8>, TransportError>> + Send;
    /// Like [`recv`](Self::recv), appending to `out` instead of returning a new
    /// buffer. Links that can read straight into `out` (TCP) override it.
    fn recv_into(
        &mut self,
        out: &mut Vec<u8>,
    ) -> impl Future<Output = Result<(), TransportError>> + Send {
        async move {
            let chunk = self.recv().await?;
            out.extend_from_slice(&chunk);
            Ok(())
        }
    }
    /// Human-readable description of the link, for logs and the UI.
    fn describe(&self) -> String;
    /// How long `send`/`recv` wait (e.g. longer while the camera shows a prompt).
    fn set_timeout(&mut self, _timeout: std::time::Duration) {}
    /// Close the link so the camera sees the end of the session right away.
    fn shutdown(&mut self) -> impl Future<Output = ()> + Send {
        async {}
    }
}

/// Runtime choice of link, so apps can switch between hardware and the simulator.
pub enum AnyTransport {
    Usb(usb::UsbTransport),
    Wifi(ptpip::PtpIpTransport),
    #[cfg(feature = "sim")]
    Sim(sim::SimCamera),
}

impl PtpTransport for AnyTransport {
    async fn send(&mut self, data: &[u8]) -> Result<(), TransportError> {
        match self {
            Self::Usb(t) => t.send(data).await,
            Self::Wifi(t) => t.send(data).await,
            #[cfg(feature = "sim")]
            Self::Sim(t) => t.send(data).await,
        }
    }

    async fn recv(&mut self) -> Result<Vec<u8>, TransportError> {
        match self {
            Self::Usb(t) => t.recv().await,
            Self::Wifi(t) => t.recv().await,
            #[cfg(feature = "sim")]
            Self::Sim(t) => t.recv().await,
        }
    }

    async fn recv_into(&mut self, out: &mut Vec<u8>) -> Result<(), TransportError> {
        match self {
            Self::Usb(t) => t.recv_into(out).await,
            Self::Wifi(t) => t.recv_into(out).await,
            #[cfg(feature = "sim")]
            Self::Sim(t) => t.recv_into(out).await,
        }
    }

    fn set_timeout(&mut self, timeout: std::time::Duration) {
        match self {
            Self::Usb(t) => t.set_timeout(timeout),
            Self::Wifi(t) => t.set_timeout(timeout),
            #[cfg(feature = "sim")]
            Self::Sim(_) => {}
        }
    }

    async fn shutdown(&mut self) {
        match self {
            Self::Usb(t) => t.shutdown().await,
            Self::Wifi(t) => t.shutdown().await,
            #[cfg(feature = "sim")]
            Self::Sim(t) => t.shutdown().await,
        }
    }

    fn describe(&self) -> String {
        match self {
            Self::Usb(t) => t.describe(),
            Self::Wifi(t) => t.describe(),
            #[cfg(feature = "sim")]
            Self::Sim(t) => t.describe(),
        }
    }
}
