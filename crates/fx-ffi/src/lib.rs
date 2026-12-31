//! The Android facade: an async API over the shared core, exported to Kotlin with
//! UniFFI (docs/history/android-plan.md). Every async call is a Kotlin `suspend fun`.
//!
//! Rules this layer keeps so the app stays stable:
//! - **No panics across the boundary**: every fallible call returns [`CameraError`]
//!   with a sentence the UI can show as-is; a panic inside a task comes back as
//!   `CameraError.Failed`.
//! - **Cancelling never cuts a transaction in half**: session operations run to
//!   completion on a spawned task (`rt::shielded`); a cancelled coroutine only
//!   abandons the result. Long operations take explicit cancel objects
//!   ([`ImportCancel`], [`LiveRemote::stop`]); connect/pair/sync are aborted and
//!   clean up after themselves.
//! - **One transaction at a time**: the PTP session sits behind an async mutex, so
//!   thumbnails, previews and imports from different coroutines interleave safely.
//! - **Bytes, not pixels**: thumbnails, previews and live view frames cross as JPEG
//!   bytes; Kotlin decodes them (plan §8).
//!
//! Kotlin implements the platform seams as interfaces: [`BleCentralFfi`] and
//! [`BleLinkFfi`] (Bluetooth), [`WifiJoinerFfi`] and [`JoinedNetworkFfi`] (Wi-Fi),
//! [`ImportSinkFfi`] (MediaStore), plus listeners for progress.

mod ble;
mod camera;
mod companion;
mod error;
mod fault;
mod import;
mod live;
mod log;
mod progress;
mod rt;
#[cfg(test)]
mod stress;
mod wifi;

pub use ble::{
    BleCentralFfi, BleConnection, BleDevice, BleLinkFfi, NotificationSink, normalize_uuid,
};
pub use camera::{
    Camera, CameraInfo, PhotoInfo, PhotoKind, open_simulated_camera, open_simulated_usb_camera,
    open_usb_camera,
};
pub use companion::{
    CompanionCore, GeoLocation, LocationFeed, SavedCamera, ShareEvent, ShareListener, SyncReport,
};
pub use error::{CameraError, PlatformError};
pub use fault::{SimulatedFault, set_simulated_fault};
pub use import::{
    ImportCancel, ImportEvent, ImportFailure, ImportListener, ImportSinkFfi, ImportSummary,
};
pub use live::{
    FocusBox, LiveFrame, LiveRemote, RemoteChoice, RemoteControl, RemoteEvent, RemoteState,
    open_simulated_remote,
};
pub use log::{app_log, start_logging};
pub(crate) use progress::ProgressSink;
pub use progress::{ConnectionState, ProgressListener};
pub use wifi::{CameraNetwork, JoinedNetworkFfi, WifiJoinerFfi};

uniffi::setup_scaffolding!();

/// Version of the core, for the About screen.
#[uniffi::export]
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}
