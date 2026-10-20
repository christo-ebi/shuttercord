//! Card import page: browse the card over USB CARD READER (PTP) or the camera's Wi-Fi
//! (PTP/IP), with thumbnails, a photo viewer, a right-click menu and import.

use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use fx_linux::camera::WifiGuard;
use fx_proto::{
    ble_payload::WifiFunction, codes::object_formats, dataset::parse_ptp_datetime, policy::Policy,
};
use fx_session::{
    CameraEntry, ImportOptions, ImportProgress, ImportReport, PtpSession, destination_for,
};
use fx_transport::{
    AnyTransport, PtpTransport, TransportError,
    sim::SimCamera,
    usb::{self, UsbCamera, UsbMode, UsbTransport},
};
use iced::advanced::{
    Clipboard, Layout, Shell, Widget, layout, overlay, renderer,
    widget::{Operation, Tree},
};
use iced::futures::SinkExt;
use iced::widget::{
    button, center, column, container, image, mouse_area, opaque, pin, progress_bar, row,
    scrollable, space, stack, text, text_input, toggler,
};
use iced::{
    Color, Element, Event, Length, Length::Fill, Point, Rectangle, Size, Subscription, Task, Theme,
    Vector, keyboard, mouse,
};
use tokio::sync::Mutex;

use crate::{listing_cache, viewer};

type Session = PtpSession<AnyTransport>;

#[derive(Clone)]
pub struct Conn {
    session: Arc<Mutex<Session>>,
    /// Restores this computer's network on disconnect (Wi-Fi only).
    wifi: Arc<Mutex<Option<WifiGuard>>>,
    /// Object count over Wi-Fi, where files are handles 1..=N.
    gallery: Option<u32>,
    /// The Wi-Fi interface joined to the camera.
    iface: Option<String>,
    sim: bool,
    /// Names the saved Wi-Fi listing for this camera (listing_cache).
    listing_key: Option<String>,
}

impl Conn {
    /// Lists the card again. Over Wi-Fi only the object count is read here; the
    /// grid then loads the files one by one.
    async fn list(&self) -> Result<Listing, fx_session::SessionError> {
        let mut s = self.session.lock().await;
        match self.gallery {
            Some(n) => {
                let n = s
                    .fuji_events()
                    .await?
                    .iter()
                    .find(|(p, _)| *p == fx_proto::codes::properties::FUJI_OBJECT_COUNT)
                    .map_or(n, |(_, v)| *v);
                Ok(Listing::Handles(Arc::new((1..=n).collect())))
            }
            // The simulated Wi-Fi gallery.
            None if self.listing_key.is_some() => {
                let n = s.list_files().await?.len() as u32;
                Ok(Listing::Handles(Arc::new((1..=n).collect())))
            }
            None => Ok(sim_listing(self.sim, s.list_files().await?)),
        }
    }
}

/// With a simulated latency the simulator's files load one by one, like Wi-Fi.
fn sim_listing(sim: bool, files: Vec<CameraEntry>) -> Listing {
    if sim && sim_latency_env().is_some() {
        Listing::Handles(Arc::new(files.iter().map(|f| f.handle).collect()))
    } else {
        Listing::All(Arc::new(files))
    }
}

impl std::fmt::Debug for Conn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Conn")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Usb,
    Wifi,
}

#[derive(Debug, Clone)]
pub struct Summary {
    model: String,
    firmware: String,
    link: String,
    /// USB bus speed, or the Wi-Fi link quality (refreshed while connected).
    rate: String,
    storage: String,
    /// `bus:address` for USB links, used to notice unplugging.
    usb_key: Option<String>,
}

struct FileItem {
    entry: CameraEntry,
    thumb: Option<image::Handle>,
    /// When the thumbnail arrived, for its fade-in (None: shown at once).
    thumb_at: Option<Instant>,
    /// A thumbnail is still on its way (the tile shimmers until then).
    thumb_wanted: bool,
    selected: bool,
    imported: bool,
}

/// What a connect or rescan found: the whole list (USB, fast), or the handles to
/// load one by one into the grid (Wi-Fi, ~100 ms per request).
#[derive(Debug, Clone)]
pub enum Listing {
    All(Arc<Vec<CameraEntry>>),
    Handles(Arc<Vec<u32>>),
}

/// The grid is still filling in.
struct Loading {
    /// Tiles to show: loaded files plus placeholders.
    total: usize,
    cancel: Arc<AtomicBool>,
}

/// Photo details and thumbnails are fetched in batches of this many, so the top
/// of the grid completes first.
const BATCH: usize = 12;
/// How long a thumbnail takes to fade in.
const FADE: Duration = Duration::from_millis(280);

struct ImportState {
    count: usize,
    index: usize,
    path: String,
    fraction: f32,
    started: Instant,
    /// Bytes of earlier files in this import, and of the current one.
    base: u64,
    cur: u64,
    /// (time, bytes so far) over the last ~2 s, for the current rate.
    samples: VecDeque<(Instant, u64)>,
    cancel: Arc<AtomicBool>,
}

impl ImportState {
    fn sample(&mut self) {
        let now = Instant::now();
        self.samples.push_back((now, self.base + self.cur));
        while self.samples.len() > 2
            && now.duration_since(self.samples[0].0) > Duration::from_secs(2)
        {
            self.samples.pop_front();
        }
    }

