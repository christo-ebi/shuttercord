//! The Bluetooth LE seam, implemented in Kotlin over `BluetoothLeScanner` and
//! `BluetoothGatt`, adapted here to `fx_transport::ble::{BleCentral, BleLink}` so
//! the shared flows (`fx-flow`) run unchanged.
//!
//! Kotlin's side must:
//! - run GATT operations **one at a time** per connection (Android drops
//!   overlapping requests), completing each suspend call only when its callback
//!   (`onCharacteristicRead/Write`, `onDescriptorWrite`) arrives;
//! - address characteristics by UUID string (lower-case, dashed), using the first
//!   match across services;
//! - for [`BleLinkFfi::subscribe`], enable notifications (CCCD write) and then
//!   forward every `onCharacteristicChanged` value to the given
//!   [`NotificationSink`] until `push` returns `false` or the link closes, then call
//!   [`NotificationSink::end`].

use std::sync::{Arc, Mutex};
use std::time::Duration;

use fx_proto::ble::{parse_uuid, uuid_to_string};
use fx_transport::ble::{BleCentral, BleError, BleLink, Discovered, Notifications, WriteKind};
use tokio::sync::mpsc;

use crate::PlatformError;

/// One device heard during a scan.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct BleDevice {
    pub address: String,
    pub name: Option<String>,
    pub rssi: Option<i16>,
    /// `ScanRecord.getManufacturerSpecificData(0x04D8)`: FUJIFILM's payload after
    /// the company ID, if present.
    pub fujifilm_data: Option<Vec<u8>>,
}

impl From<BleDevice> for Discovered {
    fn from(d: BleDevice) -> Self {
        Self {
            address: d.address,
            name: d.name,
            rssi: d.rssi,
            fujifilm: d.fujifilm_data,
        }
    }
}

/// The phone's Bluetooth adapter (Kotlin).
#[uniffi::export(with_foreign)]
#[async_trait::async_trait]
pub trait BleCentralFfi: Send + Sync {
    /// Scan for `duration_ms` and return every device heard (FUJIFILM ones at
    /// least; filtering on company ID 0x04D8 is fine).
    async fn scan(&self, duration_ms: u64) -> Result<Vec<BleDevice>, PlatformError>;
    /// Open a GATT connection (no bonding) and discover services. Return
    /// `BleConnection(yourLink)`.
    async fn connect(&self, address: String) -> Result<Arc<BleConnection>, PlatformError>;
}

/// Wraps Kotlin's [`BleLinkFfi`] for return from [`BleCentralFfi::connect`]
/// (UniFFI cannot return a foreign interface from an async foreign method).
#[derive(uniffi::Object)]
pub struct BleConnection {
    link: Arc<dyn BleLinkFfi>,
}

#[uniffi::export]
impl BleConnection {
    #[uniffi::constructor]
    pub fn new(link: Arc<dyn BleLinkFfi>) -> Arc<Self> {
        Arc::new(Self { link })
    }
}

/// One GATT connection (Kotlin). See the module notes for the threading rules.
#[uniffi::export(with_foreign)]
#[async_trait::async_trait]
pub trait BleLinkFfi: Send + Sync {
    async fn read(&self, uuid: String) -> Result<Vec<u8>, PlatformError>;
    /// `with_response`: Write Request (true) or Write Command (false).
    async fn write(
        &self,
        uuid: String,
        data: Vec<u8>,
        with_response: bool,
    ) -> Result<(), PlatformError>;
    /// Enable notifications or indications and forward them to `sink`.
    async fn subscribe(
        &self,
        uuid: String,
        sink: Arc<NotificationSink>,
    ) -> Result<(), PlatformError>;
    /// Disconnect and close the `BluetoothGatt`. Must not fail.
    async fn disconnect(&self);
    /// For logs, e.g. "X-T200 (AA:BB:…)".
    fn describe(&self) -> String;
}

/// Where Kotlin delivers notification values for one subscription.
#[derive(uniffi::Object)]
pub struct NotificationSink {
    tx: Mutex<Option<mpsc::Sender<Vec<u8>>>>,
    uuid: String,
}

