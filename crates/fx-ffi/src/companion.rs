//! The app's entry point: saved cameras, pairing, clock/location sync, and
//! connecting over Wi-Fi to the gallery or to remote shooting.
//!
//! Construct one [`CompanionCore`] per process with the phone's seams
//! ([`CompanionCore::new`]) or the simulator ([`CompanionCore::simulated`]).
//!
//! Cancelling a pairing, sync or connect coroutine aborts it: whatever was
//! opened (GATT connection, camera network, session) is closed in the background.

use std::{
    future::Future,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use fx_proto::{
    ble_payload::{CLIENT_NAME_MAX, WifiFunction},
    policy::Policy,
};
use fx_store::Store;
use fx_transport::sim_ble::SimBle;

use crate::{
    BleCentralFfi, Camera, CameraError, ConnectionState, LiveRemote, ProgressListener,
    ProgressSink, WifiJoinerFfi, ble::FfiCentral, rt, wifi::FfiJoiner,
};

/// The token the simulated camera advertises in pairing registration.
const SIM_TOKEN: [u8; 4] = [0x5A, 0x17, 0x20, 0x00];
/// Pause before the second clock sync attempt.
const SYNC_RETRY_PAUSE: Duration = Duration::from_secs(2);
/// Photos on the simulated card.
const SIM_PHOTOS: u32 = 48;

/// A camera this phone is paired with.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SavedCamera {
    /// Bluetooth address; identifies the camera in calls.
    pub address: String,
    pub model: String,
    pub firmware: String,
    pub wifi_ssid: String,
    /// The name this phone registered as.
    pub client_name: String,
    /// Unix seconds.
    pub paired_at: i64,
}

/// What a sync did.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct SyncReport {
    /// The camera asked for the time (otherwise it was set anyway).
    pub time_requests: u32,
    pub location_requests: u32,
    pub locations_sent: u32,
}

/// A location fix to send to the camera for geotagging.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct GeoLocation {
    pub latitude: f64,
    pub longitude: f64,
    /// Metres above sea level.
    pub altitude: i32,
}

enum Backend {
    Phone {
        central: Arc<dyn BleCentralFfi>,
        joiner: Arc<dyn WifiJoinerFfi>,
    },
    Sim {
        ble: SimBle,
    },
}

#[derive(uniffi::Object)]
pub struct CompanionCore {
    backend: Backend,
    store: PathBuf,
    client_name: String,
    /// Set the camera's clock on every connection, not only when it asks.
    set_clock: AtomicBool,
}

/// Run `fut` on the core's runtime; if the caller goes away, abort it (its
/// resources clean up on drop).
async fn abortable<T: Send + 'static>(
    fut: impl Future<Output = Result<T, CameraError>> + Send + 'static,
) -> Result<T, CameraError> {
    struct AbortOnDrop(tokio::task::AbortHandle);
    impl Drop for AbortOnDrop {
        fn drop(&mut self) {
            self.0.abort();
        }
    }
    let task = rt::handle().spawn(fut);
    let _abort = AbortOnDrop(task.abort_handle());
    match task.await {
        Ok(r) => r,
        Err(e) if e.is_panic() => Err(CameraError::failed(
            "Internal error in the camera core. Please try again.",
        )),
        Err(_) => Err(CameraError::Cancelled {
            reason: "Stopped.".into(),
        }),
    }
}

fn saved(p: &fx_store::Pairing) -> SavedCamera {
    SavedCamera {
        address: p.address.clone(),
        model: p.model.clone(),
        firmware: p.firmware.clone(),
        wifi_ssid: p.wifi_ssid.clone(),
        client_name: p.client_name.clone(),
        paired_at: p.paired_at,
    }
}

impl CompanionCore {
    fn build(backend: Backend, store_dir: String, client_name: String) -> Arc<Self> {
        let name: String = client_name.trim().chars().take(CLIENT_NAME_MAX).collect();
        Arc::new(Self {
            backend,
            store: PathBuf::from(store_dir).join("pairings.json"),
            client_name: if name.is_empty() {
                "Android".into()
            } else {
                name
            },
            set_clock: AtomicBool::new(true),
        })
    }

    fn pairing(&self, address: Option<&str>) -> Result<fx_store::Pairing, CameraError> {
        fx_flow::find_pairing(&self.store, address).map_err(|e| CameraError::NotPaired {
            reason: format!("{e:#}"),
        })
    }