    /// Measured bytes per second over the last ~2 s.
    fn rate(&self) -> Option<f64> {
        let ((t0, b0), (t1, b1)) = (self.samples.front()?, self.samples.back()?);
        let dt = t1.duration_since(*t0).as_secs_f64();
        (dt >= 0.5).then(|| (b1 - b0) as f64 / dt)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    View,
    OpenWith,
    Import,
    Info,
    CopyName,
    Delete,
}

struct Menu {
    handle: u32,
    at: Point,
}

enum Dialog {
    Info(u32),
    Delete { handle: u32, busy: bool },
}

pub struct CardPage {
    pub sim: bool,
    source: Source,
    /// The saved pairing Wi-Fi uses, or why there is none.
    pairing: Result<String, String>,
    /// Latest progress line while connecting over Wi-Fi.
    step: Option<String>,
    /// Reconnecting this computer's Wi-Fi after a Wi-Fi session.
    restoring: bool,
    cameras: Vec<UsbCamera>,
    webcam_mode_seen: bool,
    conn: Option<Conn>,
    summary: Option<Summary>,
    connecting: bool,
    auto_tried: Option<String>,
    files: Vec<FileItem>,
    /// Bumped whenever the list is replaced; stale loader messages are dropped.
    generation: u64,
    loading: Option<Loading>,
    /// Thumbnails from before a rescan, reused as their files load again.
    kept_thumbs: HashMap<String, image::Handle>,
    dest: String,
    import: Option<ImportState>,
    /// Average rate of the last finished import, in bytes per second.
    last_rate: Option<f64>,
    status: Option<String>,
    viewer: Option<viewer::Viewer>,
    images: viewer::Cache,
    /// Logical window size and scale factor, for decoding the viewer's image.
    window: (Size, f32),
    menu: Option<Menu>,
    /// Where the last right-click happened, and the page size then.
    right_click: (Point, Size),
    dialog: Option<Dialog>,
    allow_delete: bool,
    link_pending: bool,
    demo: Option<String>,
}

#[derive(Debug, Clone)]
pub enum Msg {
    Refresh,
    Listed(Arc<Vec<UsbCamera>>, bool),
    SetSim(bool),
    SetSource(Source),
    Connect,
    Step(String),
    Connected(Result<(Conn, Summary, Listing), String>),
    Rescan,
    Rescanned(Result<Listing, String>),
    Disconnect,
    Released(Option<String>),
    /// A file's details arrived (None: the handle was a folder or unreadable).
    Entry(u64, Option<CameraEntry>),
    /// Many at once, from the saved listing.
    Entries(u64, Vec<CameraEntry>),
    Thumb(u64, u32, Option<Vec<u8>>),
    /// The loader finished, or stopped on an error.
    LoadDone(u64, Result<(), String>),
    Frame,
    Toggle(u32),
    SelectAll,
    SelectNone,
    SelectNew,
    DestChanged(String),
    Import {
        only_selected: bool,
    },
    Progress(ImportProgress),
    ImportDone(Arc<ImportReport>),
    CancelImport,
    OpenDest,
    LinkTick,
    Link(Option<String>),
    Window(Size, f32),
    Open(u32),
    Viewer(viewer::Msg),
    RightClick(Point, Size),
    Menu(u32),
    CloseMenu,
    Action(Action, u32),
    FileReady(Result<PathBuf, String>),
    AllowDelete(bool),
    DeleteConfirmed(u32),
    Deleted(u32, Result<(), String>),
    CloseDialog,
    Escape,
    Demo,
}

const RESTORING: &str = "Disconnected; reconnecting this computer's Wi-Fi…";

fn key(c: &UsbCamera) -> String {
    format!("{}:{}", c.bus, c.address)
}

fn saved_pairing() -> Result<String, String> {
    let store = fx_store::Store::load().map_err(|e| e.to_string())?;
    match store.find(None) {
        Some(p) => Ok(format!("{} ({})", p.model, p.address)),
        None if store.pairings.is_empty() => {
            Err("Pair the camera in the Bluetooth tab first.".into())
        }
        None => Err("Several cameras are paired; remove the others in the Bluetooth tab.".into()),
    }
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
        // Dev aid: `--card-wifi` starts on the Wi-Fi source (without connecting).
        let source = if !sim && std::env::args().any(|a| a == "--card-wifi") {
            Source::Wifi
        } else {
            Source::Usb
        };
        Self {
            sim,
            source,
            pairing: saved_pairing(),
            step: None,
            restoring: false,
            cameras: vec![],
            webcam_mode_seen: false,
            conn: None,
            summary: None,
            connecting: false,
            auto_tried: None,
            files: vec![],
            generation: 0,
            loading: None,
            kept_thumbs: HashMap::new(),
            dest: dest.display().to_string(),
            import: None,
            last_rate: None,
            status: None,
            viewer: None,
            images: viewer::Cache::default(),
            window: (Size::new(1180.0, 780.0), 1.0),
            menu: None,
            right_click: (Point::ORIGIN, Size::ZERO),
            dialog: None,
            allow_delete: false,
            link_pending: false,
            // Dev aid for screenshots: `XT200_CARD_DEMO=` viewer[:index], menu, info, select,
            // delete, delete-now (simulator) or import (into a temporary folder).
            demo: std::env::var("XT200_CARD_DEMO").ok(),
        }
    }

    fn file(&self, handle: u32) -> Option<&FileItem> {
        self.files.iter().find(|f| f.entry.handle == handle)
    }

    fn is_wifi(&self) -> bool {
        self.conn.as_ref().is_some_and(|c| c.gallery.is_some())
    }

    /// Open the viewer on `files[index]`, cancelling any load for the previous photo.
    fn show(&mut self, index: usize) -> Task<Msg> {
        let Some(f) = self.files.get(index) else {
            return Task::none();
        };
        let wifi = self.is_wifi();
        let session = self.conn.as_ref().map(|c| c.session.clone());
        let fit = viewer::fit_for(self.window.0, self.window.1);
        let (v, stream) = viewer::open(&mut self.images, session, wifi, &f.entry, index, fit);
        self.viewer = Some(v);
        match stream {
            Some(s) => Task::stream(s).map(Msg::Viewer),
            None => Task::none(),
        }
    }

