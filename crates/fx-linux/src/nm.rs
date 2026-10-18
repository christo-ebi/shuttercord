//! NetworkManager via `nmcli`: find the Wi-Fi device, join the camera's open AP,
//! and put the previous connection back. All functions block; call them from
//! `spawn_blocking` in async code.

use std::{
    process::Command,
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};

pub fn nmcli(args: &[&str]) -> Result<String> {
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
pub fn clean_terminal_output(s: &str) -> String {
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

/// Channel, frequency and our IPv4 address on `iface`, for logs.
pub fn link_summary(iface: &str) -> String {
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

/// Link quality of a connected Wi-Fi interface, from `iw dev <iface> link`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WifiLink {
    pub ssid: String,
    pub freq_mhz: u32,
    pub signal_dbm: Option<i32>,
    /// Negotiated PHY rates in Mbit/s (not throughput).
    pub rx_mbps: Option<f32>,
    pub tx_mbps: Option<f32>,
}

impl std::fmt::Display for WifiLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let opt = |v: Option<f32>| v.map(|v| format!("{v:.0}")).unwrap_or_else(|| "?".into());
        write!(
            f,
            "{} {} MHz{} · signal {} dBm · PHY rx {} / tx {} Mbit/s",
            self.ssid,
            self.freq_mhz,
            channel_of(self.freq_mhz),
            self.signal_dbm
                .map(|v| v.to_string())
                .unwrap_or_else(|| "?".into()),
            opt(self.rx_mbps),
            opt(self.tx_mbps)
        )
    }
}

pub fn wifi_link(iface: &str) -> Option<WifiLink> {
    let out = Command::new("iw")
        .args(["dev", iface, "link"])
        .output()
        .ok()?;
    parse_iw_link(&String::from_utf8_lossy(&out.stdout))
}

pub fn parse_iw_link(text: &str) -> Option<WifiLink> {
    let mut l = WifiLink::default();
    let num = |s: &str| {
        s.split_whitespace()
            .next()
            .and_then(|v| v.parse::<f32>().ok())
    };
    for line in text.lines().map(str::trim) {
        if let Some(v) = line.strip_prefix("SSID: ") {
            l.ssid = v.to_string();
        } else if let Some(v) = line.strip_prefix("freq: ") {
            l.freq_mhz = num(v)? as u32;
        } else if let Some(v) = line.strip_prefix("signal: ") {
            l.signal_dbm = num(v).map(|v| v as i32);
        } else if let Some(v) = line.strip_prefix("rx bitrate: ") {
            l.rx_mbps = num(v);
        } else if let Some(v) = line.strip_prefix("tx bitrate: ") {
            l.tx_mbps = num(v);
        }
    }
    (!l.ssid.is_empty()).then_some(l)
}

pub fn channel_of(mhz: u32) -> String {
    match mhz {
        2412..=2472 => format!(" (2.4 GHz channel {})", (mhz - 2407) / 5),
        2484 => " (2.4 GHz channel 14)".into(),
        5000..=5900 => format!(" (5 GHz channel {})", (mhz - 5000) / 5),
        _ => String::new(),
    }
}

pub fn first_wifi_device() -> Option<String> {
    nmcli(&["-t", "-f", "DEVICE,TYPE", "device"])
        .ok()?
        .lines()
        .find_map(|l| {
            let (dev, ty) = l.split_once(':')?;
            (ty == "wifi").then(|| dev.to_string())
        })
}

/// Name of the connection currently active on `iface`, to restore later.
pub fn active_connection(iface: &str) -> Option<String> {
    nmcli(&["-t", "-f", "NAME,DEVICE", "connection", "show", "--active"])
        .ok()?
        .lines()
        .find_map(|l| {
            let (name, dev) = l.rsplit_once(':')?;
            (dev == iface).then(|| name.replace("\\:", ":"))
        })
}

/// Wait for `ssid` to show up in scans (the camera's AP appears 5–10 s after it
/// reports "ready", spec/wifi.md), then connect to it.
pub fn join_open_network(ssid: &str, iface: &str, log: &mut dyn FnMut(String)) -> Result<()> {
    let started = Instant::now();
    let mut seen = false;
    while started.elapsed() < JOIN_WAIT {
        // NetworkManager refuses a rescan while one runs or right after one; the
        // list below then shows the latest results without starting another.
        if let Err(e) = nmcli(&["device", "wifi", "rescan", "ifname", iface])
            && !is_scan_busy(&e.to_string())
        {
            log(format!("rescan: {e}"));
        }
        let list = nmcli(&[
            "-t", "-f", "SSID", "device", "wifi", "list", "ifname", iface, "--rescan", "no",
        ])
        .unwrap_or_default();
        if list.lines().any(|l| l == ssid) {
            seen = true;
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    if !seen {
        bail!(
            "the camera's network {ssid:?} did not appear within {} s",
            JOIN_WAIT.as_secs()
        );
    }
    log(format!(
        "{ssid:?} visible after {:.1} s",
        started.elapsed().as_secs_f64()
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

const JOIN_WAIT: Duration = Duration::from_secs(40);

fn is_scan_busy(error: &str) -> bool {
    let e = error.to_ascii_lowercase();
    e.contains("not allowed") || e.contains("scanning")
}

pub fn restore(previous: Option<&str>, iface: &str, log: &mut dyn FnMut(String)) {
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
    fn parses_iw_link() {
        let text = "Connected to aa:bb:cc:dd:ee:ff (on wlp2s0)\n\tSSID: FUJIFILM-X-T200-0000\n\tfreq: 2437.0\n\
                    \tRX: 123 bytes (4 packets)\n\tsignal: -42 dBm\n\trx bitrate: 65.0 MBit/s MCS 7\n\ttx bitrate: 58.5 MBit/s MCS 6\n";
        let l = parse_iw_link(text).unwrap();
        assert_eq!(
            (l.ssid.as_str(), l.freq_mhz, l.signal_dbm),
            ("FUJIFILM-X-T200-0000", 2437, Some(-42))
        );
        assert_eq!((l.rx_mbps, l.tx_mbps), (Some(65.0), Some(58.5)));
        assert!(parse_iw_link("Not connected.").is_none());
    }

    #[test]
    fn busy_scanner_is_not_an_error() {
        assert!(is_scan_busy(
            "nmcli device wifi rescan ifname wlp2s0: Error: Scanning not allowed while already scanning."
        ));
        assert!(is_scan_busy(
            "Error: Scanning not allowed immediately following previous scan."
        ));
        assert!(!is_scan_busy("Error: Device 'wlp9s9' not found."));
    }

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
}
