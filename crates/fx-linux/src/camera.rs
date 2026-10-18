//! Camera flows over BlueZ and NetworkManager: pair, sync the clock, wake the
//! camera's Wi-Fi, and connect a PTP session over it (spec/ble.md, spec/wifi.md).

use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use fx_ble_bluez::{Bluez, BluezLink};
use fx_proto::{
    ble_payload::{GeoFix, PairingToken, WifiFunction},
    policy::Policy,
};
use fx_session::{CameraBle, PtpSession, Served};
use fx_store::{Pairing, Store};
use fx_transport::{
    AnyTransport, TransportError,
    ptpip::{CAMERA_IP, PtpIpTransport},
};

use crate::{Say, clock, nm};

/// How long to stay connected answering the camera's time/location requests. The
/// camera asks right after the subscriptions (spec/ble.md).
pub const SERVE_WINDOW: Duration = Duration::from_secs(5);
/// Silence after an answered request that ends the window early. The camera asked
/// twice during pairing, so leave it room for a second request.
const SERVE_QUIET: Duration = Duration::from_millis(1500);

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

/// Name this computer registers with: `<hostname>-<app>`, at most 26 characters.
pub fn default_client_name(app: &str) -> String {
    let host = std::fs::read_to_string("/proc/sys/kernel/hostname").unwrap_or_default();
    let host = host.trim();
    let name = if host.is_empty() {
        app.to_string()
    } else {
        format!("{host}-{app}")
    };
    name.chars()
        .take(fx_proto::ble_payload::CLIENT_NAME_MAX)
        .collect()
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

/// Pair with a camera showing PAIRING REGISTRATION and save the pairing.
/// The camera keeps one pairing destination, so this can replace a phone.
pub async fn pair(
    bluez: &Bluez,
    client_name: &str,
    scan: Duration,
    say: Say<'_>,
) -> Result<Paired> {
    say(&format!(
        "Looking for a camera in PAIRING REGISTRATION ({} s)…",
        scan.as_secs()
    ));
    let found = bluez.scan(scan).await?;
    let mut candidates: Vec<_> = found
        .iter()
        .filter_map(|d| Some((d, PairingToken::from_advert(d.fujifilm_payload()?)?)))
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

    let cam = CameraBle::new(bluez.connect(&dev.address).await?);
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
    cam.into_inner().disconnect().await.ok();
    let (model, firmware, ssid, served) = result?;

    let mut store = Store::load()?;
    let paired_at = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    store.upsert(Pairing::new(
        &dev.address,
        token,
        client_name,
        &model,
        &firmware,
        &ssid,
        paired_at,
    ));
    store.save()?;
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

/// Connect to a saved camera and present its token.
pub async fn connect_paired(
    bluez: &Bluez,
    address: Option<&str>,
    say: Say<'_>,
) -> Result<CameraBle<BluezLink>> {
    let store = Store::load()?;
    let pairing = match store.find(address) {
        Some(p) => p.clone(),
        None if store.pairings.is_empty() => bail!("no saved pairing; pair with the camera first"),
        None if address.is_none() => bail!("several saved pairings; pick one by address"),
        None => bail!("no saved pairing for {}", address.unwrap_or_default()),
    };
    let token = pairing
        .token()
        .context("saved pairing has an invalid token; pair again")?;
    say(&format!(
        "Connecting to {} ({})…",
        pairing.model, pairing.address
    ));
    let started = Instant::now();
    let cam = CameraBle::new(bluez.connect(&pairing.address).await?);
    tracing::info!(
        secs = format!("{:.2}", started.elapsed().as_secs_f32()),
        "Bluetooth connected"
    );
    if let Err(e) = cam.register(token, &pairing.client_name).await {
        cam.into_inner().disconnect().await.ok();
        return Err(anyhow::Error::new(e).context(
            "the camera rejected the saved pairing; it may have been paired with another device since. \
             Pair again",
        ));
    }
    Ok(cam)
}

/// Answer the camera's time (and location) requests, writing the time anyway if it
/// doesn't ask. `location` is (latitude, longitude, altitude m).
pub async fn sync(
    bluez: &Bluez,
    address: Option<&str>,
    location: Option<(f64, f64, i32)>,
    say: Say<'_>,
) -> Result<Served> {
    if let Some((lat, lon, alt)) = location {
        GeoFix::new(lat, lon, alt, clock::utc_now())
            .context("latitude must be within ±90 and longitude within ±180")?;
    }
    let cam = connect_paired(bluez, address, say).await?;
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
    cam.into_inner().disconnect().await.ok();
    result
}

/// Over BLE: register, answer any time request, ask for `function`, wait for
/// "ready". Returns the camera's (open) Wi-Fi SSID.
pub async fn wake_wifi(
    bluez: &Bluez,
    address: Option<&str>,
    function: WifiFunction,
    timeout: Duration,
    say: Say<'_>,
) -> Result<String> {
    let mut steps = Steps::new();
    let cam = connect_paired(bluez, address, say).await?;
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
                false,
            )
            .await?;
        if served.time_requests > 0 {
            say("Camera asked for the time; clock synced.");
        }
        steps.done("time requests served");
        say(&format!("Asking the camera to start Wi-Fi ({function:?})…"));
        cam.start_wifi(&mut events, function, timeout).await?;
        steps.done("Wi-Fi ready over BLE");
        anyhow::Ok(ssid)
    }
    .await;
    cam.into_inner().disconnect().await.ok();
    result
}

