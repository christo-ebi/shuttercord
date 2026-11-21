//! Live view page: USB WEBCAM mode through the kernel's uvcvideo (plan §8), or the
//! camera's Wi-Fi live view (spec/wifi.md). Frames are decoded off the UI thread so
//! it only uploads RGBA.

use std::{path::PathBuf, time::Duration, time::Instant};

use anyhow::Context;
use fx_session::PtpSession;
use fx_transport::{
    PtpTransport,
    ptpip::{CAMERA_IP, EventStream, LiveViewStream},
};
use iced::futures::{SinkExt, Stream};
use iced::widget::{
    button, column, container, image, mouse_area, pick_list, pin, responsive, row, space, stack,
    text,
};
use iced::{Color, ContentFit, Element, Length::Fill, Subscription, Task, Theme, keyboard, mouse};
use tokio::sync::{mpsc, oneshot};

use crate::remote::{self, Remote};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum DeviceChoice {
    Webcam {
        path: PathBuf,
        label: String,
        fuji: bool,
    },
    /// The paired camera's live view over its own access point.
    Wifi,
}

impl DeviceChoice {
    fn fuji(&self) -> bool {
        matches!(self, Self::Webcam { fuji: true, .. })
    }
}

impl std::fmt::Display for DeviceChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Webcam { path, label, fuji } => write!(
                f,
                "{label}  ({}){}",
                path.display(),
                if *fuji { "  — FUJIFILM" } else { "" }
            ),
            Self::Wifi => f.write_str("X-T200 over Wi-Fi"),
        }
    }
}

#[derive(Debug, Clone)]
pub enum StreamEvent {
    Status(String),
    /// Format line and frame size.
    Started(String, (u32, u32)),
    Frame(image::Handle),
    /// Where the picture sits inside the frame: top and bottom as fractions of its
    /// height (the camera letterboxes; see [`remote::picture_rows`]).
    Area(f32, f32),
    Remote(remote::Update),
    Error(String),
}

#[derive(Debug, Clone)]
pub enum Msg {
    Refresh,
    Listed(Vec<DeviceChoice>),
    Select(DeviceChoice),
    Start,
    Stop,
    Event(StreamEvent),
    /// Take a photo (remote shooting over Wi-Fi).
    Shoot,
    /// The pointer over the picture, as fractions of its width and height.
    Cursor(Option<(f32, f32)>),
    /// Click on the picture: focus there.
    Tap,
    /// Change a camera setting to a value it offered.
    Set(u16, u32),
    /// Put the settings back as they were when live view started.
    Undo,
}

#[derive(Default)]
pub struct WebcamPage {
    devices: Vec<DeviceChoice>,
    selected: Option<DeviceChoice>,
    /// Bumped on every start so a restart re-creates the subscription.
    generation: u64,
    streaming: bool,
    frame: Option<image::Handle>,
    format: String,
    /// Progress while the Wi-Fi source connects.
    status: String,
    fps: f32,
    window: (u32, Option<Instant>),
    error: Option<String>,
    /// Frame size, and the picture's rows within it (top, bottom fractions).
    size: (u32, u32),
    area: (f32, f32),
    remote: Remote,
    /// `XT200_REMOTE_DEMO`: showing the remote controls without a camera.
    demo: bool,
}

