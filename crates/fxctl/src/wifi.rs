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
    process::Command,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use clap::Subcommand;
use fx_proto::{ble::hex, ptpip};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::WifiFunctionArg;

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

/// Puts the Wi-Fi interface back on its previous network when dropped.
pub(crate) struct WifiGuard {
    pub(crate) iface: String,
    previous: Option<String>,
}

impl Drop for WifiGuard {
    fn drop(&mut self) {
        restore(self.previous.as_deref(), &self.iface, &mut |m| {
            eprintln!("{m}")
        });
    }
}

/// Wake the camera's Wi-Fi over BLE (import function), join it, do Fuji's init and
/// open a PTP session (spec/wifi.md). The guard restores the previous network.
pub(crate) async fn connect_camera(
    interface: Option<&str>,
    policy: fx_proto::policy::Policy,
    function: fx_proto::ble_payload::WifiFunction,
) -> Result<(
    fx_session::PtpSession<fx_transport::AnyTransport>,
    WifiGuard,
)> {
    let store = fx_store::Store::load()?;
    let pairing = store
        .find(None)
        .cloned()
        .context("no saved pairing (or several); pair with `fxctl ble pair` first")?;
    let iface = match interface {
        Some(i) => i.to_string(),
        None => first_wifi_device().context("no Wi-Fi device found; pass --wifi-interface")?,
    };
    let bluez = fx_ble_bluez::Bluez::new(None).await?;
    let ssid = crate::wake_wifi(
        &bluez,
        Some(&pairing.address),
        function,
        Duration::from_secs(20),
    )
    .await
    .context("camera did not start Wi-Fi; if it shows an error, press BACK until the shooting screen and retry")?;

    let guard = WifiGuard {
        previous: active_connection(&iface),
        iface: iface.clone(),
    };
    eprintln!("Joining {ssid:?} on {iface}…");
    join_open_network(&ssid, &iface, &mut |m| tracing::debug!("{m}"))?;

    // The command port opens a moment after the AP comes up.
    let mut last = None;
    for _ in 0..15 {
        match fx_transport::ptpip::PtpIpTransport::connect(
            fx_transport::ptpip::CAMERA_IP,
            Some(&iface),
            &pairing.client_name,
        )
        .await
        {
            Err(fx_transport::TransportError::Io(e))
                if e.kind() == std::io::ErrorKind::ConnectionRefused =>
            {
                last = Some(e);
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            Err(e) => return Err(e.into()),
            Ok((transport, ack)) => {
                tracing::info!(camera = %ack.camera_name, "Wi-Fi init accepted");
                let mut s = fx_session::PtpSession::new(
                    fx_transport::AnyTransport::Wifi(transport),
                    policy,
                );
                s.open_fuji_wifi()
                    .await
                    .context("opening a PTP session over Wi-Fi")?;
                return Ok((s, guard));
            }
        }
    }
    Err(anyhow::anyhow!(
        "camera command port never opened: {:?}",
        last
    ))
}

pub async fn run(cmd: &WifiCommand) -> Result<()> {
    match cmd {
        WifiCommand::Live {
            frames,
            out,
            interface,
        } => live(*frames, out, interface.as_deref()).await,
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

    let (mut s, guard) = connect_camera(
        interface,
        fx_proto::policy::Policy::default(),
        fx_proto::ble_payload::WifiFunction::LiveView,
    )
    .await?;
    let iface = guard.iface.clone();
    s.fuji_wifi_enter_remote()
        .await
        .context("entering remote mode")?;
    let tid = s
        .initiate_open_capture()
        .await
        .context("InitiateOpenCapture")?;
    s.fuji_events().await?;
    tokio::time::sleep(Duration::from_millis(50)).await;

    let mut events = EventStream::connect(CAMERA_IP, Some(&iface))
        .await
        .context("event socket 55741")?;
    let mut lv = LiveViewStream::connect(CAMERA_IP, Some(&iface))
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
    drop(guard);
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
        None => first_wifi_device().context("no Wi-Fi device found; pass --interface")?,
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
        let ssid = crate::wake_wifi(&bluez, None, function.into(), Duration::from_secs(20)).await?;
        log.line(format!("BLE: camera reports Wi-Fi ready, SSID {ssid:?}"));
        Some(ssid)
    };

    let previous = if join {
        let ssid = ssid
            .as_deref()
            .context("SSID unknown; pair first (`fxctl ble pair`) or drop --join")?;
        let prev = active_connection(&iface);
        log.line(format!(
            "joining {ssid:?} on {iface} (previous connection: {prev:?})"
        ));
        if let Err(e) = join_open_network(ssid, &iface, &mut |m| log.line(m)) {
            restore(prev.as_deref(), &iface, &mut |m| log.line(m));
            return Err(e);
        }
        log.line(format!("link: {}", link_summary(&iface)));
        prev
    } else {
        None
    };

    let result = probe_camera(camera_ip, &iface, wait, &mut log).await;
    if let Err(e) = &result {
        log.line(format!("probe failed: {e:#}"));
    }
    if join {
        restore(previous.as_deref(), &iface, &mut |m| log.line(m));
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
        match fx_transport::tcp::connect(ip, port, Some(iface), Duration::from_secs(3)).await {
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

    let mut stream =
        fx_transport::tcp::connect(ip, port, Some(iface), Duration::from_secs(5)).await?;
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

fn nmcli(args: &[&str]) -> Result<String> {
    let out = Command::new("nmcli")
        .args(args)
        .output()
        .context("running nmcli (is NetworkManager installed?)")?;
    if !out.status.success() {
        bail!(
            "nmcli {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(clean_terminal_output(&String::from_utf8_lossy(&out.stdout)))
}

/// nmcli redraws progress lines with ANSI escapes and `\r`; keep the final text.
fn clean_terminal_output(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => {
                // Skip a CSI sequence: ESC [ ... final byte in @..~
                if chars.peek() == Some(&'[') {
                    chars.next();
                    for c in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
            }
            '\r' => {
                // Carriage return: drop what was drawn on the current line.
                let line_start = out.rfind('\n').map_or(0, |i| i + 1);
                out.truncate(line_start);
            }
            c => out.push(c),
        }
    }
    out
}

/// Channel, frequency and our IPv4 address on `iface`, for the transcript.
fn link_summary(iface: &str) -> String {
    let link = Command::new("iw")
        .args(["dev", iface, "link"])
        .output()
        .ok();
    let link = link
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let freq = link
        .lines()
        .find_map(|l| l.trim().strip_prefix("freq: "))
        .unwrap_or("?")
        .to_string();
    let ip = nmcli(&["-t", "-g", "IP4.ADDRESS", "device", "show", iface]).unwrap_or_default();
    let ch = freq
        .split('.')
        .next()
        .and_then(|f| f.parse::<u32>().ok())
        .map(channel_of)
        .unwrap_or_default();
    format!("freq {freq} MHz{ch}, laptop address {}", ip.trim())
}

fn channel_of(mhz: u32) -> String {
    match mhz {
        2412..=2472 => format!(" (2.4 GHz channel {})", (mhz - 2407) / 5),
        2484 => " (2.4 GHz channel 14)".into(),
        5000..=5900 => format!(" (5 GHz channel {})", (mhz - 5000) / 5),
        _ => String::new(),
    }
}

fn first_wifi_device() -> Option<String> {
    nmcli(&["-t", "-f", "DEVICE,TYPE", "device"])
        .ok()?
        .lines()
        .find_map(|l| {
            let (dev, ty) = l.split_once(':')?;
            (ty == "wifi").then(|| dev.to_string())
        })
}

/// Name of the connection currently active on `iface`, to restore later.
fn active_connection(iface: &str) -> Option<String> {
    nmcli(&["-t", "-f", "NAME,DEVICE", "connection", "show", "--active"])
        .ok()?
        .lines()
        .find_map(|l| {
            let (name, dev) = l.rsplit_once(':')?;
            (dev == iface).then(|| name.replace("\\:", ":"))
        })
}

fn join_open_network(ssid: &str, iface: &str, log: &mut dyn FnMut(String)) -> Result<()> {
    // The AP appears 5-10 s after the camera reports "ready" (spec/wifi.md), and
    // `nmcli device wifi connect` fails at once if the SSID isn't in the scan list,
    // so wait until a scan shows it.
    let deadline = Instant::now() + Duration::from_secs(40);
    let mut seen = false;
    while Instant::now() < deadline {
        let list = nmcli(&[
            "-t", "-f", "SSID", "device", "wifi", "list", "ifname", iface, "--rescan", "yes",
        ])
        .unwrap_or_default();
        if list.lines().any(|l| l == ssid) {
            seen = true;
            break;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    if !seen {
        bail!("the camera's network {ssid:?} did not appear within 40 s");
    }
    log(format!(
        "{ssid:?} visible after {:.1} s",
        40.0 - deadline
            .saturating_duration_since(Instant::now())
            .as_secs_f64()
    ));
    let mut last = None;
    for attempt in 1..=3 {
        match nmcli(&[
            "--wait", "30", "device", "wifi", "connect", ssid, "ifname", iface,
        ]) {
            Ok(out) => {
                log(format!("joined: {}", out.trim()));
                return Ok(());
            }
            Err(e) => {
                log(format!("join attempt {attempt}: {e}"));
                last = Some(e);
                std::thread::sleep(Duration::from_secs(2));
            }
        }
    }
    Err(last.unwrap())
}

fn restore(previous: Option<&str>, iface: &str, log: &mut dyn FnMut(String)) {
    match previous {
        Some(name) => match nmcli(&["--wait", "30", "connection", "up", name, "ifname", iface]) {
            Ok(_) => log(format!("restored {name:?} on {iface}")),
            Err(e) => log(format!(
                "could not restore {name:?}: {e} (run `nmcli connection up {name:?}`)"
            )),
        },
        None => log("no previous connection to restore".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_nmcli_progress_output() {
        let raw = "\x1b[2K\rWaiting\r\x1b[2K\rDevice 'wlp2s0' successfully activated.\n";
        assert_eq!(
            clean_terminal_output(raw),
            "Device 'wlp2s0' successfully activated.\n"
        );
        assert_eq!(channel_of(2462), " (2.4 GHz channel 11)");
        assert_eq!(channel_of(5180), " (5 GHz channel 36)");
    }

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