    fn start_import(&mut self, entries: Vec<CameraEntry>) -> Task<Msg> {
        let Some(conn) = self.conn.clone() else {
            return Task::none();
        };
        if entries.is_empty() {
            self.status = Some("Nothing to import.".into());
            return Task::none();
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.import = Some(ImportState {
            count: entries.len(),
            index: 0,
            path: String::new(),
            fraction: 0.0,
            started: Instant::now(),
            base: 0,
            cur: 0,
            samples: VecDeque::new(),
            cancel: cancel.clone(),
        });
        self.status = None;
        let opts = self.import_options();
        Task::stream(iced::stream::channel(256, async move |mut tx| {
            let mut progress_tx = tx.clone();
            let report = {
                let mut session = conn.session.lock().await;
                fx_session::import(&mut session, &entries, &opts, Some(&cancel), &mut |p| {
                    let _ = progress_tx.try_send(Msg::Progress(p));
                })
                .await
            };
            let _ = tx.send(Msg::ImportDone(Arc::new(report))).await;
        }))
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

    /// Replace the list, stopping any loader still filling the old one.
    fn reset_files(&mut self) {
        self.generation += 1;
        if let Some(l) = self.loading.take() {
            l.cancel.store(true, Ordering::Relaxed);
        }
        // Keep thumbnails across a rescan (keys survive Wi-Fi handle changes).
        self.kept_thumbs.extend(
            self.files
                .drain(..)
                .filter_map(|f| Some((viewer::cache_key(&f.entry), f.thumb?))),
        );
        self.viewer = None;
        self.menu = None;
        self.dialog = None;
    }

    fn item(&mut self, entry: CameraEntry) -> FileItem {
        let thumb = self.kept_thumbs.remove(&viewer::cache_key(&entry));
        let target = destination_for(&entry, &self.import_options());
        FileItem {
            imported: std::fs::metadata(target)
                .is_ok_and(|m| m.len() == entry.info.compressed_size as u64),
            thumb_at: None,
            thumb_wanted: thumb.is_none() && entry.info.thumb_compressed_size > 0,
            thumb,
            entry,
            selected: false,
        }
    }

    fn set_listing(&mut self, listing: Listing) -> Task<Msg> {
        self.reset_files();
        let Some(conn) = self.conn.clone() else {
            return Task::none();
        };
        let generation = self.generation;
        let cancel = Arc::new(AtomicBool::new(false));
        let (entries, handles) = match listing {
            Listing::All(entries) => {
                for e in entries.iter() {
                    let item = self.item(e.clone());
                    self.files.push(item);
                }
                self.kept_thumbs.clear();
                let wanted = self
                    .files
                    .iter()
                    .filter(|f| f.thumb_wanted)
                    .map(|f| f.entry.clone())
                    .collect();
                (wanted, None)
            }
            Listing::Handles(handles) => {
                self.loading = Some(Loading {
                    total: handles.len(),
                    cancel: cancel.clone(),
                });
                (Vec::new(), Some(handles))
            }
        };
        let wifi = conn.gallery.is_some();
        let pause = sim_latency(&conn);
        Task::stream(iced::stream::channel(64, async move |mut tx| {
            let done = match handles {
                Some(handles) => {
                    load_handles(&conn, &handles, &cancel, pause, generation, &mut tx).await
                }
                None => {
                    Thumbs::new(wifi)
                        .fetch(&conn, &entries, &cancel, pause, generation, &mut tx)
                        .await
                }
            };
            if !cancel.load(Ordering::Relaxed) {
                let _ = tx.send(Msg::LoadDone(generation, done)).await;
            }
        }))
    }

    /// Something on the page is moving: placeholders, or a thumbnail fading in.
    fn animating(&self) -> bool {
        self.loading.is_some()
            || self
                .files
                .iter()
                .any(|f| f.thumb_wanted || f.thumb_at.is_some_and(|t| t.elapsed() < FADE))
    }

    /// Forget the connection. A Wi-Fi session is closed and the previous network
    /// restored off the UI thread; `close` also closes a USB session.
    fn drop_connection(&mut self, why: impl Into<String>, close: bool) -> Task<Msg> {
        self.summary = None;
        self.reset_files();
        self.kept_thumbs.clear();
        if let Some(st) = self.import.take() {
            st.cancel.store(true, Ordering::Relaxed);
        }
        self.status = Some(why.into());
        let Some(conn) = self.conn.take() else {
            return Task::none();
        };
        if conn.gallery.is_none() {
            if close {
                tokio::spawn(async move {
                    let _ = conn.session.lock().await.close().await;
                });
            }
            return Task::none();
        }
        self.restoring = true;
        Task::perform(
            async move {
                let _ = conn.session.lock().await.close().await;
                let guard = conn.wifi.lock().await.take();
                match guard {
                    Some(g) => g.restore().await,
                    None => None,
                }
            },
            Msg::Released,
        )
    }

    pub fn update(&mut self, msg: Msg) -> Task<Msg> {
        match msg {
            Msg::Refresh if self.source == Source::Wifi => {
                if self.conn.is_none() && !self.connecting {
                    self.pairing = saved_pairing();
                }
                Task::none()
            }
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
                if self.source == Source::Wifi {
                    return Task::none();
                }
                if let Some(k) = self.summary.as_ref().and_then(|s| s.usb_key.clone())
                    && !self.cameras.iter().any(|c| key(c) == k)
                {
                    return self.drop_connection("Camera disconnected.", false);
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
                // The simulator is a USB-style camera.
                if on {
                    self.source = Source::Usb;
                }
                let released = self.drop_connection(
                    if on {
                        "Using the simulated camera."
                    } else {
                        "Simulator off."
                    },
                    false,
                );
                self.auto_tried = None;
                let next = if on {
                    self.update(Msg::Connect)
                } else {
                    self.update(Msg::Refresh)
                };
                Task::batch([released, next])
            }
            Msg::SetSource(source) => {
                if source == self.source {
                    return Task::none();
                }
                self.source = source;
                self.sim = false;
                self.auto_tried = None;
                self.pairing = saved_pairing();
                let released = self.drop_connection("", true);
                self.status = None;
                Task::batch([released, self.update(Msg::Refresh)])
            }
            Msg::Connect if self.source == Source::Wifi => {
                if self.restoring || self.pairing.is_err() {
                    return Task::none();
                }
                self.connecting = true;
                self.status = None;
                self.step = None;
                Task::stream(iced::stream::channel(16, async move |mut tx| {
                    let mut step_tx = tx.clone();
                    let result = connect_wifi(&mut |m| {
                        let _ = step_tx.try_send(Msg::Step(m.to_string()));
                    })
                    .await;
                    let _ = tx.send(Msg::Connected(result)).await;
                }))
            }
            Msg::Step(m) => {
                if self.connecting {
                    self.step = Some(m);
                }
                Task::none()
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
                self.step = None;
                match result {
                    Ok((conn, summary, listing)) => {
                        self.conn = Some(conn);
                        self.summary = Some(summary);
                        self.status = None;
                        let window = iced::window::latest().then(|id| match id {
                            Some(id) => iced::window::size(id).then(move |size| {
                                iced::window::scale_factor(id).map(move |f| Msg::Window(size, f))
                            }),
                            None => Task::none(),
                        });
                        let demo = if self.demo.is_some() {
                            Task::perform(tokio::time::sleep(Duration::from_millis(1500)), |_| {
                                Msg::Demo
                            })
                        } else {
                            Task::none()
                        };
                        Task::batch([
                            self.set_listing(listing),
                            window,
                            self.update(Msg::LinkTick),
                            demo,
                        ])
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
                    async move { conn.list().await.map_err(|e| e.to_string()) },
                    Msg::Rescanned,
                )
            }
            Msg::Rescanned(Ok(listing)) => self.set_listing(listing),
            Msg::Rescanned(Err(e)) => {
                self.status = Some(e);
                Task::none()
            }
            Msg::Disconnect => {
                let wifi = self.conn.as_ref().is_some_and(|c| c.gallery.is_some());
                // Doesn't immediately auto-connect again to the same camera.
                self.drop_connection(if wifi { RESTORING } else { "Disconnected." }, true)
            }
            Msg::Released(restored) => {
                self.restoring = false;
                self.status = Some(match (self.status.take(), restored) {
                    (Some(s), Some(m)) if s != RESTORING => format!("{s} Wi-Fi: {m}."),
                    (_, Some(m)) => format!("Disconnected; {m}."),
                    (Some(s), None) if s != RESTORING => s,
                    _ => "Disconnected.".into(),
                });
                Task::none()
            }
            Msg::Entry(generation, entry) if generation == self.generation => {
                match entry {
                    Some(e) => {
                        let item = self.item(e);
                        self.files.push(item);
                    }
                    None => {
                        if let Some(l) = &mut self.loading {
                            l.total = l.total.saturating_sub(1);
                        }
                    }
                }
                Task::none()
            }
            Msg::Entries(generation, entries) if generation == self.generation => {
                for e in entries {
                    let item = self.item(e);
                    self.files.push(item);
                }
                Task::none()
            }
            Msg::Thumb(generation, handle, bytes) if generation == self.generation => {
                if let Some(f) = self.files.iter_mut().find(|f| f.entry.handle == handle) {
                    f.thumb_wanted = false;
                    if let (None, Some(b)) = (&f.thumb, bytes) {
                        f.thumb = Some(image::Handle::from_bytes(b));
                        f.thumb_at = Some(Instant::now());
                    }
                }
                Task::none()
            }
            Msg::LoadDone(generation, done) if generation == self.generation => {
                self.loading = None;
                self.kept_thumbs.clear();
                for f in &mut self.files {
                    f.thumb_wanted = false;
                }
                if let Err(e) = done {
                    self.status = Some(e);
                }
                Task::none()
            }
            // From a list that has since been replaced.
            Msg::Entry(..) | Msg::Entries(..) | Msg::Thumb(..) | Msg::LoadDone(..) => Task::none(),
            Msg::Frame => Task::none(),
            Msg::Toggle(handle) => {
                self.menu = None;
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
                self.start_import(entries)
            }
            Msg::Progress(p) => {
                if let Some(st) = &mut self.import {
                    match p {
                        ImportProgress::Started { index, path, .. } => {
                            st.index = index;
                            st.path = path;
                            st.base += st.cur;
                            st.cur = 0;
                            st.fraction = 0.0;
                        }
                        ImportProgress::Bytes { done, total, .. } if total > 0 => {
                            st.fraction = done as f32 / total as f32;
                            st.cur = done;
                            st.sample();
                        }
                        _ => {}
                    }
                }
                Task::none()
            }
            Msg::CancelImport => {
                if let Some(st) = &self.import {
                    st.cancel.store(true, Ordering::Relaxed);
                }
                Task::none()
            }
            Msg::ImportDone(report) => {
                let secs = self
                    .import
                    .take()
                    .map(|st| st.started.elapsed().as_secs_f64())
                    .unwrap_or(0.0);
                self.mark_imported();
                for f in &mut self.files {
                    f.selected = false;
                }
                let speed = if report.bytes > 0 && secs > 0.0 {
                    let rate = report.bytes as f64 / secs;
                    self.last_rate = Some(rate);
                    format!(" in {secs:.1} s, average {:.1} MB/s", rate / 1e6)
                } else {
                    String::new()
                };
                let mut s = format!(
                    "{}Imported {} file(s), {:.1} MB{speed}; {} already there.",
                    if report.cancelled {
                        "Import cancelled (the unfinished file was removed). "
                    } else {
                        ""
                    },
                    report.copied.len(),
                    report.bytes as f64 / 1e6,
                    report.skipped
                );
                if let Some((path, err)) = report.failed.first() {
                    s.push_str(&format!(" {} failed — {path}: {err}", report.failed.len()));
                    if err.contains(&TransportError::Disconnected.to_string()) {
                        return self.drop_connection(s, false);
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
            Msg::LinkTick => {
                let Some(iface) = self.conn.as_ref().and_then(|c| c.iface.clone()) else {
                    return Task::none();
                };
                if self.link_pending {
                    return Task::none();
                }
                self.link_pending = true;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            fx_linux::nm::wifi_link(&iface).map(|l| l.to_string())
                        })
                        .await
                        .ok()
                        .flatten()
                    },
                    Msg::Link,
                )
            }
            Msg::Link(line) => {
                self.link_pending = false;
                if let Some(s) = &mut self.summary {
                    s.rate = match line {
                        Some(l) => format!("Wi-Fi {l} (negotiated rate)"),
                        None => "Wi-Fi link details unavailable".into(),
                    };
                }
                Task::none()
            }
            Msg::Window(size, scale) => {
                // Resize events carry no scale factor (0): keep the known one.
                self.window = (size, if scale > 0.0 { scale } else { self.window.1 });
                Task::none()
            }
            Msg::Open(handle) => {
                self.menu = None;
                match self.files.iter().position(|f| f.entry.handle == handle) {
                    Some(i) => self.show(i),
                    None => Task::none(),
                }
            }
            Msg::Viewer(m) => {
                let Some(v) = &mut self.viewer else {
                    return Task::none();
                };
                match m {
                    viewer::Msg::Prev if v.index > 0 => {
                        let i = v.index - 1;
                        self.show(i)
                    }
                    viewer::Msg::Next if v.index + 1 < self.files.len() => {
                        let i = v.index + 1;
                        self.show(i)
                    }
                    viewer::Msg::Prev | viewer::Msg::Next => Task::none(),
                    viewer::Msg::Close => {
                        self.viewer = None;
                        Task::none()
                    }
                    viewer::Msg::Progress(h, f) => {
                        v.progress(h, f);
                        Task::none()
                    }
                    viewer::Msg::Loaded(h, r) => {
                        v.loaded(&mut self.images, h, r);
                        Task::none()
                    }
                }
            }
            Msg::RightClick(at, size) => {
                self.right_click = (at, size);
                self.menu = None;
                Task::none()
            }
            Msg::Menu(handle) => {
                // Keep the menu inside the page.
                let (p, size) = self.right_click;
                let at = Point::new(
                    p.x.min(size.width - MENU_WIDTH - 8.0).max(0.0),
                    p.y.min(size.height - MENU_HEIGHT - 8.0).max(0.0),
                );
                self.menu = Some(Menu { handle, at });
                Task::none()
            }
            Msg::CloseMenu => {
                self.menu = None;
                Task::none()
            }
            Msg::Action(action, handle) => {
                self.menu = None;
                let Some(f) = self.file(handle) else {
                    return Task::none();
                };
                let entry = f.entry.clone();
                match action {
                    Action::View => self.update(Msg::Open(handle)),
                    Action::OpenWith => {
                        let Some(conn) = &self.conn else {
                            return Task::none();
                        };
                        self.status = Some(format!("Fetching {} to open it…", entry.info.filename));
                        Task::perform(
                            viewer::fetch_to_disk(conn.session.clone(), entry),
                            Msg::FileReady,
                        )
                    }
                    Action::Import => self.start_import(vec![entry]),
                    Action::Info => {
                        self.dialog = Some(Dialog::Info(handle));
                        Task::none()
                    }
                    Action::CopyName => {
                        self.status = Some(format!("Copied “{}”.", entry.info.filename));
                        iced::clipboard::write(entry.info.filename)
                    }
                    Action::Delete => {
                        if self.allow_delete {
                            self.dialog = Some(Dialog::Delete {
                                handle,
                                busy: false,
                            });
                        }
                        Task::none()
                    }
                }
            }
            Msg::FileReady(Ok(path)) => {
                self.status = match std::process::Command::new("xdg-open").arg(&path).spawn() {
                    Ok(_) => Some(format!("Opened {}", path.display())),
                    Err(e) => Some(format!("Could not open {}: {e}", path.display())),
                };
                Task::none()
            }
            Msg::FileReady(Err(e)) => {
                self.status = Some(format!("Could not fetch the file: {e}"));
                Task::none()
            }
            Msg::AllowDelete(on) => {
                self.allow_delete = on;
                Task::none()
            }
            Msg::DeleteConfirmed(handle) => {
                let Some(conn) = self.conn.clone() else {
                    return Task::none();
                };
                if !self.allow_delete || self.import.is_some() {
                    return Task::none();
                }
                self.dialog = Some(Dialog::Delete { handle, busy: true });
                Task::perform(
                    async move {
                        let mut s = conn.session.lock().await;
                        // The only place the app lifts the no-delete policy, for this call.
                        let policy = s.policy();
                        s.set_policy(Policy { scratch_card: true });
                        let r = s.delete(handle).await;
                        s.set_policy(policy);
                        r.map_err(|e| e.to_string())
                    },
                    move |r| Msg::Deleted(handle, r),
                )
            }
            Msg::Deleted(handle, r) => {
                self.dialog = None;
                let name = self
                    .file(handle)
                    .map(|f| f.entry.info.filename.clone())
                    .unwrap_or_default();
                match r {
                    Ok(()) => {
                        self.status = Some(format!("Deleted {name} from the camera."));
                        self.viewer = None;
                        // Over Wi-Fi files are list positions, which shift: list again.
                        if let Some(conn) = &mut self.conn
                            && let Some(n) = conn.gallery
                        {
                            conn.gallery = Some(n.saturating_sub(1));
                            return self.update(Msg::Rescan);
                        }
                        self.files.retain(|f| f.entry.handle != handle);
                    }
                    Err(e) => self.status = Some(format!("Could not delete {name}: {e}")),
                }
                Task::none()
            }
            Msg::CloseDialog => {
                if !matches!(self.dialog, Some(Dialog::Delete { busy: true, .. })) {
                    self.dialog = None;
                }
                Task::none()
            }
            Msg::Escape => {
                if self.dialog.is_some() {
                    self.update(Msg::CloseDialog)
                } else if self.menu.is_some() {
                    self.menu = None;
                    Task::none()
                } else {
                    self.viewer = None;
                    Task::none()
                }
            }
            Msg::Demo => {
                let Some(first) = self.files.first().map(|f| f.entry.handle) else {
                    return Task::none();
                };
                let demo = self.demo.take().unwrap_or_default();
                let (demo, index) = demo.split_once(':').unwrap_or((&demo, "0"));
                match demo {
                    "viewer" => self.show(index.parse().unwrap_or(0)),
                    "menu" => {
                        let second = self.files.get(1).map_or(first, |f| f.entry.handle);
                        self.right_click = (Point::new(260.0, 250.0), Size::new(1148.0, 700.0));
                        self.update(Msg::Menu(second))
                    }
                    "info" => self.update(Msg::Action(Action::Info, first)),
                    "delete" | "delete-now" => {
                        self.allow_delete = true;
                        let ask = self.update(Msg::Action(Action::Delete, first));
                        if demo == "delete-now" {
                            return self.update(Msg::DeleteConfirmed(first));
                        }
                        ask
                    }
                    "select" => {
                        for f in self.files.iter_mut().skip(1).take(2) {
                            f.selected = true;
                        }
                        Task::none()
                    }
                    "import" => {
                        // Never into the real Pictures folder.
                        self.dest = std::env::temp_dir()
                            .join(format!("xt200-demo-import-{}", std::process::id()))
                            .display()
                            .to_string();
                        self.mark_imported();
                        self.update(Msg::Import {
                            only_selected: false,
                        })
                    }
                    _ => Task::none(),
                }
            }
        }
    }

    pub fn subscription(&self) -> Subscription<Msg> {
        let mut subs = vec![
            iced::time::every(Duration::from_secs(2)).map(|_| Msg::Refresh),
            iced::window::resize_events().map(|(_, size)| Msg::Window(size, 0.0)),
        ];
        if self.conn.as_ref().is_some_and(|c| c.iface.is_some()) {
            subs.push(iced::time::every(Duration::from_secs(5)).map(|_| Msg::LinkTick));
        }
        if self.viewer.is_some() || self.menu.is_some() || self.dialog.is_some() {
            subs.push(keyboard::listen().filter_map(key_msg));
        }
        if self.animating() {
            subs.push(iced::window::frames().map(|_| Msg::Frame));
        }
        Subscription::batch(subs)
    }

    pub fn view(&self) -> Element<'_, Msg> {
        let status_card: Element<'_, Msg> = if let Some(s) = &self.summary {
            let measured = match self.last_rate {
                Some(r) => format!("  ·  last import measured {:.1} MB/s", r / 1e6),
                None => String::new(),
            };
            row![
                column![
                    text(format!("{}  ·  firmware {}", s.model, s.firmware)).size(18),
                    text(format!("{}  ·  {}", s.link, s.storage)).size(13),
                    text(format!("{}{measured}", s.rate)).size(13),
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
        } else if self.connecting && self.source == Source::Wifi {
            column![
                text("Connecting over Wi-Fi…").size(18),
                text(self.step.as_deref().unwrap_or("Starting…")).size(13),
            ]
            .spacing(4)
            .into()
        } else if self.connecting {
            text("Connecting… (if this hangs, check the camera's screen)").into()
        } else if self.source == Source::Wifi {
            let (label, connect) = match &self.pairing {
                Ok(p) => (format!("Paired with {p}"), !self.restoring),
                Err(e) => (e.clone(), false),
            };
            row![
                column![
                    text(label).size(16),
                    text("Connecting joins the camera's Wi-Fi; this computer's Wi-Fi is reconnected when you disconnect.")
                        .size(13),
                ]
                .spacing(4),
                space().width(Fill),
                button("Connect").on_press_maybe(connect.then_some(Msg::Connect))
            ]
            .spacing(8)
            .align_y(iced::Center)
            .into()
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

        let idle = !self.connecting && !self.restoring && self.import.is_none();
        let source_button = |label, source| {
            button(text(label))
                .padding([4, 12])
                .style(if self.source == source {
                    button::primary
                } else {
                    button::secondary
                })
                .on_press_maybe(idle.then_some(Msg::SetSource(source)))
        };
        let sources = row![
            text("Source").size(13),
            source_button("USB", Source::Usb),
            source_button("Wi-Fi", Source::Wifi),
        ]
        .spacing(8)
        .align_y(iced::Center);

        let mut page = column![
            sources,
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

            let selected = match (n_sel, &self.loading) {
                (0, Some(l)) => format!(
                    "Loading {} of {} · newest first, click a loaded photo to view",
                    self.files.len(),
                    l.total
                ),
                (0, None) => format!(
                    "{} photos and videos · click to view, right-click for more",
                    self.files.len()
                ),
                (1, _) => "1 item selected".into(),
                (n, _) => format!("{n} items selected"),
            };
            let mut options = row![
                text(selected).size(13),
                space().width(Fill),
                toggler(self.allow_delete)
                    .label("Allow deleting photos on the camera")
                    .text_size(13)
                    .on_toggle(Msg::AllowDelete),
            ]
            .spacing(12)
            .align_y(iced::Center);
            if self.allow_delete && self.is_wifi() {
                options = options.push(
                    text("Over Wi-Fi the camera lists DeleteObject, but deleting is untested.")
                        .size(12)
                        .style(text::warning),
                );
            }
            page = page.push(options);

            if let Some(st) = &self.import {
                let rate = match st.rate() {
                    Some(r) => format!("  ·  {:.1} MB/s measured", r / 1e6),
                    None => String::new(),
                };
                let cancelling = st.cancel.load(Ordering::Relaxed);
                page = page.push(
                    row![
                        column![
                            text(format!(
                                "[{}/{}] {}  {:.0}%{rate}",
                                st.index + 1,
                                st.count,
                                st.path,
                                st.fraction * 100.0
                            ))
                            .size(13),
                            progress_bar(
                                0.0..=1.0,
                                (st.index as f32 + st.fraction) / st.count as f32
                            ),
                        ]
                        .spacing(4),
                        button(if cancelling {
                            "Cancelling…"
                        } else {
                            "Cancel"
                        })
                        .style(button::danger)
                        .on_press_maybe((!cancelling).then_some(Msg::CancelImport)),
                    ]
                    .spacing(12)
                    .align_y(iced::Center),
                );
            }

            let now = Instant::now();
            let pending = self
                .loading
                .as_ref()
                .map_or(0, |l| l.total.saturating_sub(self.files.len()));
            let loaded = self.files.len();
            let tiles = self
                .files
                .iter()
                .enumerate()
                .map(|(i, f)| tile(f, i, now))
                .chain((loaded..loaded + pending).map(|i| placeholder(i, now)));
            let grid = row(tiles).spacing(10).wrap().vertical_spacing(10);
            page = page.push(scrollable(container(grid).width(Fill)).height(Fill));
        }

        let mut layers: Vec<Element<'_, Msg>> = vec![RightClicks::new(page).into()];
        if let Some(m) = &self.menu {
            layers.push(opaque(
                mouse_area(container(space()).width(Fill).height(Fill))
                    .on_press(Msg::CloseMenu)
                    .on_right_press(Msg::CloseMenu),
            ));
            layers.push(pin(self.context_menu(m.handle)).x(m.at.x).y(m.at.y).into());
        }
        if let Some(v) = &self.viewer
            && let Some(f) = self.files.get(v.index)
        {
            layers.push(
                v.view(&f.entry, f.thumb.as_ref(), self.files.len())
                    .map(Msg::Viewer),
            );
        }
        if let Some(d) = &self.dialog {
            layers.push(self.dialog(d));
        }
        stack(layers).width(Fill).height(Fill).into()
    }

    fn context_menu(&self, handle: u32) -> Element<'_, Msg> {
        let busy = self.import.is_some();
        let item = |label: &'static str, action, enabled: bool| {
            button(text(label).size(14))
                .width(Fill)
                .padding([6, 10])
                .style(button::text)
                .on_press_maybe(enabled.then_some(Msg::Action(action, handle)))
        };
        let mut items = column![
            item("View", Action::View, true),
            item("Open with default app", Action::OpenWith, true),
            item("Import this photo", Action::Import, !busy),
            item("Show info", Action::Info, true),
            item("Copy file name", Action::CopyName, true),
            item(
                "Delete from camera…",
                Action::Delete,
                self.allow_delete && !busy
            ),
        ];
        if !self.allow_delete {
            items = items.push(
                container(
                    text("Turn on “Allow deleting photos on the camera” to delete.").size(11),
                )
                .padding([2, 10]),
            );
        }
        container(items)
            .padding(4)
            .width(MENU_WIDTH)
            .style(|t: &Theme| container::Style {
                shadow: iced::Shadow {
                    color: Color::from_rgba(0.0, 0.0, 0.0, 0.5),
                    offset: Vector::new(0.0, 4.0),
                    blur_radius: 12.0,
                },
                ..container::bordered_box(t)
            })
            .into()
    }

    fn dialog(&self, d: &Dialog) -> Element<'_, Msg> {
        let handle = match d {
            Dialog::Info(h) | Dialog::Delete { handle: h, .. } => *h,
        };
        let Some(f) = self.file(handle) else {
            return space().into();
        };
        let i = &f.entry.info;
        let body: Element<'_, Msg> = match d {
            Dialog::Info(_) => {
                let date = |s: &str| match parse_ptp_datetime(s) {
                    Some((y, mo, d, h, mi, se)) => {
                        format!("{y:04}-{mo:02}-{d:02} {h:02}:{mi:02}:{se:02}")
                    }
                    None if s.is_empty() => "unknown".into(),
                    None => s.to_string(),
                };
                let format = object_formats::name(i.object_format)
                    .map(|n| format!("{n} (0x{:04X})", i.object_format))
                    .unwrap_or_else(|| format!("0x{:04X}", i.object_format));
                let line = |k: &'static str, v: String| {
                    row![text(k).size(13).width(110), text(v).size(13)].spacing(8)
                };
                column![
                    text(&i.filename).size(18),
                    line(
                        "Size",
                        format!(
                            "{:.2} MB ({} bytes)",
                            i.compressed_size as f64 / 1e6,
                            i.compressed_size
                        )
                    ),
                    line(
                        "Dimensions",
                        if i.image_pix_width > 0 {
                            format!("{} × {}", i.image_pix_width, i.image_pix_height)
                        } else {
                            "—".into()
                        }
                    ),
                    line("Captured", date(&i.capture_date)),
                    line("Format", format),
                    line(
                        "Handle",
                        format!("{} (0x{:08X})", f.entry.handle, f.entry.handle)
                    ),
                    line("On camera", f.entry.path.clone()),
                    row![
                        space().width(Fill),
                        button("Close")
                            .style(button::secondary)
                            .on_press(Msg::CloseDialog)
                    ],
                ]
                .spacing(8)
                .into()
            }
            Dialog::Delete { busy, .. } => {
                let mut c = column![
                    text(format!("Delete {} from the camera?", i.filename)).size(18),
                    text("The file is removed from the SD card. This cannot be undone.").size(13),
                ]
                .spacing(10);
                if self.is_wifi() {
                    c = c.push(
                        text("Deleting over Wi-Fi is untested.")
                            .size(13)
                            .style(text::warning),
                    );
                }
                c.push(
                    row![
                        space().width(Fill),
                        button("Cancel")
                            .style(button::secondary)
                            .on_press_maybe((!busy).then_some(Msg::CloseDialog)),
                        button(if *busy { "Deleting…" } else { "Delete" })
                            .style(button::danger)
                            .on_press_maybe((!busy).then_some(Msg::DeleteConfirmed(handle))),
                    ]
                    .spacing(8),
                )
                .into()
            }
        };
        opaque(
            center(
                container(body)
                    .padding(20)
                    .max_width(520)
                    .style(container::bordered_box),
            )
            .style(|_| container::Style {
                background: Some(Color::from_rgba(0.0, 0.0, 0.0, 0.6).into()),
                ..container::Style::default()
            }),
        )
    }
}

