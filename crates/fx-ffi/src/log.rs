//! The diagnostics log: everything the core (and the app, through [`app_log`])
//! reports goes to a small rotating file the user can share, and on Android to
//! logcat as well.
//!
//! The file holds at most [`MAX_BYTES`] before it is moved to `<name>.1` and a new
//! one starts, so the two together keep the last ~2 MB.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::PathBuf,
    sync::{Mutex, OnceLock},
};

use tracing_subscriber::{
    filter::{LevelFilter, Targets},
    fmt::MakeWriter,
    layer::SubscriberExt,
    util::SubscriberInitExt,
};

/// One file's size limit before it rotates.
pub const MAX_BYTES: u64 = 1024 * 1024;
const FILE_NAME: &str = "core.log";

struct Rotating {
    path: PathBuf,
    file: Option<File>,
    size: u64,
}

impl Rotating {
    fn open(path: PathBuf) -> Self {
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok();
        let size = file
            .as_ref()
            .and_then(|f| f.metadata().ok())
            .map_or(0, |m| m.len());
        Self { path, file, size }
    }

    fn write(&mut self, buf: &[u8]) {
        if self.size + buf.len() as u64 > MAX_BYTES {
            self.file = None;
            let _ = fs::rename(&self.path, self.path.with_extension("log.1"));
            *self = Self::open(self.path.clone());
        }
        if let Some(f) = &mut self.file
            && f.write_all(buf).is_ok()
        {
            self.size += buf.len() as u64;
        }
    }
}

static FILE: OnceLock<Mutex<Rotating>> = OnceLock::new();

/// A `tracing` writer: each formatted event goes to the file and to logcat.
struct LogWriter;

impl Write for LogWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Some(f) = FILE.get() {
            f.lock().unwrap_or_else(|e| e.into_inner()).write(buf);
        }
        logcat(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl<'a> MakeWriter<'a> for LogWriter {
    type Writer = LogWriter;
    fn make_writer(&'a self) -> Self::Writer {
        LogWriter
    }
}

#[cfg(target_os = "android")]
fn logcat(buf: &[u8]) {
    #[link(name = "log")]
    unsafe extern "C" {
        fn __android_log_write(
            prio: i32,
            tag: *const std::ffi::c_char,
            text: *const std::ffi::c_char,
        ) -> i32;
    }
    const INFO: i32 = 4;
    let text = String::from_utf8_lossy(buf);
    let text = text.trim_end().replace('\0', " ");
    if let Ok(c) = std::ffi::CString::new(text) {
        // SAFETY: both pointers are valid NUL-terminated strings for the call.
        unsafe { __android_log_write(INFO, c"fx-core".as_ptr(), c.as_ptr()) };
    }
}

#[cfg(not(target_os = "android"))]
fn logcat(_: &[u8]) {}

/// Start the diagnostics log in `dir` (e.g. `filesDir/logs`). Call once, early;
/// later calls do nothing. Returns the log file's path.
#[uniffi::export]
pub fn start_logging(dir: String) -> String {
    let dir = PathBuf::from(dir);
    let _ = fs::create_dir_all(&dir);
    let path = dir.join(FILE_NAME);
    if FILE.set(Mutex::new(Rotating::open(path.clone()))).is_ok() {
        // Fixed targets rather than an EnvFilter: no regex engine in the app.
        let filter = Targets::new()
            .with_default(LevelFilter::INFO)
            .with_target("fx_ffi", LevelFilter::DEBUG)
            .with_target("fx_flow", LevelFilter::DEBUG);
        let _ = tracing_subscriber::registry()
            .with(
                tracing_subscriber::fmt::layer()
                    .with_writer(LogWriter)
                    .with_ansi(false)
                    .with_target(true),
            )
            .with(filter)
            .try_init();
        tracing::info!(
            version = env!("CARGO_PKG_VERSION"),
            "diagnostics log started"
        );
    }
    path.to_string_lossy().into_owned()
}

/// Write one line from the app into the same log. `level`: "error", "warn",
/// "info" or "debug".
#[uniffi::export]
pub fn app_log(level: String, tag: String, message: String) {
    match level.as_str() {
        "error" => tracing::error!(target: "app", "{tag}: {message}"),
        "warn" => tracing::warn!(target: "app", "{tag}: {message}"),
        "debug" => tracing::debug!(target: "app", "{tag}: {message}"),
        _ => tracing::info!(target: "app", "{tag}: {message}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rotates_at_the_limit() {
        let dir = std::env::temp_dir().join(format!("fx-log-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut r = Rotating::open(dir.join("core.log"));
        let line = vec![b'x'; 1000];
        for _ in 0..1100 {
            r.write(&line);
        }
        let now = fs::metadata(dir.join("core.log")).unwrap().len();
        let old = fs::metadata(dir.join("core.log.1")).unwrap().len();
        assert!(now <= MAX_BYTES && old <= MAX_BYTES && old > MAX_BYTES - 1000);
        fs::remove_dir_all(dir).unwrap();
    }
}
