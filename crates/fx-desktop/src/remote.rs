//! Remote shooting over Wi-Fi (docs/remote-control-plan.md, phases 1–2), following
//! what the official app does (spec/wifi.md, cap-wifi-20261020-app).
//!
//! [`Worker`] runs inside the live view worker, between frames: it sends the page's
//! commands (take a photo, focus at a point), follows the capture events on port
//! 55741 and polls the camera's state (`D212`). [`Remote`] is the page's side: the
//! latest state for the readout, the focus box and the shutter button.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use fx_proto::{
    codes::{events as ev, properties as prop},
    container::{ContainerKind, take_container},
    dataset::{DevicePropDesc, PropForm, PropValue},
    fuji_remote::{self, FocusPoint},
};
use fx_session::{PtpSession, SessionError};
use fx_transport::PtpTransport;
use iced::widget::image;
use tokio::sync::mpsc;

/// From the page to the worker.
#[derive(Debug, Clone, Copy)]
pub enum Cmd {
    Shoot,
    FocusAt(FocusPoint),
}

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

/// How often the camera's state is read (the official app: every 0.2–3 s).
const POLL: Duration = Duration::from_millis(500);
/// If the camera never reports the exposure (0xC001), 0x9022 is sent anyway.
const CONTINUE_AFTER: Duration = Duration::from_secs(3);
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(15);

struct Capture {
    tid: u32,
    started: Instant,
    continued: bool,
}

pub struct Worker {
    cmds: mpsc::Receiver<Cmd>,
    /// Bytes from the event socket not yet forming a whole container.
    events: Vec<u8>,
    values: HashMap<u16, u32>,
    next_poll: Instant,
    capture: Option<Capture>,
}

type Tx = mpsc::Sender<crate::webcam::StreamEvent>;

async fn send(tx: &Tx, u: Update) {
    let _ = tx.send(crate::webcam::StreamEvent::Remote(u)).await;
}

/// A refusal from the camera is reported and the session goes on; a lost link ends it.
fn refused(e: SessionError) -> Result<String, anyhow::Error> {
    if e.response_code().is_some() {
        Ok(e.to_string())
    } else {
        Err(e.into())
    }
}

impl Worker {
    pub async fn start<T: PtpTransport>(
        s: &mut PtpSession<T>,
        tx: &Tx,
    ) -> Result<Self, anyhow::Error> {
        match s.fuji_remote_props().await {
            Ok(props) => send(tx, Update::Props(Arc::new(props))).await,
            Err(e) => tracing::warn!("remote controls (0x902B): {}", refused(e)?),
        }
        let (cmd_tx, cmds) = mpsc::channel(8);
        send(tx, Update::Ready(cmd_tx)).await;
        Ok(Self {
            cmds,
            events: Vec::new(),
            values: HashMap::new(),
            next_poll: Instant::now(),
            capture: None,
        })
    }

    /// Between two frames: camera events, the page's commands, the state poll.
    pub async fn tick<T: PtpTransport>(
        &mut self,
        s: &mut PtpSession<T>,
        event_bytes: &[u8],
        tx: &Tx,
    ) -> Result<(), anyhow::Error> {
        self.events.extend_from_slice(event_bytes);
        while let Some(c) = take_container(&mut self.events) {
            match c {
                Ok(c) if c.kind == ContainerKind::Event => {
                    tracing::debug!(code = format!("{:#06X}", c.code), params = ?c.params, "camera event");
                    self.on_event(s, c.code, &c.params, tx).await?;
                }
                Ok(_) => {}
                Err(e) => tracing::debug!("event socket: {e}"),
            }
        }
        while let Ok(cmd) = self.cmds.try_recv() {
            self.on_cmd(s, cmd, tx).await?;
        }
        if let Some(c) = &mut self.capture {
            if !c.continued && c.started.elapsed() > CONTINUE_AFTER {
                c.continued = true;
                if let Err(e) = s.fuji_capture_continue().await {
                    tracing::warn!("0x9022: {}", refused(e)?);
                }
            }
            if c.started.elapsed() > CAPTURE_TIMEOUT {
                self.capture = None;
                send(
                    tx,
                    Update::Failed("The camera did not confirm the photo.".into()),
                )
                .await;
            }
        }
        if Instant::now() >= self.next_poll {
            self.next_poll = Instant::now() + POLL;
            let now: HashMap<u16, u32> = s.fuji_events().await?.into_iter().collect();
            // D212 lists what the camera reports; keep earlier values it left out.
            let mut merged = self.values.clone();
            merged.extend(now);
            if merged != self.values {
                self.values = merged;
                send(tx, Update::Values(Arc::new(self.values.clone()))).await;
            }
        }
        Ok(())
    }

