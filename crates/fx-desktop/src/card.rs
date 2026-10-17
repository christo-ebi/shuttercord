//! Card import page: USB CARD READER (PTP) browsing, thumbnails and import.

use std::{path::PathBuf, sync::Arc, time::Duration};

use fx_proto::policy::Policy;
use fx_session::{
    CameraEntry, ImportOptions, ImportProgress, ImportReport, PtpSession, destination_for,
};
use fx_transport::{
    AnyTransport, PtpTransport, TransportError,
    sim::SimCamera,
    usb::{self, UsbCamera, UsbMode, UsbTransport},
};
use iced::futures::SinkExt;
use iced::widget::{
    button, column, container, image, progress_bar, row, scrollable, space, text, text_input,
};
use iced::{Element, Length::Fill, Subscription, Task};
use tokio::sync::Mutex;

type Session = PtpSession<AnyTransport>;

#[derive(Clone)]
pub struct Conn(Arc<Mutex<Session>>);

impl std::fmt::Debug for Conn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Conn")
    }
}

#[derive(Debug, Clone)]
pub struct Summary {
    model: String,
    firmware: String,
    link: String,
    storage: String,
    /// `bus:address` for USB links, used to notice unplugging.
    usb_key: Option<String>,
}

struct FileItem {
    entry: CameraEntry,
    thumb: Option<image::Handle>,
    selected: bool,
    imported: bool,
}

struct ImportState {
    count: usize,
    index: usize,
    path: String,
    fraction: f32,
}

pub struct CardPage {
    pub sim: bool,
    cameras: Vec<UsbCamera>,
    webcam_mode_seen: bool,
    conn: Option<Conn>,
    summary: Option<Summary>,
    connecting: bool,
    auto_tried: Option<String>,
    files: Vec<FileItem>,
    dest: String,
    import: Option<ImportState>,
    status: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Refresh,
    Listed(Arc<Vec<UsbCamera>>, bool),
    SetSim(bool),
    Connect,
    Connected(Result<(Conn, Summary, Arc<Vec<CameraEntry>>), String>),
    Rescan,
    Rescanned(Result<Arc<Vec<CameraEntry>>, String>),
    Disconnect,
    Thumb(u32, Option<Vec<u8>>),
    Toggle(u32),
    SelectAll,
    SelectNone,
    SelectNew,
    DestChanged(String),
    Import { only_selected: bool },
    Progress(ImportProgress),
    ImportDone(Arc<ImportReport>),
    OpenDest,
}

fn key(c: &UsbCamera) -> String {
    format!("{}:{}", c.bus, c.address)
}

impl CardPage {
    pub fn new(sim: bool) -> Self {
        let dest = directories::UserDirs::new()
            .map(|d| {
                d.picture_dir()
                    .map(PathBuf::from)
                    .unwrap_or_else(|| d.home_dir().join("Pictures"))
            })
            .unwrap_or_else(|| PathBuf::from("."))
            .join("X-T200");
        Self {
            sim,
            cameras: vec![],
            webcam_mode_seen: false,
            conn: None,
            summary: None,
            connecting: false,
            auto_tried: None,
            files: vec![],
            dest: dest.display().to_string(),
            import: None,
            status: None,
        }
    }

    fn import_options(&self) -> ImportOptions {
        ImportOptions {
            dest: PathBuf::from(&self.dest),
            by_date: true,
        }
    }

    fn mark_imported(&mut self) {
        let opts = self.import_options();
        for f in &mut self.files {
            let target = destination_for(&f.entry, &opts);
            f.imported = std::fs::metadata(target)
                .is_ok_and(|m| m.len() == f.entry.info.compressed_size as u64);
        }
    }

    fn set_files(&mut self, entries: &[CameraEntry]) -> Task<Msg> {
        self.files = entries
            .iter()
            .map(|e| FileItem {
                entry: e.clone(),
                thumb: None,
                selected: false,
                imported: false,
            })
            .collect();
        self.mark_imported();
        let Some(conn) = self.conn.clone() else {
            return Task::none();
        };
        let handles: Vec<u32> = entries
            .iter()
            .filter(|e| e.info.thumb_compressed_size > 0)
            .map(|e| e.handle)
            .collect();
        Task::stream(iced::stream::channel(16, async move |mut tx| {
            for h in handles {
                let thumb = conn.0.lock().await.thumbnail(h).await;
                let lost = matches!(&thumb, Err(fx_session::SessionError::Transport(_)));
                if tx.send(Msg::Thumb(h, thumb.ok())).await.is_err() || lost {
                    break;
                }
            }
        }))
    }

