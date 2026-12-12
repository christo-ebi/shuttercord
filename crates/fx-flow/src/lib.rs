//! Camera flows shared by every app: pair, sync the clock, wake the camera's Wi-Fi,
//! and connect a PTP session over it (spec/ble.md, spec/wifi.md).
//!
//! The flows only sequence `fx-session` steps. They never open anything themselves:
//! the platform hands them a [`BleCentral`] (BlueZ on Linux, `BluetoothGatt` on
//! Android) and a [`WifiJoiner`] (NetworkManager on Linux, `WifiNetworkSpecifier`
//! on Android). Progress goes to a [`Say`] callback so a CLI can print it and a GUI
//! can show it.

pub mod clock;
pub mod geotag;

use std::{
    future::Future,
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use fx_proto::{
    ble_payload::{GeoFix, PairingToken, WifiFunction},
    policy::Policy,
};
use fx_session::{CameraBle, PtpSession, Served};
use fx_store::{Pairing, Store};
use fx_transport::{
    AnyTransport, TransportError,
    ble::BleCentral,
    ptpip::{CAMERA_IP, PtpIpTransport},
    tcp::NetRoute,
};

/// Progress callback: one human-readable line per step.
pub type Say<'a> = &'a mut (dyn FnMut(&str) + Send);

/// How long to stay connected answering the camera's time/location requests. The
/// camera asks right after the subscriptions (spec/ble.md).
pub const SERVE_WINDOW: Duration = Duration::from_secs(5);
/// Silence after an answered request that ends the window early. The camera asked
/// twice during pairing, so leave it room for a second request.
const SERVE_QUIET: Duration = Duration::from_millis(1500);
/// A Bluetooth connect that fails faster than this was refused, not timed out.
const BUSY_REFUSAL: Duration = Duration::from_secs(3);
/// Pause before connecting again after a refusal.
const BUSY_RETRY_PAUSE: Duration = Duration::from_secs(2);
/// How long the camera gets to bring its Wi-Fi up after a BLE function request.
pub const WAKE_TIMEOUT: Duration = Duration::from_secs(20);

/// Joins the camera's open access point and keeps the phone/computer on it.
pub trait WifiJoiner: Send + Sync {
    type Joined: JoinedNetwork;
    /// Join the open network `ssid`. Dropping (or releasing) the result leaves it
    /// and puts the device back on its previous network.
    fn join(&self, ssid: &str) -> impl Future<Output = Result<Self::Joined>> + Send;
}

/// A joined camera network: sockets reach the camera through [`route`](Self::route).
pub trait JoinedNetwork: Send {
    fn route(&self) -> NetRoute;
}

/// Logs how long each connection step took, for tuning against the real camera.
struct Steps {
    start: Instant,
    last: Instant,
}

impl Steps {
    fn new() -> Self {
        let now = Instant::now();
        Self {
            start: now,
            last: now,
        }
    }

    fn done(&mut self, step: &str) {
        let now = Instant::now();
        tracing::info!(
            step,
            secs = format!("{:.2}", (now - self.last).as_secs_f32()),
            total = format!("{:.2}", (now - self.start).as_secs_f32()),
            "connect timing"
        );
        self.last = now;
    }
}

/// Result of a successful [`pair`].
#[derive(Debug, Clone)]
pub struct Paired {
    pub address: String,
    pub client_name: String,
    pub model: String,
    pub firmware: String,
    pub wifi_ssid: String,
    pub served: Served,
}

/// Pair with a camera showing PAIRING REGISTRATION and save the pairing to `store`.
/// The camera keeps one pairing destination, so this can replace a phone.
pub async fn pair<C: BleCentral>(
    central: &C,
    store: &Path,
    client_name: &str,
    scan: Duration,
    say: Say<'_>,
) -> Result<Paired> {
    say(&format!(
        "Looking for a camera in PAIRING REGISTRATION ({} s)…",
        scan.as_secs()
    ));
    let found = central.scan(scan).await?;
    let mut candidates: Vec<_> = found
        .iter()
        .filter_map(|d| Some((d, PairingToken::from_advert(d.fujifilm.as_deref()?)?)))
        .collect();
    candidates.sort_by_key(|(d, _)| std::cmp::Reverse(d.rssi));
    let Some((dev, token)) = candidates.first().copied() else {
        bail!(
            "no camera in pairing registration found. On the camera open Bluetooth SETTINGS → \
             PAIRING REGISTRATION, keep it on that screen, and try again"
        );
    };
    if candidates.len() > 1 {
        say(&format!(
            "{} cameras are in pairing registration; using the strongest signal.",
            candidates.len()
        ));
    }
    say(&format!(
        "Pairing with {} ({}) as {client_name:?}…",
        dev.name.as_deref().unwrap_or("camera"),
        dev.address
    ));

    let cam = CameraBle::new(central.connect(&dev.address).await?);
    let result = async {
        cam.register(token, client_name).await?;
        let model = cam.model().await?;
        let firmware = cam.firmware().await?;
        let ssid = cam.wifi_ssid().await?;
        // Like the app: subscribe, then answer the camera's own time request. Writing the
        // time unprompted makes the pairing screen report a date/time failure.
        let mut events = cam.subscribe_events().await?;
        let served = cam
            .serve_requests(
                &mut events,
                &clock::local_now,
                None,
                SERVE_WINDOW,
                SERVE_QUIET,
                true,
            )
            .await?;
        anyhow::Ok((model, firmware, ssid, served))
    }
    .await;
    central.disconnect(cam.into_inner()).await;
    let (model, firmware, ssid, served) = result?;

    let mut saved = Store::load_from(store)?;
    let paired_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    saved.upsert(Pairing::new(
        &dev.address,
        token,
        client_name,
        &model,
        &firmware,
        &ssid,
        paired_at,
    ));
    saved.save()?;
    if fx_model::by_ble_gap_name(&model).is_none() {
        say(&format!(
            "Note: {model:?} is not a model this tool knows; only the X-T200 has been tested."
        ));
    }
    Ok(Paired {
        address: dev.address.clone(),
        client_name: client_name.to_string(),
        model,
        firmware,
        wifi_ssid: ssid,
        served,
    })
}

/// The saved pairing for `address`, or the only one if `address` is `None`.
pub fn find_pairing(store: &Path, address: Option<&str>) -> Result<Pairing> {
    let saved = Store::load_from(store)?;
    match saved.find(address) {
        Some(p) => Ok(p.clone()),
        None if saved.pairings.is_empty() => bail!("no saved pairing; pair with the camera first"),
        None if address.is_none() => bail!("several saved pairings; pick one by address"),
        None => bail!("no saved pairing for {}", address.unwrap_or_default()),
    }
}

/// Connect to a saved camera and present its token.
pub async fn connect_paired<C: BleCentral>(
    central: &C,
    pairing: &Pairing,
    say: Say<'_>,
) -> Result<CameraBle<C::Link>> {
    let token = pairing
        .token()
        .context("saved pairing has an invalid token; pair again")?;
    say(&format!(
        "Connecting to {} ({})…",
        pairing.model, pairing.address
    ));
    let started = Instant::now();
    let link = match central.connect(&pairing.address).await {
        Ok(link) => link,
        // Refused straight away: the camera's Bluetooth is busy (e.g. just after a
        // Wi-Fi session). A camera that is off or away fails slowly instead, so
        // that is not retried.
        Err(e) if started.elapsed() < BUSY_REFUSAL => {
            tracing::warn!(error = %e, "Bluetooth connect refused at once; retrying");
            say("The camera's Bluetooth is busy; trying again…");
            tokio::time::sleep(BUSY_RETRY_PAUSE).await;
            central.connect(&pairing.address).await?
        }
        Err(e) => return Err(e.into()),
    };
    let cam = CameraBle::new(link);
    tracing::info!(
        secs = format!("{:.2}", started.elapsed().as_secs_f32()),
        "Bluetooth connected"
    );
    if let Err(e) = cam.register(token, &pairing.client_name).await {
        central.disconnect(cam.into_inner()).await;
        return Err(anyhow::Error::new(e).context(
            "the camera rejected the saved pairing; it may have been paired with another device since. \
             Pair again",
        ));
    }
    Ok(cam)
}

/// Answer the camera's time (and location) requests, writing the time anyway if it
/// doesn't ask. `location` is (latitude, longitude, altitude m).
pub async fn sync<C: BleCentral>(
    central: &C,
    pairing: &Pairing,
    location: Option<(f64, f64, i32)>,
    say: Say<'_>,
) -> Result<Served> {
    if let Some((lat, lon, alt)) = location {
        GeoFix::new(lat, lon, alt, clock::utc_now())
            .context("latitude must be within ±90 and longitude within ±180")?;
    }
    let cam = connect_paired(central, pairing, say).await?;
    let result = async {
        let mut events = cam.subscribe_events().await?;
        let fix = location.map(|(lat, lon, alt)| {
            move || GeoFix::new(lat, lon, alt, clock::utc_now()).expect("validated")
        });
        let served = cam
            .serve_requests(
                &mut events,
                &clock::local_now,
                fix.as_ref().map(|f| f as &(dyn Fn() -> GeoFix + Sync)),
                SERVE_WINDOW,
                SERVE_QUIET,
                true,
            )
            .await?;
        anyhow::Ok(served)
    }
    .await;
    central.disconnect(cam.into_inner()).await;
    result
}

/// Over BLE: register, answer any time request, ask for `function`, wait for
/// "ready". Returns the camera's (open) Wi-Fi SSID.
pub async fn wake_wifi<C: BleCentral>(
    central: &C,
    pairing: &Pairing,
    function: WifiFunction,
    timeout: Duration,
    say: Say<'_>,
) -> Result<String> {
    wake_wifi_with(central, pairing, function, timeout, false, say).await
}

/// The camera never answered over Bluetooth: off, asleep (its screen dark) or out of range.
pub const UNREACHABLE: &str = "the camera didn't answer over Bluetooth. Is it on and awake? Half-press the shutter to wake it, then try again";

/// A connection that timed out or found no device, rather than one the camera refused.
fn unreachable(e: &anyhow::Error) -> bool {
    e.chain().any(|c| {
        matches!(
            c.downcast_ref::<fx_transport::ble::BleError>(),
            Some(
                fx_transport::ble::BleError::Timeout(_)
                    | fx_transport::ble::BleError::DeviceNotFound(_)
            )
        )
    })
}

/// [`wake_wifi`], and with `set_clock` the camera's clock is set from the phone
/// even if the camera doesn't ask for the time.
pub async fn wake_wifi_with<C: BleCentral>(
    central: &C,
    pairing: &Pairing,
    function: WifiFunction,
    timeout: Duration,
    set_clock: bool,
    say: Say<'_>,
) -> Result<String> {
    let mut steps = Steps::new();
    let cam = match connect_paired(central, pairing, say).await {
        Ok(cam) => cam,
        Err(e) if unreachable(&e) => return Err(e.context(UNREACHABLE)),
        Err(e) => return Err(e),
    };
    steps.done("BLE connect + register");
    let result = async {
        let ssid = cam.wifi_ssid().await?;
        let mut events = cam.subscribe_events().await?;
        // Answer any time request first, as the app does, without forcing a write.
        let served = cam
            .serve_requests(
                &mut events,
                &clock::local_now,
                None,
                Duration::from_secs(2),
                Duration::from_millis(400),
                set_clock,
            )
            .await?;
        if served.time_requests > 0 {
            say("Camera asked for the time; clock synced.");
        } else if set_clock {
            say("Camera clock set from the phone.");
        }
        steps.done("time requests served");
        say(&format!("Asking the camera to start Wi-Fi ({function:?})…"));
        cam.start_wifi(&mut events, function, timeout).await?;
        steps.done("Wi-Fi ready over BLE");
        anyhow::Ok(ssid)
    }
    .await;
    central.disconnect(cam.into_inner()).await;
    result
}

/// Wake the camera's Wi-Fi over BLE for `function`, join its open AP, do Fuji's
/// init and open a PTP session (spec/wifi.md). The returned network keeps the
/// device on the camera's AP until it is dropped.
pub async fn connect_wifi<C: BleCentral, W: WifiJoiner>(
    central: &C,
    joiner: &W,
    pairing: &Pairing,
    policy: Policy,
    function: WifiFunction,
    say: Say<'_>,
) -> Result<(PtpSession<AnyTransport>, W::Joined)> {
    connect_wifi_with(central, joiner, pairing, policy, function, false, say).await
}

/// [`connect_wifi`], setting the camera's clock on the way when `set_clock`
/// (see [`wake_wifi_with`]).
pub async fn connect_wifi_with<C: BleCentral, W: WifiJoiner>(
    central: &C,
    joiner: &W,
    pairing: &Pairing,
    policy: Policy,
    function: WifiFunction,
    set_clock: bool,
    say: Say<'_>,
) -> Result<(PtpSession<AnyTransport>, W::Joined)> {
    let mut steps = Steps::new();
    let ssid = match wake_wifi_with(central, pairing, function, WAKE_TIMEOUT, set_clock, say).await
    {
        Ok(ssid) => ssid,
        // Nothing answered: the hint about the camera's screen would mislead.
        Err(e) if e.chain().any(|c| c.to_string() == UNREACHABLE) => return Err(e),
        Err(e) => {
            return Err(e.context(
                "camera did not start Wi-Fi; if it shows an error, press BACK until the shooting screen and retry",
            ));
        }
    };
    steps.done("BLE wake");

    say(&format!("Joining {ssid:?}…"));
    let joined = joiner.join(&ssid).await?;
    let route = joined.route();
    steps.done("AP visible + joined");

    // The command port opens a moment after the AP comes up.
    let mut last = None;
    for _ in 0..15 {
        match PtpIpTransport::connect(CAMERA_IP, &route, &pairing.client_name).await {
            Err(TransportError::Io(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => {
                last = Some(e);
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            Err(e) => return Err(e.into()),
            Ok((transport, ack)) => {
                tracing::info!(camera = %ack.camera_name, "Wi-Fi init accepted");
                steps.done("init accepted");
                let mut s = PtpSession::new(AnyTransport::Wifi(transport), policy);
                s.open_fuji_wifi()
                    .await
                    .context("opening a PTP session over Wi-Fi")?;
                steps.done("session open");
                return Ok((s, joined));
            }
        }
    }
    Err(anyhow::anyhow!(
        "camera command port never opened: {last:?}"
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fx_proto::ble::fuji_characteristics as ch;
    use fx_transport::sim_ble::{SIM_ADDRESS, SIM_SSID, SimBle};

    const TOKEN: [u8; 4] = [0xa1, 0xb2, 0xc3, 0xd4];

    fn temp_store(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("fx-flow-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("pairings.json")
    }

    fn quiet() -> impl FnMut(&str) + Send {
        |_: &str| {}
    }

    #[tokio::test(start_paused = true)]
    async fn pair_saves_then_sync_and_wake_use_the_pairing() {
        let store = temp_store("pair");
        let cam = SimBle::in_pairing_mode(TOKEN);
        let p = pair(&cam, &store, "phone", Duration::from_secs(5), &mut quiet())
            .await
            .unwrap();
        assert_eq!(
            (p.address.as_str(), p.model.as_str(), p.firmware.as_str()),
            (SIM_ADDRESS, "X-T200", "1.16")
        );
        assert_eq!(p.wifi_ssid, SIM_SSID);
        assert_eq!(p.served.time_requests, 1);
        assert!(!cam.pairing_mode(), "registration ends pairing mode");

        let saved = find_pairing(&store, None).unwrap();
        assert_eq!(saved.token().map(|t| t.0), Some(TOKEN));
        assert_eq!(saved.client_name, "phone");

        let before = cam.writes_to(ch::FUJI_TIME_SET).len();
        let served = sync(&cam, &saved, Some((12.97, 77.59, 900)), &mut quiet())
            .await
            .unwrap();
        assert_eq!(served.time_requests, 1);
        assert_eq!(cam.writes_to(ch::FUJI_TIME_SET).len(), before + 1);

        let ssid = wake_wifi(
            &cam,
            &saved,
            WifiFunction::LiveView,
            Duration::from_secs(5),
            &mut quiet(),
        )
        .await
        .unwrap();
        assert_eq!(ssid, SIM_SSID);
        assert_eq!(cam.wifi_requests(), 1);
        std::fs::remove_dir_all(store.parent().unwrap()).unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn no_camera_in_pairing_mode_explains_what_to_do() {
        let cam = SimBle::paired_with([9, 9, 9, 9]);
        let e = pair(
            &cam,
            &temp_store("none"),
            "phone",
            Duration::from_secs(1),
            &mut quiet(),
        )
        .await
        .unwrap_err();
        assert!(e.to_string().contains("PAIRING REGISTRATION"), "{e}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_stale_pairing_is_rejected_with_a_hint() {
        let store = temp_store("stale");
        pair(
            &SimBle::in_pairing_mode(TOKEN),
            &store,
            "phone",
            Duration::from_secs(1),
            &mut quiet(),
        )
        .await
        .unwrap();
        let saved = find_pairing(&store, None).unwrap();
        // The camera has since been paired with another device.
        let cam = SimBle::paired_with([1, 2, 3, 4]);
        let e = connect_paired(&cam, &saved, &mut quiet())
            .await
            .err()
            .unwrap();
        assert!(format!("{e:#}").contains("Pair again"), "{e:#}");
        std::fs::remove_dir_all(store.parent().unwrap()).unwrap();
    }

    #[tokio::test(start_paused = true)]
    async fn wifi_that_never_comes_up_times_out() {
        let mut cam = SimBle::paired_with(TOKEN);
        cam.never_ready = true;
        let pairing = Pairing::new(
            SIM_ADDRESS,
            PairingToken(TOKEN),
            "phone",
            "X-T200",
            "1.16",
            SIM_SSID,
            0,
        );
        let e = wake_wifi(
            &cam,
            &pairing,
            WifiFunction::LiveView,
            Duration::from_secs(3),
            &mut quiet(),
        )
        .await
        .unwrap_err();
        assert!(!format!("{e:#}").is_empty());
    }

    #[test]
    fn missing_store_means_pair_first() {
        let e = find_pairing(&temp_store("missing"), None).unwrap_err();
        assert!(e.to_string().contains("pair with the camera first"));
    }
}
