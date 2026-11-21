//! Remote shooting over Wi-Fi (docs/remote-control-plan.md, phases 1–2), following
//! what the official app does (spec/wifi.md, cap-wifi-20261020-app).
//!
//! [`Worker`] runs inside the live view worker, between frames: it feeds the page's
//! commands to the shared `fx_session::remote::RemoteDriver` and forwards its
//! updates. [`Remote`] is the page's side: the latest state for the readout, the
//! focus box and the shutter button.

use std::{collections::HashMap, sync::Arc};

use fx_proto::{
    codes::properties as prop,
    dataset::{DevicePropDesc, PropForm, PropValue},
    fuji_remote::{self, FocusGrid, FocusPoint},
    policy::REMOTE_SETTINGS,
};
use fx_session::{
    PtpSession,
    remote::{RemoteDriver, RemoteUpdate},
};
use fx_transport::PtpTransport;
use iced::widget::image;
use tokio::sync::mpsc;

pub use fx_session::remote::RemoteCmd as Cmd;

/// From the worker to the page.
#[derive(Debug, Clone)]
pub enum Update {
    Ready(mpsc::Sender<Cmd>),
    /// The controls remote mode offers (0x902B), with their allowed values.
    Props(Arc<Vec<DevicePropDesc>>),
    /// The camera's state (`D212`), sent when it changes.
    Values(Arc<HashMap<u16, u32>>),
    Shooting,
    Shot,
    Failed(String),
}

impl From<RemoteUpdate> for Update {
    fn from(u: RemoteUpdate) -> Self {
        match u {
            RemoteUpdate::Props(p) => Self::Props(p),
            RemoteUpdate::Values(v) => Self::Values(v),
            RemoteUpdate::Shooting => Self::Shooting,
            RemoteUpdate::Shot => Self::Shot,
            RemoteUpdate::Failed(why) => Self::Failed(why),
        }
    }
}

type Tx = mpsc::Sender<crate::webcam::StreamEvent>;

/// The shared [`RemoteDriver`] plus the page's command channel.
pub struct Worker {
    cmds: mpsc::Receiver<Cmd>,
    driver: RemoteDriver,
}

async fn forward(tx: &Tx, out: &mut Vec<RemoteUpdate>) {
    for u in out.drain(..) {
        let _ = tx.send(crate::webcam::StreamEvent::Remote(u.into())).await;
    }
}

impl Worker {
    pub async fn start<T: PtpTransport>(
        s: &mut PtpSession<T>,
        tx: &Tx,
    ) -> Result<Self, anyhow::Error> {
        let (cmd_tx, cmds) = mpsc::channel(8);
        let mut out = Vec::new();
        let driver = RemoteDriver::start(s, &mut out).await?;
        forward(tx, &mut out).await;
        let _ = tx
            .send(crate::webcam::StreamEvent::Remote(Update::Ready(cmd_tx)))
            .await;
        Ok(Self { cmds, driver })
    }

    /// Between two frames: camera events, the page's commands, the state poll.
    pub async fn tick<T: PtpTransport>(
        &mut self,
        s: &mut PtpSession<T>,
        event_bytes: &[u8],
        tx: &Tx,
    ) -> Result<(), anyhow::Error> {
        let mut cmds = Vec::new();
        while let Ok(cmd) = self.cmds.try_recv() {
            cmds.push(cmd);
        }
        let mut out = Vec::new();
        let r = self.driver.tick(s, event_bytes, cmds, &mut out).await;
        forward(tx, &mut out).await;
        Ok(r?)
    }
}

/// One choice in a setting's control.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub code: u16,
    pub value: u32,
    label: String,
}

impl std::fmt::Display for Choice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.label)
    }
}

/// A camera setting the app can change, with the values the camera offers now.
pub struct Control {
    pub code: u16,
    pub choices: Vec<Choice>,
    pub current: Option<Choice>,
}