impl WebcamPage {
    pub fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Refresh => Task::perform(
                async {
                    tokio::task::spawn_blocking(|| {
                        let mut devices: Vec<_> = fx_v4l::list_devices()
                            .into_iter()
                            .map(|d| DeviceChoice::Webcam {
                                fuji: d.usb_id.is_some_and(|(v, _)| v == fx_model::FUJIFILM_VID),
                                label: d.card,
                                path: d.path,
                            })
                            .collect();
                        if fx_store::Store::load().is_ok_and(|s| s.find(None).is_some()) {
                            devices.push(DeviceChoice::Wifi);
                        }
                        devices
                    })
                    .await
                    .unwrap_or_default()
                },
                Msg::Listed,
            ),
            Msg::Listed(devices) if self.demo => {
                self.devices = devices;
                Task::none()
            }
            Msg::Listed(devices) => {
                let still_there = self.selected.as_ref().is_some_and(|s| devices.contains(s));
                // Wi-Fi takes over the network, so it is only ever picked by hand.
                if !still_there {
                    self.selected = devices
                        .iter()
                        .find(|d| d.fuji())
                        .or(devices.first())
                        .filter(|d| **d != DeviceChoice::Wifi)
                        .cloned();
                }
                // A newly attached FUJIFILM webcam wins over a laptop camera that isn't streaming.
                if !self.streaming
                    && self.selected != Some(DeviceChoice::Wifi)
                    && let Some(fuji) = devices.iter().find(|d| d.fuji())
                {
                    self.selected = Some(fuji.clone());
                }
                if self.streaming && !still_there {
                    self.streaming = false;
                    self.error = Some("Video device went away.".into());
                }
                self.devices = devices;
                Task::none()
            }
            Msg::Select(d) => {
                self.selected = Some(d);
                if self.streaming {
                    self.generation += 1;
                }
                Task::none()
            }
            Msg::Start => {
                self.streaming = self.selected.is_some();
                self.generation += 1;
                self.error = None;
                self.status.clear();
                self.format.clear();
                self.window = (0, None);
                self.area = (0.0, 1.0);
                self.remote = Remote::default();
                Task::none()
            }
            Msg::Stop => {
                self.streaming = false;
                self.remote = Remote::default();
                Task::none()
            }
            Msg::Shoot => {
                self.remote.shoot();
                Task::none()
            }
            Msg::Cursor(c) => {
                self.remote.cursor = c;
                Task::none()
            }
            Msg::Tap => {
                self.remote.focus_at_cursor();
                Task::none()
            }
            Msg::Set(code, value) => {
                self.remote.set(code, value);
                Task::none()
            }
            Msg::Undo => {
                self.remote.undo();
                Task::none()
            }
            Msg::Event(StreamEvent::Area(top, bottom)) => {
                self.area = (top, bottom);
                Task::none()
            }
            Msg::Event(StreamEvent::Remote(u)) => {
                self.remote.apply(u, self.frame.as_ref());
                Task::none()
            }
            Msg::Event(StreamEvent::Status(s)) => {
                self.status = s;
                Task::none()
            }
            Msg::Event(StreamEvent::Started(fmt, size)) => {
                self.format = fmt;
                self.size = size;
                Task::none()
            }
            Msg::Event(StreamEvent::Frame(h)) => {
                self.frame = Some(h);
                let now = Instant::now();
                match self.window {
                    (n, Some(t0)) if now.duration_since(t0).as_secs_f32() >= 1.0 => {
                        self.fps = (n + 1) as f32 / now.duration_since(t0).as_secs_f32();
                        self.window = (0, Some(now));
                    }
                    (n, Some(t0)) => self.window = (n + 1, Some(t0)),
                    (_, None) => self.window = (0, Some(now)),
                }
                Task::none()
            }
            Msg::Event(StreamEvent::Error(e)) => {
                self.streaming = false;
                self.error = Some(e);
                Task::none()
            }
        }
    }

    /// Dev aid for checking the remote controls' layout without a camera
    /// (`XT200_REMOTE_DEMO=1`): a letterboxed still frame and sample camera values.
    /// No worker runs and no command reaches a camera.
    pub fn remote_demo(&mut self) {
        let mut img = ::image::RgbaImage::from_pixel(640, 480, ::image::Rgba([0, 0, 0, 255]));
        for y in 60..420 {
            for x in 0..640 {
                let (r, g) = ((x * 255 / 640) as u8, (y * 255 / 480) as u8);
                img.put_pixel(x, y, ::image::Rgba([r / 2 + 40, g / 2 + 60, 110, 255]));
            }
        }
        self.area = remote::picture_rows(&img);
        self.size = img.dimensions();
        self.frame = Some(image::Handle::from_rgba(640, 480, img.into_raw()));
        self.selected = Some(DeviceChoice::Wifi);
        self.streaming = true;
        self.demo = true;
        self.format = "Wi-Fi 640×480 (demo, no camera)".into();
        let (tx, _rx) = mpsc::channel(1);
        self.remote.apply(remote::Update::Ready(tx), None);
        self.remote.apply(
            remote::Update::Props(std::sync::Arc::new(remote::sample_controls())),
            None,
        );
        let values = [
            (fx_proto::codes::properties::EXPOSURE_PROGRAM_MODE, 2),
            (
                fx_proto::codes::properties::EXPOSURE_BIAS_COMPENSATION,
                0x3E8,
            ),
            (fx_proto::codes::properties::FUJI_ISO, 0x8000_0C80),
            (fx_proto::codes::properties::WHITE_BALANCE, 2),
            (fx_proto::codes::properties::FUJI_FILM_SIMULATION, 1),
            (
                fx_proto::codes::properties::FUJI_FOCUS_POINT_VALUE,
                0x1009_0504,
            ),
            (fx_proto::codes::properties::FUJI_FOCUS_STATUS, 1),
            (fx_proto::codes::properties::FUJI_SHOTS_REMAINING, 1376),
        ];
        self.remote.apply(
            remote::Update::Values(std::sync::Arc::new(values.into_iter().collect())),
            None,
        );
    }

    pub fn subscription(&self, visible: bool) -> Subscription<Msg> {
        let frames = match (&self.selected, self.streaming && visible && !self.demo) {
            (Some(d), true) => {
                Subscription::run_with((d.clone(), self.generation), stream_frames).map(Msg::Event)
            }
            _ => Subscription::none(),
        };
        if visible && self.remote.ready() {
            let space = keyboard::listen().filter_map(|e| match e {
                keyboard::Event::KeyPressed {
                    key: keyboard::Key::Named(keyboard::key::Named::Space),
                    repeat: false,
                    ..
                } => Some(Msg::Shoot),
                _ => None,
            });
            Subscription::batch([frames, space])
        } else {
            frames
        }
    }

    pub fn view(&self) -> Element<'_, Msg> {
        let controls = row![
            pick_list(self.devices.as_slice(), self.selected.clone(), Msg::Select).width(Fill),
            button("Refresh")
                .style(button::secondary)
                .on_press(Msg::Refresh),
            if self.streaming {
                button("Stop").style(button::danger).on_press(Msg::Stop)
            } else {
                button("Start preview")
                    .on_press_maybe(self.selected.is_some().then_some(Msg::Start))
            },
        ]
        .spacing(8)
        .align_y(iced::Center);

        let mut info = String::new();
        if self.streaming && !self.format.is_empty() {
            info = format!("{}  ·  {:.1} fps", self.format, self.fps);
        } else if self.streaming {
            info = self.status.clone();
        }
        if let Some(e) = &self.error {
            info = e.clone();
        }

        let wifi = self.selected == Some(DeviceChoice::Wifi);
        let hint = if wifi
            && self.error.as_ref().is_some_and(|e| {
                e.contains("did not start Wi-Fi") || e.contains("rejected the Wi-Fi init")
            }) {
            "Press BACK on the camera until the shooting screen, then try again."
        } else if wifi {
            "Starting joins the camera's Wi-Fi; this computer's Wi-Fi is reconnected when you stop."
        } else if self.devices.iter().any(|d| d.fuji()) {
            "FUJIFILM webcam detected."
        } else {
            "To use the X-T200 as a webcam: SET UP → CONNECTION SETTING → USB MODE → USB WEBCAM, then connect by USB."
        };

        let preview: Element<'_, Msg> = match (&self.frame, self.streaming) {
            (Some(h), true) if wifi && self.remote.ready() => self.remote_preview(h.clone()),
            (Some(h), true) => image(h.clone())
                .content_fit(ContentFit::Contain)
                .width(Fill)
                .height(Fill)
                .into(),
            _ => container(text("No preview").size(18)).center(Fill).into(),
        };

        let mut page = column![
            controls,
            row![
                text(hint).size(13),
                space().width(Fill),
                text(info).size(13)
            ],
            container(preview)
                .width(Fill)
                .height(Fill)
                .style(container::dark),
        ]
        .spacing(10);
        if wifi && self.streaming && self.remote.ready() {
            page = page.push(self.remote_bar());
        }
        page.into()
    }

    /// The preview with the focus box; a click focuses there.
    fn remote_preview(&self, frame: image::Handle) -> Element<'_, Msg> {
        let (fw, fh) = (self.size.0.max(1) as f32, self.size.1.max(1) as f32);
        let (top, bottom) = self.area;
        let focus = self.remote.focus_box();
        let focused = self.remote.focused();
        responsive(move |size| {
            // Where ContentFit::Contain draws the frame, then the picture inside it.
            let scale = (size.width / fw).min(size.height / fh);
            let (dw, dh) = (fw * scale, fh * scale);
            let (ox, oy) = ((size.width - dw) / 2.0, (size.height - dh) / 2.0);
            let (px, py, pw, ph) = (ox, oy + top * dh, dw, (bottom - top) * dh);
            let mut layers: Vec<Element<'_, Msg>> = vec![
                image(frame.clone())
                    .content_fit(ContentFit::Contain)
                    .width(Fill)
                    .height(Fill)
                    .into(),
            ];
            if let Some((x, y, w, h)) = focus {
                let color = if focused {
                    Color::from_rgb(0.3, 0.9, 0.4)
                } else {
                    Color::WHITE
                };
                let frame_box =
                    container(space())
                        .width(w * pw)
                        .height(h * ph)
                        .style(move |_: &Theme| container::Style {
                            border: iced::Border {
                                color,
                                width: 2.0,
                                radius: 2.0.into(),
                            },
                            ..container::Style::default()
                        });
                layers.push(pin(frame_box).x(px + x * pw).y(py + y * ph).into());
            }
            // Some(cursor) while moving or leaving, None for a click.
            let target: Element<'_, Option<Option<(f32, f32)>>> =
                mouse_area(container(space()).width(pw).height(ph))
                    .on_move(move |p| Some(Some((p.x / pw, p.y / ph))))
                    .on_exit(Some(None))
                    .on_press(None)
                    .interaction(mouse::Interaction::Crosshair)
                    .into();
            layers.push(
                pin(target.map(|m| match m {
                    Some(c) => Msg::Cursor(c),
                    None => Msg::Tap,
                }))
                .x(px)
                .y(py)
                .into(),
            );
            stack(layers).width(Fill).height(Fill).into()
        })
        .into()
    }

    /// Settings, shutter button, status and the last shot.
    fn remote_bar(&self) -> Element<'_, Msg> {
        use fx_proto::codes::properties as prop;
        let r = &self.remote;
        let controls = r.controls();
        let mut settings = row![].spacing(14).align_y(iced::Center);
        for c in &controls {
            let name = match c.code {
                prop::FUJI_ISO => "ISO",
                prop::WHITE_BALANCE => "White balance",
                prop::FUJI_FILM_SIMULATION => "Film",
                _ => "",
            };
            let control: Element<'_, Msg> =
                pick_list(c.choices.clone(), c.current.clone(), |x: remote::Choice| {
                    Msg::Set(x.code, x.value)
                })
                .text_size(13)
                .padding([4, 8])
                .into();
            settings = settings.push(
                row![text(name).size(12).style(text::secondary), control]
                    .spacing(6)
                    .align_y(iced::Center),
            );
        }
        settings = settings.push(space().width(Fill));
        if !r.changed().is_empty() {
            settings = settings.push(
                button(text("Undo changes").size(13))
                    .style(button::secondary)
                    .on_press(Msg::Undo),
            );
        }
        let shutter = button(
            text(if r.shooting {
                "Taking photo…"
            } else {
                "Take photo"
            })
            .size(15),
        )
        .padding([8, 20])
        .on_press_maybe((!r.shooting).then_some(Msg::Shoot));
        settings = settings.push(shutter);

        let status = if controls.is_empty() {
            r.readout()
        } else {
            r.status_line()
        };
        let mut info = row![
            text(status).size(12),
            text(r.note.clone().unwrap_or_else(|| {
                "Click the picture to focus there · Space takes a photo".into()
            }))
            .size(12)
            .style(text::secondary),
            space().width(Fill),
        ]
        .spacing(16)
        .align_y(iced::Center);
        if let Some(shot) = &r.last_shot {
            info = info.push(
                image(shot.clone())
                    .height(40)
                    .content_fit(ContentFit::Contain),
            );
        }
        column![settings, info].spacing(6).into()
    }
}

