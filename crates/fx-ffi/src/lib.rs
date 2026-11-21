//! The Android facade: an async API over the shared core, exported to Kotlin with
//! UniFFI (docs/android-plan.md). Every call is a Kotlin `suspend fun`; cancelling
//! the coroutine drops the Rust future.
//!
//! Rules this layer keeps so the app stays stable:
//! - **No panics across the boundary**: every fallible call returns [`CameraError`]
//!   with a sentence the UI can show as-is.
//! - **One transaction at a time**: the PTP session sits behind an async mutex, so
//!   thumbnails, previews and imports from different coroutines interleave safely.
//! - **Bytes, not pixels**: thumbnails and previews cross as JPEG bytes; Kotlin
//!   decodes them (plan §8).

use std::sync::Arc;

use fx_proto::{
    codes::object_formats as fmt,
    dataset::{ObjectInfo, parse_ptp_datetime},
    policy::Policy,
};
use fx_session::{PtpSession, SessionError};
use fx_transport::{AnyTransport, TransportError, sim::SimCamera};
use tokio::sync::Mutex;

uniffi::setup_scaffolding!();

/// Why a camera call failed. `reason` is a complete sentence for the UI. (Not
/// `message`: Kotlin exceptions already have one, and the names would clash.)
#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum CameraError {
    /// The link to the camera is gone; reconnect.
    #[error("{reason}")]
    Disconnected { reason: String },
    /// The camera answered but refused (it is busy, or the file is gone).
    #[error("{reason}")]
    Refused { reason: String, code: u16 },
    /// The safety policy stopped the request before it reached the camera.
    #[error("{reason}")]
    Blocked { reason: String },
    /// Anything else (bad data, local storage).
    #[error("{reason}")]
    Failed { reason: String },
}

impl From<SessionError> for CameraError {
    fn from(e: SessionError) -> Self {
        let reason = e.to_string();
        match e {
            SessionError::Transport(TransportError::Disconnected | TransportError::Timeout)
            | SessionError::Transport(TransportError::Io(_)) => Self::Disconnected {
                reason: format!("Lost the connection to the camera ({reason})."),
            },
            SessionError::Response { code, .. } => Self::Refused { reason, code },
            SessionError::Blocked(_) => Self::Blocked { reason },
            _ => Self::Failed { reason },
        }
    }
}

/// What the camera says about itself.
#[derive(Debug, Clone, uniffi::Record)]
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

fn photo_info(handle: u32, i: &ObjectInfo) -> PhotoInfo {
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

/// An open connection to a camera's gallery.
#[derive(uniffi::Object)]
pub struct Camera {
    session: Mutex<PtpSession<AnyTransport>>,
    info: CameraInfo,
    count: u32,
}

impl Camera {
    /// Open the session and enter the gallery the way the Wi-Fi app does.
    async fn open(transport: AnyTransport) -> Result<Arc<Self>, CameraError> {
        let mut s = PtpSession::new(transport, Policy::default());
        let dev = s.open_fuji_wifi().await?.clone();
        let count = s.fuji_wifi_enter_gallery().await?;
        let info = CameraInfo {
            model: format!("{} {}", dev.manufacturer, dev.model),
            firmware: dev.device_version,
            link: fx_transport::PtpTransport::describe(s.transport()),
        };
        Ok(Arc::new(Self {
            session: Mutex::new(s),
            info,
            count,
        }))
    }
}

/// A simulated X-T200 with `photos` JPEGs: the whole app works without a camera.
#[uniffi::export(async_runtime = "tokio")]
pub async fn open_simulated_camera(photos: u32) -> Result<Arc<Camera>, CameraError> {
    Camera::open(AnyTransport::Sim(SimCamera::wifi_gallery(photos))).await
}

#[uniffi::export(async_runtime = "tokio")]
impl Camera {
    pub fn info(&self) -> CameraInfo {
        self.info.clone()
    }

    /// Files on the card; handles run from 1 (newest) to this count.
    pub fn photo_count(&self) -> u32 {
        self.count
    }

    /// Details of one file. Cheap enough to call as a grid scrolls.
    pub async fn photo(&self, handle: u32) -> Result<PhotoInfo, CameraError> {
        let info = self.session.lock().await.object_info(handle).await?;
        Ok(photo_info(handle, &info))
    }

    /// The camera's thumbnail (JPEG, about 160×120).
    pub async fn thumbnail(&self, handle: u32) -> Result<Vec<u8>, CameraError> {
        Ok(self.session.lock().await.thumbnail(handle).await?)
    }

    /// A phone-sized copy of a photo (JPEG), much faster than the original.
    pub async fn preview(&self, handle: u32) -> Result<Vec<u8>, CameraError> {
        Ok(self
            .session
            .lock()
            .await
            .fuji_download_resized(handle)
            .await?)
    }

    /// End the session so the camera sees it close right away. (Not `close`: Kotlin
    /// objects are `AutoCloseable`, whose `close()` frees the Rust object.)
    pub async fn end_session(&self) {
        let mut s = self.session.lock().await;
        if let Err(e) = s.close().await {
            tracing::debug!("close: {e}");
        }
    }
}

/// Version of the core, for the About screen.
#[uniffi::export]
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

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
        cam.end_session().await;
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
}