/// The page's view of the camera while remote shooting runs.
#[derive(Default)]
pub struct Remote {
    cmd: Option<mpsc::Sender<Cmd>>,
    props: Arc<Vec<DevicePropDesc>>,
    values: Arc<HashMap<u16, u32>>,
    /// The settings when live view started, for "Undo changes".
    start: HashMap<u16, u32>,
    /// A photo is being taken.
    pub shooting: bool,
    /// The result of the last action, or why it failed.
    pub note: Option<String>,
    /// The preview frame from the moment the shutter fired.
    pub last_shot: Option<image::Handle>,
    /// Pointer position over the picture, as fractions of its width and height.
    pub cursor: Option<(f32, f32)>,
}

impl Remote {
    pub fn ready(&self) -> bool {
        self.cmd.is_some()
    }

    pub fn apply(&mut self, u: Update, frame: Option<&image::Handle>) {
        match u {
            Update::Ready(cmd) => self.cmd = Some(cmd),
            Update::Props(p) => self.props = p,
            Update::Values(v) => {
                if self.start.is_empty() {
                    self.start = REMOTE_SETTINGS
                        .iter()
                        .filter_map(|c| Some((*c, *v.get(c)?)))
                        .collect();
                }
                self.values = v;
            }
            Update::Shooting => {
                self.shooting = true;
                self.note = None;
                self.last_shot = frame.cloned();
            }
            Update::Shot => {
                self.shooting = false;
                self.note = Some(match self.values.get(&prop::FUJI_SHOTS_REMAINING) {
                    Some(n) => format!("Saved on the camera's card · {n} shots left"),
                    None => "Saved on the camera's card".into(),
                });
            }
            Update::Failed(e) => {
                self.shooting = false;
                self.note = Some(e);
            }
        }
    }

    pub fn shoot(&mut self) {
        if self.shooting {
            return;
        }
        if let Some(cmd) = &self.cmd {
            let _ = cmd.try_send(Cmd::Shoot);
        }
    }

    /// The settings the camera lets the app change now (from its control list),
    /// in the order exposure compensation, ISO, white balance, film simulation.
    pub fn controls(&self) -> Vec<Control> {
        REMOTE_SETTINGS
            .iter()
            .filter_map(|&code| {
                let d = self.props.iter().find(|d| d.code == code && d.writable)?;
                let PropForm::Enum(values) = &d.form else {
                    return None;
                };
                let choices: Vec<Choice> = values
                    .iter()
                    .filter_map(|v| match v {
                        PropValue::UInt(u) => Some(*u as u32),
                        _ => None,
                    })
                    .map(|value| Choice {
                        code,
                        value,
                        label: fuji_remote::format_setting(code, value),
                    })
                    .collect();
                let mask = width_mask(d.datatype);
                let current = self.values.get(&code).and_then(|cur| {
                    choices
                        .iter()
                        .find(|c| c.value & mask == cur & mask)
                        .cloned()
                });
                Some(Control {
                    code,
                    choices,
                    current,
                })
            })
            .collect()
    }

    pub fn set(&mut self, code: u16, value: u32) {
        if let Some(cmd) = &self.cmd {
            self.note = None;
            let _ = cmd.try_send(Cmd::Set(code, value));
        }
    }

    /// Settings changed from when live view started, that can be put back.
    pub fn changed(&self) -> Vec<(u16, u32)> {
        let controls = self.controls();
        self.start
            .iter()
            .filter(|(code, start)| {
                controls.iter().any(|c| {
                    c.code == **code
                        && c.current.as_ref().is_some_and(|cur| cur.value != **start)
                        && c.choices.iter().any(|x| x.value == **start)
                })
            })
            .map(|(c, v)| (*c, *v))
            .collect()
    }

    pub fn undo(&mut self) {
        for (code, value) in self.changed() {
            self.set(code, value);
        }
    }

    /// Focus at the pointer's position.
    pub fn focus_at_cursor(&mut self) {
        let (Some((fx, fy)), Some(cmd)) = (self.cursor, &self.cmd) else {
            return;
        };
        if self.shooting {
            return;
        }
        let point = self.grid().point_at(fx, fy);
        let _ = cmd.try_send(Cmd::FocusAt(point));
    }

