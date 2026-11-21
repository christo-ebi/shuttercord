//! The Bluetooth LE seam (plan §7): read, write and subscribe by UUID.
//!
//! Session code (pairing, time/geotag sync, remote shutter) talks only to
//! [`BleLink`]. Linux implements it over BlueZ in `fx-ble-bluez`; Android will
//! implement it in Kotlin and pass it in through UniFFI.

use std::{future::Future, time::Duration};

#[derive(Debug, thiserror::Error)]
pub enum BleError {
    #[error("no Bluetooth adapter (is bluetoothd running and the adapter powered?)")]
    NoAdapter,
    #[error("Bluetooth adapter {0} is powered off (try `bluetoothctl power on`)")]
    AdapterOff(String),
    #[error("device {0} not found; is the camera advertising?")]
    DeviceNotFound(String),
    #[error("characteristic {0} not found on this device")]
    NoSuchCharacteristic(String),
    #[error("characteristic {0} does not support {1}")]
    NotSupported(String, &'static str),
    #[error(
        "the device accepted the connection, then dropped it after {0:.1} s. A camera may do this \
         when it isn't in PAIRING REGISTRATION, or once a registration session has been used; \
         restart PAIRING REGISTRATION on the camera and try again"
    )]
    Dropped(f32),
    #[error("timed out: {0}")]
    Timeout(&'static str),
    #[error("Bluetooth stack error: {0}")]
    Stack(String),
}

/// How a write is sent: with an ATT response (Write Request) or without (Write Command).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriteKind {
    WithResponse,
    WithoutResponse,
}

/// Notifications or indications from one characteristic, in arrival order.
/// Dropping the receiver ends the subscription.
pub type Notifications = tokio::sync::mpsc::Receiver<Vec<u8>>;

/// A connected GATT client. UUIDs are 128-bit (see `fx_proto::ble`).
///
/// When the same characteristic UUID appears in more than one service, the
/// implementation uses the first one found.
pub trait BleLink: Send + Sync {
    fn read(&self, characteristic: u128) -> impl Future<Output = Result<Vec<u8>, BleError>> + Send;
    fn write(
        &self,
        characteristic: u128,
        data: &[u8],
        kind: WriteKind,
    ) -> impl Future<Output = Result<(), BleError>> + Send;
    fn subscribe(
        &self,
        characteristic: u128,
    ) -> impl Future<Output = Result<Notifications, BleError>> + Send;
    fn describe(&self) -> String;
}

/// One device heard during a scan, reduced to what the session flows need.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Discovered {
    pub address: String,
    pub name: Option<String>,
    /// Signal strength, if the device was heard during this scan.
    pub rssi: Option<i16>,
    /// FUJIFILM's manufacturer-specific payload (company ID 0x04D8), if present.
    pub fujifilm: Option<Vec<u8>>,
}

/// The local Bluetooth adapter: scan for cameras and open GATT connections.
/// Linux implements it over BlueZ; Android in Kotlin through UniFFI.
pub trait BleCentral: Send + Sync {
    type Link: BleLink;
    /// Listen for advertisements for `duration` and return every device heard.
    fn scan(
        &self,
        duration: Duration,
    ) -> impl Future<Output = Result<Vec<Discovered>, BleError>> + Send;
    /// Connect (no bonding: the X-T200 registers a token over GATT instead).
    fn connect(&self, address: &str) -> impl Future<Output = Result<Self::Link, BleError>> + Send;
    /// Close a connection opened by [`connect`](Self::connect). Best effort.
    fn disconnect(&self, link: Self::Link) -> impl Future<Output = ()> + Send;
}