const MENU_WIDTH: f32 = 240.0;
const MENU_HEIGHT: f32 = 250.0;

fn key_msg(e: keyboard::Event) -> Option<Msg> {
    use keyboard::key::Named;
    let keyboard::Event::KeyPressed {
        key: keyboard::Key::Named(k),
        ..
    } = e
    else {
        return None;
    };
    match k {
        Named::Escape => Some(Msg::Escape),
        Named::ArrowLeft => Some(Msg::Viewer(viewer::Msg::Prev)),
        Named::ArrowRight => Some(Msg::Viewer(viewer::Msg::Next)),
        _ => None,
    }
}

/// Where the shimmer's highlight is for tile `index`, from -0.4 to 1.4 across it.
/// Neighbouring tiles lag slightly, so a wave runs down the grid.
fn shimmer_at(index: usize, now: Instant) -> f32 {
    const PERIOD: f32 = 1.5;
    let t = now.duration_since(*EPOCH).as_secs_f32() / PERIOD - index as f32 * 0.07;
    t.rem_euclid(1.0) * 1.8 - 0.4
}

static EPOCH: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);

/// A loading block with a soft highlight sweeping across it.
fn skeleton<'a>(width: f32, height: f32, at: f32) -> container::Container<'a, Msg> {
    container(space())
        .width(width)
        .height(height)
        .style(move |t: &Theme| {
            let p = t.extended_palette();
            let base = p.background.strong.color;
            let glow = p.background.weakest.color;
            // Sample the highlight's bell curve at fixed stops (iced allows eight).
            let mut g = iced::gradient::Linear::new(1.75);
            for k in 0..8 {
                let x = k as f32 / 7.0;
                let w = (1.0 - ((x - at) / 0.35).powi(2)).max(0.0);
                g = g.add_stop(x, mix(base, glow, w * w * 0.8));
            }
            container::Style {
                background: Some(iced::Background::Gradient(g.into())),
                border: iced::Border::default().rounded(4),
                ..container::Style::default()
            }
        })
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

/// A tile whose file details have not arrived yet.
fn placeholder<'a>(index: usize, now: Instant) -> Element<'a, Msg> {
    let at = shimmer_at(index, now);
    container(
        column![
            skeleton(160.0, 120.0, at),
            skeleton(112.0, 13.0, at),
            skeleton(56.0, 11.0, at),
        ]
        .spacing(6)
        .width(160),
    )
    .padding(6)
    .into()
}

fn tile(f: &FileItem, index: usize, now: Instant) -> Element<'_, Msg> {
    let i = &f.entry.info;
    let h = f.entry.handle;
    let preview: Element<'_, Msg> = match &f.thumb {
        Some(t) => {
            let shown = f.thumb_at.map_or(1.0, |at| {
                (now.saturating_duration_since(at).as_secs_f32() / FADE.as_secs_f32()).min(1.0)
            });
            // Ease out, so the photo settles in softly.
            let opacity = 1.0 - (1.0 - shown).powi(3);
            image(t.clone())
                .width(160)
                .height(120)
                .opacity(opacity)
                .into()
        }
        None => {
            let ext = i.filename.rsplit('.').next().unwrap_or("").to_uppercase();
            let label = text(ext).size(20);
            if f.thumb_wanted {
                stack![
                    skeleton(160.0, 120.0, shimmer_at(index, now)),
                    center(label.style(text::secondary)),
                ]
                .width(160)
                .height(120)
                .into()
            } else {
                container(label)
                    .center(160)
                    .height(120)
                    .style(container::dark)
                    .into()
            }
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
    let selected = f.selected;
    let body = container(
        column![preview, text(&i.filename).size(13), text(meta).size(11)]
            .spacing(4)
            .width(160),
    )
    .padding(6)
    .style(move |t: &Theme| {
        let p = t.extended_palette();
        container::Style {
            background: selected.then(|| p.primary.weak.color.scale_alpha(0.25).into()),
            border: iced::Border {
                color: if selected {
                    p.primary.base.color
                } else {
                    Color::TRANSPARENT
                },
                width: 2.0,
                radius: 6.0.into(),
            },
            ..container::Style::default()
        }
    });
    let body = mouse_area(body)
        .on_press(Msg::Open(h))
        .on_right_press(Msg::Menu(h))
        .interaction(mouse::Interaction::Pointer);
    let check = button(
        text(if selected { "✓" } else { "" })
            .size(13)
            .center()
            .width(Fill)
            .height(Fill),
    )
    .width(24)
    .height(24)
    .padding(0)
    .style(move |t: &Theme, status| {
        let p = t.extended_palette();
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(if selected {
                p.primary.base.color.into()
            } else {
                Color::from_rgba(0.0, 0.0, 0.0, if hovered { 0.7 } else { 0.45 }).into()
            }),
            text_color: p.primary.base.text,
            border: iced::Border {
                color: Color::WHITE.scale_alpha(if hovered || selected { 1.0 } else { 0.8 }),
                width: 1.5,
                radius: 12.0.into(),
            },
            ..button::Style::default()
        }
    })
    .on_press(Msg::Toggle(h));
    stack![body, container(check).padding(10)].into()
}