fn stream_frames(key: &(DeviceChoice, u64)) -> impl Stream<Item = StreamEvent> + use<> {
    let source = key.0.clone();
    with_stop_on_drop(move |tx, stop| match source {
        DeviceChoice::Webcam { path, .. } => {
            std::thread::Builder::new()
                .name("webcam-capture".into())
                .spawn(move || capture_loop(path, tx))
                .expect("spawn capture thread");
        }
        DeviceChoice::Wifi => {
            tokio::spawn(wifi_live_view(tx, stop));
        }
    })
}

/// Forwards what `start`'s worker sends. The worker's stop receiver fires when the
/// subscription drops the stream, since the sender lives in the stream's future.
fn with_stop_on_drop(
    start: impl FnOnce(mpsc::Sender<StreamEvent>, oneshot::Receiver<()>) + Send + 'static,
) -> impl Stream<Item = StreamEvent> {
    iced::stream::channel(4, async move |mut tx| {
        let (ftx, mut frx) = mpsc::channel(2);
        let (_stop, stop_rx) = oneshot::channel();
        start(ftx, stop_rx);
        while let Some(ev) = frx.recv().await {
            if tx.send(ev).await.is_err() {
                break;
            }
        }
    })
}

/// One Wi-Fi live view at a time: a restart waits until the previous one has put
/// the network back.
static WIFI_TURN: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Stop was pressed (or the page went away): the stop sender has been dropped.
fn stopped(stop: &mut oneshot::Receiver<()>) -> bool {
    !matches!(stop.try_recv(), Err(oneshot::error::TryRecvError::Empty))
}

