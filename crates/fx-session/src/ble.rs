//! The X-T200's Bluetooth LE protocol as the official app drives it
//! (spec/ble.md, "Official app protocol").
//!
//! Every write goes through [`fx_proto::policy::check_ble_write`], so only
//! characteristic/value shapes seen in captures can reach the camera.

use std::time::Duration;

use fx_proto::{
    ble::{fuji_characteristics as ch, printable, sig_characteristics as sig},
    ble_payload::{self as p, BleDateTime, GeoFix, PairingToken, WifiFunction},
    policy::{Blocked, check_ble_write},
};
use fx_transport::ble::{BleError, BleLink, Notifications, WriteKind};

/// Value of a `FujiTimeRequest` / `FujiGeotagRequest` notification asking for data.
const REQUEST: [u8; 2] = [0x01, 0x00];

#[derive(Debug, thiserror::Error)]
pub enum BleSessionError {
    #[error(transparent)]
    Ble(#[from] BleError),
    #[error("blocked by safety policy: {0}")]
    Blocked(#[from] Blocked),
    #[error("camera did not report {0} within {1:?}")]
    Timeout(&'static str, Duration),
    #[error("unexpected value from camera: {0}")]
    Protocol(String),
}

/// The camera's notification channels, subscribed in the app's order.
/// Dropping this ends the subscriptions.
pub struct CameraEvents {
    pub function_status: Notifications,
    pub time_request: Notifications,
    pub geotag_request: Notifications,
    _others: Vec<Notifications>,
}

/// What [`CameraBle::serve_requests`] did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Served {
    pub time_requests: u32,
    pub geotag_requests: u32,
    pub geotags_sent: u32,
}

/// A connected camera, spoken to over a [`BleLink`].
pub struct CameraBle<L: BleLink> {
    link: L,
}

impl<L: BleLink> CameraBle<L> {
    pub fn new(link: L) -> Self {
        Self { link }
    }

    pub fn link(&self) -> &L {
        &self.link
    }

    pub fn into_inner(self) -> L {
        self.link
    }

    async fn write(&self, characteristic: u128, data: &[u8]) -> Result<(), BleSessionError> {
        check_ble_write(characteristic, data)?;
        self.link
            .write(characteristic, data, WriteKind::WithResponse)
            .await?;
        Ok(())
    }

    /// Present the pairing token and client name. This must be the first thing on
    /// every connection: before it, the camera answers vendor reads with ATT 0x0E
    /// and disconnects. The order matches the app: token, name, `eb41`.
    pub async fn register(
        &self,
        token: PairingToken,
        client_name: &str,
    ) -> Result<(), BleSessionError> {
        self.write(ch::FUJI_PAIRING_TOKEN, &token.0).await?;
        self.write(ch::FUJI_PAIRING_CLIENT_NAME, &p::client_name(client_name))
            .await?;
        self.write(ch::FUJI_PAIRING_EB41, &p::PAIRING_EB41_VALUE)
            .await?;
        Ok(())
    }

    /// The camera's Wi-Fi access point name (the AP is open; no password).
    pub async fn wifi_ssid(&self) -> Result<String, BleSessionError> {
        self.read_text(ch::FUJI_WIFI_SSID, "Wi-Fi SSID").await
    }

    /// The GAP device name, e.g. `X-T200` (use this to identify the body; see `fx-model`).
    pub async fn model(&self) -> Result<String, BleSessionError> {
        self.read_text(sig::DEVICE_NAME, "device name").await
    }

    pub async fn firmware(&self) -> Result<String, BleSessionError> {
        self.read_text(sig::FIRMWARE_REVISION, "firmware revision")
            .await
    }

    async fn read_text(&self, characteristic: u128, what: &str) -> Result<String, BleSessionError> {
        let raw = self.link.read(characteristic).await?;
        printable(&raw)
            .ok_or_else(|| BleSessionError::Protocol(format!("{what} is not text: {raw:02x?}")))
    }

    /// Subscribe to the camera's notifications in the order the app does
    /// (spec/ble.md step 11). The camera starts asking for time/location after this.
    pub async fn subscribe_events(&self) -> Result<CameraEvents, BleSessionError> {
        let function_status = self.link.subscribe(ch::FUJI_FUNCTION_STATUS).await?;
        let bd17 = self.link.subscribe(ch::FUJI_NOTIFY_BD17).await?;
        let time_request = self.link.subscribe(ch::FUJI_TIME_REQUEST).await?;
        let geotag_request = self.link.subscribe(ch::FUJI_GEOTAG_REQUEST).await?;
        let e049 = self.link.subscribe(ch::FUJI_NOTIFY_049E).await?;
        Ok(CameraEvents {
            function_status,
            time_request,
            geotag_request,
            _others: vec![bd17, e049],
        })
    }

    /// Answer the camera's time (and, if `location` is given, location) requests for
    /// at most `window`, as the app does. Once a time request has been answered, stop
    /// after `quiet` without further notifications. If the camera asked for nothing,
    /// the time is written once anyway when `always_set_time` is true.
    pub async fn serve_requests(
        &self,
        events: &mut CameraEvents,
        local_now: &(dyn Fn() -> BleDateTime + Sync),
        location: Option<&(dyn Fn() -> GeoFix + Sync)>,
        window: Duration,
        quiet: Duration,
        always_set_time: bool,
    ) -> Result<Served, BleSessionError> {
        let mut served = Served::default();
        let deadline = tokio::time::Instant::now() + window;
        let mut stop = deadline;
        loop {
            tokio::select! {
                _ = tokio::time::sleep_until(stop) => break,
                v = events.time_request.recv() => match v {
                    Some(v) if v == REQUEST => {
                        self.set_time(local_now()).await?;
                        served.time_requests += 1;
                    }
                    Some(v) => tracing::debug!(value = ?v, "time request value"),
                    None => break,
                },
                v = events.geotag_request.recv() => match v {
                    Some(v) if v == REQUEST => {
                        served.geotag_requests += 1;
                        if let Some(loc) = location {
                            self.set_location(loc()).await?;
                            served.geotags_sent += 1;
                        }
                    }
                    Some(v) => tracing::debug!(value = ?v, "geotag request value"),
                    None => break,
                },
            }
            if served.time_requests > 0 {
                stop = deadline.min(tokio::time::Instant::now() + quiet);
            }
        }
        if served.time_requests == 0 && always_set_time {
            tracing::info!("camera did not ask for the time; setting it anyway");
            self.set_time(local_now()).await?;
        }
        Ok(served)
    }

    /// Set the camera clock (local time). Prefer [`Self::serve_requests`]: the camera
    /// expects the time in answer to its own request (spec/ble.md).
    pub async fn set_time(&self, local: BleDateTime) -> Result<(), BleSessionError> {
        self.write(ch::FUJI_TIME_SET, &local.encode()).await
    }

    pub async fn set_location(&self, fix: GeoFix) -> Result<(), BleSessionError> {
        self.write(ch::FUJI_GEOTAG_SET, &fix.encode()).await
    }

    /// Remote Release: [`SHUTTER_CMD`](fx_proto::ble_payload::SHUTTER_CMD), then
    /// `action`. A [`ShutterAction::Press`] or `Focus` holds until a `Release`.
    pub async fn shutter(
        &self,
        action: fx_proto::ble_payload::ShutterAction,
    ) -> Result<(), BleSessionError> {
        self.write(ch::FUJI_SHUTTER_7FCF, &fx_proto::ble_payload::SHUTTER_CMD)
            .await?;
        self.write(ch::FUJI_SHUTTER_7FCF, &action.encode()).await
    }

    /// The app's keep-alive: a SerialNumber read every 5 s while connected.
    pub async fn keepalive(&self) -> Result<(), BleSessionError> {
        self.link.read(sig::SERIAL_NUMBER).await?;
        Ok(())
    }

    /// Ask the camera to start `function` on Wi-Fi and wait until it reports ready.
    /// Afterwards the client leaves BLE and joins the camera's open AP.
    pub async fn start_wifi(
        &self,
        events: &mut CameraEvents,
        function: WifiFunction,
        timeout: Duration,
    ) -> Result<(), BleSessionError> {
        self.write(ch::FUJI_FUNCTION_REQUEST, &function.encode())
            .await?;
        let wait = async {
            while let Some(v) = events.function_status.recv().await {
                tracing::debug!(value = ?v, "function status");
                if v == p::FUNCTION_READY {
                    return true;
                }
            }
            false
        };
        match tokio::time::timeout(timeout, wait).await {
            Ok(true) => Ok(()),
            Ok(false) => Err(BleSessionError::Protocol(
                "status subscription ended".into(),
            )),
            Err(_) => {
                // No new indication: if Wi-Fi is already up from an earlier request, the
                // status reads "ready" and the camera keeps its AP running.
                match self.link.read(ch::FUJI_FUNCTION_STATUS).await {
                    Ok(v) if v == p::FUNCTION_READY => {
                        tracing::info!("no new ready indication, but Wi-Fi is already active");
                        Ok(())
                    }
                    _ => Err(BleSessionError::Timeout("Wi-Fi ready", timeout)),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    /// Records writes and answers like the camera did in the captures.
    #[derive(Default)]
    struct FakeCamera {
        writes: Mutex<Vec<(u128, Vec<u8>)>>,
        registered: Mutex<bool>,
        subs: Mutex<HashMap<u128, tokio::sync::mpsc::Sender<Vec<u8>>>>,
        sub_order: Mutex<Vec<u128>>,
        never_ready: bool,
        already_on: bool,
        asks_geotag: bool,
        silent: bool,
    }

    impl FakeCamera {
        fn notify(&self, c: u128, v: &[u8]) {
            if let Some(tx) = self.subs.lock().unwrap().get(&c) {
                tx.try_send(v.to_vec()).unwrap();
            }
        }
    }

    impl BleLink for FakeCamera {
        async fn read(&self, c: u128) -> Result<Vec<u8>, BleError> {
            let padded = |s: &str| {
                let mut v = s.as_bytes().to_vec();
                v.resize(30, 0);
                v
            };
            match c {
                sig::DEVICE_NAME => Ok(b"X-T200\0".to_vec()),
                sig::FIRMWARE_REVISION => Ok(padded("1.16")),
                sig::SERIAL_NUMBER => Ok(padded("0000")),
                ch::FUJI_WIFI_SSID if *self.registered.lock().unwrap() => {
                    Ok(padded("FUJIFILM-X-T200-0000"))
                }
                ch::FUJI_FUNCTION_STATUS if self.already_on => Ok(p::FUNCTION_READY.to_vec()),
                ch::FUJI_FUNCTION_STATUS => Ok(vec![0, 0]),
                _ => Err(BleError::Stack("ATT error: 0x0e".into())),
            }
        }

        async fn write(&self, c: u128, data: &[u8], _: WriteKind) -> Result<(), BleError> {
            self.writes.lock().unwrap().push((c, data.to_vec()));
            if c == ch::FUJI_PAIRING_TOKEN {
                *self.registered.lock().unwrap() = true;
            }
            if c == ch::FUJI_FUNCTION_REQUEST && !self.never_ready {
                self.notify(ch::FUJI_FUNCTION_STATUS, &[0x00, 0x00]);
                self.notify(ch::FUJI_FUNCTION_STATUS, &p::FUNCTION_READY);
            }
            Ok(())
        }

        async fn subscribe(&self, c: u128) -> Result<Notifications, BleError> {
            let (tx, rx) = tokio::sync::mpsc::channel(8);
            self.subs.lock().unwrap().insert(c, tx);
            self.sub_order.lock().unwrap().push(c);
            // Like the camera: once the request channels are enabled it asks.
            if c == ch::FUJI_TIME_REQUEST && !self.silent {
                self.notify(c, &REQUEST);
            }
            if c == ch::FUJI_GEOTAG_REQUEST && self.asks_geotag {
                self.notify(c, &REQUEST);
            }
            Ok(rx)
        }

        fn describe(&self) -> String {
            "fake".into()
        }
    }

    const TOKEN: PairingToken = PairingToken([0xa1, 0xb2, 0xc3, 0xd4]);
    const T: BleDateTime = BleDateTime {
        year: 2026,
        month: 10,
        day: 17,
        hour: 21,
        minute: 1,
        second: 48,
    };

    const MS20: Duration = Duration::from_millis(20);
    const MS50: Duration = Duration::from_millis(50);

    fn now() -> BleDateTime {
        T
    }

    fn writes_to(cam: &CameraBle<FakeCamera>, c: u128) -> usize {
        cam.link()
            .writes
            .lock()
            .unwrap()
            .iter()
            .filter(|(w, _)| *w == c)
            .count()
    }

    #[tokio::test]
    async fn register_follows_the_app_sequence() {
        let cam = CameraBle::new(FakeCamera::default());
        assert!(
            cam.wifi_ssid().await.is_err(),
            "vendor reads fail before registration"
        );
        cam.register(TOKEN, "laptop").await.unwrap();
        let w = cam.link().writes.lock().unwrap().clone();
        assert_eq!(
            w,
            vec![
                (ch::FUJI_PAIRING_TOKEN, vec![0xa1, 0xb2, 0xc3, 0xd4]),
                (ch::FUJI_PAIRING_CLIENT_NAME, b"laptop\0".to_vec()),
                (ch::FUJI_PAIRING_EB41, vec![0x02, 0x00]),
            ]
        );
        assert_eq!(cam.wifi_ssid().await.unwrap(), "FUJIFILM-X-T200-0000");
        assert_eq!(cam.model().await.unwrap(), "X-T200");
        assert_eq!(cam.firmware().await.unwrap(), "1.16");
    }

    #[tokio::test]
    async fn subscribes_in_app_order_and_answers_time_request() {
        let cam = CameraBle::new(FakeCamera::default());
        cam.register(TOKEN, "laptop").await.unwrap();
        let mut ev = cam.subscribe_events().await.unwrap();
        assert_eq!(
            *cam.link().sub_order.lock().unwrap(),
            vec![
                ch::FUJI_FUNCTION_STATUS,
                ch::FUJI_NOTIFY_BD17,
                ch::FUJI_TIME_REQUEST,
                ch::FUJI_GEOTAG_REQUEST,
                ch::FUJI_NOTIFY_049E
            ]
        );
        let served = cam
            .serve_requests(&mut ev, &now, None, MS50, MS50, true)
            .await
            .unwrap();
        assert_eq!(
            served,
            Served {
                time_requests: 1,
                geotag_requests: 0,
                geotags_sent: 0
            }
        );
        assert_eq!(
            writes_to(&cam, ch::FUJI_TIME_SET),
            1,
            "answered once, no extra unprompted write"
        );
        let w = cam.link().writes.lock().unwrap().clone();
        assert_eq!(
            w.last().unwrap(),
            &(
                ch::FUJI_TIME_SET,
                vec![0xea, 0x07, 0x0a, 0x11, 0x15, 0x01, 0x30]
            )
        );
    }

    #[tokio::test]
    async fn answers_geotag_only_with_a_location() {
        let fix = || GeoFix::new(1.5, -2.5, 10, T).unwrap();
        let cam = CameraBle::new(FakeCamera {
            asks_geotag: true,
            ..Default::default()
        });
        let mut ev = cam.subscribe_events().await.unwrap();
        let s = cam
            .serve_requests(&mut ev, &now, Some(&fix), MS50, MS50, true)
            .await
            .unwrap();
        assert_eq!((s.geotag_requests, s.geotags_sent), (1, 1));
        assert_eq!(writes_to(&cam, ch::FUJI_GEOTAG_SET), 1);

        let cam = CameraBle::new(FakeCamera {
            asks_geotag: true,
            ..Default::default()
        });
        let mut ev = cam.subscribe_events().await.unwrap();
        let s = cam
            .serve_requests(&mut ev, &now, None, MS50, MS50, true)
            .await
            .unwrap();
        assert_eq!((s.geotag_requests, s.geotags_sent), (1, 0));
        assert_eq!(writes_to(&cam, ch::FUJI_GEOTAG_SET), 0);
    }

    #[tokio::test]
    async fn sets_time_unprompted_only_when_asked_to() {
        let cam = CameraBle::new(FakeCamera {
            silent: true,
            ..Default::default()
        });
        let mut ev = cam.subscribe_events().await.unwrap();
        cam.serve_requests(&mut ev, &now, None, MS20, MS20, false)
            .await
            .unwrap();
        assert_eq!(writes_to(&cam, ch::FUJI_TIME_SET), 0);
        cam.serve_requests(&mut ev, &now, None, MS20, MS20, true)
            .await
            .unwrap();
        assert_eq!(writes_to(&cam, ch::FUJI_TIME_SET), 1);
    }

    #[tokio::test]
    async fn stops_early_once_answered_and_quiet() {
        let cam = CameraBle::new(FakeCamera::default());
        let mut ev = cam.subscribe_events().await.unwrap();
        let started = std::time::Instant::now();
        let served = cam
            .serve_requests(&mut ev, &now, None, Duration::from_secs(5), MS50, true)
            .await
            .unwrap();
        assert_eq!(served.time_requests, 1);
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "{:?}",
            started.elapsed()
        );

        // A second request inside the quiet period is still answered.
        let cam = CameraBle::new(FakeCamera::default());
        let mut ev = cam.subscribe_events().await.unwrap();
        let again = async {
            tokio::time::sleep(MS20).await;
            cam.link().notify(ch::FUJI_TIME_REQUEST, &REQUEST);
        };
        let (served, ()) = tokio::join!(
            cam.serve_requests(&mut ev, &now, None, Duration::from_secs(5), MS50 * 2, true),
            again
        );
        assert_eq!(served.unwrap().time_requests, 2);

        // Without a request it waits the whole window.
        let cam = CameraBle::new(FakeCamera {
            silent: true,
            ..Default::default()
        });
        let mut ev = cam.subscribe_events().await.unwrap();
        let started = std::time::Instant::now();
        cam.serve_requests(&mut ev, &now, None, Duration::from_millis(200), MS20, false)
            .await
            .unwrap();
        assert!(started.elapsed() >= Duration::from_millis(200));
    }

    #[tokio::test]
    async fn wifi_request_waits_for_ready() {
        let cam = CameraBle::new(FakeCamera::default());
        let mut ev = cam.subscribe_events().await.unwrap();
        cam.start_wifi(
            &mut ev,
            WifiFunction::ImportSelectedOnApp,
            Duration::from_secs(1),
        )
        .await
        .unwrap();
        assert_eq!(writes_to(&cam, ch::FUJI_FUNCTION_REQUEST), 1);

        let cam = CameraBle::new(FakeCamera {
            never_ready: true,
            ..Default::default()
        });
        let mut ev = cam.subscribe_events().await.unwrap();
        let err = cam
            .start_wifi(&mut ev, WifiFunction::LiveView, Duration::from_millis(50))
            .await
            .unwrap_err();
        assert!(matches!(err, BleSessionError::Timeout(..)), "{err}");

        // Already in Wi-Fi mode: no new indication, but the status reads "ready".
        let cam = CameraBle::new(FakeCamera {
            never_ready: true,
            already_on: true,
            ..Default::default()
        });
        let mut ev = cam.subscribe_events().await.unwrap();
        cam.start_wifi(
            &mut ev,
            WifiFunction::ImportSelectedOnApp,
            Duration::from_millis(50),
        )
        .await
        .unwrap();
    }
}