/// Reports right-clicks with their position in this widget (before its content sees
/// them), so the context menu opens at the cursor.
struct RightClicks<'a> {
    content: Element<'a, Msg>,
}

impl<'a> RightClicks<'a> {
    fn new(content: impl Into<Element<'a, Msg>>) -> Self {
        Self {
            content: content.into(),
        }
    }
}

impl Widget<Msg, Theme, iced::Renderer> for RightClicks<'_> {
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(&self.content)]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn size(&self) -> Size<Length> {
        self.content.as_widget().size()
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &iced::Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.content
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &iced::Renderer,
        operation: &mut dyn Operation,
    ) {
        self.content
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, operation);
    }

    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &iced::Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Msg>,
        viewport: &Rectangle,
    ) {
        if let Event::Mouse(mouse::Event::ButtonPressed(mouse::Button::Right)) = event
            && let Some(p) = cursor.position_in(layout.bounds())
        {
            shell.publish(Msg::RightClick(p, layout.bounds().size()));
        }
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &iced::Renderer,
    ) -> mouse::Interaction {
        self.content.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }

    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut iced::Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.content.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        );
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &iced::Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Msg, Theme, iced::Renderer>> {
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}

impl<'a> From<RightClicks<'a>> for Element<'a, Msg> {
    fn from(w: RightClicks<'a>) -> Self {
        Element::new(w)
    }
}

