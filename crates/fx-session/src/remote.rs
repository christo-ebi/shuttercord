//! Remote shooting over Wi-Fi (docs/history/remote-control-plan.md), following what the
//! official app does (spec/wifi.md, cap-wifi-20261020-app). Shared by every app.
//!
//! [`RemoteDriver`] runs between live view frames: it sends the app's commands
//! (take a photo, focus at a point, change a setting), follows the capture events
//! from port 55741 and polls the camera's state (`D212`). It does no I/O of its own
//! beyond the session it is handed, and reports through [`RemoteUpdate`]s, so a UI
//! of any kind can sit on top.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use fx_proto::{
    codes::{events as ev, properties as prop},
    container::{ContainerKind, take_container},
    dataset::DevicePropDesc,
    fuji_remote::{self, FocusPoint},
};
use fx_transport::{
    PtpTransport,
    ptpip::{CAMERA_IP, EventStream, LiveViewStream},
    tcp::NetRoute,
};

use crate::{PtpSession, SessionError};

/// What the app asks the camera to do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RemoteCmd {
    Shoot,
    FocusAt(FocusPoint),
    /// Set exposure compensation, ISO, white balance or film simulation.
    Set(u16, u32),
}

/// What changed on the camera, for the app to show.
#[derive(Debug, Clone)]
pub enum RemoteUpdate {
    /// The controls remote mode offers (0x902B), with their allowed values.
    Props(Arc<Vec<DevicePropDesc>>),
    /// The camera's state (`D212`), sent when it changes.
    Values(Arc<HashMap<u16, u32>>),
    /// A photo is being taken.
    Shooting,
    /// The camera finished the photo.
    Shot,
    /// The camera refused something; the session goes on.
    Failed(String),
}

/// How often the camera's state is read (the official app: every 0.2–3 s).
const POLL: Duration = Duration::from_millis(500);
/// How often the control list is read again, so allowed values follow the camera's
/// mode (the official app: about every 5 s).
const PROPS_EVERY: Duration = Duration::from_secs(5);
/// If the camera never reports the exposure (0xC001), 0x9022 is sent anyway.
const CONTINUE_AFTER: Duration = Duration::from_secs(3);
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(15);

struct Capture {
    tid: u32,
    started: Instant,
    continued: bool,
}

/// Remote-mode state between frames. Errors returned from its methods mean the
/// link is gone; refusals from the camera arrive as [`RemoteUpdate::Failed`].
pub struct RemoteDriver {
    /// Bytes from the event socket not yet forming a whole container.
    events: Vec<u8>,
    values: HashMap<u16, u32>,
    next_poll: Instant,
    next_props: Instant,
    props: Vec<DevicePropDesc>,
    capture: Option<Capture>,
}

/// A refusal from the camera is reported and the session goes on; a lost link ends it.
fn refused(e: SessionError) -> Result<String, SessionError> {
    if e.response_code().is_some() {
        Ok(e.to_string())
    } else {
        Err(e)
    }
}

fn failed(out: &mut Vec<RemoteUpdate>, why: String) {
    tracing::warn!("remote: {why}");
    out.push(RemoteUpdate::Failed(why));
}

impl RemoteDriver {
    /// Read the control list once (it opens the session's remote-settings tier).
    pub async fn start<T: PtpTransport>(
        s: &mut PtpSession<T>,
        out: &mut Vec<RemoteUpdate>,
    ) -> Result<Self, SessionError> {
        let mut d = Self {
            events: Vec::new(),
            values: HashMap::new(),
            next_poll: Instant::now(),
            next_props: Instant::now(),
            props: Vec::new(),
            capture: None,
        };
        d.refresh_props(s, out).await?;
        Ok(d)
    }

    /// The camera's latest state (`D212` values, merged).
    pub fn values(&self) -> &HashMap<u16, u32> {
        &self.values
    }

    /// A photo is in progress; further commands are ignored until it ends.
    pub fn shooting(&self) -> bool {
        self.capture.is_some()
    }

    /// Read the control list (0x902B) and open the session's remote-settings tier
    /// with exactly the values it offers.
    async fn refresh_props<T: PtpTransport>(
        &mut self,
        s: &mut PtpSession<T>,
        out: &mut Vec<RemoteUpdate>,
    ) -> Result<(), SessionError> {
        self.next_props = Instant::now() + PROPS_EVERY;
        match s.fuji_remote_props().await {
            Ok(props) => {
                s.allow_remote_settings(&props);
                if props != self.props {
                    self.props = props.clone();
                    out.push(RemoteUpdate::Props(Arc::new(props)));
                }
            }
            Err(e) => tracing::warn!("remote controls (0x902B): {}", refused(e)?),
        }
        Ok(())
    }

