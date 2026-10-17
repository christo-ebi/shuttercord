//! Session logic shared by `fxctl`, the desktop app and (later) Android.
//! Talks only to [`PtpTransport`]; never opens a device itself.

mod import;
mod ptp;

pub use import::{ImportOptions, ImportProgress, ImportReport, destination_for, import};
pub use ptp::{CameraEntry, PtpSession, Response, SessionError};
