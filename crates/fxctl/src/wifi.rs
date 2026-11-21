//! `fxctl wifi probe`: plan §10.5 pass 1, the laptop as the camera's Wi-Fi client.
//!
//! Wakes the camera's Wi-Fi over BLE, optionally joins its open AP with
//! NetworkManager, checks which TCP ports answer, sends a standard CIPA PTP/IP
//! Init Command Request, and records every byte the camera returns. Afterwards it
//! restores the previous Wi-Fi connection. The transcript is the raw material for
//! the Fuji PTP/IP spec; nothing here assumes libfuji's layout.

use std::{
    fmt::Write as _,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use fx_proto::{ble::hex, ptpip};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::WifiFunctionArg;
use fx_linux::nm;

/// Ports to check: Fuji command/event/live view (libfuji hint) and the CIPA default.
const PORTS: [(u16, &str); 4] = [
    (55740, "command"),
    (55741, "events"),
    (55742, "live view"),
    (15740, "CIPA PTP/IP"),
];

#[derive(Subcommand)]
pub enum WifiCommand {
    /// Wake the camera's Wi-Fi, connect, and record how it answers (read-only).
    Probe {
        /// Which function to request over BLE before probing.
        #[arg(long, value_enum, default_value = "import")]
        function: WifiFunctionArg,
        /// Don't use BLE: the camera's Wi-Fi is already on (e.g. started from its menu).
        #[arg(long)]
        no_ble: bool,
        /// Join the camera's network with NetworkManager, and switch back afterwards.
        /// With one Wi-Fi adapter this drops the internet connection while it runs.
        #[arg(long)]
        join: bool,
        /// Wi-Fi interface joined to the camera (default: the first Wi-Fi device).
        #[arg(long)]
        interface: Option<String>,
        /// Camera address on its own network (libfuji hint; unconfirmed).
        #[arg(long, default_value = "192.168.0.1")]
        camera_ip: Ipv4Addr,
        /// Seconds to wait for an answer to the init request (time to press OK on the camera).
        #[arg(long, default_value_t = 30)]
        wait: u64,
        /// Where transcripts go.
        #[arg(long, default_value = "captures/wifi")]
        out: PathBuf,
    },
    /// Enter remote mode (as live view does) and record what the camera offers for
    /// remote shooting: DeviceInfo, every property's description, the event list.
    /// Then watch for `--watch` seconds, printing every change while you turn one dial
    /// at a time on the camera. Read-only: no camera setting is written.
    RemoteProbe {
        /// Seconds to watch for changes made on the camera.
        #[arg(long, default_value_t = 90)]
        watch: u64,
        /// Also try GetDevicePropDesc on 0x5001–0x5020 and 0xD001–0xD3FF (~2 min).
        #[arg(long)]
        scan: bool,
        /// Where the transcript goes.
        #[arg(long, default_value = "captures/wifi/remote")]
        out: PathBuf,
        /// Wi-Fi interface (default: the first Wi-Fi device).
        #[arg(long)]
        interface: Option<String>,
    },
    /// Check remote shooting end to end: for each trial change one setting (or the
    /// focus point), take a photo, then read every photo's metadata back and compare
    /// with what was requested. Settings are put back afterwards. Each trial adds a
    /// photo to the card, so without --yes this only prints the plan.
    RemoteTest {
        /// Groups to run: iso, ev, wb, film, focus.
        #[arg(long, value_delimiter = ',', default_values_t = ["iso", "ev", "wb", "film", "focus"].map(String::from))]
        only: Vec<String>,
        /// Take the photos (each trial adds one to the card).
        #[arg(long)]
        yes: bool,
        /// Where the report and photo headers go.
        #[arg(long, default_value = "captures/wifi/remote-test")]
        out: PathBuf,
        /// Wi-Fi interface (default: the first Wi-Fi device).
        #[arg(long)]
        interface: Option<String>,
    },
    /// Start live view over Wi-Fi, receive frames, save a few JPEGs and report the rate.
    Live {
        /// How many frames to receive.
        #[arg(long, default_value_t = 60)]
        frames: u32,
        /// Where to save sample frames.
        #[arg(long, default_value = "captures/wifi/live")]
        out: PathBuf,
        /// Wi-Fi interface (default: the first Wi-Fi device).
        #[arg(long)]
        interface: Option<String>,
    },
}

pub async fn run(cmd: &WifiCommand) -> Result<()> {
    match cmd {
        WifiCommand::Live {
            frames,
            out,
            interface,
        } => live(*frames, out, interface.as_deref()).await,
        WifiCommand::RemoteTest {
            only,
            yes,
            out,
            interface,
        } => crate::remote_test::run(only, *yes, out, interface.as_deref()).await,
        WifiCommand::RemoteProbe {
            watch,
            scan,
            out,
            interface,
        } => remote_probe(*watch, *scan, out, interface.as_deref()).await,
        WifiCommand::Probe {
            function,
            no_ble,
            join,
            interface,
            camera_ip,
            wait,
            out,
        } => {
            probe(
                *function,
                *no_ble,
                *join,
                interface.clone(),
                *camera_ip,
                *wait,
                out,
            )
            .await
        }
    }
}

async fn live(frames: u32, out: &Path, interface: Option<&str>) -> Result<()> {
    use fx_proto::ptpip::fuji;
    use fx_transport::ptpip::{CAMERA_IP, EventStream, LiveViewStream};

    let (mut s, guard) = fx_linux::camera::connect_wifi(
        interface,
        fx_proto::policy::Policy::default(),
        fx_proto::ble_payload::WifiFunction::LiveView,
        &mut |m| eprintln!("{m}"),
    )
    .await?;
    let route = guard.route();
    s.fuji_wifi_enter_remote()
        .await
        .context("entering remote mode")?;
    let tid = s
        .initiate_open_capture()
        .await
        .context("InitiateOpenCapture")?;
    s.fuji_events().await?;
    tokio::time::sleep(Duration::from_millis(50)).await;

    let mut events = EventStream::connect(CAMERA_IP, &route)
        .await
        .context("event socket 55741")?;
    let mut lv = LiveViewStream::connect(CAMERA_IP, &route)
        .await
        .context("live view socket 55742")?;
    std::fs::create_dir_all(out)?;

    let start = Instant::now();
    let (mut bytes, mut got) = (0usize, 0u32);
    let mut last_seq: Option<u32> = None;
    let result = async {
        for i in 0..frames {
            let f = lv.next_frame(Duration::from_secs(5)).await?;
            if i == 0 {
                println!(
                    "first frame after {:.2} s; header {}",
                    start.elapsed().as_secs_f64(),
                    hex(&f.header)
                );
            }
            if !f.jpeg.starts_with(&[0xFF, 0xD8]) {
                println!(
                    "frame {i}: not a JPEG start ({})",
                    hex(&f.jpeg[..f.jpeg.len().min(16)])
                );
            }
            if i == 0 || i + 1 == frames || i == frames / 2 {
                std::fs::write(out.join(format!("frame-{i:03}.jpg")), &f.jpeg)?;
            }
            let seq = fuji::liveview_sequence(&f.header);
            if !fuji::liveview_reserved_zero(&f.header) {
                println!("frame {i}: unexpected header bytes: {}", hex(&f.header));
            }
            if let Some(prev) = last_seq
                && seq != prev.wrapping_add(1)
            {
                println!("frame {i}: counter jumped {prev} -> {seq}");
            }
            last_seq = Some(seq);
            bytes += f.jpeg.len();
            got += 1;
            let ev = events.read_available(Duration::from_millis(1)).await?;
            if !ev.is_empty() {
                println!(
                    "event socket: [{}] {}",
                    ev.len(),
                    hex(&ev[..ev.len().min(64)])
                );
            }
        }
        anyhow::Ok(())
    }
    .await;

    let secs = start.elapsed().as_secs_f64().max(0.001);
    println!(
        "{got} frames in {secs:.1} s = {:.1} fps, average {:.0} KB per frame; samples in {}",
        got as f64 / secs,
        bytes as f64 / got.max(1) as f64 / 1000.0,
        out.display()
    );
    if let Err(e) = s.terminate_open_capture(tid).await {
        eprintln!("TerminateOpenCapture: {e}");
    }
    s.close().await.ok();
    if let Some(m) = guard.restore().await {
        eprintln!("{m}");
    }
    result
}

/// Timestamped transcript, printed live and saved at the end.
struct Log {
    start: Instant,
    text: String,
}

impl Log {
    fn line(&mut self, msg: impl AsRef<str>) {
        let line = format!(
            "{:>8.3}s  {}",
            self.start.elapsed().as_secs_f64(),
            msg.as_ref()
        );
        println!("{line}");
        self.text.push_str(&line);
        self.text.push('\n');
    }
}

async fn probe(
    function: WifiFunctionArg,
    no_ble: bool,
    join: bool,
    interface: Option<String>,
    camera_ip: Ipv4Addr,
    wait: u64,
    out: &Path,
) -> Result<()> {
    let mut log = Log {
        start: Instant::now(),
        text: String::new(),
    };
    let iface = match interface {
        Some(i) => i,
        None => nm::first_wifi_device().context("no Wi-Fi device found; pass --interface")?,
    };
    log.line(format!(
        "probe: function {function:?}, interface {iface}, camera {camera_ip}"
    ));

    let ssid = if no_ble {
        let store = fx_store::Store::load()?;
        store
            .find(None)
            .map(|p| p.wifi_ssid.clone())
            .filter(|s| !s.is_empty())
    } else {
        let bluez = fx_ble_bluez::Bluez::new(None).await?;
        let ssid = fx_linux::camera::wake_wifi(
            &bluez,
            None,
            function.into(),
            Duration::from_secs(20),
            &mut |m| eprintln!("{m}"),
        )
        .await?;
        log.line(format!("BLE: camera reports Wi-Fi ready, SSID {ssid:?}"));
        Some(ssid)
    };

    let previous = if join {
        let ssid = ssid
            .as_deref()
            .context("SSID unknown; pair first (`fxctl ble pair`) or drop --join")?;
        let prev = nm::active_connection(&iface);
        log.line(format!(
            "joining {ssid:?} on {iface} (previous connection: {prev:?})"
        ));
        if let Err(e) = nm::join_open_network(ssid, &iface, &mut |m| log.line(m)) {
            nm::restore(prev.as_deref(), &iface, &mut |m| log.line(m));
            return Err(e);
        }
        log.line(format!("link: {}", nm::link_summary(&iface)));
        prev
    } else {
        None
    };

    let result = probe_camera(camera_ip, &iface, wait, &mut log).await;
    if let Err(e) = &result {
        log.line(format!("probe failed: {e:#}"));
    }
    if join {
        nm::restore(previous.as_deref(), &iface, &mut |m| log.line(m));
    }

    let dir = out.join(format!(
        "probe-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    std::fs::write(dir.join("probe.txt"), &log.text)?;
    println!("Transcript saved to {}", dir.join("probe.txt").display());
    result
}

async fn probe_camera(ip: Ipv4Addr, iface: &str, wait: u64, log: &mut Log) -> Result<()> {
    let mut open = Vec::new();
    for (port, what) in PORTS {
        match fx_transport::tcp::connect(
            ip,
            port,
            &fx_transport::tcp::NetRoute::Interface(iface.into()),
            Duration::from_secs(3),
        )
        .await
        {
            Ok(_) => {
                log.line(format!("port {port} ({what}): open"));
                open.push(port);
            }
            Err(e) => log.line(format!("port {port} ({what}): {e}")),
        }
    }
    let Some(&port) = open.first() else {
        bail!("no port answered at {ip}; is the laptop on the camera's network?");
    };

    let mut stream = fx_transport::tcp::connect(
        ip,
        port,
        &fx_transport::tcp::NetRoute::Interface(iface.into()),
        Duration::from_secs(5),
    )
    .await?;
    let guid = random_guid();
    let init = ptpip::init_command_request(guid, "fxctl", 0x0001_0000).encode();
    log.line(format!(
        "-> {port} CIPA InitCommandRequest [{}] {}",
        init.len(),
        hex(&init)
    ));
    stream.write_all(&init).await?;
    log.line(format!(
        "waiting up to {wait} s for an answer; if the camera asks, press OK"
    ));

    let deadline = Instant::now() + Duration::from_secs(wait);
    let mut buf = vec![0u8; 64 * 1024];
    let mut total = Vec::new();
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        // After the first bytes, give the camera 3 s more, then stop.
        let window = if total.is_empty() {
            remaining
        } else {
            remaining.min(Duration::from_secs(3))
        };
        if window.is_zero() {
            break;
        }
        match tokio::time::timeout(window, stream.read(&mut buf)).await {
            Ok(Ok(0)) => {
                log.line("<- connection closed by camera");
                break;
            }
            Ok(Ok(n)) => {
                log.line(format!("<- [{n}] {}", hex(&buf[..n])));
                total.extend_from_slice(&buf[..n]);
            }
            Ok(Err(e)) => {
                log.line(format!("<- read error: {e}"));
                break;
            }
            Err(_) => break,
        }
    }
    if total.is_empty() {
        log.line("no answer to the CIPA init request");
    } else {
        describe_packets(&total, log);
    }
    Ok(())
}

/// Annotate the reply as CIPA PTP/IP packets where it parses as such.
fn describe_packets(mut data: &[u8], log: &mut Log) {
    let mut note = String::new();
    while let Ok(Some((p, used))) = ptpip::Packet::decode(data) {
        let _ = write!(note, "type {} len {}; ", p.kind, used);
        data = &data[used..];
    }
    if note.is_empty() {
        log.line("reply does not parse as CIPA PTP/IP framing");
    } else {
        log.line(format!(
            "as CIPA packets: {note}{} byte(s) left over",
            data.len()
        ));
    }
}

fn random_guid() -> [u8; 16] {
    let mut g = [0u8; 16];
    if let Ok(bytes) = std::fs::read("/proc/sys/kernel/random/uuid") {
        let hexs: String = String::from_utf8_lossy(&bytes)
            .chars()
            .filter(|c| c.is_ascii_hexdigit())
            .collect();
        for (i, b) in g.iter_mut().enumerate() {
            *b = u8::from_str_radix(&hexs[2 * i..2 * i + 2], 16).unwrap_or(0);
        }
    }
    g
}

async fn remote_probe(watch: u64, scan: bool, out: &Path, interface: Option<&str>) -> Result<()> {
    use fx_proto::{codes, dataset::DeviceInfo};
    use fx_transport::ptpip::{CAMERA_IP, EventStream, LiveViewStream};

    let mut log = Log {
        start: Instant::now(),
        text: String::new(),
    };
    let (mut s, guard) = fx_linux::camera::connect_wifi(
        interface,
        fx_proto::policy::Policy::default(),
        fx_proto::ble_payload::WifiFunction::LiveView,
        &mut |m| eprintln!("{m}"),
    )
    .await?;
    let route = guard.route();
    let info_line = |i: &DeviceInfo| {
        let list = |v: &[u16]| {
            v.iter()
                .map(|c| format!("{c:04X}"))
                .collect::<Vec<_>>()
                .join(" ")
        };
        format!(
            "operations [{}]\n          events [{}]\n          properties [{}]",
            list(&i.operations_supported),
            list(&i.events_supported),
            list(&i.device_properties_supported)
        )
    };
    if let Some(i) = s.device_info() {
        log.line(format!("DeviceInfo before remote mode: {}", info_line(i)));
    }
    s.fuji_wifi_enter_remote()
        .await
        .context("entering remote mode")?;
    let tid = s
        .initiate_open_capture()
        .await
        .context("InitiateOpenCapture")?;
    log.line("remote mode: InitiateOpenCapture OK");

    let result = async {
        let info = DeviceInfo::decode(&s.get_data(codes::operations::GET_DEVICE_INFO, &[]).await?)?;
        log.line(format!("DeviceInfo in remote mode: {}", info_line(&info)));
        let mut props = info.device_properties_supported.clone();
        if scan {
            let listed = props.clone();
            props.extend(
                (0x5001..=0x5020)
                    .chain(0xD001..=0xD3FF)
                    .filter(|c| !listed.contains(c)),
            );
        }
        log.line("--- property descriptions (GetDevicePropDesc) ---");
        for code in props {
            let d = s.prop_desc(code).await;
            // While scanning, only codes that answer are worth a line.
            if d.is_ok() || info.device_properties_supported.contains(&code) {
                log.line(crate::prop_line(code, d));
            }
        }
        let mut events = s.fuji_events().await?;
        log.line(format!("event list (D212): {}", fmt_events(&events)));

        // Live view must be drained or the camera stalls; events may arrive on 55741.
        s.fuji_events().await?;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let mut ev_sock = EventStream::connect(CAMERA_IP, &route)
            .await
            .context("event socket 55741")?;
        let mut lv = LiveViewStream::connect(CAMERA_IP, &route)
            .await
            .context("live view socket 55742")?;
        log.line(format!(
            "--- watching {watch} s: change ONE setting at a time on the camera ---"
        ));
        let end = Instant::now() + Duration::from_secs(watch);
        let mut next_poll = Instant::now();
        while Instant::now() < end {
            lv.next_frame(Duration::from_secs(5)).await?;
            let raw = ev_sock.read_available(Duration::from_millis(1)).await?;
            if !raw.is_empty() {
                log.line(format!("event socket [{}]: {}", raw.len(), hex(&raw)));
            }
            if Instant::now() >= next_poll {
                next_poll = Instant::now() + Duration::from_millis(500);
                let now = s.fuji_events().await?;
                let changed: Vec<(u16, u32)> = now
                    .iter()
                    .filter(|e| !events.contains(e))
                    .copied()
                    .collect();
                if !changed.is_empty() {
                    log.line(format!("changed: {}", fmt_events(&changed)));
                }
                events = now;
            }
        }
        anyhow::Ok(())
    }
    .await;
    if let Err(e) = &result {
        log.line(format!("stopped: {e:#}"));
    }
    s.terminate_open_capture(tid).await.ok();
    s.close().await.ok();
    if let Some(m) = guard.restore().await {
        eprintln!("{m}");
    }
    std::fs::create_dir_all(out)?;
    let path = out.join(format!(
        "remote-probe-{}.txt",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0)
    ));
    std::fs::write(&path, &log.text)?;
    println!("transcript: {}", path.display());
    result
}

/// `D212` pairs as `CODE=value` with the property name when known.
fn fmt_events(ev: &[(u16, u32)]) -> String {
    use fx_proto::codes;
    ev.iter()
        .map(|(p, v)| match codes::properties::name(*p) {
            Some(n) => format!("{p:04X}({n})={v:#X}"),
            None => format!("{p:04X}={v:#X}"),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn guid_is_random_and_nonzero() {
        let (a, b) = (random_guid(), random_guid());
        assert_ne!(a, [0; 16]);
        assert_ne!(a, b);
    }

    #[test]
    fn describes_cipa_and_garbage() {
        let mut log = Log {
            start: Instant::now(),
            text: String::new(),
        };
        let ack = ptpip::Packet {
            kind: ptpip::packet_type::INIT_COMMAND_ACK,
            payload: vec![1, 0, 0, 0],
        }
        .encode();
        describe_packets(&ack, &mut log);
        assert!(
            log.text.contains("type 2 len 12; 0 byte(s) left over"),
            "{}",
            log.text
        );
        describe_packets(&[1, 2, 3], &mut log);
        assert!(log.text.contains("does not parse"), "{}", log.text);
    }
}