    /// Between two frames: camera events (`event_bytes`, as read from port 55741),
    /// the app's commands, the state poll.
    pub async fn tick<T: PtpTransport>(
        &mut self,
        s: &mut PtpSession<T>,
        event_bytes: &[u8],
        cmds: impl IntoIterator<Item = RemoteCmd>,
        out: &mut Vec<RemoteUpdate>,
    ) -> Result<(), SessionError> {
        self.events.extend_from_slice(event_bytes);
        while let Some(c) = take_container(&mut self.events) {
            match c {
                Ok(c) if c.kind == ContainerKind::Event => {
                    tracing::debug!(code = format!("{:#06X}", c.code), params = ?c.params, "camera event");
                    self.on_event(s, c.code, &c.params, out).await?;
                }
                Ok(_) => {}
                Err(e) => tracing::debug!("event socket: {e}"),
            }
        }
        for cmd in cmds {
            self.on_cmd(s, cmd, out).await?;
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
                failed(out, "The camera did not confirm the photo.".into());
            }
        }
        if Instant::now() >= self.next_props && self.capture.is_none() {
            self.refresh_props(s, out).await?;
        }
        if Instant::now() >= self.next_poll {
            self.next_poll = Instant::now() + POLL;
            let now: HashMap<u16, u32> = s.fuji_events().await?.into_iter().collect();
            // D212 lists what the camera reports; keep earlier values it left out.
            let mut merged = self.values.clone();
            merged.extend(now);
            if merged != self.values {
                self.values = merged;
                out.push(RemoteUpdate::Values(Arc::new(self.values.clone())));
            }
        }
        Ok(())
    }

    async fn on_cmd<T: PtpTransport>(
        &mut self,
        s: &mut PtpSession<T>,
        cmd: RemoteCmd,
        out: &mut Vec<RemoteUpdate>,
    ) -> Result<(), SessionError> {
        if self.capture.is_some() {
            return Ok(());
        }
        match cmd {
            RemoteCmd::Shoot => match s.fuji_initiate_capture().await {
                Ok(tid) => {
                    self.capture = Some(Capture {
                        tid,
                        started: Instant::now(),
                        continued: false,
                    });
                    out.push(RemoteUpdate::Shooting);
                }
                Err(e) => failed(out, format!("Photo: {}", refused(e)?)),
            },
            RemoteCmd::FocusAt(point) => {
                // As the official app does: let go of a held focus before moving it.
                if self.values.get(&prop::FUJI_FOCUS_STATUS) == Some(&1)
                    && let Err(e) = s.fuji_release_focus().await
                {
                    tracing::warn!("release focus: {}", refused(e)?);
                }
                if let Err(e) = s.fuji_focus_at(point).await {
                    failed(out, format!("Focus: {}", refused(e)?));
                }
                self.next_poll = Instant::now();
            }
            RemoteCmd::Set(property, value) => {
                tracing::info!(
                    property = format!("{property:#06X}"),
                    value = format!("{value:#X}"),
                    "remote: set"
                );
                match s.set_remote_setting(property, value).await {
                    Ok(()) => {}
                    Err(SessionError::Blocked(b)) => failed(out, format!("Not sent: {b}")),
                    Err(e) => {
                        let name = fuji_remote::label(property).unwrap_or("Setting");
                        failed(out, format!("{name}: {}", refused(e)?));
                    }
                }
                // The camera may change other values too (e.g. a mode): read both soon.
                self.next_poll = Instant::now();
                self.next_props = Instant::now() + Duration::from_millis(300);
            }
        }
        Ok(())
    }

    async fn on_event<T: PtpTransport>(
        &mut self,
        s: &mut PtpSession<T>,
        code: u16,
        params: &[u32],
        out: &mut Vec<RemoteUpdate>,
    ) -> Result<(), SessionError> {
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
                out.push(RemoteUpdate::Shot);
            }
            _ => {}
        }
        Ok(())
    }
}

