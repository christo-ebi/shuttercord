//! Errors crossing the boundary, in both directions.
//!
//! - [`CameraError`]: what Rust reports to Kotlin. `reason` is a complete
//!   sentence the UI can show as-is.
//! - [`PlatformError`]: what Kotlin's seam implementations (Bluetooth, Wi-Fi,
//!   MediaStore) report to Rust. Throw the matching `PlatformException` subclass.
//!
//! Fields are `reason`, not `message`: Kotlin exceptions already have a
//! `message`, and the names would clash. Likewise no exported method is named
//! `close` or `destroy` (UniFFI objects are `AutoCloseable` with `destroy()`).

use fx_session::{BleSessionError, SessionError};
use fx_transport::{TransportError, ble::BleError};

/// Why a call failed. `reason` is a complete sentence for the UI.
#[derive(Debug, Clone, PartialEq, thiserror::Error, uniffi::Error)]
pub enum CameraError {
    /// The link to the camera is gone; reconnect.
    #[error("{reason}")]
    Disconnected { reason: String },
    /// The camera answered but refused (it is busy, or the file is gone).
    #[error("{reason}")]
    Refused { reason: String, code: u16 },
    /// The safety policy stopped the request before it reached the camera.
    #[error("{reason}")]
    Blocked { reason: String },
    /// No usable pairing: pair (again) with the camera.
    #[error("{reason}")]
    NotPaired { reason: String },
    /// Bluetooth is off, the camera is not advertising, or a GATT step failed.
    #[error("{reason}")]
    Bluetooth { reason: String },
    /// Joining the camera's Wi-Fi failed.
    #[error("{reason}")]
    Wifi { reason: String },
    /// Stopped on request.
    #[error("{reason}")]
    Cancelled { reason: String },
    /// Anything else (bad data, local storage).
    #[error("{reason}")]
    Failed { reason: String },
}

impl CameraError {
    pub(crate) fn failed(reason: impl Into<String>) -> Self {
        Self::Failed {
            reason: reason.into(),
        }
    }

    pub(crate) fn closed() -> Self {
        Self::Disconnected {
            reason: "The connection to the camera is closed.".into(),
        }
    }
}

impl From<SessionError> for CameraError {
    fn from(e: SessionError) -> Self {
        let reason = e.to_string();
        match e {
            SessionError::Transport(t) => t.into(),
            SessionError::Response { code, .. } => Self::Refused { reason, code },
            SessionError::Blocked(_) => Self::Blocked { reason },
            _ => Self::Failed { reason },
        }
    }
}

impl From<TransportError> for CameraError {
    fn from(e: TransportError) -> Self {
        let reason = e.to_string();
        match e {
            TransportError::InitRejected(why) => Self::Refused {
                reason,
                code: why as u16,
            },
            TransportError::Disconnected | TransportError::Timeout | TransportError::Io(_) => {
                Self::Disconnected {
                    reason: format!("Lost the connection to the camera ({reason})."),
                }
            }
            TransportError::Usb(_) => Self::Failed { reason },
        }
    }
}

impl From<anyhow::Error> for CameraError {
    /// Flows (`fx-flow`) return `anyhow` errors with context; the kind comes from
    /// the innermost typed cause, the reason from the whole chain.
    fn from(e: anyhow::Error) -> Self {
        let reason = format!("{e:#}");
        for cause in e.chain() {
            if let Some(p) = cause.downcast_ref::<PlatformError>() {
                return match p {
                    PlatformError::Wifi { .. } => Self::Wifi { reason },
                    PlatformError::Cancelled { .. } => Self::Cancelled { reason },
                    _ => Self::Bluetooth { reason },
                };
            }
            if cause.is::<BleError>() || cause.is::<BleSessionError>() {
                return Self::Bluetooth { reason };
            }
            if let Some(s) = cause.downcast_ref::<SessionError>() {
                return match Self::from(clone_session_kind(s)) {
                    Self::Refused { code, .. } => Self::Refused { reason, code },
                    Self::Disconnected { .. } => Self::Disconnected { reason },
                    Self::Blocked { .. } => Self::Blocked { reason },
                    _ => Self::Failed { reason },
                };
            }
            if let Some(t) = cause.downcast_ref::<TransportError>() {
                return match t {
                    TransportError::InitRejected(r) => Self::Refused {
                        reason,
                        code: *r as u16,
                    },
                    TransportError::Usb(_) => Self::Failed { reason },
                    _ => Self::Disconnected { reason },
                };
            }
        }
        if reason.contains("pair with the camera first")
            || reason.contains("Pair again")
            || reason.contains("no saved pairing")
        {
            return Self::NotPaired { reason };
        }
        Self::Failed { reason }
    }
}