/// Puts the Wi-Fi interface back on its previous network. Prefer
/// [`WifiGuard::restore`]; dropping it restores too, blocking the current thread.
pub struct WifiGuard {
    inner: Option<(String, Option<String>)>,
}

impl WifiGuard {
    pub fn interface(&self) -> &str {
        self.inner.as_ref().map(|(i, _)| i.as_str()).unwrap_or("")
    }

    /// Reconnect the previous network without blocking the async runtime.
    pub async fn restore(mut self) -> Option<String> {
        let (iface, previous) = self.inner.take()?;
        tokio::task::spawn_blocking(move || {
            let mut msg = String::new();
            nm::restore(previous.as_deref(), &iface, &mut |m| msg = m);
            msg
        })
        .await
        .ok()
    }
}

impl Drop for WifiGuard {
    fn drop(&mut self) {
        if let Some((iface, previous)) = self.inner.take() {
            nm::restore(previous.as_deref(), &iface, &mut |m| tracing::info!("{m}"));
        }
    }
}

/// Wake the camera's Wi-Fi over BLE for `function`, join its open AP, do Fuji's
/// init and open a PTP session (spec/wifi.md). The guard restores the previous
/// network. Uses the only saved pairing.
pub async fn connect_wifi(
    interface: Option<&str>,
    policy: Policy,
    function: WifiFunction,
    say: Say<'_>,
) -> Result<(PtpSession<AnyTransport>, WifiGuard)> {
    let pairing = Store::load()?
        .find(None)
        .cloned()
        .context("no saved pairing (or several); pair with the camera first")?;
    let iface = match interface {
        Some(i) => i.to_string(),
        None => tokio::task::spawn_blocking(nm::first_wifi_device)
            .await?
            .context("no Wi-Fi device found")?,
    };
    let mut steps = Steps::new();
    let bluez = Bluez::new(None).await?;
    let ssid = wake_wifi(&bluez, Some(&pairing.address), function, Duration::from_secs(20), say)
        .await
        .context("camera did not start Wi-Fi; if it shows an error, press BACK until the shooting screen and retry")?;

    let previous = {
        let iface = iface.clone();
        tokio::task::spawn_blocking(move || nm::active_connection(&iface)).await?
    };
    let guard = WifiGuard {
        inner: Some((iface.clone(), previous)),
    };
    steps.done("BLE wake");
    say(&format!("Joining {ssid:?} on {iface}…"));
    {
        let (ssid, iface) = (ssid.clone(), iface.clone());
        tokio::task::spawn_blocking(move || {
            nm::join_open_network(&ssid, &iface, &mut |m| tracing::info!("{m}"))
        })
        .await??;
    }
    steps.done("AP visible + joined");

    // The command port opens a moment after the AP comes up.
    let mut last = None;
    for _ in 0..15 {
        match PtpIpTransport::connect(CAMERA_IP, Some(&iface), &pairing.client_name).await {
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
                return Ok((s, guard));
            }
        }
    }
    Err(anyhow::anyhow!(
        "camera command port never opened: {last:?}"
    ))
}

#[cfg(test)]
mod tests {
    #[test]
    fn client_name_is_bounded() {
        let n = super::default_client_name("xt200-companion-with-a-long-suffix");
        assert!(n.chars().count() <= fx_proto::ble_payload::CLIENT_NAME_MAX);
        assert!(!n.is_empty());
    }
}