    fn drop_connection(&mut self, why: impl Into<String>) {
        self.conn = None;
        self.summary = None;
        self.files.clear();
        self.import = None;
        self.status = Some(why.into());
    }

    pub fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Refresh => Task::perform(
                async {
                    tokio::task::spawn_blocking(|| {
                        usb::list_cameras(Some(fx_model::FUJIFILM_VID)).unwrap_or_default()
                    })
                    .await
                    .unwrap_or_default()
                },
                |all| {
                    let webcam = all.iter().any(|c| c.mode == UsbMode::Webcam);
                    let ptp = all.into_iter().filter(|c| c.mode == UsbMode::Ptp).collect();
                    Msg::Listed(Arc::new(ptp), webcam)
                },
            ),
            Msg::Listed(cams, webcam) => {
                self.cameras = (*cams).clone();
                self.webcam_mode_seen = webcam;
                if let Some(k) = self.summary.as_ref().and_then(|s| s.usb_key.clone())
                    && !self.cameras.iter().any(|c| key(c) == k)
                {
                    self.drop_connection("Camera disconnected.");
                }
                if self.cameras.is_empty() {
                    self.auto_tried = None;
                }
                // Connect automatically when exactly one camera shows up.
                if !self.sim && self.conn.is_none() && !self.connecting && self.cameras.len() == 1 {
                    let k = key(&self.cameras[0]);
                    if self.auto_tried.as_ref() != Some(&k) {
                        self.auto_tried = Some(k);
                        return self.update(Msg::Connect);
                    }
                }
                Task::none()
            }
            Msg::SetSim(on) => {
                self.sim = on;
                self.drop_connection(if on {
                    "Using the simulated camera."
                } else {
                    "Simulator off."
                });
                self.auto_tried = None;
                if on {
                    self.update(Msg::Connect)
                } else {
                    self.update(Msg::Refresh)
                }
            }
            Msg::Connect => {
                self.connecting = true;
                self.status = None;
                let target = if self.sim {
                    None
                } else {
                    self.cameras.first().cloned()
                };
                Task::perform(connect(self.sim, target), Msg::Connected)
            }
            Msg::Connected(result) => {
                self.connecting = false;
                match result {
                    Ok((conn, summary, entries)) => {
                        self.conn = Some(conn);
                        self.summary = Some(summary);
                        self.status = None;
                        self.set_files(&entries)
                    }
                    Err(e) => {
                        self.status = Some(e);
                        Task::none()
                    }
                }
            }
            Msg::Rescan => {
                let Some(conn) = self.conn.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        conn.0
                            .lock()
                            .await
                            .list_files()
                            .await
                            .map(Arc::new)
                            .map_err(|e| e.to_string())
                    },
                    Msg::Rescanned,
                )
            }
            Msg::Rescanned(Ok(entries)) => self.set_files(&entries),
            Msg::Rescanned(Err(e)) => {
                self.status = Some(e);
                Task::none()
            }
            Msg::Disconnect => {
                if let Some(conn) = self.conn.take() {
                    tokio::spawn(async move {
                        let _ = conn.0.lock().await.close().await;
                    });
                }
                self.drop_connection("Disconnected.");
                // Don't immediately auto-connect again to the same camera.
                Task::none()
            }
            Msg::Thumb(handle, bytes) => {
                if let (Some(f), Some(b)) = (
                    self.files.iter_mut().find(|f| f.entry.handle == handle),
                    bytes,
                ) {
                    f.thumb = Some(image::Handle::from_bytes(b));
                }
                Task::none()
            }
            Msg::Toggle(handle) => {
                if let Some(f) = self.files.iter_mut().find(|f| f.entry.handle == handle) {
                    f.selected = !f.selected;
                }
                Task::none()
            }
            Msg::SelectAll | Msg::SelectNone | Msg::SelectNew => {
                for f in &mut self.files {
                    f.selected = match msg {
                        Msg::SelectAll => true,
                        Msg::SelectNone => false,
                        _ => !f.imported,
                    };
                }
                Task::none()
            }
            Msg::DestChanged(d) => {
                self.dest = d;
                self.mark_imported();
                Task::none()
            }
            Msg::Import { only_selected } => {
                let Some(conn) = self.conn.clone() else {
                    return Task::none();
                };
                let entries: Vec<CameraEntry> = self
                    .files
                    .iter()
                    .filter(|f| {
                        if only_selected {
                            f.selected
                        } else {
                            !f.imported
                        }
                    })
                    .map(|f| f.entry.clone())
                    .collect();
                if entries.is_empty() {
                    self.status = Some("Nothing to import.".into());
                    return Task::none();
                }
                self.import = Some(ImportState {
                    count: entries.len(),
                    index: 0,
                    path: String::new(),
                    fraction: 0.0,
                });
                self.status = None;
                let opts = self.import_options();
                Task::stream(iced::stream::channel(256, async move |mut tx| {
                    let mut progress_tx = tx.clone();
                    let report = {
                        let mut session = conn.0.lock().await;
                        fx_session::import(&mut session, &entries, &opts, &mut |p| {
                            let _ = progress_tx.try_send(Msg::Progress(p));
                        })
                        .await
                    };
                    let _ = tx.send(Msg::ImportDone(Arc::new(report))).await;
                }))
            }
            Msg::Progress(p) => {
                if let Some(st) = &mut self.import {
                    match p {
                        ImportProgress::Started { index, path, .. } => {
                            st.index = index;
                            st.path = path;
                        }
                        ImportProgress::Bytes { done, total, .. } if total > 0 => {
                            st.fraction = done as f32 / total as f32;
                        }
                        _ => {}
                    }
                }
                Task::none()
            }
            Msg::ImportDone(report) => {
                self.import = None;
                self.mark_imported();
                for f in &mut self.files {
                    f.selected = false;
                }
                let mut s = format!(
                    "Imported {} file(s), {:.1} MB; {} already there.",
                    report.copied.len(),
                    report.bytes as f64 / 1e6,
                    report.skipped
                );
                if let Some((path, err)) = report.failed.first() {
                    s.push_str(&format!(" {} failed — {path}: {err}", report.failed.len()));
                    if err.contains(&TransportError::Disconnected.to_string()) {
                        self.drop_connection(s);
                        return Task::none();
                    }
                }
                self.status = Some(s);
                Task::none()
            }
            Msg::OpenDest => {
                let _ = std::fs::create_dir_all(&self.dest);
                if let Err(e) = std::process::Command::new("xdg-open")
                    .arg(&self.dest)
                    .spawn()
                {
                    self.status = Some(format!("Could not open folder: {e}"));
                }
                Task::none()
            }
        }
    }

    pub fn subscription(&self) -> Subscription<Msg> {
        iced::time::every(Duration::from_secs(2)).map(|_| Msg::Refresh)
    }

    pub fn view(&self) -> Element<'_, Msg> {
        let status_card: Element<'_, Msg> = if let Some(s) = &self.summary {
            row![
                column![
                    text(format!("{}  ·  firmware {}", s.model, s.firmware)).size(18),
                    text(format!("{}  ·  {}", s.link, s.storage)).size(13),
                ]
                .spacing(4),
                space().width(Fill),
                button("Rescan")
                    .style(button::secondary)
                    .on_press_maybe(self.import.is_none().then_some(Msg::Rescan)),
                button("Disconnect")
                    .style(button::secondary)
                    .on_press_maybe(self.import.is_none().then_some(Msg::Disconnect)),
            ]
            .spacing(8)
            .align_y(iced::Center)
            .into()
        } else if self.connecting {
            text("Connecting… (if this hangs, check the camera's screen)").into()
        } else if self.sim {
            row![
                text("Simulated camera").size(18),
                space().width(Fill),
                button("Connect").on_press(Msg::Connect)
            ]
            .align_y(iced::Center)
            .into()
        } else if let Some(cam) = self.cameras.first() {
            row![
                text(format!("Found {}", cam.label())).size(16),
                space().width(Fill),
                button("Connect").on_press(Msg::Connect)
            ]
            .align_y(iced::Center)
            .into()
        } else if self.webcam_mode_seen {
            text("The camera is in USB WEBCAM mode. For card import set USB MODE → USB CARD READER, or open the Webcam tab.")
                .into()
        } else {
            column![
                text("No camera connected").size(18),
                text("Connect the X-T200 with a data USB-C cable and set SET UP → CONNECTION SETTING → USB MODE → USB CARD READER.")
                    .size(13),
            ]
            .spacing(4)
            .into()
        };

        let mut page = column![
            container(status_card)
                .padding(12)
                .width(Fill)
                .style(container::rounded_box)
        ]
        .spacing(12);

        if let Some(msg) = &self.status {
            page = page.push(text(msg).size(13));
        }

        if self.summary.is_some() {
            let busy = self.import.is_some();
            let n_sel = self.files.iter().filter(|f| f.selected).count();
            let n_new = self.files.iter().filter(|f| !f.imported).count();
            let toolbar = row![
                button("All")
                    .style(button::secondary)
                    .on_press(Msg::SelectAll),
                button("None")
                    .style(button::secondary)
                    .on_press(Msg::SelectNone),
                button("New")
                    .style(button::secondary)
                    .on_press(Msg::SelectNew),
                space().width(12),
                text("Import to"),
                text_input("destination folder", &self.dest)
                    .on_input(Msg::DestChanged)
                    .width(Fill),
                button("Open")
                    .style(button::secondary)
                    .on_press(Msg::OpenDest),
                button(text(format!("Import selected ({n_sel})"))).on_press_maybe(
                    (!busy && n_sel > 0).then_some(Msg::Import {
                        only_selected: true
                    })
                ),
                button(text(format!("Import new ({n_new})")))
                    .style(button::success)
                    .on_press_maybe((!busy && n_new > 0).then_some(Msg::Import {
                        only_selected: false
                    })),
            ]
            .spacing(8)
            .align_y(iced::Center);
            page = page.push(toolbar);

            if let Some(st) = &self.import {
                page = page.push(
                    column![
                        text(format!(
                            "[{}/{}] {}  {:.0}%",
                            st.index + 1,
                            st.count,
                            st.path,
                            st.fraction * 100.0
                        ))
                        .size(13),
                        progress_bar(0.0..=1.0, (st.index as f32 + st.fraction) / st.count as f32),
                    ]
                    .spacing(4),
                );
            }

            let tiles = self.files.iter().map(|f| tile(f));
            let grid = row(tiles).spacing(10).wrap().vertical_spacing(10);
            page = page.push(scrollable(container(grid).width(Fill)).height(Fill));
        }
        page.into()
    }
}

