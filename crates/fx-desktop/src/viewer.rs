//! Full-window photo viewer for the card page: shows the thumbnail at once, then the
//! full JPEG, fetched in chunks (cancellable) through a small in-memory LRU and an
//! on-disk cache under `~/.cache/xt200-companion/`.

use std::{
    collections::VecDeque,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use fx_proto::codes::object_formats;
use fx_session::{CHUNK, CameraEntry, PtpSession};
use fx_transport::AnyTransport;
use iced::futures::{SinkExt, Stream};
use iced::widget::{button, center, column, container, image, opaque, row, space, stack, text};
use iced::{Color, ContentFit, Element, Length::Fill, Size};
use tokio::sync::Mutex;

type Session = Arc<Mutex<PtpSession<AnyTransport>>>;

/// Decoded images kept in memory (each is at most window-sized RGBA).
const MEMORY_IMAGES: usize = 5;
/// The on-disk cache is trimmed, oldest first, to this size.
const DISK_BYTES: u64 = 2 << 30;

#[derive(Debug, Clone)]
pub enum Msg {
    Prev,
    Next,
    Close,
    Progress(u32, f32),
    Loaded(u32, Result<Loaded, String>),
}

#[derive(Debug, Clone)]
pub struct Loaded {
    key: String,
    jpeg: Arc<Vec<u8>>,
    image: image::Handle,
    fit: (u32, u32),
    /// A smaller interim image (medium-resolution hook); the full one follows.
    medium: bool,
}

pub struct Viewer {
    pub index: usize,
    pub handle: u32,
    full: Option<image::Handle>,
    medium: bool,
    progress: Option<f32>,
    error: Option<String>,
    cancel: Arc<AtomicBool>,
}

impl Viewer {
    /// Stops a pending load; called on close and when moving to another photo.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

impl Drop for Viewer {
    fn drop(&mut self) {
        self.cancel();
    }
}

struct Cached {
    key: String,
    jpeg: Arc<Vec<u8>>,
    image: Option<(image::Handle, (u32, u32))>,
}

/// Recently viewed photos, most recent last.
#[derive(Default)]
pub struct Cache {
    items: VecDeque<Cached>,
}

impl Cache {
    fn get(&mut self, key: &str) -> Option<&Cached> {
        let i = self.items.iter().position(|c| c.key == key)?;
        let c = self.items.remove(i)?;
        self.items.push_back(c);
        self.items.back()
    }

    fn put(&mut self, l: &Loaded) {
        self.items.retain(|c| c.key != l.key);
        self.items.push_back(Cached {
            key: l.key.clone(),
            jpeg: l.jpeg.clone(),
            image: Some((l.image.clone(), l.fit)),
        });
        while self.items.len() > MEMORY_IMAGES {
            self.items.pop_front();
        }
    }
}

/// Stable across sessions (Wi-Fi handles are list positions, so not part of it).
pub fn cache_key(e: &CameraEntry) -> String {
    let safe = |s: &str| -> String {
        s.chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    };
    format!(
        "{}-{}-{}",
        safe(&e.info.capture_date),
        e.info.compressed_size,
        safe(&e.info.filename)
    )
}

fn cache_dir() -> Option<PathBuf> {
    directories::BaseDirs::new().map(|d| d.cache_dir().join("xt200-companion").join("files"))
}

fn thumb_path(e: &CameraEntry) -> Option<PathBuf> {
    let dir = directories::BaseDirs::new()?
        .cache_dir()
        .join("xt200-companion")
        .join("thumbs");
    Some(dir.join(format!("{}.jpg", cache_key(e))))
}

/// A thumbnail saved by an earlier session, so reconnecting skips the camera.
pub fn cached_thumb(e: &CameraEntry) -> Option<Vec<u8>> {
    std::fs::read(thumb_path(e)?).ok().filter(|b| !b.is_empty())
}

pub fn store_thumb(e: &CameraEntry, bytes: &[u8]) {
    let Some(path) = thumb_path(e) else { return };
    let saved = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|_| std::fs::write(&path, bytes));
    if let Err(err) = saved {
        tracing::debug!("caching thumbnail {}: {err}", path.display());
    }
}

/// `<cache>/<key>/<filename>`, so apps opened on it see the camera's file name.
pub fn cache_path(e: &CameraEntry) -> Option<PathBuf> {
    let name = fx_session::destination_for(
        e,
        &fx_session::ImportOptions {
            dest: PathBuf::new(),
            by_date: false,
        },
    );
    Some(cache_dir()?.join(cache_key(e)).join(name))
}

pub fn is_jpeg(e: &CameraEntry) -> bool {
    e.info.object_format == object_formats::EXIF_JPEG
        || e.info.filename.to_ascii_uppercase().ends_with(".JPG")
}

/// Read a whole object with GetPartialObject, taking the session lock per chunk so
/// thumbnails and other requests can run in between. `Ok(None)` when cancelled.
pub async fn download(
    session: &Session,
    e: &CameraEntry,
    cancel: Option<&AtomicBool>,
    progress: &mut (dyn FnMut(f32) + Send),
) -> Result<Option<Vec<u8>>, String> {
    let size = e.info.compressed_size as usize;
    let cancelled = || cancel.is_some_and(|c| c.load(Ordering::Relaxed));
    let mut buf = Vec::with_capacity(size);
    while buf.len() < size {
        let before = buf.len();
        {
            let mut s = session.lock().await;
            if cancelled() {
                return Ok(None);
            }
            let max = (size - before).min(CHUNK as usize) as u32;
            s.download_partial(e.handle, before as u32, max, &mut |c, _| {
                buf.extend_from_slice(c)
            })
            .await
            .map_err(|err| err.to_string())?;
        }
        if buf.len() == before {
            return Err(format!("camera sent no data at offset {before}"));
        }
        progress(buf.len() as f32 / size.max(1) as f32);
    }
    Ok(Some(buf))
}

/// The file in the disk cache, downloading it first if needed.
pub async fn fetch_to_disk(session: Session, e: CameraEntry) -> Result<PathBuf, String> {
    let path = cache_path(&e).ok_or("no cache directory")?;
    if read_cached(&path, &e).await.is_some() {
        return Ok(path);
    }
    let data = download(&session, &e, None, &mut |_| {})
        .await?
        .ok_or("cancelled")?;
    store(path.clone(), Arc::new(data)).await?;
    Ok(path)
}

async fn read_cached(path: &Path, e: &CameraEntry) -> Option<Vec<u8>> {
    let size = e.info.compressed_size as usize;
    let data = tokio::fs::read(path).await.ok()?;
    (data.len() == size).then_some(data)
}

async fn store(path: PathBuf, data: Arc<Vec<u8>>) -> Result<(), String> {
    tokio::task::spawn_blocking(move || -> std::io::Result<()> {
        let dir = path.parent().unwrap_or(Path::new("."));
        std::fs::create_dir_all(dir)?;
        let part = path.with_extension("part");
        std::fs::write(&part, &*data)?;
        std::fs::rename(&part, &path)?;
        if let Some(root) = dir.parent() {
            prune(root, DISK_BYTES);
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("could not write the cache: {e}"))
}

/// Remove the least recently written entries until `root` is under `max` bytes.
fn prune(root: &Path, max: u64) {
    let Ok(dirs) = std::fs::read_dir(root) else {
        return;
    };
    let mut entries: Vec<(std::time::SystemTime, u64, PathBuf)> = dirs
        .flatten()
        .filter_map(|d| {
            let files = std::fs::read_dir(d.path()).ok()?;
            let (mut size, mut time) = (0, std::time::SystemTime::UNIX_EPOCH);
            for f in files.flatten() {
                let m = f.metadata().ok()?;
                size += m.len();
                time = time.max(m.modified().ok()?);
            }
            Some((time, size, d.path()))
        })
        .collect();
    let mut total: u64 = entries.iter().map(|e| e.1).sum();
    entries.sort();
    for (_, size, dir) in entries {
        if total <= max {
            break;
        }
        if std::fs::remove_dir_all(&dir).is_ok() {
            total -= size;
        }
    }
}

/// Medium resolution over Wi-Fi: the camera resizes JPEGs itself (0xD226), sending
/// 2048×1152 (~0.5 MB, ~0.1 s) instead of the original (spec/wifi.md).
async fn fetch_medium(session: &Session, e: &CameraEntry) -> Option<Vec<u8>> {
    if e.info.object_format != fx_proto::codes::object_formats::EXIF_JPEG {
        return None;
    }
    match session.lock().await.fuji_download_resized(e.handle).await {
        Ok(jpeg) => Some(jpeg),
        Err(err) => {
            tracing::warn!(handle = e.handle, "resized download: {err}");
            None
        }
    }
}

/// Decode a JPEG, apply its EXIF orientation and scale it to fit `fit`.
fn decode(jpeg: &[u8], fit: (u32, u32)) -> Result<image::Handle, String> {
    use ::image::{DynamicImage, ImageDecoder, codecs::jpeg::JpegDecoder, imageops::FilterType};
    let mut dec = JpegDecoder::new(std::io::Cursor::new(jpeg)).map_err(|e| e.to_string())?;
    let orientation = dec.orientation().ok();
    let mut img = DynamicImage::from_decoder(dec).map_err(|e| e.to_string())?;
    if let Some(o) = orientation {
        img.apply_orientation(o);
    }
    if img.width() > fit.0 || img.height() > fit.1 {
        img = img.resize(fit.0, fit.1, FilterType::Triangle);
    }
    let rgba = img.into_rgba8();
    Ok(image::Handle::from_rgba(
        rgba.width(),
        rgba.height(),
        rgba.into_raw(),
    ))
}

async fn decode_off_thread(jpeg: Arc<Vec<u8>>, fit: (u32, u32)) -> Result<image::Handle, String> {
    tokio::task::spawn_blocking(move || decode(&jpeg, fit))
        .await
        .map_err(|e| e.to_string())?
}

/// Open the viewer on `files[index]`. `fit` is the window size in physical pixels.
pub fn open(
    cache: &mut Cache,
    session: Option<Session>,
    wifi: bool,
    e: &CameraEntry,
    index: usize,
    fit: (u32, u32),
) -> (Viewer, Option<impl Stream<Item = Msg> + use<>>) {
    let mut v = Viewer {
        index,
        handle: e.handle,
        full: None,
        medium: false,
        progress: None,
        error: None,
        cancel: Arc::new(AtomicBool::new(false)),
    };
    if !is_jpeg(e) {
        return (v, None);
    }
    let key = cache_key(e);
    let mut jpeg = None;
    if let Some(c) = cache.get(&key) {
        if let Some((img, f)) = &c.image
            && f.0 >= fit.0 * 4 / 5
            && f.1 >= fit.1 * 4 / 5
        {
            v.full = Some(img.clone());
            return (v, None);
        }
        jpeg = Some(c.jpeg.clone());
    }
    let Some(session) = session else {
        return (v, None);
    };
    v.progress = Some(0.0);
    let (e, cancel) = (e.clone(), v.cancel.clone());
    let stream = iced::stream::channel(8, async move |mut tx| {
        let h = e.handle;
        let result = async {
            let jpeg = match jpeg {
                Some(j) => j,
                None => {
                    let path = cache_path(&e);
                    let on_disk = match &path {
                        Some(p) => read_cached(p, &e).await,
                        None => None,
                    };
                    match on_disk {
                        Some(d) => Arc::new(d),
                        None => {
                            if wifi && let Some(m) = fetch_medium(&session, &e).await {
                                let m = Arc::new(m);
                                if let Ok(image) = decode_off_thread(m.clone(), fit).await {
                                    let medium = Loaded {
                                        key: String::new(),
                                        jpeg: m,
                                        image,
                                        fit,
                                        medium: true,
                                    };
                                    let _ = tx.send(Msg::Loaded(h, Ok(medium))).await;
                                }
                            }
                            let mut ptx = tx.clone();
                            let Some(d) = download(&session, &e, Some(&cancel), &mut |f| {
                                let _ = ptx.try_send(Msg::Progress(h, f));
                            })
                            .await?
                            else {
                                return Ok(None);
                            };
                            let d = Arc::new(d);
                            if let Some(p) = path
                                && let Err(err) = store(p, d.clone()).await
                            {
                                tracing::warn!("{err}");
                            }
                            d
                        }
                    }
                }
            };
            if cancel.load(Ordering::Relaxed) {
                return Ok(None);
            }
            let image = decode_off_thread(jpeg.clone(), fit).await?;
            Ok(Some(Loaded {
                key: cache_key(&e),
                jpeg,
                image,
                fit,
                medium: false,
            }))
        }
        .await;
        let msg = match result {
            Ok(None) => return,
            Ok(Some(l)) => Ok(l),
            Err(err) => Err(err),
        };
        let _ = tx.send(Msg::Loaded(h, msg)).await;
    });
    (v, Some(stream))
}

impl Viewer {
    /// Apply a load result; one for another photo only fills the cache.
    pub fn loaded(&mut self, cache: &mut Cache, handle: u32, r: Result<Loaded, String>) {
        match r {
            Ok(l) if l.medium => {
                if handle == self.handle && self.full.is_none() {
                    self.full = Some(l.image);
                    self.medium = true;
                }
            }
            Ok(l) => {
                cache.put(&l);
                if handle == self.handle {
                    self.full = Some(l.image);
                    self.medium = false;
                    self.progress = None;
                }
            }
            Err(e) if handle == self.handle => {
                self.progress = None;
                self.error = Some(e);
            }
            Err(_) => {}
        }
    }

    pub fn progress(&mut self, handle: u32, f: f32) {
        if handle == self.handle {
            self.progress = Some(f);
        }
    }

    pub fn view<'a>(
        &'a self,
        e: &'a CameraEntry,
        thumb: Option<&'a image::Handle>,
        count: usize,
    ) -> Element<'a, Msg> {
        let picture: Element<'_, Msg> = match self.full.as_ref().or(thumb) {
            Some(h) => image(h.clone())
                .content_fit(ContentFit::Contain)
                .filter_method(image::FilterMethod::Linear)
                .width(Fill)
                .height(Fill)
                .into(),
            None => center(
                text(
                    e.info
                        .filename
                        .rsplit('.')
                        .next()
                        .unwrap_or("")
                        .to_uppercase(),
                )
                .size(40),
            )
            .into(),
        };
        let status = if let Some(err) = &self.error {
            format!("Could not load the full image: {err}")
        } else if let Some(f) = self.progress {
            let what = if self.medium {
                "Medium preview; loading the full image"
            } else {
                "Loading the full image"
            };
            format!("{what}… {:.0}%", f * 100.0)
        } else if !is_jpeg(e) {
            "Preview only; import the file to open it.".into()
        } else {
            String::new()
        };
        let i = &e.info;
        let top = row![
            text(&i.filename).size(16),
            text(format!(
                "{} × {}  ·  {:.1} MB",
                i.image_pix_width,
                i.image_pix_height,
                i.compressed_size as f64 / 1e6
            ))
            .size(13),
            space().width(Fill),
            text(format!("{} / {count}", self.index + 1)).size(13),
            button("Close")
                .style(button::secondary)
                .on_press(Msg::Close),
        ]
        .spacing(12)
        .align_y(iced::Center);
        let arrow = |label, msg: Option<Msg>| {
            button(text(label).size(28))
                .padding([12, 14])
                .style(button::secondary)
                .on_press_maybe(msg)
        };
        let arrows = row![
            arrow("‹", (self.index > 0).then_some(Msg::Prev)),
            space().width(Fill),
            arrow("›", (self.index + 1 < count).then_some(Msg::Next)),
        ]
        .align_y(iced::Center);
        let content = column![
            top,
            stack![
                container(picture).padding([0, 64]),
                center(arrows).padding(0)
            ]
            .width(Fill)
            .height(Fill),
            text(status).size(13),
        ]
        .spacing(8);
        opaque(
            container(content)
                .padding(12)
                .width(Fill)
                .height(Fill)
                .style(|_| container::Style {
                    background: Some(Color::from_rgb(0.04, 0.04, 0.05).into()),
                    ..container::Style::default()
                }),
        )
    }
}

/// Window size in physical pixels, for decoding.
pub fn fit_for(window: Size, scale: f32) -> (u32, u32) {
    (
        ((window.width - 160.0).max(320.0) * scale) as u32,
        ((window.height - 120.0).max(240.0) * scale) as u32,
    )
}
