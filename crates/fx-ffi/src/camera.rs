//! The camera's gallery over an open PTP session: browse, thumbnails, previews and
//! import. Every session operation is shielded (see `rt`), so cancelling a Kotlin
//! coroutine never cuts a transaction in half.

use std::{
    future::Future,
    pin::Pin,
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering},
    },
};

use fx_proto::{
    codes::{object_formats as fmt, properties as prop},
    dataset::{ObjectInfo, parse_ptp_datetime},
    mov,
    policy::Policy,
};
use fx_session::PtpSession;
use fx_transport::{AnyTransport, PtpTransport};
use tokio::sync::Mutex;

use crate::{
    CameraError, ConnectionState, ProgressSink,
    import::{self, ImportCancel, ImportListener, ImportSinkFfi, ImportSummary},
    rt::{shielded, spawn_detached},
    wifi::NetworkLease,
};

pub(crate) type Session = PtpSession<AnyTransport>;
pub(crate) type SharedSession = Arc<Mutex<Option<Session>>>;
type SessionFut<'a, T> = Pin<Box<dyn Future<Output = Result<T, CameraError>> + Send + 'a>>;

/// Run `f` on the session to completion, whatever happens to the caller.
pub(crate) async fn with_session<T, F>(shared: &SharedSession, f: F) -> Result<T, CameraError>
where
    T: Send + 'static,
    F: for<'a> FnOnce(&'a mut Session) -> SessionFut<'a, T> + Send + 'static,
{
    let shared = shared.clone();
    shielded(async move {
        let mut guard = shared.lock().await;
        let s = guard.as_mut().ok_or_else(CameraError::closed)?;
        f(s).await
    })
    .await
}

/// What the camera says about itself.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct CameraInfo {
    pub model: String,
    pub firmware: String,
    /// How we are connected, e.g. "Wi-Fi X-T200 (192.168.0.1)".
    pub link: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PhotoKind {
    Jpeg,
    Raw,
    Movie,
    Other,
}

/// One file on the card.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct PhotoInfo {
    /// Over Wi-Fi: 1 is the newest.
    pub handle: u32,
    pub name: String,
    pub size: u64,
    pub kind: PhotoKind,
    /// Local capture time as ISO 8601 (`2026-10-17T21:01:48`), if the camera gave one.
    pub captured: Option<String>,
    pub width: u32,
    pub height: u32,
}

pub(crate) fn photo_info(handle: u32, i: &ObjectInfo) -> PhotoInfo {
    let ext = i
        .filename
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_uppercase())
        .unwrap_or_default();
    let kind = match (i.object_format, ext.as_str()) {
        (fmt::EXIF_JPEG | fmt::JFIF, _) | (_, "JPG" | "JPEG") => PhotoKind::Jpeg,
        (_, "RAF") => PhotoKind::Raw,
        (fmt::QUICK_TIME | fmt::AVI | fmt::MPEG, _) | (_, "MOV" | "MP4") => PhotoKind::Movie,
        _ => PhotoKind::Other,
    };
    PhotoInfo {
        handle,
        name: i.filename.clone(),
        size: i.compressed_size as u64,
        kind,
        captured: parse_ptp_datetime(&i.capture_date)
            .map(|(y, mo, d, h, mi, s)| format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}")),
        width: i.image_pix_width,
        height: i.image_pix_height,
    }
}

pub(crate) fn camera_info(s: &Session) -> CameraInfo {
    let dev = s.device_info();
    CameraInfo {
        model: dev
            .map(|d| format!("{} {}", d.manufacturer, d.model))
            .unwrap_or_default(),
        firmware: dev.map(|d| d.device_version.clone()).unwrap_or_default(),
        link: s.transport().describe(),
    }
}

/// The film simulation recorded in a JPEG's maker notes ("Classic Chrome"), from
/// the file or its start; `None` without them.
#[uniffi::export]
pub fn film_simulation(jpeg: Vec<u8>) -> Option<String> {
    fx_proto::exif::from_jpeg(&jpeg)?
        .film_simulation()
        .map(str::to_owned)
}

