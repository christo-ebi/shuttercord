//! TCP to the camera over its Wi-Fi access point (plan §8, `NetBinder` on Linux).
//!
//! The camera's AP and many home networks both use 192.168.0.0/24, so a socket
//! must be pinned to the interface joined to the camera (`SO_BINDTODEVICE`), or the
//! kernel may route `192.168.0.1` to the home router instead.

use std::{
    io,
    net::{Ipv4Addr, SocketAddr},
    os::fd::AsRawFd,
    time::Duration,
};

use tokio::net::{TcpSocket, TcpStream};

/// Connect to `ip:port`, optionally bound to `interface` (e.g. `wlp2s0`).
pub async fn connect(
    ip: Ipv4Addr,
    port: u16,
    interface: Option<&str>,
    timeout: Duration,
) -> io::Result<TcpStream> {
    let socket = TcpSocket::new_v4()?;
    if let Some(name) = interface {
        bind_to_device(&socket, name)?;
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[tokio::test]
    async fn connects_and_binds_to_loopback() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut b = [0u8; 4];
            s.read_exact(&mut b).await.unwrap();
            b
        });
        let mut c = connect(
            Ipv4Addr::LOCALHOST,
            port,
            Some("lo"),
            Duration::from_secs(2),
        )
        .await
        .unwrap();
        c.write_all(b"ping").await.unwrap();
        assert_eq!(&server.await.unwrap(), b"ping");
    }

    #[tokio::test]
    async fn rejects_bad_interface_names() {
        let e = connect(Ipv4Addr::LOCALHOST, 9, Some(""), Duration::from_millis(100))
            .await
            .unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
    }
}
