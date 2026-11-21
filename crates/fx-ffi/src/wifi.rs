//! The Wi-Fi seam, implemented in Kotlin with `WifiNetworkSpecifier` and
//! `ConnectivityManager.requestNetwork`, adapted here to `fx_flow::WifiJoiner`.
//!
//! The phone stays on its normal network for everything else: only sockets that
//! Rust opens to the camera are bound to the camera's network, through
//! [`JoinedNetworkFfi::bind_socket`] (`Network.bindSocket`), so mobile data keeps
//! working.

use std::sync::{Arc, Mutex};

use fx_flow::{JoinedNetwork, WifiJoiner};
use fx_transport::tcp::{NetBinder, NetRoute};

use crate::{PlatformError, ProgressSink};

/// Joins the camera's access point (Kotlin).
#[uniffi::export(with_foreign)]
#[async_trait::async_trait]
pub trait WifiJoinerFfi: Send + Sync {
    /// Request the open network `ssid` (peer-to-peer `WifiNetworkSpecifier`, no
    /// internet capability) and complete once `onAvailable` fires, returning
    /// `CameraNetwork(yourNetwork)`. Throw `PlatformException.Wifi` on
    /// `onUnavailable` or if the user declines.
    async fn join(&self, ssid: String) -> Result<Arc<CameraNetwork>, PlatformError>;
}

/// Wraps Kotlin's [`JoinedNetworkFfi`] for return from [`WifiJoinerFfi::join`]
/// (UniFFI cannot return a foreign interface from an async foreign method).
#[derive(uniffi::Object)]
pub struct CameraNetwork {
    net: Arc<dyn JoinedNetworkFfi>,
}

#[uniffi::export]
impl CameraNetwork {
    #[uniffi::constructor]
    pub fn new(network: Arc<dyn JoinedNetworkFfi>) -> Arc<Self> {
        Arc::new(Self { net: network })
    }
}

/// The joined camera network (Kotlin): holds the `NetworkCallback` and `Network`.
#[uniffi::export(with_foreign)]
pub trait JoinedNetworkFfi: Send + Sync {
    /// Bind the unconnected socket `fd` to the camera's network. The fd stays
    /// owned by Rust: use `ParcelFileDescriptor.fromFd(fd)` (a dup), call
    /// `Network.bindSocket(pfd.fileDescriptor)`, then close the dup.
    fn bind_socket(&self, fd: i32) -> Result<(), PlatformError>;
    /// For logs.
    fn describe(&self) -> String;
    /// Leave the network (`unregisterNetworkCallback`). Called exactly once, when
    /// Rust is done with the camera; must not fail.
    fn release(&self);
}

/// Kotlin's network as a socket binder.
struct Binder(Arc<dyn JoinedNetworkFfi>);

impl NetBinder for Binder {
    fn bind_socket(&self, fd: std::os::fd::RawFd) -> std::io::Result<()> {
        self.0.bind_socket(fd).map_err(Into::into)
    }

    fn describe(&self) -> String {
        self.0.describe()
    }
}

/// Holds the camera network while a session uses it; dropping it releases it.
pub(crate) struct NetworkLease {
    net: Mutex<Option<Arc<dyn JoinedNetworkFfi>>>,
}

impl NetworkLease {
    pub(crate) fn new(net: Arc<dyn JoinedNetworkFfi>) -> Self {
        Self {
            net: Mutex::new(Some(net)),
        }
    }

    pub(crate) fn route(&self) -> NetRoute {
        match self.net.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            Some(n) => NetRoute::Binder(Arc::new(Binder(n.clone()))),
            None => NetRoute::System,
        }
    }

    /// Release now (idempotent).
    pub(crate) fn release(&self) {
        let net = self.net.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(n) = net {
            tracing::info!("releasing {}", n.describe());
            n.release();
        }
    }
}

impl Drop for NetworkLease {
    fn drop(&mut self) {
        self.release();
    }
}

impl JoinedNetwork for NetworkLease {
    fn route(&self) -> NetRoute {
        NetworkLease::route(self)
    }
}

/// Kotlin's joiner as an `fx_flow::WifiJoiner`, reporting the connection steps.
pub(crate) struct FfiJoiner {
    pub joiner: Arc<dyn WifiJoinerFfi>,
    pub progress: ProgressSink,
}

impl WifiJoiner for FfiJoiner {
    type Joined = NetworkLease;

    async fn join(&self, ssid: &str) -> anyhow::Result<NetworkLease> {
        self.progress.state(crate::ConnectionState::JoiningWifi);
        let net = self.joiner.join(ssid.to_string()).await?.net.clone();
        self.progress.state(crate::ConnectionState::OpeningSession);
        Ok(NetworkLease::new(net))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A joined network that records what Rust asked of it.
    #[derive(Default)]
    pub(crate) struct FakeNetwork {
        pub binds: AtomicUsize,
        pub releases: AtomicUsize,
    }

    impl JoinedNetworkFfi for FakeNetwork {
        fn bind_socket(&self, fd: i32) -> Result<(), PlatformError> {
            assert!(fd >= 0);
            self.binds.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        fn describe(&self) -> String {
            "fake network".into()
        }
        fn release(&self) {
            self.releases.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[tokio::test]
    async fn lease_binds_sockets_and_releases_once() {
        let net = Arc::new(FakeNetwork::default());
        let lease = NetworkLease::new(net.clone());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        fx_transport::tcp::connect(
            std::net::Ipv4Addr::LOCALHOST,
            port,
            &lease.route(),
            std::time::Duration::from_secs(2),
        )
        .await
        .unwrap();
        assert_eq!(net.binds.load(Ordering::SeqCst), 1);
        lease.release();
        drop(lease);
        assert_eq!(net.releases.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_refused_bind_stops_the_connect() {
        struct Gone;
        impl JoinedNetworkFfi for Gone {
            fn bind_socket(&self, _: i32) -> Result<(), PlatformError> {
                Err(PlatformError::Wifi {
                    reason: "network lost".into(),
                })
            }
            fn describe(&self) -> String {
                "gone".into()
            }
            fn release(&self) {}
        }
        let lease = NetworkLease::new(Arc::new(Gone));
        let e = fx_transport::tcp::connect(
            std::net::Ipv4Addr::LOCALHOST,
            9,
            &lease.route(),
            std::time::Duration::from_millis(200),
        )
        .await
        .unwrap_err();
        assert!(e.to_string().contains("network lost"));
    }
}
