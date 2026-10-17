//! Webcam page: live preview of USB WEBCAM mode through the kernel's uvcvideo (plan §8).
//! Frames are decoded on the capture thread so the UI thread only uploads RGBA.

use std::{path::PathBuf, time::Instant};

use iced::futures::{SinkExt, Stream};
use iced::widget::{button, column, container, image, pick_list, row, space, text};
use iced::{ContentFit, Element, Length::Fill, Subscription, Task};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceChoice {
    path: PathBuf,
    label: String,
    fuji: bool,
}

impl std::fmt::Display for DeviceChoice {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}  ({}){}",
            self.label,
            self.path.display(),
            if self.fuji { "  — FUJIFILM" } else { "" }
        )
    }
}

#[derive(Debug, Clone)]
pub enum StreamEvent {
    Started(String),
    Frame(image::Handle),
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
    fps: f32,
    window: (u32, Option<Instant>),
    error: Option<String>,
}

impl WebcamPage {
    pub fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Refresh => Task::perform(
                async {
                    tokio::task::spawn_blocking(|| {
                        fx_v4l::list_devices()
                            .into_iter()
                            .map(|d| DeviceChoice {
                                fuji: d.usb_id.is_some_and(|(v, _)| v == fx_model::FUJIFILM_VID),
                                label: d.card,
                                path: d.path,
                            })
                            .collect()
                    })
                    .await
                    .unwrap_or_default()
                },
                Msg::Listed,
            ),
            Msg::Listed(devices) => {
                let still_there = self.selected.as_ref().is_some_and(|s| devices.contains(s));
                if !still_there {
                    self.selected = devices.iter().find(|d| d.fuji).or(devices.first()).cloned();
                }
                // A newly attached FUJIFILM webcam wins over a laptop camera that isn't streaming.
                if !self.streaming
                    && let Some(fuji) = devices.iter().find(|d| d.fuji)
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
                self.window = (0, None);
                Task::none()
            }
            Msg::Stop => {
                self.streaming = false;
                Task::none()
            }
            Msg::Event(StreamEvent::Started(fmt)) => {
                self.format = fmt;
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

    pub fn subscription(&self, visible: bool) -> Subscription<Msg> {
        match (&self.selected, self.streaming && visible) {
            (Some(d), true) => {
                Subscription::run_with((d.path.clone(), self.generation), stream_frames)
                    .map(Msg::Event)
            }
            _ => Subscription::none(),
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
        }
        if let Some(e) = &self.error {
            info = e.clone();
        }

        let hint = if self.devices.iter().any(|d| d.fuji) {
            "FUJIFILM webcam detected."
        } else {
            "To use the X-T200 as a webcam: SET UP → CONNECTION SETTING → USB MODE → USB WEBCAM, then connect by USB."
        };

        let preview: Element<'_, Msg> = match (&self.frame, self.streaming) {
            (Some(h), true) => image(h.clone())
                .content_fit(ContentFit::Contain)
                .width(Fill)
                .height(Fill)
                .into(),
            _ => container(text("No preview").size(18)).center(Fill).into(),
        };

        column![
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
        .spacing(10)
        .into()
    }
}

fn stream_frames(key: &(PathBuf, u64)) -> impl Stream<Item = StreamEvent> + use<> {
    let path = key.0.clone();
    iced::stream::channel(4, async move |mut tx| {
        let (ftx, mut frx) = tokio::sync::mpsc::channel(2);
        std::thread::Builder::new()
            .name("webcam-capture".into())
            .spawn(move || capture_loop(path, ftx))
            .expect("spawn capture thread");
        while let Some(ev) = frx.recv().await {
            if tx.send(ev).await.is_err() {
                break;
            }
        }
    })
}

/// Runs until the receiver is dropped (subscription ended) or the device fails.
fn capture_loop(path: PathBuf, tx: tokio::sync::mpsc::Sender<StreamEvent>) {
    let mut cap = match fx_v4l::Capture::start(&path, (1920, 1080)) {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.blocking_send(StreamEvent::Error(e.to_string()));
            return;
        }
    };
    if tx
        .blocking_send(StreamEvent::Started(format!(
            "{} {}×{}",
            cap.format, cap.width, cap.height
        )))
        .is_err()
    {
        return;
    }
    let mut first = true;
    loop {
        let event = match cap.next_frame(std::time::Duration::from_secs(3)) {
            Ok(fx_v4l::Frame::Jpeg(jpeg)) => {
                let jpeg = fx_proto::mjpeg::ensure_huffman_tables(&jpeg);
                match ::image::load_from_memory_with_format(&jpeg, ::image::ImageFormat::Jpeg) {
                    Ok(img) => {
                        let rgba = img.to_rgba8();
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
                    Err(_) => continue,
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
