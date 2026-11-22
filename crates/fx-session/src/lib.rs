//! Session logic shared by `fxctl`, the desktop app and (later) Android.
//! Talks only to the [`fx_transport::PtpTransport`] and [`fx_transport::ble::BleLink`]
//! seams; never opens a device itself.

mod ble;
mod import;
mod ptp;
pub mod remote;

pub use ble::{BleSessionError, CameraBle, CameraEvents, Served};
pub use import::{
    CHUNK, FsPart, FsSink, ImportOptions, ImportProgress, ImportReport, ImportSink,
    destination_for, download_chunked, import, import_into, is_jpeg, phone_sized_name,
    relative_for,
};
pub use ptp::{CameraEntry, PtpSession, Response, SessionError};