/// Only the kind matters when re-labelling a session error found in a chain.
fn clone_session_kind(s: &SessionError) -> SessionError {
    match s {
        SessionError::Response { code, name, op } => SessionError::Response {
            code: *code,
            name: name.clone(),
            op: op.clone(),
        },
        SessionError::Transport(_) => SessionError::Transport(TransportError::Disconnected),
        SessionError::Blocked(b) => SessionError::Blocked(b.clone()),
        other => SessionError::Protocol(other.to_string()),
    }
}

/// An error from Kotlin's side of a seam.
#[derive(Debug, Clone, PartialEq, thiserror::Error, uniffi::Error)]
pub enum PlatformError {
    /// Bluetooth is off or unavailable.
    #[error("{reason}")]
    BluetoothOff { reason: String },
    /// A permission is missing (`BLUETOOTH_SCAN`, `BLUETOOTH_CONNECT`, …).
    #[error("{reason}")]
    PermissionDenied { reason: String },
    /// No such device or characteristic.
    #[error("{reason}")]
    NotFound { reason: String },
    /// The device dropped the connection.
    #[error("{reason}")]
    Disconnected { reason: String },
    /// The operation took too long.
    #[error("{reason}")]
    Timeout { reason: String },
    /// Joining or using the camera's Wi-Fi failed (`requestNetwork` unavailable,
    /// user declined, network lost).
    #[error("{reason}")]
    Wifi { reason: String },
    /// The user cancelled (e.g. dismissed a system dialog).
    #[error("{reason}")]
    Cancelled { reason: String },
    /// Anything else.
    #[error("{reason}")]
    Failed { reason: String },
}

impl From<uniffi::UnexpectedUniFFICallbackError> for PlatformError {
    /// Kotlin threw something that is not a `PlatformException`.
    fn from(e: uniffi::UnexpectedUniFFICallbackError) -> Self {
        Self::Failed {
            reason: format!("Unexpected error on the phone side: {}", e.reason),
        }
    }
}

impl From<PlatformError> for BleError {
    fn from(e: PlatformError) -> Self {
        match e {
            PlatformError::BluetoothOff { reason } => BleError::AdapterOff(reason),
            PlatformError::NotFound { reason } => BleError::DeviceNotFound(reason),
            PlatformError::Disconnected { .. } => BleError::Dropped(0.0),
            PlatformError::Timeout { .. } => BleError::Timeout("Bluetooth operation"),
            other => BleError::Stack(other.to_string()),
        }
    }
}

impl From<PlatformError> for std::io::Error {
    fn from(e: PlatformError) -> Self {
        std::io::Error::other(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::Context;

    #[test]
    fn flow_errors_keep_their_kind_and_whole_message() {
        let e =
            anyhow::Error::new(BleError::AdapterOff("hci0".into())).context("waking the camera");
        let c = CameraError::from(e);
        assert!(
            matches!(&c, CameraError::Bluetooth { reason } if reason.starts_with("waking the camera: "))
        );

        let e: anyhow::Result<()> = Err(PlatformError::Wifi {
            reason: "declined".into(),
        })
        .context("joining");
        assert!(matches!(
            CameraError::from(e.unwrap_err()),
            CameraError::Wifi { .. }
        ));

        let e = anyhow::Error::new(TransportError::InitRejected(0x2019)).context("connect");
        assert!(matches!(
            CameraError::from(e),
            CameraError::Refused { code: 0x2019, .. }
        ));

        let e = anyhow::anyhow!("no saved pairing; pair with the camera first");
        assert!(matches!(
            CameraError::from(e),
            CameraError::NotPaired { .. }
        ));
    }

    #[test]
    fn platform_errors_map_to_ble_errors() {
        let b: BleError = PlatformError::BluetoothOff {
            reason: "off".into(),
        }
        .into();
        assert!(matches!(b, BleError::AdapterOff(_)));
    }
}
