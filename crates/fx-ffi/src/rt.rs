//! Where Rust work runs, and how it survives Kotlin's cancellation.
//!
//! Kotlin cancels coroutines freely (a thumbnail scrolls off screen, a screen
//! closes). Dropping a future in the middle of a PTP transaction would leave the
//! session out of step with the camera. So every session operation is
//! [`shielded`]: it runs to completion on a spawned task, and the exported
//! function only awaits its result. Cancelling abandons the result; the
//! transaction still finishes and the session lock is released.

use std::{future::Future, sync::LazyLock};

use tokio::runtime::{Handle, Runtime};

use crate::CameraError;

/// Used when no Tokio runtime is current (e.g. a `Drop` on a Kotlin thread).
static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("fx-core")
        .enable_all()
        .build()
        .expect("building the core's Tokio runtime")
});

/// The current runtime, or the core's own.
pub(crate) fn handle() -> Handle {
    Handle::try_current().unwrap_or_else(|_| RUNTIME.handle().clone())
}

/// Run `fut` to completion even if the caller stops waiting. A panic inside comes
/// back as an error instead of crossing into Kotlin.
pub(crate) async fn shielded<T, F>(fut: F) -> Result<T, CameraError>
where
    T: Send + 'static,
    F: Future<Output = Result<T, CameraError>> + Send + 'static,
{
    match handle().spawn(fut).await {
        Ok(r) => r,
        Err(e) if e.is_panic() => {
            tracing::error!("core task panicked: {e}");
            Err(CameraError::failed(
                "Internal error in the camera core. Please reconnect and try again.",
            ))
        }
        Err(_) => Err(CameraError::Cancelled {
            reason: "The operation was stopped.".into(),
        }),
    }
}

/// Fire and forget (cleanup from `Drop`).
pub(crate) fn spawn_detached(fut: impl Future<Output = ()> + Send + 'static) {
    handle().spawn(fut);
}
