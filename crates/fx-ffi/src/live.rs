//! Remote shooting with live view (docs/history/remote-control-plan.md).
//!
//! Kotlin pulls frames in a loop with [`LiveRemote::next_frame`]; between frames
//! the shared `RemoteDriver` sends queued commands, follows the camera's events
//! and polls its state. Each frame carries what changed, so the UI needs no other
//! channel. Positions (focus) are fractions of the *picture*: on the X-T200 the
//! 3:2 picture sits centred in the 4:3 frame with black bars above and below.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex as StdMutex},
    time::{Duration, Instant},
};

use fx_proto::{
    codes::properties as prop,
    dataset::{DevicePropDesc, PropForm, PropValue, datatype},
    fuji_remote::{self, FocusGrid, FocusPoint},
    policy::{Policy, REMOTE_SETTINGS},
};
use fx_session::{
    PtpSession,
    remote::{RemoteCmd, RemoteDriver, RemoteUpdate, open_live_streams},
};
use fx_transport::{
    AnyTransport,
    ptpip::{EventStream, LiveViewStream},
};
use tokio::sync::Mutex;

use crate::{
    Camera, CameraError, ConnectionState, ProgressSink,
    camera::{Session, camera_info},
    rt::{shielded, spawn_detached},
    wifi::NetworkLease,
};

/// One choice of a setting.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct RemoteChoice {
    pub value: u32,
    pub label: String,
}

/// A setting the app can change now, with the values the camera offers.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct RemoteControl {
    /// PTP property code, passed back to [`LiveRemote::set`].
    pub code: u16,
    pub label: String,
    pub choices: Vec<RemoteChoice>,
    /// The current choice's value, if it is one of `choices`.
    pub current: Option<u32>,
}

/// The focus area, as fractions of the picture.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct FocusBox {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Everything the remote screen shows besides the picture.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct RemoteState {
    /// e.g. "P · +1/3 EV · ISO 400 · WB Auto · Provia · 1376 shots left".
    pub readout: String,
    pub controls: Vec<RemoteControl>,
    pub focus_box: Option<FocusBox>,
    /// Focus found and held.
    pub focused: bool,
    pub shots_left: Option<u32>,
    /// A photo is being taken; the shutter button should show it.
    pub shooting: bool,
}

/// Something that happened, for a snackbar or a haptic.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum RemoteEvent {
    Shooting,
    /// The photo is on the card (handle 1 in the gallery).
    Shot,
    Failed {
        reason: String,
    },
}

/// One live view frame and what changed since the previous one.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct LiveFrame {
    /// A complete JPEG (Huffman tables included), 640×480 on the X-T200.
    pub jpeg: Vec<u8>,
    /// Present when anything on the remote screen changed.
    pub state: Option<RemoteState>,
    pub events: Vec<RemoteEvent>,
}

/// What the camera reported, turned into screen state.
#[derive(Default)]
struct RemoteView {
    props: Vec<DevicePropDesc>,
    values: HashMap<u16, u32>,
    shooting: bool,
}

/// Bits a value of this data type occupies: D212 reports every value as a u32.
fn width_mask(dt: u16) -> u32 {
    match dt {
        datatype::INT8 | datatype::UINT8 => 0xFF,
        datatype::INT16 | datatype::UINT16 => 0xFFFF,
        _ => u32::MAX,
    }
}

impl RemoteView {
    /// Apply driver updates; returns events and whether the state changed.
    fn apply(&mut self, updates: Vec<RemoteUpdate>) -> (Vec<RemoteEvent>, bool) {
        let mut events = Vec::new();
        let mut changed = false;
        for u in updates {
            changed = true;
            match u {
                RemoteUpdate::Props(p) => self.props = p.as_ref().clone(),
                RemoteUpdate::Values(v) => self.values = v.as_ref().clone(),
                RemoteUpdate::Shooting => {
                    self.shooting = true;
                    events.push(RemoteEvent::Shooting);
                }
                RemoteUpdate::Shot => {
                    self.shooting = false;
                    events.push(RemoteEvent::Shot);
                }
                RemoteUpdate::Failed(reason) => {
                    self.shooting = false;
                    events.push(RemoteEvent::Failed { reason });
                }
            }
        }
        (events, changed)
    }