/// The negotiated USB bus speed (not throughput).
fn usb_rate(cam: &UsbCamera) -> String {
    use nusb::Speed;
    let (name, mbit) = match cam.info.speed() {
        Some(Speed::Low) => ("USB 1.0 Low Speed", "1.5"),
        Some(Speed::Full) => ("USB 1.1 Full Speed", "12"),
        Some(Speed::High) => ("USB 2.0 High Speed", "480"),
        Some(Speed::Super) => ("USB 3.0 SuperSpeed", "5000"),
        Some(Speed::SuperPlus) => ("USB 3.1 SuperSpeed+", "10000"),
        _ => return "USB, bus speed unknown".into(),
    };
    format!("{name} · {mbit} Mbit/s (bus rate)")
}

type Sender = iced::futures::channel::mpsc::Sender<Msg>;

/// Loads `handles` into the grid: details first for a batch, then its thumbnails,
/// so the top of the grid fills in completely while the rest shows placeholders.
/// Over Wi-Fi (handles 1..=N) a saved listing that still matches the card stands in
/// for the GetObjectInfo of every photo it covers (listing_cache explains how), and
/// whatever this load gets is saved after every batch, so a load cut short (or the
/// app closed) still speeds up the next one.
async fn load_handles(
    conn: &Conn,
    handles: &[u32],
    cancel: &AtomicBool,
    pause: Pause,
    generation: u64,
    tx: &mut Sender,
) -> Result<(), String> {
    let key = conn.listing_key.as_deref();
    let (new, saved) = match key {
        Some(key) => reusable(conn, key, handles).await,
        None => (0, Vec::new()),
    };
    let reused = saved.len();
    let mut l = Loader {
        conn,
        cancel,
        pause,
        generation,
        thumbs: Thumbs::new(conn.gallery.is_some()),
        infos: Vec::new(),
        contiguous: true,
        save: key.map(|k| (k, handles.len() as u32)),
        save_from: new + reused,
    };
    let result = async {
        // New photos (on top), then the saved ones, then any the save did not cover.
        Ok(l.fetch(&handles[..new], tx).await?
            && l.reuse(new as u32 + 1, saved, tx).await?
            && l.fetch(&handles[new + reused..], tx).await?)
    }
    .await;
    l.checkpoint();
    result.map(|_| ())
}

