//! Progress of multi-step flows, for the UI: human-readable steps plus a coarse
//! connection state the app can switch screens on.

use std::sync::Arc;

/// Where a connection attempt is. The core owns this; the UI only shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ConnectionState {
    /// Finding or connecting to the camera over Bluetooth.
    ConnectingBluetooth,
    /// Asking the camera (over Bluetooth) to start its Wi-Fi.
    WakingCamera,
    /// Joining the camera's Wi-Fi network.
    JoiningWifi,
    /// Fuji's Wi-Fi handshake and the PTP session.
    OpeningSession,
    /// The camera may be asking to allow the connection: "Press OK on the camera".
    AwaitingCameraOk,
    Connected,
    /// The connection ended (closed, failed or lost).
    Closed,
}

/// Receives progress (Kotlin). Called from Rust worker threads: hand the values
/// to the UI thread (e.g. a `MutableStateFlow`) and return quickly.
#[uniffi::export(with_foreign)]
pub trait ProgressListener: Send + Sync {
    /// One step, as a sentence ("Joining FUJIFILM-X-T200-1234…").
    fn on_step(&self, text: String);
    fn on_state(&self, state: ConnectionState);
}

/// An optional listener, cheap to clone into tasks.
#[derive(Clone, Default)]
pub(crate) struct ProgressSink(Option<Arc<dyn ProgressListener>>);

impl ProgressSink {
    pub(crate) fn new(listener: Option<Arc<dyn ProgressListener>>) -> Self {
        Self(listener)
    }

    pub(crate) fn say(&self, text: &str) {
        tracing::info!("{text}");
        if let Some(l) = &self.0 {
            l.on_step(text.to_string());
        }
    }

    pub(crate) fn state(&self, state: ConnectionState) {
        tracing::info!(?state, "connection state");
        if let Some(l) = &self.0 {
            l.on_state(state);
        }
    }

    /// As an `fx_flow::Say` callback.
    pub(crate) fn say_fn(&self) -> impl FnMut(&str) + Send + use<> {
        let me = self.clone();
        move |t: &str| me.say(t)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Records everything, like a view model would.
    #[derive(Default)]
    pub(crate) struct Recorder {
        pub steps: Mutex<Vec<String>>,
        pub states: Mutex<Vec<ConnectionState>>,
    }

    impl ProgressListener for Recorder {
        fn on_step(&self, text: String) {
            self.steps.lock().unwrap().push(text);
        }
        fn on_state(&self, state: ConnectionState) {
            self.states.lock().unwrap().push(state);
        }
    }
}