    /// Where the focus points are, from the camera's range for D17C (else the
    /// X-T200's), keeping the upper half the camera currently reports.
    fn grid(&self) -> FocusGrid {
        let max = self
            .props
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
        let mut g = FocusGrid::from_range_max(max);
        if let Some(v) = self.values.get(&prop::FUJI_FOCUS_POINT_VALUE) {
            g.rest = FocusPoint::from_raw(*v).rest;
        }
        g
    }

    /// The focus box as (x, y, width, height) fractions of the picture: one pitch
    /// square around the current point's centre.
    pub fn focus_box(&self) -> Option<(f32, f32, f32, f32)> {
        let p = FocusPoint::from_raw(*self.values.get(&prop::FUJI_FOCUS_POINT_VALUE)?);
        if p.x == 0 || p.y == 0 {
            return None; // not a valid point; the camera uses its centre
        }
        let g = self.grid();
        let (cx, cy) = g.centre(p);
        let (w, h) = g.pitch;
        Some((cx - w / 2.0, cy - h / 2.0, w, h))
    }

    /// The camera holds focus (D209 = 1).
    pub fn focused(&self) -> bool {
        self.values.get(&prop::FUJI_FOCUS_STATUS) == Some(&1)
    }

    /// Mode, movie mode and shots left: what the setting controls don't show.
    pub fn status_line(&self) -> String {
        let v = |code| self.values.get(&code).copied();
        let mut parts = Vec::new();
        if let Some(m) = v(prop::EXPOSURE_PROGRAM_MODE) {
            parts.push(format!("Mode {}", fuji_remote::format_program(m)));
        }
        // Read-only for now: the camera refuses direct writes (spec/wifi.md).
        if let Some(e) = v(prop::EXPOSURE_BIAS_COMPENSATION) {
            parts.push(format!("{} EV", fuji_remote::format_ev(e)));
        }
        if v(prop::FUJI_MOVIE_MODE) == Some(1) {
            parts.push("Movie mode".into());
        }
        if let Some(n) = v(prop::FUJI_SHOTS_REMAINING) {
            parts.push(format!("{n} shots left"));
        }
        parts.join("  ·  ")
    }

    /// One line of the camera's current settings.
    pub fn readout(&self) -> String {
        let v = |code| self.values.get(&code).copied();
        let mut parts = Vec::new();
        if let Some(m) = v(prop::EXPOSURE_PROGRAM_MODE) {
            parts.push(fuji_remote::format_program(m));
        }
        if let Some(e) = v(prop::EXPOSURE_BIAS_COMPENSATION) {
            parts.push(format!("{} EV", fuji_remote::format_ev(e)));
        }
        if let Some(i) = v(prop::FUJI_ISO) {
            parts.push(format!("ISO {}", fuji_remote::format_iso(i)));
        }
        if let Some(w) = v(prop::WHITE_BALANCE) {
            parts.push(format!("WB {}", fuji_remote::format_white_balance(w)));
        }
        if let Some(f) = v(prop::FUJI_FILM_SIMULATION) {
            parts.push(fuji_remote::format_film_simulation(f));
        }
        if v(prop::FUJI_MOVIE_MODE) == Some(1) {
            parts.push("Movie mode".into());
        }
        if let Some(n) = v(prop::FUJI_SHOTS_REMAINING) {
            parts.push(format!("{n} shots left"));
        }
        parts.join("  ·  ")
    }
}