struct Loader<'a> {
    conn: &'a Conn,
    cancel: &'a AtomicBool,
    pause: Pause,
    generation: u64,
    thumbs: Thumbs,
    /// Every entry so far, in handle order from handle 1.
    infos: Vec<fx_proto::dataset::ObjectInfo>,
    /// No handle was skipped, so `infos[i]` is handle `i + 1`.
    contiguous: bool,
    /// Where to save the listing (camera key, photos on the card), over Wi-Fi.
    save: Option<(&'a str, u32)>,
    /// Entries needed before saving: until the reused ones are shown again, the
    /// old save is the better one.
    save_from: usize,
}

impl Loader<'_> {
    fn checkpoint(&self) {
        if let Some((key, total)) = self.save
            && self.contiguous
            && !self.infos.is_empty()
            && self.infos.len() >= self.save_from
        {
            listing_cache::save(key, total, &self.infos);
        }
    }

    /// Fetches `handles` in batches. `Ok(false)`: stopped (cancelled, page gone).
    async fn fetch(&mut self, handles: &[u32], tx: &mut Sender) -> Result<bool, String> {
        for batch in handles.chunks(BATCH) {
            let mut wanted = Vec::new();
            for &h in batch {
                if self.cancel.load(Ordering::Relaxed) {
                    return Ok(false);
                }
                self.pause.wait().await;
                let info = self.conn.session.lock().await.object_info(h).await;
                let entry = match info {
                    Ok(info) if !info.is_folder() => Some(CameraEntry {
                        handle: h,
                        path: info.filename.clone(),
                        info,
                    }),
                    Ok(_) => None,
                    Err(e) if e.response_code().is_some() => {
                        tracing::warn!(handle = h, "skipping: {e}");
                        None
                    }
                    Err(e) => return Err(format!("Listing the card failed: {e}")),
                };
                match &entry {
                    Some(e) => {
                        self.infos.push(e.info.clone());
                        if e.info.thumb_compressed_size > 0 {
                            wanted.push(e.clone());
                        }
                    }
                    None => self.contiguous = false,
                }
                if tx.send(Msg::Entry(self.generation, entry)).await.is_err() {
                    return Ok(false);
                }
            }
            self.thumbs(&wanted, tx).await?;
            self.checkpoint();
        }
        Ok(true)
    }

    /// Shows saved entries at handles `first..`, all at once.
    async fn reuse(
        &mut self,
        first: u32,
        saved: Vec<fx_proto::dataset::ObjectInfo>,
        tx: &mut Sender,
    ) -> Result<bool, String> {
        if saved.is_empty() {
            return Ok(true);
        }
        let entries: Vec<CameraEntry> = (first..)
            .zip(&saved)
            .map(|(handle, info)| CameraEntry {
                handle,
                path: info.filename.clone(),
                info: info.clone(),
            })
            .collect();
        self.infos.extend(saved);
        let wanted: Vec<CameraEntry> = entries
            .iter()
            .filter(|e| e.info.thumb_compressed_size > 0)
            .cloned()
            .collect();
        if tx
            .send(Msg::Entries(self.generation, entries))
            .await
            .is_err()
        {
            return Ok(false);
        }
        self.thumbs(&wanted, tx).await?;
        Ok(true)
    }

    async fn thumbs(&mut self, wanted: &[CameraEntry], tx: &mut Sender) -> Result<(), String> {
        self.thumbs
            .fetch(
                self.conn,
                wanted,
                self.cancel,
                self.pause,
                self.generation,
                tx,
            )
            .await
    }
}