fn tile(f: &FileItem) -> Element<'_, Msg> {
    let i = &f.entry.info;
    let preview: Element<'_, Msg> = match &f.thumb {
        Some(h) => image(h.clone()).width(160).height(120).into(),
        None => {
            let ext = i.filename.rsplit('.').next().unwrap_or("").to_uppercase();
            container(text(ext).size(20))
                .center(160)
                .height(120)
                .style(container::dark)
                .into()
        }
    };
    let size = if i.compressed_size >= 1_000_000 {
        format!("{:.1} MB", i.compressed_size as f64 / 1e6)
    } else {
        format!("{} KB", i.compressed_size / 1000)
    };
    let meta = if f.imported {
        format!("{size}  ·  ✓ imported")
    } else {
        size
    };
    button(
        column![preview, text(&i.filename).size(13), text(meta).size(11)]
            .spacing(4)
            .width(160),
    )
    .padding(6)
    .style(if f.selected {
        button::primary
    } else {
        button::text
    })
    .on_press(Msg::Toggle(f.entry.handle))
    .into()
}

async fn connect(
    sim: bool,
    target: Option<UsbCamera>,
) -> Result<(Conn, Summary, Arc<Vec<CameraEntry>>), String> {
    let (transport, usb_key) = if sim {
        (AnyTransport::Sim(SimCamera::new(24)), None)
    } else {
        let cam = target.ok_or("No camera found.")?;
        let k = key(&cam);
        let t = tokio::task::spawn_blocking(move || UsbTransport::open(&cam))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        (AnyTransport::Usb(t), Some(k))
    };
    let link = transport.describe();
    let mut s = PtpSession::new(transport, Policy::default());
    let info = s
        .open()
        .await
        .map_err(|e| format!("Could not open a session: {e}"))?
        .clone();
    let mut storage = Vec::new();
    for id in s.storage_ids().await.map_err(|e| e.to_string())? {
        if let Ok(si) = s.storage_info(id).await {
            storage.push(format!(
                "{} {:.1} of {:.1} GB free",
                si.description,
                si.free_space_bytes as f64 / 1e9,
                si.max_capacity as f64 / 1e9
            ));
        }
    }
    let files = s
        .list_files()
        .await
        .map_err(|e| format!("Listing the card failed: {e}"))?;
    let summary = Summary {
        model: format!("{} {}", info.manufacturer, info.model),
        firmware: info.device_version.clone(),
        link,
        storage: if storage.is_empty() {
            "no card".into()
        } else {
            storage.join(", ")
        },
        usb_key,
    };
    Ok((Conn(Arc::new(Mutex::new(s))), summary, Arc::new(files)))
}