    async fn on_cmd<T: PtpTransport>(
        &mut self,
        s: &mut PtpSession<T>,
        cmd: Cmd,
        tx: &Tx,
    ) -> Result<(), anyhow::Error> {
        if self.capture.is_some() {
            return Ok(());
        }
        match cmd {
            Cmd::Shoot => match s.fuji_initiate_capture().await {
                Ok(tid) => {
                    self.capture = Some(Capture {
                        tid,
                        started: Instant::now(),
                        continued: false,
                    });
                    send(tx, Update::Shooting).await;
                }
                Err(e) => send(tx, Update::Failed(format!("Photo: {}", refused(e)?))).await,
            },
            Cmd::FocusAt(point) => {
                // As the official app does: let go of a held focus before moving it.
                if self.values.get(&prop::FUJI_FOCUS_STATUS) == Some(&1)
                    && let Err(e) = s.fuji_release_focus().await
                {
                    tracing::warn!("release focus: {}", refused(e)?);
                }
                if let Err(e) = s.fuji_focus_at(point).await {
                    send(tx, Update::Failed(format!("Focus: {}", refused(e)?))).await;
                }
                self.next_poll = Instant::now();
            }
        }
        Ok(())
    }

    async fn on_event<T: PtpTransport>(
        &mut self,
        s: &mut PtpSession<T>,
        code: u16,
        params: &[u32],
        tx: &Tx,
    ) -> Result<(), anyhow::Error> {
        let Some(c) = &mut self.capture else {
            return Ok(());
        };
        if params.first() != Some(&c.tid) {
            return Ok(());
        }
        match code {
            ev::FUJI_EVENT_C001 if !c.continued => {
                c.continued = true;
                if let Err(e) = s.fuji_capture_continue().await {
                    tracing::warn!("0x9022: {}", refused(e)?);
                }
            }
            ev::CAPTURE_COMPLETE => {
                self.capture = None;
                self.next_poll = Instant::now();
                send(tx, Update::Shot).await;
            }
            _ => {}
        }
        Ok(())
    }
}

/// The page's view of the camera while remote shooting runs.
#[derive(Default)]
pub struct Remote {
    cmd: Option<mpsc::Sender<Cmd>>,
    props: Arc<Vec<DevicePropDesc>>,
    values: Arc<HashMap<u16, u32>>,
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
            Update::Values(v) => self.values = v,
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

    /// Focus at the pointer's position.
    pub fn focus_at_cursor(&mut self) {
        let (Some((fx, fy)), Some(cmd)) = (self.cursor, &self.cmd) else {
            return;
        };
        if self.shooting {
            return;
        }
        let (cols, rows, rest) = self.grid();
        let cell = |f: f32, n: u8| ((f.clamp(0.0, 0.999) * n as f32) as u8).min(n - 1);
        let point = FocusPoint {
            x: cell(fx, cols),
            y: cell(fy, rows),
            rest,
        };
        let _ = cmd.try_send(Cmd::FocusAt(point));
    }

    /// Focus grid size (columns, rows) and the constant upper half, from the
    /// camera's range for D17C, else from the X-T200's observed range.
    fn grid(&self) -> (u8, u8, u16) {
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
        let max = FocusPoint::from_raw(max);
        let rest = self
            .values
            .get(&prop::FUJI_FOCUS_POINT_VALUE)
            .map_or(max.rest, |v| FocusPoint::from_raw(*v).rest);
        (
            max.x.saturating_add(1).max(1),
            max.y.saturating_add(1).max(1),
            rest,
        )
    }

    /// The focus box as (x, y, width, height) fractions of the picture.
    pub fn focus_box(&self) -> Option<(f32, f32, f32, f32)> {
        let p = FocusPoint::from_raw(*self.values.get(&prop::FUJI_FOCUS_POINT_VALUE)?);
        let (cols, rows, _) = self.grid();
        let (w, h) = (1.0 / cols as f32, 1.0 / rows as f32);
        Some((p.x as f32 * w, p.y as f32 * h, w, h))
    }

    /// The camera holds focus (D209 = 1).
    pub fn focused(&self) -> bool {
        self.values.get(&prop::FUJI_FOCUS_STATUS) == Some(&1)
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
            parts.push(format!("Film simulation {f}"));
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
        let (mut r, mut rx) = remote_with(&[(prop::FUJI_FOCUS_POINT_VALUE, 0x1009_0504)]);
        // Without the camera's range: the X-T200's 14 × 8 grid.
        r.cursor = Some((0.0, 0.0));
        r.focus_at_cursor();
        r.cursor = Some((0.999, 0.999));
        r.focus_at_cursor();
        let raw = |rx: &mut mpsc::Receiver<Cmd>| match rx.try_recv() {
            Ok(Cmd::FocusAt(p)) => p.raw(),
            other => panic!("{other:?}"),
        };
        assert_eq!(raw(&mut rx), 0x1009_0000);
        assert_eq!(raw(&mut rx), 0x1009_0D07);
        let (x, y, w, h) = r.focus_box().unwrap();
        // 0x1009_0504: x (byte 1) = 5, y (byte 0) = 4.
        assert_eq!((x, y), (5.0 / 14.0, 4.0 / 8.0));
        assert_eq!((w, h), (1.0 / 14.0, 1.0 / 8.0));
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