/// After InitiateOpenCapture: let the camera open its sockets, then connect the
/// live view (55742) and event (55741) streams over `route`.
pub async fn open_live_streams<T: PtpTransport>(
    s: &mut PtpSession<T>,
    route: &NetRoute,
) -> Result<(LiveViewStream, EventStream), SessionError> {
    s.fuji_events().await?;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let events = EventStream::connect(CAMERA_IP, route)
        .await
        .inspect_err(|e| tracing::warn!("event socket 55741: {e}"))?;
    let lv = LiveViewStream::connect(CAMERA_IP, route)
        .await
        .inspect_err(|e| tracing::warn!("live view socket 55742: {e}"))?;
    Ok((lv, events))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fx_proto::{dataset::PropValue, policy::Policy};
    use fx_transport::sim::SimCamera;

    async fn remote_session() -> PtpSession<SimCamera> {
        let mut s = PtpSession::new(SimCamera::wifi_gallery(4), Policy::default());
        s.open().await.unwrap();
        s.initiate_open_capture().await.unwrap();
        s
    }

    /// One tick, with whatever the camera put on its event socket.
    async fn tick(
        d: &mut RemoteDriver,
        s: &mut PtpSession<SimCamera>,
        cmds: Vec<RemoteCmd>,
    ) -> Vec<RemoteUpdate> {
        let events = s.transport_mut().take_events();
        let mut out = Vec::new();
        d.tick(s, &events, cmds, &mut out).await.unwrap();
        out
    }

    #[tokio::test]
    async fn start_reads_controls_then_values() {
        let mut s = remote_session().await;
        let mut out = Vec::new();
        let mut d = RemoteDriver::start(&mut s, &mut out).await.unwrap();
        assert!(matches!(&out[..], [RemoteUpdate::Props(p)] if p.len() == 4));
        let out = tick(&mut d, &mut s, vec![]).await;
        assert!(out.iter().any(|u| matches!(u, RemoteUpdate::Values(_))));
        assert_eq!(d.values().get(&prop::FUJI_SHOTS_REMAINING), Some(&1376));
        // Nothing changed: the next poll sends nothing.
        d.next_poll = Instant::now();
        assert!(tick(&mut d, &mut s, vec![]).await.is_empty());
    }

    #[tokio::test]
    async fn shoot_follows_the_capture_events_to_shot() {
        let mut s = remote_session().await;
        let mut d = RemoteDriver::start(&mut s, &mut Vec::new()).await.unwrap();
        let out = tick(&mut d, &mut s, vec![RemoteCmd::Shoot]).await;
        assert!(out.iter().any(|u| matches!(u, RemoteUpdate::Shooting)));
        assert!(d.shooting());
        // Commands during a capture are ignored. 0xC001 arrives → 0x9022 →
        // CaptureComplete on the following read.
        let mut out = tick(&mut d, &mut s, vec![RemoteCmd::Shoot]).await;
        out.extend(tick(&mut d, &mut s, vec![]).await);
        assert!(
            out.iter().any(|u| matches!(u, RemoteUpdate::Shot)),
            "{out:?}"
        );
        d.next_poll = Instant::now();
        tick(&mut d, &mut s, vec![]).await;
        assert!(!d.shooting());
        let log = &s.transport().log;
        assert_eq!(
            log.iter()
                .filter(|c| **c == fx_proto::codes::operations::INITIATE_CAPTURE)
                .count(),
            1
        );
        assert_eq!(d.values().get(&prop::FUJI_SHOTS_REMAINING), Some(&1375));
    }

    #[tokio::test]
    async fn settings_go_through_only_with_offered_values() {
        let mut s = remote_session().await;
        let mut d = RemoteDriver::start(&mut s, &mut Vec::new()).await.unwrap();
        // White balance 4 is offered.
        let out = tick(&mut d, &mut s, vec![RemoteCmd::Set(prop::WHITE_BALANCE, 4)]).await;
        assert!(
            !out.iter().any(|u| matches!(u, RemoteUpdate::Failed(_))),
            "{out:?}"
        );
        assert_eq!(d.values().get(&prop::WHITE_BALANCE), Some(&4));
        let wb = s
            .transport()
            .controls
            .iter()
            .find(|c| c.code == prop::WHITE_BALANCE)
            .unwrap();
        assert_eq!(wb.current, PropValue::UInt(4));
        // 0x1234 is not: the policy stops it before it reaches the camera.
        let sets_before = s.transport().log.len();
        let out = tick(
            &mut d,
            &mut s,
            vec![RemoteCmd::Set(prop::WHITE_BALANCE, 0x1234)],
        )
        .await;
        assert!(
            out.iter()
                .any(|u| matches!(u, RemoteUpdate::Failed(m) if m.starts_with("Not sent"))),
            "{out:?}"
        );
        assert!(
            !s.transport().log[sets_before..]
                .contains(&fx_proto::codes::operations::SET_DEVICE_PROP_VALUE)
        );
    }

    #[tokio::test]
    async fn focus_moves_and_releases_a_held_focus_first() {
        let mut s = remote_session().await;
        let mut d = RemoteDriver::start(&mut s, &mut Vec::new()).await.unwrap();
        let point = FocusPoint::from_raw(0x1009_0302);
        tick(&mut d, &mut s, vec![RemoteCmd::FocusAt(point)]).await;
        assert_eq!(d.values().get(&prop::FUJI_FOCUS_STATUS), Some(&1));
        tick(&mut d, &mut s, vec![RemoteCmd::FocusAt(point)]).await;
        let log = &s.transport().log;
        let release = fx_proto::codes::operations::FUJI_RELEASE_FOCUS;
        assert_eq!(log.iter().filter(|c| **c == release).count(), 1);
    }
}