    fn controls(&self) -> Vec<RemoteControl> {
        REMOTE_SETTINGS
            .iter()
            .filter_map(|&code| {
                let d = self.props.iter().find(|d| d.code == code && d.writable)?;
                let PropForm::Enum(values) = &d.form else {
                    return None;
                };
                let choices: Vec<RemoteChoice> = values
                    .iter()
                    .filter_map(|v| match v {
                        PropValue::UInt(u) => Some(*u as u32),
                        _ => None,
                    })
                    .map(|value| RemoteChoice {
                        value,
                        label: fuji_remote::format_setting(code, value),
                    })
                    .collect();
                let mask = width_mask(d.datatype);
                let current = self.values.get(&code).and_then(|cur| {
                    choices
                        .iter()
                        .find(|c| c.value & mask == cur & mask)
                        .map(|c| c.value)
                });
                Some(RemoteControl {
                    code,
                    label: fuji_remote::label(code).unwrap_or("Setting").to_string(),
                    choices,
                    current,
                })
            })
            .collect()
    }

    fn readout(&self) -> String {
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
        parts.join(" · ")
    }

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

    fn focus_box(&self) -> Option<FocusBox> {
        let p = FocusPoint::from_raw(*self.values.get(&prop::FUJI_FOCUS_POINT_VALUE)?);
        if p.x == 0 || p.y == 0 {
            return None; // not a valid point; the camera uses its centre
        }
        let g = self.grid();
        let (cx, cy) = g.centre(p);
        let (w, h) = g.pitch;
        Some(FocusBox {
            x: cx - w / 2.0,
            y: cy - h / 2.0,
            width: w,
            height: h,
        })
    }

    fn state(&self) -> RemoteState {
        RemoteState {
            readout: self.readout(),
            controls: self.controls(),
            focus_box: self.focus_box(),
            focused: self.values.get(&prop::FUJI_FOCUS_STATUS) == Some(&1),
            shots_left: self.values.get(&prop::FUJI_SHOTS_REMAINING).copied(),
            shooting: self.shooting,
        }
    }
}

enum Source {
    Camera {
        lv: LiveViewStream,
        events: EventStream,
    },
    /// Generated frames at ~30 fps; events come from the simulated session.
    Sim { n: u32, next_at: Instant },
}

const SIM_FRAME: Duration = Duration::from_millis(33);

struct Live {
    session: Session,
    tid: u32,
    driver: RemoteDriver,
    source: Source,
    lease: Option<NetworkLease>,
}

impl Live {
    async fn frame(&mut self) -> Result<(Vec<u8>, Vec<u8>), CameraError> {
        match &mut self.source {
            Source::Camera { lv, events } => {
                let frame = lv.next_frame(Duration::from_secs(5)).await?;
                let ev = events.read_available(Duration::from_millis(1)).await?;
                Ok((
                    fx_proto::mjpeg::ensure_huffman_tables(&frame.jpeg).into_owned(),
                    ev,
                ))
            }
            Source::Sim { n, next_at } => {
                tokio::time::sleep_until((*next_at).into()).await;
                *next_at = Instant::now().max(*next_at + SIM_FRAME);
                *n += 1;
                let ev = match self.session.transport_mut() {
                    AnyTransport::Sim(sim) => sim.take_events(),
                    _ => Vec::new(),
                };
                Ok((fx_transport::sim::live_view_frame(*n), ev))
            }
        }
    }

    /// Leave remote mode; the session stays open.
    async fn end_capture(&mut self) {
        if let Err(e) = self.session.terminate_open_capture(self.tid).await {
            tracing::warn!("TerminateOpenCapture: {e}");
        }
    }
}

/// Remote shooting with live view. Pull frames with [`Self::next_frame`] from one
/// coroutine; call the commands from anywhere.
#[derive(uniffi::Object)]
pub struct LiveRemote {
    live: Arc<Mutex<Option<Live>>>,
    cmds: Arc<StdMutex<Vec<RemoteCmd>>>,
    view: Arc<StdMutex<RemoteView>>,
    /// Updates from start-up, delivered with the first frame.
    pending: Arc<StdMutex<Vec<RemoteUpdate>>>,
}