/// How many photos are new (handles `1..=new`), and the saved entries that follow
/// them, checked with two GetObjectInfo requests (listing_cache explains how).
async fn reusable(
    conn: &Conn,
    key: &str,
    handles: &[u32],
) -> (usize, Vec<fx_proto::dataset::ObjectInfo>) {
    let saved = listing_cache::load(key);
    let Some((new, probes)) = listing_cache::probe(&saved, handles.len() as u32) else {
        return (0, Vec::new());
    };
    let mut s = conn.session.lock().await;
    let mut holds = true;
    for (h, want) in probes
        .into_iter()
        .zip([saved.infos.first(), saved.infos.last()])
    {
        holds &= s.object_info(h).await.ok().as_ref() == want;
    }
    tracing::info!(
        saved = saved.infos.len(),
        of = saved.total,
        new,
        holds,
        "checked the saved listing"
    );
    if holds {
        (new as usize, saved.infos)
    } else {
        (0, Vec::new())
    }
}

/// Fetches thumbnails, from the disk cache when it has them. GetThumb is untested
/// over Wi-Fi, so there it stops asking after three failures in a row.
struct Thumbs {
    wifi: bool,
    failures: u32,
}

impl Thumbs {
    fn new(wifi: bool) -> Self {
        Self { wifi, failures: 0 }
    }

    async fn fetch(
        &mut self,
        conn: &Conn,
        entries: &[CameraEntry],
        cancel: &AtomicBool,
        pause: Pause,
        generation: u64,
        tx: &mut Sender,
    ) -> Result<(), String> {
        for e in entries {
            if cancel.load(Ordering::Relaxed) {
                break;
            }
            let bytes = match viewer::cached_thumb(e) {
                Some(b) => Some(b),
                None if self.wifi && self.failures >= 3 => None,
                None => {
                    pause.wait().await;
                    let r = conn.session.lock().await.thumbnail(e.handle).await;
                    match r {
                        Ok(b) => {
                            self.failures = 0;
                            viewer::store_thumb(e, &b);
                            Some(b)
                        }
                        Err(fx_session::SessionError::Transport(err)) => {
                            return Err(format!("Lost the camera: {err}"));
                        }
                        Err(err) => {
                            tracing::debug!(handle = e.handle, "thumbnail: {err}");
                            self.failures += 1;
                            None
                        }
                    }
                }
            };
            if tx
                .send(Msg::Thumb(generation, e.handle, bytes))
                .await
                .is_err()
            {
                break;
            }
        }
        Ok(())
    }
}

/// A delay before each simulated request (`XT200_SIM_LATENCY_MS`), to try the
/// Wi-Fi loading experience without a camera.
#[derive(Clone, Copy)]
struct Pause(Option<Duration>);

impl Pause {
    async fn wait(self) {
        if let Some(d) = self.0 {
            tokio::time::sleep(d).await;
        }
    }
}

fn sim_latency_env() -> Option<Duration> {
    let ms: u64 = std::env::var("XT200_SIM_LATENCY_MS").ok()?.parse().ok()?;
    Some(Duration::from_millis(ms))
}

fn sim_latency(conn: &Conn) -> Pause {
    Pause(conn.sim.then(sim_latency_env).flatten())
}

async fn connect(sim: bool, target: Option<UsbCamera>) -> Result<(Conn, Summary, Listing), String> {
    // XT200_SIM_WIFI=<photos>: simulate the Wi-Fi gallery (handles 1..=N, newest
    // first) to try the progressive load and the saved listing without a camera.
    let sim_wifi: Option<u32> = sim
        .then(|| std::env::var("XT200_SIM_WIFI").ok()?.parse().ok())
        .flatten();
    let (transport, usb_key, rate) = if sim {
        (
            AnyTransport::Sim(match sim_wifi {
                Some(n) => SimCamera::wifi_gallery(n),
                None => SimCamera::new(24),
            }),
            None,
            "Simulated link (no bus speed)".to_string(),
        )
    } else {
        let cam = target.ok_or("No camera found.")?;
        let k = key(&cam);
        let rate = usb_rate(&cam);
        let t = tokio::task::spawn_blocking(move || UsbTransport::open(&cam))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
        (AnyTransport::Usb(t), Some(k), rate)
    };
    let link = transport.describe();
    let mut s = PtpSession::new(transport, Policy::default());
    let info = s
        .open()
        .await
        .map_err(|e| format!("Could not open a session: {e}"))?
        .clone();
    let storage = storage(&mut s).await.map_err(|e| e.to_string())?;
    let files = s
        .list_files()
        .await
        .map_err(|e| format!("Listing the card failed: {e}"))?;
    let summary = Summary {
        model: format!("{} {}", info.manufacturer, info.model),
        firmware: info.device_version.clone(),
        link,
        rate,
        storage,
        usb_key,
    };
    let conn = Conn {
        session: Arc::new(Mutex::new(s)),
        wifi: Arc::new(Mutex::new(None)),
        gallery: None,
        iface: None,
        sim,
        listing_key: sim_wifi.map(|_| listing_cache::camera_key("simulator")),
    };
    let listing = match sim_wifi {
        Some(_) => Listing::Handles(Arc::new((1..=files.len() as u32).collect())),
        None => sim_listing(sim, files),
    };
    Ok((conn, summary, listing))
}

async fn storage(s: &mut Session) -> Result<String, fx_session::SessionError> {
    let mut storage = Vec::new();
    for id in s.storage_ids().await? {
        if let Ok(si) = s.storage_info(id).await {
            storage.push(format!(
                "{} {:.1} of {:.1} GB free",
                si.description,
                si.free_space_bytes as f64 / 1e9,
                si.max_capacity as f64 / 1e9
            ));
        }
    }
    Ok(if storage.is_empty() {
        "no card".into()
    } else {
        storage.join(", ")
    })
}

/// Wake the camera's Wi-Fi over BLE, join it and enter its gallery. On failure after
/// joining, the previous network is restored before returning.
async fn connect_wifi(
    say: &mut (dyn FnMut(&str) + Send),
) -> Result<(Conn, Summary, Listing), String> {
    let (mut s, guard) = fx_linux::camera::connect_wifi(
        None,
        Policy::default(),
        WifiFunction::ImportSelectedOnApp,
        say,
    )
    .await
    .map_err(|e| {
        let full = format!("{e:#}");
        tracing::warn!("Wi-Fi connect failed: {full}");
        if full.contains("rejected the Wi-Fi init") || full.contains("did not start Wi-Fi") {
            "Press BACK on the camera until the shooting screen, then try again.".to_string()
        } else {
            full
        }
    })?;
    say("Opening the camera's gallery…");
    // Only the count here: the grid then shows placeholders and fills them in.
    let n = match s.fuji_wifi_enter_gallery().await {
        Ok(n) => n,
        Err(e) => {
            let _ = s.close().await;
            guard.restore().await;
            return Err(format!("Listing the card over Wi-Fi failed: {e}"));
        }
    };
    let storage = storage(&mut s)
        .await
        .unwrap_or_else(|_| "storage unknown".into());
    let (model, firmware) = s
        .device_info()
        .map(|i| {
            (
                format!("{} {}", i.manufacturer, i.model),
                i.device_version.clone(),
            )
        })
        .unwrap_or_default();
    let listing_key = s
        .device_info()
        .map(|i| listing_cache::camera_key(&format!("{} {}", i.model, i.serial_number)));
    let summary = Summary {
        model,
        firmware,
        link: s.transport().describe(),
        rate: "Wi-Fi link: measuring…".into(),
        storage,
        usb_key: None,
    };
    let iface = Some(guard.interface().to_string()).filter(|i| !i.is_empty());
    let conn = Conn {
        session: Arc::new(Mutex::new(s)),
        wifi: Arc::new(Mutex::new(Some(guard))),
        gallery: Some(n),
        iface,
        sim: false,
        listing_key,
    };
    Ok((conn, summary, Listing::Handles(Arc::new((1..=n).collect()))))
}
