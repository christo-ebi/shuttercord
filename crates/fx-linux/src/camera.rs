//! Camera flows over BlueZ and NetworkManager. The sequences themselves live in
//! `fx-flow` (shared with Android); this module supplies the Linux seams and keeps
//! the simple signatures `fxctl` and the desktop app use.

use std::time::Duration;

use anyhow::{Context, Result};
use fx_ble_bluez::{Bluez, BluezLink};
use fx_flow::{JoinedNetwork, WifiJoiner};
use fx_proto::{ble_payload::WifiFunction, policy::Policy};
use fx_session::{CameraBle, PtpSession, Served};
use fx_store::Store;
use fx_transport::{AnyTransport, tcp::NetRoute};

pub use fx_flow::{Paired, SERVE_WINDOW};

use crate::{Say, nm};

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

/// Pair with a camera showing PAIRING REGISTRATION and save the pairing.
/// The camera keeps one pairing destination, so this can replace a phone.
pub async fn pair(
    bluez: &Bluez,
    client_name: &str,
    scan: Duration,
    say: Say<'_>,
) -> Result<Paired> {
    fx_flow::pair(bluez, &Store::default_path()?, client_name, scan, say).await
}

/// Connect to a saved camera and present its token.
pub async fn connect_paired(
    bluez: &Bluez,
    address: Option<&str>,
    say: Say<'_>,
) -> Result<CameraBle<BluezLink>> {
    let pairing = fx_flow::find_pairing(&Store::default_path()?, address)?;
    fx_flow::connect_paired(bluez, &pairing, say).await
}

/// Answer the camera's time (and location) requests, writing the time anyway if it
/// doesn't ask. `location` is (latitude, longitude, altitude m).
pub async fn sync(
    bluez: &Bluez,
    address: Option<&str>,
    location: Option<(f64, f64, i32)>,
    say: Say<'_>,
) -> Result<Served> {
    let pairing = fx_flow::find_pairing(&Store::default_path()?, address)?;
    fx_flow::sync(bluez, &pairing, location, say).await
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
    let pairing = fx_flow::find_pairing(&Store::default_path()?, address)?;
    fx_flow::wake_wifi(bluez, &pairing, function, timeout, say).await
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

    /// Route for sockets to the camera: pinned to the joined interface.
    pub fn route(&self) -> NetRoute {
        NetRoute::Interface(self.interface().to_string())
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

impl JoinedNetwork for WifiGuard {
    fn route(&self) -> NetRoute {
        WifiGuard::route(self)
    }
}

impl Drop for WifiGuard {
    fn drop(&mut self) {
        if let Some((iface, previous)) = self.inner.take() {
            nm::restore(previous.as_deref(), &iface, &mut |m| tracing::info!("{m}"));
        }
    }
}

/// Joins the camera's AP on one interface through NetworkManager.
pub struct NmJoiner {
    pub interface: String,
}

impl WifiJoiner for NmJoiner {
    type Joined = WifiGuard;

    async fn join(&self, ssid: &str) -> Result<WifiGuard> {
        let iface = self.interface.clone();
        let previous = {
            let iface = iface.clone();
            tokio::task::spawn_blocking(move || nm::active_connection(&iface)).await?
        };
        // Created before joining so a failed join still restores the previous network.
        let guard = WifiGuard {
            inner: Some((iface.clone(), previous)),
        };
        let ssid = ssid.to_string();
        tracing::info!("joining {ssid:?} on {iface}");
        tokio::task::spawn_blocking(move || {
            nm::join_open_network(&ssid, &iface, &mut |m| tracing::info!("{m}"))
        })
        .await??;
        Ok(guard)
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
    let pairing = fx_flow::find_pairing(&Store::default_path()?, None)
        .context("no saved pairing (or several); pair with the camera first")?;
    let interface = match interface {
        Some(i) => i.to_string(),
        None => tokio::task::spawn_blocking(nm::first_wifi_device)
            .await?
            .context("no Wi-Fi device found")?,
    };
    let bluez = Bluez::new(None).await?;
    fx_flow::connect_wifi(
        &bluez,
        &NmJoiner { interface },
        &pairing,
        policy,
        function,
        say,
    )
    .await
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