/// The sequence `fxctl wifi live` uses on the real camera, then frames until `stop`
/// fires or something fails. Stop is honoured between steps (and while the camera
/// waits for OK), so a stopped start does not go on into remote mode. Always
/// restores the network.
async fn wifi_live_view(tx: mpsc::Sender<StreamEvent>, mut stop: oneshot::Receiver<()>) {
    let _turn = match WIFI_TURN.try_lock() {
        Ok(t) => t,
        Err(_) => {
            let _ = tx.try_send(StreamEvent::Status(
                "Closing the previous live view first…".into(),
            ));
            WIFI_TURN.lock().await
        }
    };
    if stopped(&mut stop) {
        return;
    }
    let mut say = {
        let tx = tx.clone();
        move |m: &str| {
            let _ = tx.try_send(StreamEvent::Status(m.to_string()));
        }
    };
    // Not cancelled on stop: interrupting the BLE wake or the join would skip its cleanup.
    let (mut s, guard) = match fx_linux::camera::connect_wifi(
        None,
        fx_proto::policy::Policy::default(),
        fx_proto::ble_payload::WifiFunction::LiveView,
        &mut say,
    )
    .await
    {
        Ok(c) => c,
        Err(e) => {
            tracing::warn!("Wi-Fi live view: {e:#}");
            let _ = tx.send(StreamEvent::Error(format!("{e:#}"))).await;
            return;
        }
    };
    let route = guard.route();

    let error = if stopped(&mut stop) {
        None
    } else {
        say("If the camera asks to allow the connection, press OK on the camera…");
        let opened = async {
            s.fuji_wifi_enter_remote()
                .await
                .context("entering remote mode")?;
            s.initiate_open_capture()
                .await
                .context("InitiateOpenCapture")
        };
        // The camera can wait up to 90 s for OK: Stop must not wait that long. The
        // session is closed below either way, which ends remote mode.
        let opened = tokio::select! {
            r = opened => Some(r),
            _ = &mut stop => None,
        };
        match opened {
            None => None,
            Some(Err(e)) => Some(e),
            Some(Ok(tid)) => {
                say("Starting live view…");
                let streams = async {
                    s.fuji_events().await?;
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    let events = EventStream::connect(CAMERA_IP, &route)
                        .await
                        .context("event socket 55741")?;
                    let lv = LiveViewStream::connect(CAMERA_IP, &route)
                        .await
                        .context("live view socket 55742")?;
                    anyhow::Ok((lv, events))
                }
                .await;
                let error = match streams {
                    Err(e) => Some(e),
                    Ok((lv, events)) => match remote::Worker::start(&mut s, &tx).await {
                        Err(e) => Some(e),
                        Ok(mut worker) => tokio::select! {
                            e = pump(lv, events, &tx, Some((&mut s, &mut worker))) => Some(e),
                            _ = &mut stop => None,
                        },
                    },
                };
                if let Err(e) = s.terminate_open_capture(tid).await {
                    tracing::warn!("TerminateOpenCapture: {e}");
                }
                error
            }
        }
    };
    match &error {
        // Report first: the preview stops, and a restart waits on WIFI_TURN for the restore.
        Some(e) => {
            tracing::warn!("Wi-Fi live view: {e:#}");
            let _ = tx.send(StreamEvent::Error(format!("{e:#}"))).await;
        }
        None => tracing::info!("Wi-Fi live view stopped"),
    }
    s.close().await.ok();
    if let Some(m) = guard.restore().await {
        tracing::info!("{m}");
    }
}

