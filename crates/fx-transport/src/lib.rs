//! The transport seam (plan §7). Protocol and session code only ever see
//! [`PtpTransport`]; this crate supplies the Linux implementations.

pub mod ble;
#[cfg(feature = "sim")]
pub mod sim;
pub mod usb;

use std::future::Future;

#[derive(Debug, thiserror::Error)]
pub enum TransportError {
    #[error("camera disconnected")]
    Disconnected,
    #[error("timed out waiting for the camera")]
    Timeout,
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
    /// Human-readable description of the link, for logs and the UI.
    fn describe(&self) -> String;
}

/// Runtime choice of link, so apps can switch between hardware and the simulator.
pub enum AnyTransport {
    Usb(usb::UsbTransport),
    #[cfg(feature = "sim")]
    Sim(sim::SimCamera),
}

impl PtpTransport for AnyTransport {
    async fn send(&mut self, data: &[u8]) -> Result<(), TransportError> {
        match self {
            Self::Usb(t) => t.send(data).await,
            #[cfg(feature = "sim")]
            Self::Sim(t) => t.send(data).await,
        }
    }

    async fn recv(&mut self) -> Result<Vec<u8>, TransportError> {
        match self {
            Self::Usb(t) => t.recv().await,
            #[cfg(feature = "sim")]
            Self::Sim(t) => t.recv().await,
        }
    }

    fn describe(&self) -> String {
        match self {
            Self::Usb(t) => t.describe(),
            #[cfg(feature = "sim")]
            Self::Sim(t) => t.describe(),
        }
    }
}