/// How much of a movie's `moov` atom is read for its length (`mvhd` comes first).
const MOVIE_HEADER_READ: u32 = 4 * 1024;
/// Top-level atoms looked at before giving up (a movie has four or five).
const MAX_ATOMS: usize = 16;
/// Largest JPEG sent whole as a USB preview.
const MAX_USB_PREVIEW: u32 = 40 * 1024 * 1024;
/// Enough of a JPEG for its EXIF orientation (IFD0 follows the header).
const ORIENTATION_HEAD: u32 = 4 * 1024;
/// A whole file is read in pieces this big, the session free in between: about half
/// a second each over Wi-Fi, so thumbnails keep coming and a cancel lands soon.
const DOWNLOAD_PIECE: u32 = 1024 * 1024;
/// Largest file read whole into memory by [`Camera::download`].
const MAX_DOWNLOAD: u32 = 64 * 1024 * 1024;

/// An open connection to a camera's gallery.
#[derive(uniffi::Object)]
pub struct Camera {
    session: SharedSession,
    info: CameraInfo,
    count: AtomicU32,
    /// The camera's Wi-Fi, held while the session lives (none for the simulator).
    lease: std::sync::Mutex<Option<NetworkLease>>,
    /// Over USB: the PTP handle of each file, newest first (`index[0]` is the
    /// app's handle 1). Over Wi-Fi the camera already numbers files 1..=count.
    index: Option<Vec<u32>>,
}

impl Camera {
    /// Enter the gallery on an open session, the way the Wi-Fi app does. The camera
    /// may ask to allow the connection first.
    pub(crate) async fn enter_gallery(
        mut s: Session,
        lease: Option<NetworkLease>,
        progress: &ProgressSink,
    ) -> Result<Arc<Self>, CameraError> {
        progress.state(ConnectionState::AwaitingCameraOk);
        progress.say("If the camera asks to allow the connection, press OK on the camera.");
        let count = match s.fuji_wifi_enter_gallery().await {
            Ok(n) => n,
            Err(e) => {
                s.close().await.ok();
                drop(lease);
                progress.state(ConnectionState::Closed);
                return Err(e.into());
            }
        };
        progress.state(ConnectionState::Connected);
        Ok(Self::from_parts(s, count, lease))
    }

    pub(crate) fn from_parts(s: Session, count: u32, lease: Option<NetworkLease>) -> Arc<Self> {
        Arc::new(Self {
            info: camera_info(&s),
            session: Arc::new(Mutex::new(Some(s))),
            count: AtomicU32::new(count),
            lease: std::sync::Mutex::new(lease),
            index: None,
        })
    }

    /// A standard PTP session (USB CARD READER): list the card, newest first, and
    /// number the files 1..=count like the Wi-Fi gallery does.
    pub(crate) async fn open_listed(mut s: Session) -> Result<Arc<Self>, CameraError> {
        let listed = async {
            s.open().await?;
            s.list_files().await
        }
        .await;
        let mut files = match listed {
            Ok(f) => f,
            Err(e) => {
                s.close().await.ok();
                return Err(e.into());
            }
        };
        // Newest first: by capture time (ISO basic form sorts as text), then handle.
        files.sort_by(|a, b| {
            (b.info.capture_date.as_str(), b.handle).cmp(&(a.info.capture_date.as_str(), a.handle))
        });
        let index: Vec<u32> = files.iter().map(|f| f.handle).collect();
        Ok(Arc::new(Self {
            info: camera_info(&s),
            count: AtomicU32::new(index.len() as u32),
            session: Arc::new(Mutex::new(Some(s))),
            lease: std::sync::Mutex::new(None),
            index: Some(index),
        }))
    }

    /// The camera's handle for the app's `handle` (1 = newest).
    fn real(&self, handle: u32) -> Result<u32, CameraError> {
        match &self.index {
            None => Ok(handle),
            Some(index) => handle
                .checked_sub(1)
                .and_then(|i| index.get(i as usize))
                .copied()
                .ok_or_else(|| CameraError::failed(format!("no photo {handle} on the card"))),
        }
    }

    fn over_usb(&self) -> bool {
        self.index.is_some()
    }