/// The four settings as the X-T200 lists them in P mode (0x902B,
/// cap-wifi-20261020-app), for the layout demo and tests.
pub fn sample_controls() -> Vec<DevicePropDesc> {
    use fx_proto::dataset::datatype::{UINT16, UINT32};
    let desc = |code, datatype, current: u128, values: Vec<u128>| DevicePropDesc {
        code,
        datatype,
        writable: true,
        default: PropValue::UInt(values[0]),
        current: PropValue::UInt(current),
        form: PropForm::Enum(values.into_iter().map(PropValue::UInt).collect()),
    };
    // −5 … +5 EV in thirds, as signed thousandths in a u16.
    let ev: Vec<u128> = (-15..=15)
        .map(|t: i32| ((t as f64 * 1000.0 / 3.0).round() as i16 as u16) as u128)
        .collect();
    vec![
        desc(prop::EXPOSURE_BIAS_COMPENSATION, UINT16, 0x3E8, ev),
        desc(
            prop::FUJI_ISO,
            UINT32,
            0x8000_0C80,
            vec![
                0x8000_1900,
                0x8000_0C80,
                0x8000_0640,
                0x8000_0320,
                0x8000_0190,
                0x4000_C800,
                0x4000_6400,
                0x3200,
                0x2710,
                0x1F40,
                0x1900,
                0x1388,
                0xFA0,
                0xC80,
                0x9C4,
                0x7D0,
                0x640,
                0x4E2,
                0x3E8,
                0x320,
                0x280,
                0x1F4,
                0x190,
                0x140,
                0xFA,
                0xC8,
                0x4000_0064,
            ],
        ),
        desc(
            prop::WHITE_BALANCE,
            UINT16,
            2,
            vec![
                2, 4, 6, 0x8001, 0x8002, 0x8003, 0x8006, 0x800A, 0x800B, 0x800C,
            ],
        ),
        desc(
            prop::FUJI_FILM_SIMULATION,
            UINT16,
            1,
            vec![1, 2, 3, 4, 5, 11, 6, 7, 8, 9, 10],
        ),
    ]
}

/// Bits a value of this data type occupies: D212 reports every value as a u32.
fn width_mask(datatype: u16) -> u32 {
    use fx_proto::dataset::datatype::*;
    match datatype {
        INT8 | UINT8 => 0xFF,
        INT16 | UINT16 => 0xFFFF,
        _ => u32::MAX,
    }
}

