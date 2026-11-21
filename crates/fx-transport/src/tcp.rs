//! TCP to the camera over its Wi-Fi access point (plan §8, the `NetBinder` seam).
//!
//! The camera's AP and many home networks both use 192.168.0.0/24, so a socket
//! must be pinned to the network joined to the camera, or the OS may route
//! `192.168.0.1` to the home router instead. How it is pinned is platform-specific,
//! so callers pass a [`NetRoute`]:
//!
//! - Linux: [`NetRoute::Interface`] binds with `SO_BINDTODEVICE` (e.g. `wlp2s0`).
//! - Android: [`NetRoute::Binder`] hands the fd to Kotlin, which calls
//!   `Network.bindSocket`, so mobile data keeps working on the other network.

use std::{
    fmt,
    io,
    net::{Ipv4Addr, SocketAddr},
    os::fd::{AsRawFd, RawFd},
    sync::Arc,
    time::Duration,
};

use tokio::net::{TcpSocket, TcpStream};

/// Pins a socket to a network before it connects (Android: `Network.bindSocket`).
pub trait NetBinder: Send + Sync {
    /// Bind the (unconnected) socket `fd` to the camera's network.
    fn bind_socket(&self, fd: RawFd) -> io::Result<()>;
    /// Human-readable name of the network, for logs.
    fn describe(&self) -> String;
}

/// Which network sockets to the camera use.
#[derive(Clone, Default)]
pub enum NetRoute {
    /// Whatever the OS routing table picks (tests, loopback, a single network).
    #[default]
    System,
    /// A Linux network interface by name, via `SO_BINDTODEVICE`.
    Interface(String),
    /// A platform callback, e.g. Android's `Network.bindSocket`.
    Binder(Arc<dyn NetBinder>),
}

impl NetRoute {
    /// The interface name, if this route is one (for link-quality readouts).
    pub fn interface(&self) -> Option<&str> {
        match self {
            Self::Interface(name) => Some(name),
            _ => None,
        }
    }

    fn apply(&self, socket: &TcpSocket) -> io::Result<()> {
        match self {
            Self::System => Ok(()),
            Self::Interface(name) => bind_to_device(socket, name),
            Self::Binder(b) => b.bind_socket(socket.as_raw_fd()),
        }
    }
}

impl fmt::Debug for NetRoute {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::System => f.write_str("System"),
            Self::Interface(name) => write!(f, "Interface({name})"),
            Self::Binder(b) => write!(f, "Binder({})", b.describe()),
        }
    }
}

/// Connect to `ip:port` over `route`.
pub async fn connect(
    ip: Ipv4Addr,
    port: u16,
    route: &NetRoute,
    timeout: Duration,
) -> io::Result<TcpStream> {
    let socket = TcpSocket::new_v4()?;
    route.apply(&socket)?;
    socket.set_nodelay(true)?;
    match tokio::time::timeout(timeout, socket.connect(SocketAddr::from((ip, port)))).await {
        Ok(r) => r,
        Err(_) => Err(io::Error::new(
            io::ErrorKind::TimedOut,
            format!("connecting to {ip}:{port}"),
        )),
    }
}

/// Shut both directions down: the peer sees EOF even while this end stays alive.
pub fn shutdown(stream: &TcpStream) -> io::Result<()> {
    // SAFETY: valid fd owned by `stream`.
    if unsafe { libc::shutdown(stream.as_raw_fd(), libc::SHUT_RDWR) } == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn bind_to_device(socket: &TcpSocket, name: &str) -> io::Result<()> {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() >= libc::IFNAMSIZ {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("bad interface name {name:?}"),
        ));
    }
    // SAFETY: valid fd and a byte buffer of the stated length.
    let r = unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_BINDTODEVICE,
            bytes.as_ptr().cast(),
            bytes.len() as libc::socklen_t,
        )
    };
    if r == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn bind_to_device(_socket: &TcpSocket, name: &str) -> io::Result<()> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        format!("binding to interface {name:?} needs Linux"),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    async fn ping_through(route: &NetRoute) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut b = [0u8; 4];
            s.read_exact(&mut b).await.unwrap();
            b
        });
        let mut c = connect(Ipv4Addr::LOCALHOST, port, route, Duration::from_secs(2))
            .await
            .unwrap();
        c.write_all(b"ping").await.unwrap();
        assert_eq!(&server.await.unwrap(), b"ping");
    }

    #[tokio::test]
    async fn connects_and_binds_to_loopback() {
        ping_through(&NetRoute::Interface("lo".into())).await;
    }

    #[tokio::test]
    async fn binder_sees_the_socket_before_connect() {
        struct Counting(AtomicUsize);
        impl NetBinder for Counting {
            fn bind_socket(&self, fd: RawFd) -> io::Result<()> {
                assert!(fd >= 0);
                self.0.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
            fn describe(&self) -> String {
                "test".into()
            }
        }
        let binder = Arc::new(Counting(AtomicUsize::new(0)));
        ping_through(&NetRoute::Binder(binder.clone())).await;
        assert_eq!(binder.0.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn binder_errors_stop_the_connect() {
        struct Refuse;
        impl NetBinder for Refuse {
            fn bind_socket(&self, _: RawFd) -> io::Result<()> {
                Err(io::Error::other("network gone"))
            }
            fn describe(&self) -> String {
                "refuse".into()
            }
        }
        let e = connect(
            Ipv4Addr::LOCALHOST,
            9,
            &NetRoute::Binder(Arc::new(Refuse)),
            Duration::from_millis(100),
        )
        .await
        .unwrap_err();
        assert_eq!(e.to_string(), "network gone");
    }

    #[tokio::test]
    async fn rejects_bad_interface_names() {
        let e = connect(
            Ipv4Addr::LOCALHOST,
            9,
            &NetRoute::Interface(String::new()),
            Duration::from_millis(100),
        )
        .await
        .unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
    }
}