/// Decodes live view frames until a socket fails or the receiver goes away. Frames
/// are dropped rather than queued when the UI lags, so the camera's socket keeps draining.
#[cfg(test)]
async fn pump_frames(
    lv: LiveViewStream,
    events: EventStream,
    tx: &mpsc::Sender<StreamEvent>,
) -> anyhow::Error {
    pump::<fx_transport::AnyTransport>(lv, events, tx, None).await
}

/// The live view loop. With a session and a remote [`remote::Worker`], the worker
/// runs between frames: camera events, the page's commands, the state poll.
async fn pump<T: PtpTransport>(
    mut lv: LiveViewStream,
    mut events: EventStream,
    tx: &mpsc::Sender<StreamEvent>,
    mut remote: Option<(&mut PtpSession<T>, &mut remote::Worker)>,
) -> anyhow::Error {
    let mut size = None;
    let mut area = (0.0, 1.0);
    let mut n: u64 = 0;
    loop {
        let frame = match lv.next_frame(Duration::from_secs(5)).await {
            Ok(f) => f,
            Err(e) => return anyhow::Error::new(e).context("live view"),
        };
        let ev = match events.read_available(Duration::from_millis(1)).await {
            Ok(ev) => ev,
            Err(e) => return anyhow::Error::new(e).context("event socket"),
        };
        if let Some((s, worker)) = remote.as_mut()
            && let Err(e) = worker.tick(s, &ev, tx).await
        {
            return e.context("remote control");
        }
        let Ok(Some(rgba)) = tokio::task::spawn_blocking(move || jpeg_to_rgba(&frame.jpeg)).await
        else {
            continue;
        };
        if size != Some(rgba.dimensions()) {
            size = Some(rgba.dimensions());
            let started = StreamEvent::Started(
                format!("Wi-Fi {}×{}", rgba.width(), rgba.height()),
                rgba.dimensions(),
            );
            if tx.send(started).await.is_err() {
                return anyhow::anyhow!("preview closed");
            }
        }
        // Where the picture sits in the frame: checked now and then, it rarely changes.
        if n.is_multiple_of(90) {
            let now = remote::picture_rows(&rgba);
            if now != area {
                area = now;
                let _ = tx.send(StreamEvent::Area(area.0, area.1)).await;
            }
        }
        n += 1;
        let handle = image::Handle::from_rgba(rgba.width(), rgba.height(), rgba.into_raw());
        if let Err(mpsc::error::TrySendError::Closed(_)) = tx.try_send(StreamEvent::Frame(handle)) {
            return anyhow::anyhow!("preview closed");
        }
    }
}