    /// BLE wake + Wi-Fi join + session, for `function`. Simulator: BLE wake only,
    /// then a simulated session.
    async fn open_session(
        self: Arc<Self>,
        address: Option<String>,
        function: WifiFunction,
        progress: ProgressSink,
    ) -> Result<(crate::camera::Session, Option<crate::wifi::NetworkLease>), CameraError> {
        let pairing = self.pairing(address.as_deref())?;
        progress.state(ConnectionState::WakingCamera);
        let mut say = progress.say_fn();
        match &self.backend {
            Backend::Phone { central, joiner } => {
                let joiner = FfiJoiner {
                    joiner: joiner.clone(),
                    progress: progress.clone(),
                };
                let (s, lease) = fx_flow::connect_wifi_with(
                    &FfiCentral(central.clone()),
                    &joiner,
                    &pairing,
                    Policy::default(),
                    function,
                    self.set_clock.load(Ordering::Relaxed),
                    &mut say,
                )
                .await
                .inspect_err(|_| progress.state(ConnectionState::Closed))?;
                Ok((s, Some(lease)))
            }
            Backend::Sim { ble } => {
                let set_clock = self.set_clock.load(Ordering::Relaxed);
                fx_flow::wake_wifi_with(
                    ble,
                    &pairing,
                    function,
                    fx_flow::WAKE_TIMEOUT,
                    set_clock,
                    &mut say,
                )
                .await
                .inspect_err(|_| progress.state(ConnectionState::Closed))?;
                progress.state(ConnectionState::JoiningWifi);
                progress.state(ConnectionState::OpeningSession);
                let mut s = fx_session::PtpSession::new(
                    fx_transport::AnyTransport::Sim(fx_transport::sim::SimCamera::wifi_gallery(
                        SIM_PHOTOS,
                    )),
                    Policy::default(),
                );
                s.open_fuji_wifi().await?;
                Ok((s, None))
            }
        }
    }
}

#[uniffi::export(async_runtime = "tokio")]
impl CompanionCore {
    /// The real thing: Kotlin's Bluetooth and Wi-Fi, pairings saved in `store_dir`
    /// (e.g. `context.filesDir`), registering with cameras as `client_name`
    /// (e.g. the phone's model; at most 26 characters are used).
    #[uniffi::constructor]
    pub fn new(
        central: Arc<dyn BleCentralFfi>,
        joiner: Arc<dyn WifiJoinerFfi>,
        store_dir: String,
        client_name: String,
    ) -> Arc<Self> {
        Self::build(Backend::Phone { central, joiner }, store_dir, client_name)
    }

    /// A simulated X-T200 for the emulator: it is always in pairing registration
    /// when you pair, and its card holds a couple of dozen photos.
    #[uniffi::constructor]
    pub fn simulated(store_dir: String) -> Arc<Self> {
        Self::build(
            Backend::Sim {
                ble: SimBle::in_pairing_mode(SIM_TOKEN),
            },
            store_dir,
            "Simulator".into(),
        )
    }

    /// Set the camera's clock from the phone on every connection (default), or
    /// only when the camera asks for the time.
    pub fn set_clock_on_connect(&self, on: bool) {
        self.set_clock.store(on, Ordering::Relaxed);
    }

    pub fn is_simulated(&self) -> bool {
        matches!(self.backend, Backend::Sim { .. })
    }

    pub fn saved_cameras(&self) -> Result<Vec<SavedCamera>, CameraError> {
        let store =
            Store::load_from(&self.store).map_err(|e| CameraError::failed(e.to_string()))?;
        Ok(store.pairings.iter().map(saved).collect())
    }

    /// Forget a pairing on the phone (the camera keeps its own until re-paired).
    pub fn forget(&self, address: String) -> Result<bool, CameraError> {
        let mut store =
            Store::load_from(&self.store).map_err(|e| CameraError::failed(e.to_string()))?;
        let removed = store.remove(&address);
        if removed {
            store
                .save()
                .map_err(|e| CameraError::failed(e.to_string()))?;
        }
        Ok(removed)
    }

    /// Pair with a camera showing Bluetooth SETTINGS → PAIRING REGISTRATION,
    /// scanning for up to `scan_seconds`, and save it. The camera then asks to set
    /// its clock from the phone: the user confirms with OK on the camera.
    pub async fn pair(
        self: Arc<Self>,
        scan_seconds: u32,
        progress: Option<Arc<dyn ProgressListener>>,
    ) -> Result<SavedCamera, CameraError> {
        let progress = ProgressSink::new(progress);
        abortable(async move {
            progress.state(ConnectionState::ConnectingBluetooth);
            let scan = Duration::from_secs(scan_seconds.clamp(3, 60) as u64);
            let mut say = progress.say_fn();
            let result = match &self.backend {
                Backend::Phone { central, .. } => {
                    let central = FfiCentral(central.clone());
                    fx_flow::pair(&central, &self.store, &self.client_name, scan, &mut say).await
                }
                Backend::Sim { ble } => {
                    ble.enter_pairing_mode();
                    fx_flow::pair(ble, &self.store, &self.client_name, scan, &mut say).await
                }
            };
            progress.state(ConnectionState::Closed);
            let p = result?;
            let saved_now = self.pairing(Some(&p.address))?;
            Ok(saved(&saved_now))
        })
        .await
    }