impl LiveRemote {
    /// Enter remote mode on an open Wi-Fi session (the camera may ask for OK),
    /// open the live view and event sockets, and read the controls.
    pub(crate) async fn start(
        mut session: Session,
        lease: Option<NetworkLease>,
        progress: &ProgressSink,
    ) -> Result<Arc<Self>, CameraError> {
        progress.state(ConnectionState::AwaitingCameraOk);
        progress.say("If the camera asks to allow the connection, press OK on the camera.");
        let simulated = matches!(session.transport(), AnyTransport::Sim(_));
        let started = async {
            session.fuji_wifi_enter_remote().await?;
            let tid = session.initiate_open_capture().await?;
            progress.say("Starting live view…");
            let source = if simulated {
                Source::Sim {
                    n: 0,
                    next_at: Instant::now(),
                }
            } else {
                let route = lease.as_ref().map(NetworkLease::route).unwrap_or_default();
                let (lv, events) = open_live_streams(&mut session, &route).await?;
                Source::Camera { lv, events }
            };
            let mut out = Vec::new();
            let driver = RemoteDriver::start(&mut session, &mut out).await?;
            Ok::<_, CameraError>((tid, source, driver, out))
        }
        .await;
        let (tid, source, driver, out) = match started {
            Ok(s) => s,
            Err(e) => {
                session.close().await.ok();
                progress.state(ConnectionState::Closed);
                return Err(e);
            }
        };
        progress.state(ConnectionState::Connected);
        Ok(Arc::new(Self {
            live: Arc::new(Mutex::new(Some(Live {
                session,
                tid,
                driver,
                source,
                lease,
            }))),
            cmds: Arc::default(),
            view: Arc::default(),
            pending: Arc::new(StdMutex::new(out)),
        }))
    }

    pub(crate) async fn simulated(progress: &ProgressSink) -> Result<Arc<Self>, CameraError> {
        let mut s = PtpSession::new(
            AnyTransport::Sim(fx_transport::sim::SimCamera::wifi_gallery(12)),
            Policy::default(),
        );
        s.open_fuji_wifi().await?;
        Self::start(s, None, progress).await
    }

    fn queue(&self, cmd: RemoteCmd) {
        self.cmds
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(cmd);
    }
}

impl Drop for LiveRemote {
    fn drop(&mut self) {
        let live = self.live.clone();
        spawn_detached(async move {
            if let Some(mut l) = live.lock().await.take() {
                l.end_capture().await;
                l.session.close().await.ok();
            }
        });
    }
}

/// Remote shooting against the simulated camera (emulator, UI work).
#[uniffi::export(async_runtime = "tokio")]
pub async fn open_simulated_remote() -> Result<Arc<LiveRemote>, CameraError> {
    shielded(async move { LiveRemote::simulated(&ProgressSink::default()).await }).await
}

#[uniffi::export(async_runtime = "tokio")]
impl LiveRemote {
    /// The next frame (waits for it), after sending queued commands and reading
    /// the camera's state. Cancelling the call never cuts a transfer in half.
    pub async fn next_frame(&self) -> Result<LiveFrame, CameraError> {
        let (live, cmds, view, pending) = (
            self.live.clone(),
            self.cmds.clone(),
            self.view.clone(),
            self.pending.clone(),
        );
        shielded(async move {
            let mut guard = live.lock().await;
            let l = guard.as_mut().ok_or_else(CameraError::closed)?;
            let (jpeg, event_bytes) = l.frame().await?;
            let queued = std::mem::take(&mut *cmds.lock().unwrap_or_else(|e| e.into_inner()));
            let mut out = std::mem::take(&mut *pending.lock().unwrap_or_else(|e| e.into_inner()));
            l.driver
                .tick(&mut l.session, &event_bytes, queued, &mut out)
                .await?;
            let mut v = view.lock().unwrap_or_else(|e| e.into_inner());
            let (events, changed) = v.apply(out);
            Ok(LiveFrame {
                jpeg,
                state: changed.then(|| v.state()),
                events,
            })
        })
        .await
    }

    /// The screen state right now (e.g. after rotation).
    pub fn state(&self) -> RemoteState {
        self.view.lock().unwrap_or_else(|e| e.into_inner()).state()
    }

    /// Take a photo. Ignored while one is being taken.
    pub fn shoot(&self) {
        self.queue(RemoteCmd::Shoot);
    }

    /// Focus at a point of the picture, as fractions of its width and height.
    pub fn focus_at(&self, x: f32, y: f32) {
        let point = self
            .view
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .grid()
            .point_at(x.clamp(0.0, 1.0), y.clamp(0.0, 1.0));
        self.queue(RemoteCmd::FocusAt(point));
    }