#[uniffi::export]
impl NotificationSink {
    /// Deliver one value. Returns `false` once Rust no longer listens: then turn
    /// the notifications off.
    pub fn push(&self, value: Vec<u8>) -> bool {
        let guard = self.tx.lock().unwrap_or_else(|e| e.into_inner());
        let Some(tx) = guard.as_ref() else {
            return false;
        };
        match tx.try_send(value) {
            Ok(()) => true,
            Err(mpsc::error::TrySendError::Full(_)) => {
                tracing::warn!(uuid = %self.uuid, "notification dropped: Rust side is behind");
                true
            }
            Err(mpsc::error::TrySendError::Closed(_)) => false,
        }
    }

    /// The subscription ended on the phone side (link lost or closed).
    pub fn end(&self) {
        self.tx.lock().unwrap_or_else(|e| e.into_inner()).take();
    }
}

impl NotificationSink {
    pub(crate) fn new(uuid: String) -> (Arc<Self>, Notifications) {
        let (tx, rx) = mpsc::channel(32);
        (
            Arc::new(Self {
                tx: Mutex::new(Some(tx)),
                uuid,
            }),
            rx,
        )
    }
}

/// Kotlin's adapter as a [`BleCentral`].
#[derive(Clone)]
pub(crate) struct FfiCentral(pub Arc<dyn BleCentralFfi>);

/// Kotlin's GATT connection as a [`BleLink`]. If a flow is aborted before it
/// disconnects, dropping the link disconnects in the background.
pub(crate) struct FfiLink {
    link: Arc<dyn BleLinkFfi>,
    open: bool,
}

impl FfiLink {
    async fn close(mut self) {
        self.open = false;
        self.link.disconnect().await;
    }
}

impl Drop for FfiLink {
    fn drop(&mut self) {
        if self.open {
            let link = self.link.clone();
            crate::rt::spawn_detached(async move { link.disconnect().await });
        }
    }
}

impl BleCentral for FfiCentral {
    type Link = FfiLink;

    async fn scan(&self, duration: Duration) -> Result<Vec<Discovered>, BleError> {
        let found = self.0.scan(duration.as_millis() as u64).await?;
        Ok(found.into_iter().map(Into::into).collect())
    }

    async fn connect(&self, address: &str) -> Result<FfiLink, BleError> {
        Ok(FfiLink {
            link: self.0.connect(address.to_string()).await?.link.clone(),
            open: true,
        })
    }

    async fn disconnect(&self, link: FfiLink) {
        link.close().await;
    }
}

impl BleLink for FfiLink {
    async fn read(&self, characteristic: u128) -> Result<Vec<u8>, BleError> {
        Ok(self.link.read(uuid_to_string(characteristic)).await?)
    }

    async fn write(
        &self,
        characteristic: u128,
        data: &[u8],
        kind: WriteKind,
    ) -> Result<(), BleError> {
        let with_response = kind == WriteKind::WithResponse;
        Ok(self
            .link
            .write(uuid_to_string(characteristic), data.to_vec(), with_response)
            .await?)
    }

    async fn subscribe(&self, characteristic: u128) -> Result<Notifications, BleError> {
        let uuid = uuid_to_string(characteristic);
        let (sink, rx) = NotificationSink::new(uuid.clone());
        self.link.subscribe(uuid, sink).await?;
        Ok(rx)
    }

    fn describe(&self) -> String {
        self.link.describe()
    }
}

