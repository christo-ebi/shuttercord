//! `fxctl wifi remote-test`: remote shooting checked against the photos themselves.
//!
//! Each trial changes one setting (or the focus point) the way the desktop app does,
//! waits for the camera to report it, and takes a photo. Afterwards the settings are
//! put back, the camera goes to its gallery, and the first 256 KB of every new photo
//! (where the EXIF is) is read and compared with what was asked for.

use std::{
    collections::HashMap,
    fmt::Write as _,
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use fx_proto::{
    codes::{events as ev, properties as prop},
    container::{ContainerKind, take_container},
    dataset::{DevicePropDesc, PropForm, PropValue},
    exif,
    fuji_remote::{self, FocusPoint},
    policy::REMOTE_SETTINGS,
};
use fx_session::{PtpSession, SessionError};
use fx_transport::{
    PtpTransport,
    ptpip::{CAMERA_IP, EventStream, LiveViewStream},
};

#[derive(Debug, Clone, Copy)]
enum Action {
    Set(u16, u32),
    Focus(u8, u8),
}

struct Trial {
    group: &'static str,
    action: Action,
    label: String,
}

struct Outcome {
    trial: Trial,
    /// The command was accepted (or why not).
    sent: Result<(), String>,
    /// What the camera reported afterwards (D212): the setting, or D17C for focus.
    reported: Option<u32>,
    /// D209 after a focus trial.
    focus_status: Option<u32>,
    captured: Result<(), String>,
}

const GROUPS: [&str; 6] = ["iso", "ev", "wb", "film", "focus", "focus-sweep"];
const FOCUS_POINTS: [(f32, f32); 7] = [
    (0.0, 0.0),
    (1.0, 0.0),
    (0.0, 1.0),
    (1.0, 1.0),
    (0.5, 0.5),
    (0.08, 0.15),
    (0.92, 0.85),
];

pub async fn run(only: &[String], yes: bool, out: &Path, interface: Option<&str>) -> Result<()> {
    for g in only {
        anyhow::ensure!(
            GROUPS.contains(&g.as_str()),
            "unknown group {g:?} (use {GROUPS:?})"
        );
    }
    let want = |g: &str| only.iter().any(|o| o == g);
    if !yes {
        // The X-T200's lists in P mode (spec/wifi.md): 4 ISO, 2 EV, 10 WB, 11 film.
        let n: usize = [
            ("iso", 4),
            ("ev", 2),
            ("wb", 10),
            ("film", 11),
            ("focus", 7),
            ("focus-sweep", 27),
        ]
        .iter()
        .filter(|(g, _)| want(g))
        .map(|(_, n)| n)
        .sum();
        println!(
            "This takes about {n} photos onto the camera's card ({}), then reads their \
             metadata back.\nSettings are put back afterwards; the photos stay on the card.\n\
             Run again with --yes to go ahead.",
            only.join(", ")
        );
        return Ok(());
    }

    let (mut s, guard) = fx_linux::camera::connect_wifi(
        interface,
        fx_proto::policy::Policy::default(),
        fx_proto::ble_payload::WifiFunction::LiveView,
        &mut |m| eprintln!("{m}"),
    )
    .await?;
    let iface = guard.interface().to_string();
    let mut report = String::new();
    let result = async {
        s.fuji_wifi_enter_remote()
            .await
            .context("entering remote mode")?;
        let oc = s
            .initiate_open_capture()
            .await
            .context("InitiateOpenCapture")?;
        s.fuji_events().await?;
        tokio::time::sleep(Duration::from_millis(50)).await;
        let mut events = EventStream::connect(CAMERA_IP, Some(&iface))
            .await
            .context("event socket 55741")?;
        let lv = LiveViewStream::connect(CAMERA_IP, Some(&iface))
            .await
            .context("live view socket 55742")?;
        // The camera expects its live view to be read.
        let drain = tokio::spawn(async move {
            let mut lv = lv;
            while lv.next_frame(Duration::from_secs(5)).await.is_ok() {}
        });

        let props = s.fuji_remote_props().await.context("control list 0x902B")?;
        s.allow_remote_settings(&props);
        let start: HashMap<u16, u32> = s.fuji_events().await?.into_iter().collect();
        let trials = plan(&want, &props);
        eprintln!("{} trials", trials.len());

        let mut evbuf = Vec::new();
        let mut outcomes = Vec::new();
        for (i, trial) in trials.into_iter().enumerate() {
            eprintln!("[{}] {} {}", i + 1, trial.group, trial.label);
            outcomes.push(run_trial(&mut s, &mut events, &mut evbuf, trial).await?);
        }

        // Put everything back as it was.
        for &code in REMOTE_SETTINGS {
            if let Some(&v) = start.get(&code)
                && s.fuji_events()
                    .await?
                    .iter()
                    .any(|(p, now)| *p == code && *now != v)
                && let Err(e) = s.set_remote_setting(code, v).await
            {
                eprintln!("restoring {code:#06X}: {e}");
            }
        }
        if let Some(&p) = start.get(&prop::FUJI_FOCUS_POINT_VALUE) {
            let _ = s.fuji_focus_at(FocusPoint::from_raw(p)).await;
            let _ = s.fuji_release_focus().await;
        }

        s.terminate_open_capture(oc).await.ok();
        drain.abort();
        let count = s.fuji_wifi_remote_to_gallery().await.context("gallery")?;
        let shots = outcomes.iter().filter(|o| o.captured.is_ok()).count() as u32;
        eprintln!("gallery: {count} objects; reading the newest {shots}");

        std::fs::create_dir_all(out)?;
        let mut newest = shots;
        for o in &outcomes {
            let meta = if o.captured.is_ok() {
                // Handle 1 is the newest photo, so the first trial is handle `shots`.
                let handle = newest;
                newest -= 1;
                let mut head = Vec::new();
                let read = s
                    .download_partial(handle, 0, 256 * 1024, &mut |chunk, _| {
                        head.extend_from_slice(chunk)
                    })
                    .await;
                let name = s
                    .object_info(handle)
                    .await
                    .map(|i| i.filename)
                    .unwrap_or_default();
                match read {
                    Ok(_) => {
                        std::fs::write(out.join(format!("{name}.head")), &head)?;
                        Some((name, exif::from_jpeg(&head)))
                    }
                    Err(e) => {
                        eprintln!("reading handle {handle}: {e}");
                        None
                    }
                }
            } else {
                None
            };
            let line = verdict(o, meta.as_ref());
            println!("{line}");
            writeln!(report, "{line}")?;
        }
        anyhow::Ok(())
    }
    .await;
    s.close().await.ok();
    if let Some(m) = guard.restore().await {
        eprintln!("{m}");
    }
    if !report.is_empty() {
        std::fs::create_dir_all(out)?;
        let path = out.join("report.txt");
        std::fs::write(&path, &report)?;
        println!("report: {}", path.display());
    }
    result
}

/// The trials, from the values the camera offers right now.
fn plan(want: &dyn Fn(&str) -> bool, props: &[DevicePropDesc]) -> Vec<Trial> {
    let offered = |code: u16| -> Vec<u32> {
        props
            .iter()
            .find(|d| d.code == code)
            .and_then(|d| match &d.form {
                PropForm::Enum(v) => Some(
                    v.iter()
                        .filter_map(|x| match x {
                            PropValue::UInt(u) => Some(*u as u32),
                            _ => None,
                        })
                        .collect(),
                ),
                _ => None,
            })
            .unwrap_or_default()
    };
    let set = |group, code, values: Vec<u32>| {
        values.into_iter().map(move |v| Trial {
            group,
            action: Action::Set(code, v),
            label: fuji_remote::format_setting(code, v),
        })
    };
    let pick = |code, wanted: &[u32]| -> Vec<u32> {
        let o = offered(code);
        wanted.iter().copied().filter(|v| o.contains(v)).collect()
    };
    let mut t: Vec<Trial> = Vec::new();
    if want("iso") {
        t.extend(set(
            "iso",
            prop::FUJI_ISO,
            pick(prop::FUJI_ISO, &[0xC8, 0x320, 0xC80, 0x8000_0640]),
        ));
    }
    if want("ev") {
        // −1 and +⅔ EV, written directly (the official app steps with 0x902E instead).
        let ev = prop::EXPOSURE_BIAS_COMPENSATION;
        t.extend(set("ev", ev, pick(ev, &[0xFC18, 0x029B])));
    }
    if want("wb") {
        t.extend(set("wb", prop::WHITE_BALANCE, offered(prop::WHITE_BALANCE)));
    }
    if want("film") {
        t.extend(set(
            "film",
            prop::FUJI_FILM_SIMULATION,
            offered(prop::FUJI_FILM_SIMULATION),
        ));
    }
    if want("focus-sweep") {
        // Every column along the middle row and every row along the middle column,
        // one past each end, then the candidate corners: maps the focus grid.
        let points = (0..=14u8)
            .map(|x| (x, 4u8))
            .chain((0..=8u8).filter(|y| *y != 4).map(|y| (7u8, y)))
            .chain([(1, 1), (13, 1), (1, 7), (13, 7)]);
        for (x, y) in points {
            t.push(Trial {
                group: "sweep",
                action: Action::Focus(x, y),
                label: format!("point ({x}, {y})"),
            });
        }
    }
    if want("focus") {
        // Positions in the picture, mapped the way the desktop app maps clicks.
        let grid = focus_grid(props);
        for (fx, fy) in FOCUS_POINTS {
            let FocusPoint { x, y, .. } = grid.point_at(fx, fy);
            t.push(Trial {
                group: "focus",
                action: Action::Focus(x, y),
                label: format!("cell ({x}, {y})"),
            });
        }
    }
    t
}

/// The focus grid, from the camera's range for D17C.
fn focus_grid(props: &[DevicePropDesc]) -> fuji_remote::FocusGrid {
    let max = props
        .iter()
        .find(|d| d.code == prop::FUJI_FOCUS_POINT_VALUE)
        .and_then(|d| match &d.form {
            PropForm::Range {
                max: PropValue::UInt(m),
                ..
            } => Some(*m as u32),
            _ => None,
        })
        .unwrap_or(0x1009_0D07);
    fuji_remote::FocusGrid::from_range_max(max)
}

async fn run_trial<T: PtpTransport>(
    s: &mut PtpSession<T>,
    events: &mut EventStream,
    evbuf: &mut Vec<u8>,
    trial: Trial,
) -> Result<Outcome> {
    let refused = |e: SessionError| -> Result<String> {
        if e.response_code().is_some() || matches!(e, SessionError::Blocked(_)) {
            Ok(e.to_string())
        } else {
            Err(e.into())
        }
    };
    let (sent, watch, target) = match trial.action {
        Action::Set(code, v) => match s.set_remote_setting(code, v).await {
            Ok(()) => (Ok(()), code, Some(v)),
            Err(e) => (Err(refused(e)?), code, Some(v)),
        },
        Action::Focus(x, y) => {
            let now: HashMap<u16, u32> = s.fuji_events().await?.into_iter().collect();
            let rest = now
                .get(&prop::FUJI_FOCUS_POINT_VALUE)
                .map_or(0x1009, |v| FocusPoint::from_raw(*v).rest);
            if now.get(&prop::FUJI_FOCUS_STATUS) == Some(&1) {
                let _ = s.fuji_release_focus().await;
            }
            let p = FocusPoint { x, y, rest };
            match s.fuji_focus_at(p).await {
                Ok(()) => (Ok(()), prop::FUJI_FOCUS_POINT_VALUE, Some(p.raw())),
                Err(e) => (Err(refused(e)?), prop::FUJI_FOCUS_POINT_VALUE, None),
            }
        }
    };
    // Wait (up to 3 s) for the camera to report the value; for focus, also for D209.
    let mut reported = None;
    let mut focus_status = None;
    let until = Instant::now() + Duration::from_secs(3);
    while Instant::now() < until {
        let now: HashMap<u16, u32> = s.fuji_events().await?.into_iter().collect();
        if let Some(v) = now.get(&watch) {
            reported = Some(*v);
        }
        focus_status = now.get(&prop::FUJI_FOCUS_STATUS).copied().or(focus_status);
        let value_ok = target.is_some_and(|t| reported.is_some_and(|r| r & 0xFFFF == t & 0xFFFF));
        let focus_done = !matches!(trial.action, Action::Focus(..)) || focus_status == Some(1);
        if value_ok && focus_done {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let captured = capture(s, events, evbuf).await?;
    Ok(Outcome {
        trial,
        sent,
        reported,
        focus_status,
        captured,
    })
}

/// InitiateCapture, 0x9022 once the exposure is reported (0xC001, or after 3 s),
/// then wait for CaptureComplete. The outer error is a lost link.
async fn capture<T: PtpTransport>(
    s: &mut PtpSession<T>,
    events: &mut EventStream,
    buf: &mut Vec<u8>,
) -> Result<Result<(), String>> {
    let tid = match s.fuji_initiate_capture().await {
        Ok(t) => t,
        Err(e) if e.response_code().is_some() => return Ok(Err(e.to_string())),
        Err(e) => return Err(e.into()),
    };
    let start = Instant::now();
    let mut continued = false;
    while start.elapsed() < Duration::from_secs(15) {
        buf.extend(events.read_available(Duration::from_millis(200)).await?);
        while let Some(c) = take_container(buf) {
            let Ok(c) = c else { continue };
            if c.kind != ContainerKind::Event || c.params.first() != Some(&tid) {
                continue;
            }
            if c.code == ev::FUJI_EVENT_C001 && !continued {
                continued = true;
                s.fuji_capture_continue().await.ok();
            }
            if c.code == ev::CAPTURE_COMPLETE {
                return Ok(Ok(()));
            }
        }
        if !continued && start.elapsed() > Duration::from_secs(3) {
            continued = true;
            s.fuji_capture_continue().await.ok();
        }
    }
    Ok(Err("no CaptureComplete within 15 s".into()))
}

/// One line per trial: what was asked, what the camera reported, what the photo says.
fn verdict(o: &Outcome, meta: Option<&(String, Option<exif::Exif>)>) -> String {
    let t = &o.trial;
    let asked = format!("{:<5} {:<24}", t.group, t.label);
    let sent = match &o.sent {
        Ok(()) => String::new(),
        Err(e) => format!("  REFUSED: {e}"),
    };
    let reported = o.reported.map_or("–".into(), |v| format!("{v:#X}"));
    let shot = match (&o.captured, meta) {
        (Err(e), _) => return format!("{asked} camera={reported}{sent}  NO PHOTO: {e}"),
        (Ok(()), None) => return format!("{asked} camera={reported}{sent}  photo unread"),
        (Ok(()), Some((name, None))) => {
            return format!("{asked} camera={reported}{sent}  {name}: no EXIF");
        }
        (Ok(()), Some((name, Some(e)))) => (name, e),
    };
    let (name, e) = shot;
    let fuji = |tag| e.fuji(tag).map_or("–".into(), |v| v.to_string());
    let check = match t.action {
        Action::Set(prop::FUJI_ISO, v) => {
            let iso = e.iso().unwrap_or(0);
            let want = v & 0x00FF_FFFF;
            let ok = if v & 0x8000_0000 != 0 {
                iso <= want
            } else {
                iso == want
            };
            format!("EXIF ISO {iso}  {}", if ok { "OK" } else { "MISMATCH" })
        }
        Action::Set(prop::EXPOSURE_BIAS_COMPENSATION, v) => {
            let bias = e.exposure_bias().unwrap_or(f64::NAN);
            let ok = (bias - fuji_remote::ev(v) as f64).abs() < 0.05;
            format!(
                "EXIF bias {bias:+.2}  {}",
                if ok { "OK" } else { "MISMATCH" }
            )
        }
        Action::Set(prop::WHITE_BALANCE, _) => format!("Fuji WB (1002) {}", fuji(0x1002)),
        Action::Set(prop::FUJI_FILM_SIMULATION, _) => format!(
            "Fuji film (1401) {}  saturation (1003) {}",
            fuji(0x1401),
            fuji(0x1003)
        ),
        Action::Focus(x, y) => {
            let w = e.get(0xA002).and_then(|v| v.first()).unwrap_or(6000.0);
            let h = e.get(0xA003).and_then(|v| v.first()).unwrap_or(3376.0);
            let at = FocusPoint::from_raw(o.reported.unwrap_or(0));
            let kept = if (at.x, at.y) == (x, y) {
                "kept".to_string()
            } else {
                format!("camera set ({}, {})", at.x, at.y)
            };
            match e.fuji(0x1023) {
                Some(exif::Value::Numbers(p)) if p.len() == 2 => format!(
                    "{kept} AF={}  photo focus px ({}, {}) = ({:.1}%, {:.1}%)",
                    o.focus_status.unwrap_or(0),
                    p[0],
                    p[1],
                    p[0] / w * 100.0,
                    p[1] / h * 100.0
                ),
                _ => format!("{kept}  no focus position in the photo"),
            }
        }
        Action::Set(..) => String::new(),
    };
    format!("{asked} camera={reported}{sent}  {name}: {check}")
}