    /// Set the camera's clock from the phone (and send `location` if the camera
    /// asks for one). `address`: which saved camera, or the only one.
    pub async fn sync(
        self: Arc<Self>,
        address: Option<String>,
        location: Option<GeoLocation>,
        progress: Option<Arc<dyn ProgressListener>>,
    ) -> Result<SyncReport, CameraError> {
        let progress = ProgressSink::new(progress);
        abortable(async move {
            let pairing = self.pairing(address.as_deref())?;
            let loc = location.map(|l| (l.latitude, l.longitude, l.altitude));
            progress.state(ConnectionState::ConnectingBluetooth);
            let mut say = progress.say_fn();
            // Right after a Wi-Fi session the camera's Bluetooth can still be busy and
            // drop the first connection: try once more after a pause.
            let mut served = Err(anyhow::anyhow!("not tried"));
            for attempt in 0..2 {
                if attempt > 0 {
                    say("Trying again…");
                    tokio::time::sleep(SYNC_RETRY_PAUSE).await;
                }
                served = match &self.backend {
                    Backend::Phone { central, .. } => {
                        fx_flow::sync(&FfiCentral(central.clone()), &pairing, loc, &mut say).await
                    }
                    Backend::Sim { ble } => fx_flow::sync(ble, &pairing, loc, &mut say).await,
                };
                match &served {
                    Ok(_) => break,
                    Err(e) => {
                        tracing::warn!(attempt, error = %format!("{e:#}"), "clock sync failed")
                    }
                }
            }
            progress.state(ConnectionState::Closed);
            let served = served?;
            Ok(SyncReport {
                time_requests: served.time_requests,
                location_requests: served.geotag_requests,
                locations_sent: served.geotags_sent,
            })
        })
        .await
    }

    /// Connect over Wi-Fi to the camera's gallery (browse and import).
    pub async fn connect_gallery(
        self: Arc<Self>,
        address: Option<String>,
        progress: Option<Arc<dyn ProgressListener>>,
    ) -> Result<Arc<Camera>, CameraError> {
        let progress = ProgressSink::new(progress);
        abortable(async move {
            let (s, lease) = self
                .open_session(address, WifiFunction::ImportSelectedOnApp, progress.clone())
                .await?;
            Camera::enter_gallery(s, lease, &progress).await
        })
        .await
    }

    /// Connect over Wi-Fi for remote shooting with live view.
    pub async fn connect_remote(
        self: Arc<Self>,
        address: Option<String>,
        progress: Option<Arc<dyn ProgressListener>>,
    ) -> Result<Arc<LiveRemote>, CameraError> {
        let progress = ProgressSink::new(progress);
        abortable(async move {
            let (s, lease) = self
                .open_session(address, WifiFunction::LiveView, progress.clone())
                .await?;
            LiveRemote::start(s, lease, &progress).await
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::progress::tests::Recorder;

    fn store_dir(name: &str) -> String {
        let d =
            std::env::temp_dir().join(format!("fx-ffi-companion-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d.to_string_lossy().into_owned()
    }

    #[tokio::test(start_paused = true)]
    async fn simulated_pair_sync_connect_and_forget() {
        let dir = store_dir("sim");
        let c = CompanionCore::simulated(dir.clone());
        assert!(c.saved_cameras().unwrap().is_empty());
        assert!(matches!(
            c.clone().connect_gallery(None, None).await,
            Err(CameraError::NotPaired { .. })
        ));

        let rec = Arc::new(Recorder::default());
        let cam = c.clone().pair(5, Some(rec.clone())).await.unwrap();
        assert_eq!(cam.model, "X-T200");
        assert_eq!(cam.client_name, "Simulator");
        assert_eq!(c.saved_cameras().unwrap(), vec![cam.clone()]);
        assert!(!rec.steps.lock().unwrap().is_empty());

        let r = c
            .clone()
            .sync(
                None,
                Some(GeoLocation {
                    latitude: 12.97,
                    longitude: 77.59,
                    altitude: 900,
                }),
                None,
            )
            .await
            .unwrap();
        assert_eq!(r.time_requests, 1);

        let rec = Arc::new(Recorder::default());
        let gallery = c
            .clone()
            .connect_gallery(Some(cam.address.clone()), Some(rec.clone()))
            .await
            .unwrap();
        assert_eq!(gallery.photo_count(), SIM_PHOTOS);
        assert_eq!(
            *rec.states.lock().unwrap(),
            vec![
                ConnectionState::WakingCamera,
                ConnectionState::JoiningWifi,
                ConnectionState::OpeningSession,
                ConnectionState::AwaitingCameraOk,
                ConnectionState::Connected,
            ]
        );
        gallery.end_session().await;

        let remote = c.clone().connect_remote(None, None).await.unwrap();
        assert!(remote.next_frame().await.unwrap().state.is_some());
        remote.stop().await;

        assert!(c.forget(cam.address).unwrap());
        assert!(c.saved_cameras().unwrap().is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn a_cancelled_connect_reports_cancelled() {
        let dir = store_dir("cancel");
        let c = CompanionCore::simulated(dir.clone());
        c.clone().pair(5, None).await.unwrap();
        // Dropped straight away: the task is aborted, nothing is left running.
        let _ = tokio::time::timeout(Duration::ZERO, c.clone().connect_gallery(None, None)).await;
        // A later connect works.
        let g = c.clone().connect_gallery(None, None).await.unwrap();
        g.end_session().await;
        std::fs::remove_dir_all(dir).unwrap();
    }
}