    /// Open a simulated camera's session and gallery.
    pub(crate) async fn simulated(
        photos: u32,
        progress: &ProgressSink,
    ) -> Result<Arc<Self>, CameraError> {
        let sim = crate::fault::armed(fx_transport::sim::SimCamera::wifi_gallery(photos));
        Self::simulated_from(sim, progress).await
    }

    /// A simulated Wi-Fi gallery over the given simulated camera (e.g. with a fault).
    pub(crate) async fn simulated_from(
        sim: fx_transport::sim::SimCamera,
        progress: &ProgressSink,
    ) -> Result<Arc<Self>, CameraError> {
        let mut s = PtpSession::new(AnyTransport::Sim(sim), Policy::default());
        s.open_fuji_wifi().await?;
        Self::enter_gallery(s, None, progress).await
    }

    fn take_lease(&self) -> Option<NetworkLease> {
        self.lease.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

impl Drop for Camera {
    /// Forgotten without `end_session()`: end the session in the background, then leave
    /// the camera's network.
    fn drop(&mut self) {
        let shared = self.session.clone();
        let lease = self.take_lease();
        spawn_detached(async move {
            if let Some(mut s) = shared.lock().await.take() {
                s.close().await.ok();
            }
            drop(lease);
        });
    }
}

/// Open the camera over USB from a usbfs file descriptor (Android:
/// `UsbDeviceConnection.getFileDescriptor()`, duplicated; the core owns and
/// closes it). The camera must be in USB CARD READER mode. `label` names the
/// connection in [`CameraInfo::link`].
#[uniffi::export(async_runtime = "tokio")]
pub async fn open_usb_camera(fd: i32, label: String) -> Result<Arc<Camera>, CameraError> {
    if fd < 0 {
        return Err(CameraError::failed("No USB connection to the camera."));
    }
    // SAFETY: the caller hands over a file descriptor it no longer uses.
    let fd = unsafe { <std::os::fd::OwnedFd as std::os::fd::FromRawFd>::from_raw_fd(fd) };
    shielded(async move {
        let t = fx_transport::usb::UsbTransport::from_fd(fd, &label)?;
        Camera::open_listed(PtpSession::new(AnyTransport::Usb(t), Policy::default())).await
    })
    .await
}

/// A simulated X-T200 on a USB cable (USB CARD READER): `photos` JPEGs plus a RAW
/// and a movie, in DCIM folders, listed like a real card.
#[uniffi::export(async_runtime = "tokio")]
pub async fn open_simulated_usb_camera(photos: u32) -> Result<Arc<Camera>, CameraError> {
    shielded(async move {
        let s = PtpSession::new(
            AnyTransport::Sim(crate::fault::armed(fx_transport::sim::SimCamera::new(
                photos,
            ))),
            Policy::default(),
        );
        Camera::open_listed(s).await
    })
    .await
}

/// A simulated X-T200 with `photos` JPEGs: the whole gallery works without a camera.
#[uniffi::export(async_runtime = "tokio")]
pub async fn open_simulated_camera(photos: u32) -> Result<Arc<Camera>, CameraError> {
    shielded(async move { Camera::simulated(photos, &ProgressSink::default()).await }).await
}

#[uniffi::export(async_runtime = "tokio")]
impl Camera {
    pub fn info(&self) -> CameraInfo {
        self.info.clone()
    }

    /// Files on the card; handles run from 1 (newest) to this count.
    pub fn photo_count(&self) -> u32 {
        self.count.load(Ordering::Relaxed)
    }

    /// Ask the camera for its file count again (e.g. after remote shots).
    pub async fn refresh(&self) -> Result<u32, CameraError> {
        if self.over_usb() {
            // The listing was taken when the cable was connected; reconnect to re-read.
            return Ok(self.photo_count());
        }
        let n = with_session(&self.session, |s| {
            Box::pin(async move {
                let ev = s.fuji_events().await?;
                Ok(ev
                    .iter()
                    .find(|(p, _)| *p == prop::FUJI_OBJECT_COUNT)
                    .map(|(_, v)| *v))
            })
        })
        .await?;
        if let Some(n) = n {
            self.count.store(n, Ordering::Relaxed);
        }
        Ok(self.photo_count())
    }

    /// Details of one file. Cheap enough to call as a grid scrolls.
    pub async fn photo(&self, handle: u32) -> Result<PhotoInfo, CameraError> {
        let real = self.real(handle)?;
        with_session(&self.session, move |s| {
            Box::pin(async move { Ok(photo_info(handle, &s.object_info(real).await?)) })
        })
        .await
    }

    /// The camera's thumbnail (JPEG, about 160×120).
    pub async fn thumbnail(&self, handle: u32) -> Result<Vec<u8>, CameraError> {
        let real = self.real(handle)?;
        with_session(&self.session, move |s| {
            Box::pin(async move { Ok(s.thumbnail(real).await?) })
        })
        .await
    }

    /// How a JPEG should be turned to stand upright: its EXIF orientation (1–8; 1
    /// upright, 6 and 8 portrait), read from the file's first few KB. The camera's
    /// thumbnails and resized copies are stored unturned. 1 for anything without one.
    pub async fn orientation(&self, handle: u32) -> Result<u16, CameraError> {
        let real = self.real(handle)?;
        with_session(&self.session, move |s| {
            Box::pin(async move {
                let mut head = Vec::with_capacity(ORIENTATION_HEAD as usize);
                s.download_partial(real, 0, ORIENTATION_HEAD, &mut |c, _| {
                    head.extend_from_slice(c)
                })
                .await?;
                Ok(fx_proto::exif::orientation_from_head(&head).unwrap_or(1))
            })
        })
        .await
    }

    /// A JPEG's EXIF, read from the original's first 70 KB: its start up to the
    /// Exif segment (with the maker notes), closed as a tiny JPEG; empty for other
    /// files or without one. For when the preview's EXIF is missing or cut down.
    pub async fn exif(&self, handle: u32) -> Result<Vec<u8>, CameraError> {
        let real = self.real(handle)?;
        with_session(&self.session, move |s| {
            Box::pin(async move {
                let info = s.object_info(real).await?;
                if !matches!(photo_info(real, &info).kind, PhotoKind::Jpeg) {
                    return Ok(Vec::new());
                }
                let want = info
                    .compressed_size
                    .min(fx_proto::exif::HEAD_WITH_MAKER_NOTES);
                let mut head = Vec::with_capacity(want as usize);
                s.download_partial(real, 0, want, &mut |c, _| head.extend_from_slice(c))
                    .await?;
                Ok(fx_proto::exif::exif_only(&head).unwrap_or_default())
            })
        })
        .await
    }

    /// A movie's length in milliseconds, from its QuickTime header, or `None` if the
    /// file has none. Walks the file's top-level atoms with a few small reads (the
    /// header may follow the media data) instead of downloading it.
    pub async fn movie_duration_ms(&self, handle: u32) -> Result<Option<u64>, CameraError> {
        let real = self.real(handle)?;
        with_session(&self.session, move |s| {
            Box::pin(async move {
                let len = s.object_info(real).await?.compressed_size as u64;
                let mut offset = 0u64;
                for _ in 0..MAX_ATOMS {
                    if offset + 8 > len {
                        break;
                    }
                    let at = u32::try_from(offset)
                        .map_err(|_| CameraError::failed("movie header beyond 4 GB"))?;
                    let mut head = Vec::with_capacity(16);
                    s.download_partial(real, at, 16, &mut |c, _| head.extend_from_slice(c))
                        .await?;
                    let Some(atom) = mov::atom_header(&head) else {
                        break;
                    };
                    if atom.is(b"moov") {
                        let start = offset + atom.header as u64;
                        let end = atom.size.map_or(len, |size| offset + size).min(len);
                        let want = (end.saturating_sub(start)).min(MOVIE_HEADER_READ as u64) as u32;
                        let start = u32::try_from(start)
                            .map_err(|_| CameraError::failed("movie header beyond 4 GB"))?;
                        let mut body = Vec::with_capacity(want as usize);
                        s.download_partial(real, start, want, &mut |c, _| {
                            body.extend_from_slice(c)
                        })
                        .await?;
                        return Ok(mov::moov_duration_ms(&body));
                    }
                    match atom.size {
                        Some(size) => offset += size,
                        None => break,
                    }
                }
                Ok(None)
            })
        })
        .await
    }

    /// A phone-sized copy of a photo (JPEG), much faster than the original. Over
    /// USB, where the camera has no resized download, the original JPEG itself
    /// (fast on a cable; decode it scaled down), or the thumbnail for other files.
    pub async fn preview(&self, handle: u32) -> Result<Vec<u8>, CameraError> {
        let real = self.real(handle)?;
        let usb = self.over_usb();
        with_session(&self.session, move |s| {
            Box::pin(async move {
                if !usb {
                    return Ok(s.fuji_download_resized(real).await?);
                }
                let info = s.object_info(real).await?;
                let jpeg = matches!(photo_info(real, &info).kind, PhotoKind::Jpeg);
                if !jpeg || info.compressed_size > MAX_USB_PREVIEW {
                    return Ok(s.thumbnail(real).await?);
                }
                let mut data = Vec::with_capacity(info.compressed_size as usize);
                s.download(real, &mut |chunk, _| data.extend_from_slice(chunk))
                    .await?;
                Ok(data)
            })
        })
        .await
    }

    /// The whole file, as stored on the card (e.g. the original JPEG for zooming in).
    /// Read in pieces with the session free in between; cancelling the coroutine
    /// stops it after the current piece.
    pub async fn download(&self, handle: u32) -> Result<Vec<u8>, CameraError> {
        let real = self.real(handle)?;
        let size = with_session(&self.session, move |s| {
            Box::pin(async move { Ok(s.object_info(real).await?.compressed_size) })
        })
        .await?;
        if size > MAX_DOWNLOAD {
            return Err(CameraError::failed(format!(
                "file too big to open ({} MB)",
                size >> 20
            )));
        }
        let mut data = Vec::with_capacity(size as usize);
        while (data.len() as u32) < size {
            let offset = data.len() as u32;
            let max = (size - offset).min(DOWNLOAD_PIECE);
            let piece = with_session(&self.session, move |s| {
                Box::pin(async move {
                    let mut piece = Vec::with_capacity(max as usize);
                    s.download_partial(real, offset, max, &mut |c, _| piece.extend_from_slice(c))
                        .await?;
                    Ok(piece)
                })
            })
            .await?;
            if piece.is_empty() {
                return Err(CameraError::failed(format!(
                    "camera sent no data at offset {offset} of {size}"
                )));
            }
            data.extend_from_slice(&piece);
        }
        data.truncate(size as usize);
        Ok(data)
    }

    /// Copy files into `sink` as `<YYYY-MM-DD>/<name>` (or `<name>` without
    /// `by_date`); a name already used in this import gets a number
    /// (`DSCF0001-2.JPG`). `handles`: the files to copy, or all of them. Files the sink
    /// already has at the same size are skipped, so "import all" fetches only
    /// what is new. With `phone_sized`, over Wi-Fi, JPEGs come as the camera's
    /// resized copy (about 2 MP, ~0.5 MB) named `DSCF0001_S.JPG`; RAF and video files,
    /// and everything over USB, are always copied whole. Stop with `cancel`;
    /// cancelling the coroutine stops it too, after the current chunk.
    pub async fn import(
        &self,
        handles: Option<Vec<u32>>,
        by_date: bool,
        phone_sized: bool,
        sink: Arc<dyn ImportSinkFfi>,
        listener: Arc<dyn ImportListener>,
        cancel: Arc<ImportCancel>,
    ) -> Result<ImportSummary, CameraError> {
        // All of them oldest first, the order they were taken: when two files share a
        // name, the older one keeps it on every import.
        let handles = handles.unwrap_or_else(|| (1..=self.photo_count()).rev().collect());
        let handles = handles
            .into_iter()
            .map(|h| self.real(h))
            .collect::<Result<Vec<_>, _>>()?;
        let stop_on_drop = cancel.guard();
        let shared = self.session.clone();
        let phone_sized = phone_sized && !self.over_usb();
        let r = shielded(async move {
            import::run(
                &shared,
                handles,
                by_date,
                phone_sized,
                sink,
                listener,
                &cancel,
            )
            .await
        })
        .await;
        stop_on_drop.disarm();
        r
    }

    /// End the session so the camera sees it close right away, then leave its
    /// network. Further calls fail with `Disconnected`.
    pub async fn end_session(&self) {
        let shared = self.session.clone();
        let lease = self.take_lease();
        let _ = shielded(async move {
            let session = shared.lock().await.take();
            if let Some(mut s) = session
                && let Err(e) = s.close().await
            {
                tracing::debug!("close: {e}");
            }
            drop(lease);
            Ok(())
        })
        .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[tokio::test]
    async fn usb_camera_numbers_files_newest_first() {
        let cam = open_simulated_usb_camera(20).await.unwrap();
        // 20 JPEGs, one RAF and one MOV.
        assert_eq!(cam.photo_count(), 22);
        let newest = cam.photo(1).await.unwrap();
        let oldest = cam.photo(22).await.unwrap();
        assert_eq!(newest.handle, 1);
        assert!(
            newest.captured > oldest.captured,
            "{newest:?} vs {oldest:?}"
        );
        assert_eq!(oldest.name, "DSCF0001.JPG");
        assert!(cam.thumbnail(22).await.unwrap().starts_with(&[0xFF, 0xD8]));
        // Over USB a preview is the original JPEG.
        let preview = cam.preview(22).await.unwrap();
        assert!(preview.starts_with(&[0xFF, 0xD8]));
        assert_eq!(preview.len() as u64, oldest.size);
        assert!(matches!(
            cam.photo(23).await,
            Err(CameraError::Failed { .. })
        ));
        cam.end_session().await;
    }

    #[tokio::test]
    async fn simulated_gallery_end_to_end() {
        let cam = open_simulated_camera(6).await.unwrap();
        assert_eq!(cam.photo_count(), 6);
        assert!(cam.info().model.contains("X-T200"), "{:?}", cam.info());
        let p = cam.photo(1).await.unwrap();
        assert_eq!(p.kind, PhotoKind::Jpeg);
        assert!(p.captured.as_deref().is_some_and(|c| c.len() == 19));
        let thumb = cam.thumbnail(1).await.unwrap();
        assert_eq!(&thumb[..2], &[0xFF, 0xD8]);
        let preview = cam.preview(2).await.unwrap();
        assert_eq!(&preview[..2], &[0xFF, 0xD8]);
        assert_eq!(cam.refresh().await.unwrap(), 6);
        cam.end_session().await;
        assert!(matches!(
            cam.photo(1).await,
            Err(CameraError::Disconnected { .. })
        ));
    }

    #[tokio::test]
    async fn download_reads_the_whole_file() {
        let cam = open_simulated_usb_camera(3).await.unwrap();
        // The oldest file is a JPEG (the RAW and the movie are newer).
        let oldest = cam.photo_count();
        let info = cam.photo(oldest).await.unwrap();
        assert_eq!(info.kind, PhotoKind::Jpeg);
        let whole = cam.download(oldest).await.unwrap();
        assert_eq!(whole.len() as u64, info.size);
        // Over USB a JPEG's preview is the original itself.
        assert_eq!(whole, cam.preview(oldest).await.unwrap());

        let cam = open_simulated_camera(3).await.unwrap();
        let info = cam.photo(1).await.unwrap();
        let whole = cam.download(1).await.unwrap();
        assert_eq!(whole.len() as u64, info.size);
        assert_eq!(&whole[..2], &[0xFF, 0xD8]);
    }

    #[tokio::test]
    async fn movie_length_from_its_header() {
        for cam in [
            open_simulated_camera(3).await.unwrap(),
            open_simulated_usb_camera(3).await.unwrap(),
        ] {
            let mut movie = None;
            for h in 1..=cam.photo_count() {
                if cam.photo(h).await.unwrap().kind == PhotoKind::Movie {
                    movie = Some(h);
                }
            }
            let Some(movie) = movie else {
                // Over Wi-Fi the simulator may list JPEGs only.
                continue;
            };
            // 3 s; its header follows the media data.
            assert_eq!(cam.movie_duration_ms(movie).await.unwrap(), Some(3000));
            // A JPEG has no movie header; the session stays usable.
            let jpeg = if movie == 1 { 2 } else { 1 };
            assert_eq!(cam.movie_duration_ms(jpeg).await.unwrap(), None);
            assert!(
                cam.thumbnail(movie)
                    .await
                    .unwrap()
                    .starts_with(&[0xFF, 0xD8])
            );
            cam.end_session().await;
        }
    }

    /// Each simulated photo records one of the X-T200's film simulations; the
    /// preview keeps them, and [`Camera::exif`] reads them from the file's start.
    #[tokio::test]
    async fn film_simulation_from_the_maker_notes() {
        for cam in [
            open_simulated_camera(12).await.unwrap(),
            open_simulated_usb_camera(12).await.unwrap(),
        ] {
            let mut seen = Vec::new();
            for h in 1..=cam.photo_count() {
                if cam.photo(h).await.unwrap().kind != PhotoKind::Jpeg {
                    assert!(cam.exif(h).await.unwrap().is_empty());
                    continue;
                }
                let film = film_simulation(cam.exif(h).await.unwrap()).expect("film simulation");
                assert_eq!(
                    film_simulation(cam.preview(h).await.unwrap()).as_deref(),
                    Some(film.as_str())
                );
                seen.push(film);
            }
            assert!(seen.iter().any(|f| f == "Classic Chrome"), "{seen:?}");
            assert!(seen.iter().any(|f| f == "Monochrome + R"), "{seen:?}");
            cam.end_session().await;
        }
        assert_eq!(film_simulation(b"not a jpeg".to_vec()), None);
    }

    /// Swiping away drops a download part-way: the session must stay in step.
    #[tokio::test]
    async fn a_dropped_download_leaves_the_session_usable() {
        let cam = open_simulated_camera(3).await.unwrap();
        for _ in 0..5 {
            let _ = tokio::time::timeout(Duration::ZERO, cam.download(1)).await;
        }
        assert_eq!(&cam.thumbnail(2).await.unwrap()[..2], &[0xFF, 0xD8]);
        assert_eq!(
            cam.download(3).await.unwrap().len() as u64,
            cam.photo(3).await.unwrap().size
        );
    }

    #[tokio::test]
    async fn missing_photo_is_a_refusal_not_a_disconnect() {
        let cam = open_simulated_camera(2).await.unwrap();
        match cam.photo(99).await {
            Err(CameraError::Refused { code, .. }) => assert_eq!(code, 0x2009),
            other => panic!("{other:?}"),
        }
        // The session is still usable afterwards.
        assert!(cam.photo(1).await.is_ok());
    }

    /// Kotlin cancels a thumbnail as it scrolls off screen: the transaction must
    /// still finish, and the next call must work with the session in step.
    #[tokio::test]
    async fn a_dropped_call_does_not_break_the_session() {
        let cam = open_simulated_camera(4).await.unwrap();
        for _ in 0..20 {
            // Dropped before it can finish (the sim answers on the next poll).
            let _ = tokio::time::timeout(Duration::ZERO, cam.thumbnail(2)).await;
            tokio::select! {
                biased;
                _ = std::future::ready(()) => {}
                _ = cam.preview(3) => {}
            }
        }
        let thumb = cam.thumbnail(1).await.unwrap();
        assert_eq!(&thumb[..2], &[0xFF, 0xD8]);
        assert_eq!(cam.photo(4).await.unwrap().handle, 4);
        // Every transaction ID was used once, in order: none was cut short.
        let tids: Vec<u32> = {
            let g = cam.session.lock().await;
            let AnyTransport::Sim(sim) = g.as_ref().unwrap().transport() else {
                unreachable!()
            };
            sim.tids.iter().map(|(_, t)| *t).collect()
        };
        let mut sorted = tids.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(tids, sorted, "transaction IDs reused or out of order");
    }
}