fn jpeg_to_rgba(jpeg: &[u8]) -> Option<::image::RgbaImage> {
    let jpeg = fx_proto::mjpeg::ensure_huffman_tables(jpeg);
    ::image::load_from_memory_with_format(&jpeg, ::image::ImageFormat::Jpeg)
        .ok()
        .map(|img| img.to_rgba8())
}

/// Runs until the receiver is dropped (subscription ended) or the device fails.
fn capture_loop(path: PathBuf, tx: mpsc::Sender<StreamEvent>) {
    let mut cap = match fx_v4l::Capture::start(&path, (1920, 1080)) {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.blocking_send(StreamEvent::Error(e.to_string()));
            return;
        }
    };
    if tx
        .blocking_send(StreamEvent::Started(
            format!("{} {}×{}", cap.format, cap.width, cap.height),
            (cap.width, cap.height),
        ))
        .is_err()
    {
        return;
    }
    let mut first = true;
    loop {
        let event = match cap.next_frame(std::time::Duration::from_secs(3)) {
            Ok(fx_v4l::Frame::Jpeg(jpeg)) => {
                match jpeg_to_rgba(&jpeg) {
                    Some(rgba) => {
                        if std::mem::take(&mut first) {
                            let luma: u64 = rgba
                                .pixels()
                                .map(|p| (p[0] as u64 + p[1] as u64 + p[2] as u64) / 3)
                                .sum();
                            tracing::debug!(
                                mean_luma = luma / (rgba.width() * rgba.height()) as u64,
                                "first webcam frame"
                            );
                        }
                        StreamEvent::Frame(image::Handle::from_rgba(
                            rgba.width(),
                            rgba.height(),
                            rgba.into_raw(),
                        ))
                    }
                    // Corrupt frames happen on USB hiccups; skip them.
                    None => continue,
                }
            }
            Ok(fx_v4l::Frame::Rgba {
                width,
                height,
                pixels,
            }) => StreamEvent::Frame(image::Handle::from_rgba(width, height, pixels)),
            Err(e) => {
                let _ = tx.blocking_send(StreamEvent::Error(e.to_string()));
                return;
            }
        };
        if tx.blocking_send(event).is_err() {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iced::futures::StreamExt;
    use tokio::io::AsyncWriteExt;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn dropping_the_stream_stops_the_worker() {
        let (done_tx, done_rx) = oneshot::channel();
        let mut stream = Box::pin(with_stop_on_drop(move |tx, stop| {
            tokio::spawn(async move {
                tx.send(StreamEvent::Status("connecting".into()))
                    .await
                    .unwrap();
                let _ = stop.await;
                // Cleanup still runs after the stream is gone.
                tokio::time::sleep(Duration::from_millis(20)).await;
                done_tx.send(()).unwrap();
            });
        }));
        assert!(matches!(stream.next().await, Some(StreamEvent::Status(_))));
        drop(stream);
        tokio::time::timeout(Duration::from_secs(2), done_rx)
            .await
            .expect("worker saw the stop")
            .unwrap();
    }

    fn jpeg(width: u32, height: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        ::image::RgbImage::from_pixel(width, height, ::image::Rgb([200, 40, 40]))
            .write_to(&mut out, ::image::ImageFormat::Jpeg)
            .unwrap();
        out.into_inner()
    }

    /// The camera's live view and event ports, on loopback.
    #[tokio::test]
    async fn frames_are_decoded_and_bad_ones_skipped() {
        use fx_proto::ptpip::fuji;
        let lv_listener = TcpListener::bind(("127.0.0.1", fuji::LIVEVIEW_PORT))
            .await
            .unwrap();
        let ev_listener = TcpListener::bind(("127.0.0.1", fuji::EVENT_PORT))
            .await
            .unwrap();
        let camera = tokio::spawn(async move {
            let (mut ev, _) = ev_listener.accept().await.unwrap();
            let (mut lv, _) = lv_listener.accept().await.unwrap();
            ev.write_all(&[1, 2, 3, 4]).await.unwrap();
            for body in [jpeg(8, 6), b"not a jpeg".to_vec(), jpeg(8, 6)] {
                let mut header = [0u8; fuji::LIVEVIEW_HEADER_LEN];
                let len = (fuji::LIVEVIEW_HEADER_LEN + body.len()) as u32;
                header[..4].copy_from_slice(&len.to_le_bytes());
                lv.write_all(&header).await.unwrap();
                lv.write_all(&body).await.unwrap();
            }
            (ev, lv)
        });
        let events = EventStream::connect(std::net::Ipv4Addr::LOCALHOST, &fx_transport::tcp::NetRoute::System)
            .await
            .unwrap();
        let lv = LiveViewStream::connect(std::net::Ipv4Addr::LOCALHOST, &fx_transport::tcp::NetRoute::System)
            .await
            .unwrap();
        let (tx, mut rx) = mpsc::channel(8);
        let pump = tokio::spawn(async move { pump_frames(lv, events, &tx).await });
        // Closing the live view socket ends the pump; the event socket stays up.
        let (_ev, lv_socket) = camera.await.unwrap();
        drop(lv_socket);
        let err = tokio::time::timeout(Duration::from_secs(5), pump)
            .await
            .unwrap()
            .unwrap();
        assert!(format!("{err:#}").contains("live view"), "{err:#}");

        let mut got = Vec::new();
        while let Ok(ev) = rx.try_recv() {
            got.push(match ev {
                StreamEvent::Started(f, _) => f,
                StreamEvent::Frame(_) => "frame".into(),
                other => format!("{other:?}"),
            });
        }
        assert_eq!(got, ["Wi-Fi 8×6", "frame", "frame"]);
    }
}