/// Rows of pure black at the top and bottom of a frame: the camera letterboxes a
/// 16:9 (or other) picture inside its 640×480 live view. Returns the picture's
/// top and bottom as fractions of the frame height; (0, 1) if there are no bars.
pub fn picture_rows(rgba: &::image::RgbaImage) -> (f32, f32) {
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return (0.0, 1.0);
    }
    let black = |y: u32| {
        (0..w)
            .step_by(4)
            .all(|x| rgba.get_pixel(x, y).0[..3].iter().all(|&c| c <= 8))
    };
    let top = (0..h).take_while(|&y| black(y)).count() as u32;
    if top >= h / 3 {
        return (0.0, 1.0); // a dark scene, not bars
    }
    let bottom = (0..h).rev().take_while(|&y| black(y)).count() as u32;
    if bottom >= h / 3 {
        return (0.0, 1.0);
    }
    (top as f32 / h as f32, (h - bottom) as f32 / h as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote_with(values: &[(u16, u32)]) -> (Remote, mpsc::Receiver<Cmd>) {
        let (tx, rx) = mpsc::channel(4);
        let mut r = Remote::default();
        r.apply(Update::Ready(tx), None);
        r.apply(
            Update::Values(Arc::new(values.iter().copied().collect())),
            None,
        );
        (r, rx)
    }

    #[test]
    fn tap_maps_to_the_focus_grid() {
        let (mut r, mut rx) = remote_with(&[(prop::FUJI_FOCUS_POINT_VALUE, 0x1009_0704)]);
        // Corners of the picture go to the corner points (1-based; 0 is invalid).
        r.cursor = Some((0.0, 0.0));
        r.focus_at_cursor();
        r.cursor = Some((1.0, 1.0));
        r.focus_at_cursor();
        let raw = |rx: &mut mpsc::Receiver<Cmd>| match rx.try_recv() {
            Ok(Cmd::FocusAt(p)) => p.raw(),
            other => panic!("{other:?}"),
        };
        assert_eq!(raw(&mut rx), 0x1009_0101);
        assert_eq!(raw(&mut rx), 0x1009_0D07);
        // The centre point's box is centred on the picture.
        let (x, y, w, h) = r.focus_box().unwrap();
        assert!((x + w / 2.0 - 0.5).abs() < 1e-6 && (y + h / 2.0 - 0.5).abs() < 1e-6);
        // A point the camera rejected (0) has no box.
        r.apply(
            Update::Values(Arc::new(HashMap::from([(
                prop::FUJI_FOCUS_POINT_VALUE,
                0x1009_0000,
            )]))),
            None,
        );
        assert!(r.focus_box().is_none());
    }

    #[test]
    fn readout_and_shot_note() {
        let (mut r, _rx) = remote_with(&[
            (prop::EXPOSURE_PROGRAM_MODE, 2),
            (prop::EXPOSURE_BIAS_COMPENSATION, 0x3E8),
            (prop::FUJI_ISO, 0x8000_0C80),
            (prop::WHITE_BALANCE, 2),
            (prop::FUJI_SHOTS_REMAINING, 1376),
        ]);
        assert_eq!(
            r.readout(),
            "P  ·  +1 EV  ·  ISO Auto (up to 3200)  ·  WB Auto  ·  1376 shots left"
        );
        r.apply(Update::Shooting, None);
        assert!(r.shooting);
        r.apply(Update::Shot, None);
        assert!(!r.shooting);
        assert_eq!(
            r.note.as_deref(),
            Some("Saved on the camera's card · 1376 shots left")
        );
    }

    #[test]
    fn controls_and_undo() {
        let (mut r, mut rx) = remote_with(&[
            (prop::EXPOSURE_BIAS_COMPENSATION, 0x3E8),
            (prop::FUJI_ISO, 0x8000_0C80),
            (prop::WHITE_BALANCE, 2),
            (prop::FUJI_FILM_SIMULATION, 1),
        ]);
        r.apply(Update::Props(Arc::new(sample_controls())), None);
        let controls = r.controls();
        // Exposure compensation is offered by the camera but not writable here.
        let codes: Vec<u16> = controls.iter().map(|c| c.code).collect();
        assert_eq!(
            codes,
            [
                prop::FUJI_ISO,
                prop::WHITE_BALANCE,
                prop::FUJI_FILM_SIMULATION
            ]
        );
        assert_eq!(
            controls[0].current.as_ref().unwrap().to_string(),
            "Auto (up to 3200)"
        );
        assert_eq!(controls[2].choices[3].to_string(), "Monochrome");
        assert!(r.status_line().contains("+1 EV"));
        // The camera applies new values; undo writes the start values back.
        r.set(prop::WHITE_BALANCE, 0x8006);
        assert!(matches!(
            rx.try_recv(),
            Ok(Cmd::Set(prop::WHITE_BALANCE, 0x8006))
        ));
        r.apply(
            Update::Values(Arc::new(HashMap::from([
                (prop::EXPOSURE_BIAS_COMPENSATION, 0x3E8),
                (prop::FUJI_ISO, 0x320),
                (prop::WHITE_BALANCE, 0x8006),
                (prop::FUJI_FILM_SIMULATION, 1),
            ]))),
            None,
        );
        let mut changed = r.changed();
        changed.sort();
        assert_eq!(
            changed,
            [(prop::WHITE_BALANCE, 2), (prop::FUJI_ISO, 0x8000_0C80)]
        );
        r.undo();
        let mut sent = vec![];
        while let Ok(Cmd::Set(c, v)) = rx.try_recv() {
            sent.push((c, v));
        }
        sent.sort();
        assert_eq!(sent, changed);
    }

    #[test]
    fn letterbox_rows() {
        let mut img = ::image::RgbaImage::from_pixel(64, 48, ::image::Rgba([0, 0, 0, 255]));
        for y in 6..42 {
            for x in 0..64 {
                img.put_pixel(x, y, ::image::Rgba([90, 120, 60, 255]));
            }
        }
        assert_eq!(picture_rows(&img), (6.0 / 48.0, 42.0 / 48.0));
        let dark = ::image::RgbaImage::from_pixel(64, 48, ::image::Rgba([0, 0, 0, 255]));
        assert_eq!(picture_rows(&dark), (0.0, 1.0));
    }
}
