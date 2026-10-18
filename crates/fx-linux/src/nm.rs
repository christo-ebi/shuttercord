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
