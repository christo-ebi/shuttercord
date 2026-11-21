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

/// An open connection to a camera's gallery.
#[derive(uniffi::Object)]
pub struct Camera {
    session: SharedSession,
    info: CameraInfo,
    count: AtomicU32,
    /// The camera's Wi-Fi, held while the session lives (none for the simulator).
    lease: std::sync::Mutex<Option<NetworkLease>>,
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
        })
    }

    /// Open a simulated camera's session and gallery.
    pub(crate) async fn simulated(
        photos: u32,
        progress: &ProgressSink,
    ) -> Result<Arc<Self>, CameraError> {
        let mut s = PtpSession::new(
            AnyTransport::Sim(fx_transport::sim::SimCamera::wifi_gallery(photos)),
            Policy::default(),
        );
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
        with_session(&self.session, move |s| {
            Box::pin(async move { Ok(photo_info(handle, &s.object_info(handle).await?)) })
        })
        .await
    }

    /// The camera's thumbnail (JPEG, about 160×120).
    pub async fn thumbnail(&self, handle: u32) -> Result<Vec<u8>, CameraError> {
        with_session(&self.session, move |s| {
            Box::pin(async move { Ok(s.thumbnail(handle).await?) })
        })
        .await
    }

    /// A phone-sized copy of a photo (JPEG), much faster than the original.
    pub async fn preview(&self, handle: u32) -> Result<Vec<u8>, CameraError> {
        with_session(&self.session, move |s| {
            Box::pin(async move { Ok(s.fuji_download_resized(handle).await?) })
        })
        .await
    }

    /// Copy files into `sink` as `<YYYY-MM-DD>/<name>` (or `<name>` without
    /// `by_date`). `handles`: the files to copy, or all of them. Files the sink
    /// already has at the same size are skipped, so "import all" fetches only
    /// what is new. Stop with `cancel`; cancelling the coroutine stops it too,
    /// after the current chunk.
    pub async fn import(
        &self,
        handles: Option<Vec<u32>>,
        by_date: bool,
        sink: Arc<dyn ImportSinkFfi>,
        listener: Arc<dyn ImportListener>,
        cancel: Arc<ImportCancel>,
    ) -> Result<ImportSummary, CameraError> {
        let handles = handles.unwrap_or_else(|| (1..=self.photo_count()).collect());
        let stop_on_drop = cancel.guard();
        let shared = self.session.clone();
        let r = shielded(async move {
            import::run(&shared, handles, by_date, sink, listener, &cancel).await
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