/// UUIDs as Kotlin sees them (`java.util.UUID.toString()` form).
#[uniffi::export]
pub fn normalize_uuid(uuid: String) -> Option<String> {
    parse_uuid(&uuid).map(uuid_to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fx_transport::sim_ble::{SIM_ADDRESS, SimBle, SimBleLink};

    /// A "Kotlin" implementation backed by the simulated camera, exercising the
    /// adapters the way the phone would: strings and byte vectors only.
    pub(crate) struct KotlinLikeCentral(pub SimBle);
    struct KotlinLikeLink {
        sim: SimBle,
        link: SimBleLink,
        tasks: Mutex<Vec<tokio::task::JoinHandle<()>>>,
    }

    fn uuid(s: &str) -> Result<u128, PlatformError> {
        parse_uuid(s).ok_or(PlatformError::NotFound {
            reason: format!("bad UUID {s}"),
        })
    }

    fn platform(e: BleError) -> PlatformError {
        PlatformError::Failed {
            reason: e.to_string(),
        }
    }

    #[async_trait::async_trait]
    impl BleCentralFfi for KotlinLikeCentral {
        async fn scan(&self, duration_ms: u64) -> Result<Vec<BleDevice>, PlatformError> {
            let found = BleCentral::scan(&self.0, Duration::from_millis(duration_ms))
                .await
                .map_err(platform)?;
            Ok(found
                .into_iter()
                .map(|d| BleDevice {
                    address: d.address,
                    name: d.name,
                    rssi: d.rssi,
                    fujifilm_data: d.fujifilm,
                })
                .collect())
        }

        async fn connect(&self, address: String) -> Result<Arc<BleConnection>, PlatformError> {
            let link = BleCentral::connect(&self.0, &address)
                .await
                .map_err(|_| PlatformError::NotFound { reason: address })?;
            Ok(BleConnection::new(Arc::new(KotlinLikeLink {
                sim: self.0.clone(),
                link,
                tasks: Mutex::default(),
            })))
        }
    }

    #[async_trait::async_trait]
    impl BleLinkFfi for KotlinLikeLink {
        async fn read(&self, u: String) -> Result<Vec<u8>, PlatformError> {
            self.link.read(uuid(&u)?).await.map_err(platform)
        }

        async fn write(&self, u: String, data: Vec<u8>, wr: bool) -> Result<(), PlatformError> {
            let kind = if wr {
                WriteKind::WithResponse
            } else {
                WriteKind::WithoutResponse
            };
            self.link
                .write(uuid(&u)?, &data, kind)
                .await
                .map_err(platform)
        }

        async fn subscribe(
            &self,
            u: String,
            sink: Arc<NotificationSink>,
        ) -> Result<(), PlatformError> {
            let mut rx = self.link.subscribe(uuid(&u)?).await.map_err(platform)?;
            // Like a GATT callback thread forwarding onCharacteristicChanged.
            self.tasks.lock().unwrap().push(tokio::spawn(async move {
                while let Some(v) = rx.recv().await {
                    if !sink.push(v) {
                        break;
                    }
                }
                sink.end();
            }));
            Ok(())
        }

        async fn disconnect(&self) {
            for t in self.tasks.lock().unwrap().drain(..) {
                t.abort();
            }
        }

        fn describe(&self) -> String {
            format!("kotlin-like link to {}", self.sim.pairing_mode())
        }
    }

    #[tokio::test]
    async fn sink_reports_when_rust_stops_listening() {
        let (sink, rx) = NotificationSink::new("x".into());
        assert!(sink.push(vec![1]));
        drop(rx);
        assert!(!sink.push(vec![2]));
        let (sink, mut rx) = NotificationSink::new("y".into());
        sink.end();
        assert_eq!(rx.recv().await, None);
        assert!(!sink.push(vec![3]));
    }

    #[tokio::test(start_paused = true)]
    async fn adapters_carry_the_whole_pairing_flow() {
        let dir = std::env::temp_dir().join(format!("fx-ffi-ble-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = dir.join("pairings.json");
        let sim = SimBle::in_pairing_mode([1, 2, 3, 4]);
        let central = FfiCentral(Arc::new(KotlinLikeCentral(sim.clone())));
        let p = fx_flow::pair(
            &central,
            &store,
            "phone",
            Duration::from_secs(2),
            &mut |_| {},
        )
        .await
        .unwrap();
        assert_eq!(p.address, SIM_ADDRESS);
        assert_eq!(p.served.time_requests, 1);
        let saved = fx_flow::find_pairing(&store, None).unwrap();
        let ssid = fx_flow::wake_wifi(
            &central,
            &saved,
            fx_proto::ble_payload::WifiFunction::LiveView,
            Duration::from_secs(5),
            &mut |_| {},
        )
        .await
        .unwrap();
        assert_eq!(ssid, fx_transport::sim_ble::SIM_SSID);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn uuids_normalise_to_kotlin_form() {
        assert_eq!(
            normalize_uuid("00002A00-0000-1000-8000-00805F9B34FB".into()).as_deref(),
            Some("00002a00-0000-1000-8000-00805f9b34fb")
        );
        assert_eq!(normalize_uuid("nope".into()), None);
    }
}