    /// Change a setting to one of its offered values (from [`RemoteState::controls`]).
    /// Other values are refused by the safety policy.
    pub fn set(&self, code: u16, value: u32) {
        self.queue(RemoteCmd::Set(code, value));
    }

    /// Leave remote mode and close the session (and the camera's network).
    pub async fn stop(&self) {
        let live = self.live.clone();
        let _ = shielded(async move {
            if let Some(mut l) = live.lock().await.take() {
                l.end_capture().await;
                l.session.close().await.ok();
                drop(l.lease);
            }
            Ok(())
        })
        .await;
    }

    /// Leave remote mode and switch the same connection to the gallery, without
    /// another OK on the camera: to show or import the photos just taken.
    pub async fn open_gallery(&self) -> Result<Arc<Camera>, CameraError> {
        let live = self.live.clone();
        shielded(async move {
            let mut l = live.lock().await.take().ok_or_else(CameraError::closed)?;
            l.end_capture().await;
            match l.session.fuji_wifi_remote_to_gallery().await {
                Ok(n) => {
                    tracing::info!(info = ?camera_info(&l.session), "remote → gallery");
                    Ok(Camera::from_parts(l.session, n, l.lease))
                }
                Err(e) => {
                    l.session.close().await.ok();
                    Err(e.into())
                }
            }
        })
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn frames_until(
        r: &LiveRemote,
        max: usize,
        mut done: impl FnMut(&LiveFrame) -> bool,
    ) -> Vec<LiveFrame> {
        let mut seen = Vec::new();
        for _ in 0..max {
            let f = r.next_frame().await.unwrap();
            let stop = done(&f);
            seen.push(f);
            if stop {
                break;
            }
        }
        seen
    }

    #[tokio::test(start_paused = true)]
    async fn simulated_remote_streams_and_shoots() {
        let r = open_simulated_remote().await.unwrap();
        let first = r.next_frame().await.unwrap();
        assert_eq!(&first.jpeg[..2], &[0xFF, 0xD8]);
        let state = first.state.expect("controls arrive with the first frame");
        // ISO, white balance, film simulation. Exposure compensation stays
        // read-only (the policy's REMOTE_SETTINGS) until 0x902E is understood.
        let codes: Vec<u16> = state.controls.iter().map(|c| c.code).collect();
        assert_eq!(codes.len(), 3, "{codes:x?}");
        assert!(!codes.contains(&prop::EXPOSURE_BIAS_COMPENSATION));
        let wb = state
            .controls
            .iter()
            .find(|c| c.code == prop::WHITE_BALANCE)
            .unwrap();
        assert_eq!(wb.current, Some(2));
        assert!(wb.choices.iter().all(|c| !c.label.is_empty()));

        r.shoot();
        let seen = frames_until(&r, 20, |f| f.events.contains(&RemoteEvent::Shot)).await;
        let events: Vec<_> = seen.iter().flat_map(|f| f.events.clone()).collect();
        assert_eq!(events, vec![RemoteEvent::Shooting, RemoteEvent::Shot]);

        r.set(prop::WHITE_BALANCE, 4);
        frames_until(&r, 20, |_| false).await;
        let wb = r
            .state()
            .controls
            .into_iter()
            .find(|c| c.code == prop::WHITE_BALANCE)
            .unwrap();
        assert_eq!(wb.current, Some(4));

        r.focus_at(0.5, 0.5);
        frames_until(&r, 20, |_| false).await;
        let s = r.state();
        assert!(s.focused);
        let b = s.focus_box.unwrap();
        assert!((b.x + b.width / 2.0 - 0.5).abs() < 0.05, "{b:?}");

        let cam = r.open_gallery().await.unwrap();
        assert_eq!(cam.photo_count(), 13, "the new photo is in the gallery");
        assert!(matches!(
            r.next_frame().await,
            Err(CameraError::Disconnected { .. })
        ));
        cam.end_session().await;
    }

    #[tokio::test(start_paused = true)]
    async fn refused_settings_come_back_as_events() {
        let r = open_simulated_remote().await.unwrap();
        r.next_frame().await.unwrap();
        r.set(prop::WHITE_BALANCE, 0x1234);
        let f = r.next_frame().await.unwrap();
        assert!(
            matches!(&f.events[..], [RemoteEvent::Failed { reason }] if reason.starts_with("Not sent")),
            "{:?}",
            f.events
        );
        r.stop().await;
    }
}
