//! Import into the phone's storage. Kotlin supplies the sink (MediaStore pending
//! entries); Rust fetches, writes through the entry's file descriptor and decides
//! when a file is complete.

use std::{
    fs::File,
    io::{self, BufWriter, Write},
    os::fd::FromRawFd,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use fx_session::{ImportProgress, ImportSink, import_into, relative_for};

use crate::{CameraError, PlatformError, camera::SharedSession, camera::photo_info};

/// Where imported files go (Kotlin), e.g. MediaStore under `Pictures/X-T200/`.
/// Called from a Rust worker thread; each call may block briefly.
#[uniffi::export(with_foreign)]
pub trait ImportSinkFfi: Send + Sync {
    /// Is `relative_path` (`2026-10-17/DSCF0001.JPG`) already there with `size` bytes?
    /// Without `exact_size` any size counts: a phone-sized copy (`DSCF0001_S.JPG`),
    /// whose size is only known once fetched; `size` is then the original's.
    /// `captured` is the file's capture time as in `PhotoInfo` (null when the camera
    /// doesn't say), so an import history can tell apart two photos with one name
    /// and size from different cards.
    fn exists(
        &self,
        relative_path: String,
        size: u64,
        exact_size: bool,
        captured: Option<String>,
    ) -> Result<bool, PlatformError>;
    /// Create a pending, invisible entry for `relative_path`, a copy of a camera file
    /// of `size` bytes (a phone-sized copy is smaller), and return a writable
    /// file descriptor for it. Ownership of the fd passes to Rust
    /// (`ParcelFileDescriptor.detachFd()`); Rust closes it before `commit`/`abort`.
    /// `captured` as for `exists`.
    fn begin(
        &self,
        relative_path: String,
        size: u64,
        captured: Option<String>,
    ) -> Result<i32, PlatformError>;
    /// The file is complete: publish it (clear `IS_PENDING`). Returns its location
    /// (a `content://` URI).
    fn commit(&self, relative_path: String) -> Result<String, PlatformError>;
    /// Throw the pending entry away. Must not fail.
    fn abort(&self, relative_path: String);
}

/// Progress of an import, one event per step.
#[derive(Debug, Clone, PartialEq, uniffi::Enum)]
pub enum ImportEvent {
    Started {
        index: u32,
        count: u32,
        name: String,
        size: u64,
    },
    /// Sent about every 256 KiB.
    Bytes {
        index: u32,
        done: u64,
        total: u64,
    },
    Skipped {
        index: u32,
        name: String,
    },
    Finished {
        index: u32,
        name: String,
        location: String,
    },
    Failed {
        index: u32,
        name: String,
        reason: String,
    },
    Cancelled {
        index: u32,
        name: String,
    },
}

/// Receives import progress (Kotlin). Called from a Rust worker thread.
#[uniffi::export(with_foreign)]
pub trait ImportListener: Send + Sync {
    fn on_event(&self, event: ImportEvent);
}

#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct ImportFailure {
    pub name: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, uniffi::Record)]
pub struct ImportSummary {
    pub copied: u32,
    pub skipped: u32,
    pub failed: Vec<ImportFailure>,
    pub bytes: u64,
    pub cancelled: bool,
    /// Where each copied file is (`content://` URIs).
    pub locations: Vec<String>,
}

/// Stops an import after the current chunk; the session stays usable.
#[derive(uniffi::Object, Default)]
pub struct ImportCancel {
    flag: Arc<AtomicBool>,
}

#[uniffi::export]
impl ImportCancel {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::default()
    }

    pub fn cancel(&self) {
        self.flag.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Relaxed)
    }
}

impl ImportCancel {
    /// Cancels if dropped before [`StopOnDrop::disarm`]: the coroutine went away.
    pub(crate) fn guard(&self) -> StopOnDrop {
        StopOnDrop(Some(self.flag.clone()))
    }
}

pub(crate) struct StopOnDrop(Option<Arc<AtomicBool>>);

impl StopOnDrop {
    pub(crate) fn disarm(mut self) {
        self.0 = None;
    }
}

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        if let Some(f) = &self.0 {
            f.store(true, Ordering::Relaxed);
        }
    }
}

/// An open pending entry. Time spent writing adds to the sink's [`PhoneTime`].
pub(crate) struct FdPart(BufWriter<File>, Arc<Mutex<PhoneTime>>);

impl Write for FdPart {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let t = Instant::now();
        let r = self.0.write(buf);
        self.1.lock().unwrap().write += t.elapsed();
        r
    }
    fn flush(&mut self) -> io::Result<()> {
        let t = Instant::now();
        let r = self.0.flush();
        self.1.lock().unwrap().write += t.elapsed();
        r
    }
}

/// Where an import's time went on the phone's side, while the camera waited:
/// asking whether a file is there, creating its entry, writing, and finishing
/// (flushing to storage and publishing). Logged per file, to compare with the
/// whole time on a real phone.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct PhoneTime {
    check: Duration,
    begin: Duration,
    write: Duration,
    finish: Duration,
}

impl PhoneTime {
    fn total(&self) -> Duration {
        self.check + self.begin + self.write + self.finish
    }
}

/// Kotlin's sink as an `fx_session::ImportSink`, with the capture time of the
/// file going through it (files go one at a time), timing its calls.
struct FfiSink(
    Arc<dyn ImportSinkFfi>,
    Option<String>,
    Arc<Mutex<PhoneTime>>,
);

impl FfiSink {
    fn timed<T>(&self, slot: fn(&mut PhoneTime) -> &mut Duration, f: impl FnOnce() -> T) -> T {
        let t = Instant::now();
        let r = f();
        *slot(&mut self.2.lock().unwrap()) += t.elapsed();
        r
    }
}

fn rel(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

impl ImportSink for FfiSink {
    type Part = FdPart;

    fn exists(&mut self, path: &Path, size: u64, exact_size: bool) -> io::Result<bool> {
        let captured = self.1.clone();
        Ok(self.timed(
            |t| &mut t.check,
            || self.0.exists(rel(path), size, exact_size, captured),
        )?)
    }

    fn begin(&mut self, path: &Path, size: u64) -> io::Result<FdPart> {
        let captured = self.1.clone();
        let fd = self.timed(|t| &mut t.begin, || self.0.begin(rel(path), size, captured))?;
        if fd < 0 {
            return Err(io::Error::other(format!("invalid file descriptor {fd}")));
        }
        // SAFETY: the sink's contract hands ownership of this open fd to Rust.
        let file = unsafe { File::from_raw_fd(fd) };
        Ok(FdPart(
            BufWriter::with_capacity(1 << 20, file),
            self.2.clone(),
        ))
    }

    fn commit(&mut self, part: FdPart, path: &Path) -> io::Result<PathBuf> {
        self.timed(
            |t| &mut t.finish,
            || {
                let closed = part
                    .0
                    .into_inner()
                    .map_err(|e| e.into_error())
                    .and_then(|f| f.sync_all());
                if let Err(e) = closed {
                    self.0.abort(rel(path));
                    return Err(e);
                }
                match self.0.commit(rel(path)) {
                    Ok(location) => Ok(PathBuf::from(location)),
                    Err(e) => {
                        self.0.abort(rel(path));
                        Err(e.into())
                    }
                }
            },
        )
    }

    fn abort(&mut self, part: FdPart, path: &Path) {
        drop(part);
        self.0.abort(rel(path));
    }
}

fn event(p: ImportProgress, index: u32, count: u32) -> ImportEvent {
    let name = |path: String| path.rsplit('/').next().unwrap_or_default().to_string();
    match p {
        ImportProgress::Started { path, size, .. } => ImportEvent::Started {
            index,
            count,
            name: name(path),
            size,
        },
        ImportProgress::Bytes { done, total, .. } => ImportEvent::Bytes { index, done, total },
        ImportProgress::Skipped { path, .. } => ImportEvent::Skipped {
            index,
            name: name(path),
        },
        ImportProgress::Finished { path, .. } => ImportEvent::Finished {
            index,
            name: path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            location: path.to_string_lossy().into_owned(),
        },
        ImportProgress::Failed { path, error, .. } => ImportEvent::Failed {
            index,
            name: name(path),
            reason: error,
        },
        ImportProgress::Cancelled { path, .. } => ImportEvent::Cancelled {
            index,
            name: name(path),
        },
    }
}

/// Import `handles` one file at a time, taking the session lock per file so
/// thumbnails and previews can interleave. `phone_sized`: JPEGs as the camera's
/// resized copies (Wi-Fi only).
pub(crate) async fn run(
    shared: &SharedSession,
    handles: Vec<u32>,
    by_date: bool,
    phone_sized: bool,
    sink: Arc<dyn ImportSinkFfi>,
    listener: Arc<dyn ImportListener>,
    cancel: &ImportCancel,
) -> Result<ImportSummary, CameraError> {
    let mut sink = FfiSink(sink, None, Arc::default());
    let started = Instant::now();
    let mut phone = PhoneTime::default();
    let mut summary = ImportSummary::default();
    // Where each file of this import goes: two files with one name (the camera's
    // numbering was reset) must not land on, or be skipped as, the same file.
    let mut used = std::collections::HashSet::new();
    let count = handles.len() as u32;
    for (index, handle) in (0u32..).zip(handles) {
        let mut guard = shared.lock().await;
        let s = guard.as_mut().ok_or_else(CameraError::closed)?;
        let entry = match s.object_info(handle).await {
            Ok(info) if info.is_folder() => continue,
            Ok(info) => fx_session::CameraEntry {
                handle,
                path: info.filename.clone(),
                info,
            },
            Err(e) if e.response_code().is_some() => {
                let name = format!("#{handle}");
                let reason = e.to_string();
                listener.on_event(ImportEvent::Failed {
                    index,
                    name: name.clone(),
                    reason: reason.clone(),
                });
                summary.failed.push(ImportFailure { name, reason });
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        let mut entry = entry;
        let mut n = 1;
        while !used.insert(relative_for(&entry, by_date)) {
            n += 1;
            entry.info.filename = numbered(&entry.path, n);
        }
        let info = photo_info(handle, &entry.info);
        tracing::debug!(name = %info.name, "importing");
        sink.1 = info.captured;
        *sink.2.lock().unwrap() = PhoneTime::default();
        let file_started = Instant::now();
        let report = import_into(
            s,
            std::slice::from_ref(&entry),
            &mut sink,
            by_date,
            phone_sized,
            Some(&cancel.flag),
            &mut |p| listener.on_event(event(p, index, count)),
        )
        .await;
        drop(guard);
        let spent = *sink.2.lock().unwrap();
        phone.check += spent.check;
        phone.begin += spent.begin;
        phone.write += spent.write;
        phone.finish += spent.finish;
        if report.bytes > 0 {
            let wall = file_started.elapsed();
            tracing::info!(
                "imported {}: {} in {} · {} (phone {}: check {}, create {}, write {}, finish {})",
                info.name,
                mb(report.bytes),
                secs(wall),
                rate(report.bytes, wall),
                secs(spent.total()),
                secs(spent.check),
                secs(spent.begin),
                secs(spent.write),
                secs(spent.finish),
            );
        }
        summary.copied += report.copied.len() as u32;
        summary.skipped += report.skipped as u32;
        summary.bytes += report.bytes;
        summary.locations.extend(
            report
                .copied
                .iter()
                .map(|p| p.to_string_lossy().into_owned()),
        );
        let lost_link = report
            .failed
            .iter()
            .any(|(_, m)| m.contains("disconnected") || m.contains("timed out"));
        summary.failed.extend(
            report
                .failed
                .into_iter()
                .map(|(path, reason)| ImportFailure { name: path, reason }),
        );
        if report.cancelled {
            summary.cancelled = true;
            break;
        }
        if lost_link {
            return Err(CameraError::Disconnected {
                reason: "Lost the connection to the camera during the import.".into(),
            });
        }
    }
    let wall = started.elapsed();
    tracing::info!(
        "import: {} files, {} in {} · {} (phone {}: check {}, create {}, write {}, finish {})",
        summary.copied,
        mb(summary.bytes),
        secs(wall),
        rate(summary.bytes, wall),
        secs(phone.total()),
        secs(phone.check),
        secs(phone.begin),
        secs(phone.write),
        secs(phone.finish),
    );
    Ok(summary)
}

fn mb(bytes: u64) -> String {
    format!("{:.2} MB", bytes as f64 / 1e6)
}

fn secs(d: Duration) -> String {
    format!("{:.2} s", d.as_secs_f64())
}

fn rate(bytes: u64, d: Duration) -> String {
    format!("{:.2} MB/s", bytes as f64 / 1e6 / d.as_secs_f64().max(1e-6))
}

/// `DSCF0001.JPG`, 2 → `DSCF0001-2.JPG`.
fn numbered(name: &str, n: u32) -> String {
    match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{stem}-{n}.{ext}"),
        _ => format!("{name}-{n}"),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::camera::open_simulated_camera;
    use std::{collections::HashMap, io::Read, os::fd::IntoRawFd, sync::Mutex};

    /// A MediaStore-like sink over real files: pending entries are files in a temp
    /// folder, handed over by fd, published by rename.
    pub(crate) struct FileStore {
        pub dir: PathBuf,
        pub published: Mutex<HashMap<String, u64>>,
        pub aborted: Mutex<Vec<String>>,
        /// The capture time each path was asked about with.
        pub captured: Mutex<HashMap<String, Option<String>>>,
        pub fail: Option<String>,
    }

    impl FileStore {
        pub fn new(name: &str) -> Arc<Self> {
            let dir =
                std::env::temp_dir().join(format!("fx-ffi-import-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Arc::new(Self {
                dir,
                published: Mutex::default(),
                aborted: Mutex::default(),
                captured: Mutex::default(),
                fail: None,
            })
        }
        pub fn pending(&self, rel: &str) -> PathBuf {
            self.dir.join(format!("{}.pending", rel.replace('/', "_")))
        }
    }

    impl ImportSinkFfi for FileStore {
        fn exists(
            &self,
            r: String,
            size: u64,
            exact: bool,
            at: Option<String>,
        ) -> Result<bool, PlatformError> {
            self.captured.lock().unwrap().insert(r.clone(), at);
            let published = self.published.lock().unwrap();
            Ok(published.get(&r).is_some_and(|&n| !exact || n == size))
        }
        fn begin(&self, r: String, _size: u64, at: Option<String>) -> Result<i32, PlatformError> {
            assert_eq!(self.captured.lock().unwrap().get(&r), Some(&at));
            if self.fail.as_deref() == Some(r.as_str()) {
                return Err(PlatformError::Failed {
                    reason: "storage full".into(),
                });
            }
            Ok(File::create(self.pending(&r)).unwrap().into_raw_fd())
        }
        fn commit(&self, r: String) -> Result<String, PlatformError> {
            let size = std::fs::metadata(self.pending(&r)).unwrap().len();
            self.published.lock().unwrap().insert(r.clone(), size);
            Ok(format!("content://media/{r}"))
        }
        fn abort(&self, r: String) {
            let _ = std::fs::remove_file(self.pending(&r));
            self.aborted.lock().unwrap().push(r);
        }
    }

    #[derive(Default)]
    pub(crate) struct Events(pub Mutex<Vec<ImportEvent>>);
    impl ImportListener for Events {
        fn on_event(&self, e: ImportEvent) {
            self.0.lock().unwrap().push(e);
        }
    }

    #[tokio::test]
    async fn imports_through_fds_then_skips_on_rerun() {
        let cam = open_simulated_camera(3).await.unwrap();
        let store = FileStore::new("ok");
        let events = Arc::new(Events::default());
        let r = cam
            .import(
                None,
                true,
                false,
                store.clone(),
                events.clone(),
                ImportCancel::new(),
            )
            .await
            .unwrap();
        assert_eq!((r.copied, r.skipped, r.failed.len()), (3, 0, 0));
        assert!(r.locations[0].starts_with("content://media/2026-"));
        let first = store
            .published
            .lock()
            .unwrap()
            .keys()
            .next()
            .cloned()
            .unwrap();
        let mut bytes = Vec::new();
        File::open(store.pending(&first))
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        assert_eq!(&bytes[..2], &[0xFF, 0xD8]);
        assert!(
            events
                .0
                .lock()
                .unwrap()
                .iter()
                .any(|e| matches!(e, ImportEvent::Finished { .. }))
        );

        let r = cam
            .import(
                None,
                true,
                false,
                store.clone(),
                events.clone(),
                ImportCancel::new(),
            )
            .await
            .unwrap();
        assert_eq!((r.copied, r.skipped), (0, 3));
        std::fs::remove_dir_all(&store.dir).unwrap();
    }

    #[tokio::test]
    async fn a_storage_error_fails_one_file_and_cancel_stops() {
        let cam = open_simulated_camera(3).await.unwrap();
        let name = cam.photo(2).await.unwrap().name;
        let mut s = FileStore::new("fail");
        Arc::get_mut(&mut s).unwrap().fail = Some(name.clone());
        let r = cam
            .import(
                None,
                false,
                false,
                s.clone(),
                Arc::new(Events::default()),
                ImportCancel::new(),
            )
            .await
            .unwrap();
        assert_eq!(r.copied, 2);
        assert_eq!(r.failed.len(), 1);
        assert!(r.failed[0].reason.contains("storage full"));

        let cancel = ImportCancel::new();
        cancel.cancel();
        let r = cam
            .import(
                None,
                false,
                false,
                FileStore::new("cancel"),
                Arc::new(Events::default()),
                cancel,
            )
            .await
            .unwrap();
        assert!(r.cancelled);
        assert_eq!(r.copied, 0);
        // The session is fine afterwards.
        assert!(cam.thumbnail(1).await.is_ok());
        std::fs::remove_dir_all(&s.dir).unwrap();
    }

    #[test]
    fn dropping_the_guard_cancels_unless_disarmed() {
        let c = ImportCancel::new();
        c.guard().disarm();
        assert!(!c.is_cancelled());
        drop(c.guard());
        assert!(c.is_cancelled());
    }

    /// A simulated gallery of `n` photos that runs into `fault`.
    async fn faulty(n: u32, fault: fx_transport::sim::SimFault) -> Arc<crate::Camera> {
        let mut sim = fx_transport::sim::SimCamera::wifi_gallery(n);
        sim.fault = Some(fault);
        crate::Camera::simulated_from(sim, &crate::ProgressSink::default())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn a_dropped_link_keeps_whole_files_and_reports_disconnected() {
        let cam = faulty(5, fx_transport::sim::SimFault::DisconnectOnChunk(3)).await;
        let store = FileStore::new("drop");
        let r = cam
            .import(
                None,
                false,
                false,
                store.clone(),
                Arc::new(Events::default()),
                ImportCancel::new(),
            )
            .await;
        assert!(matches!(r, Err(CameraError::Disconnected { .. })), "{r:?}");
        // The two finished files are published; the broken one is thrown away.
        assert_eq!(store.published.lock().unwrap().len(), 2);
        assert_eq!(store.aborted.lock().unwrap().len(), 1);
        // The camera stays usable as an object: further calls fail cleanly.
        assert!(matches!(
            cam.thumbnail(1).await,
            Err(CameraError::Disconnected { .. })
        ));
        cam.end_session().await;
        std::fs::remove_dir_all(&store.dir).unwrap();
    }

    #[tokio::test]
    async fn a_frozen_camera_ends_the_import_with_an_error() {
        let cam = faulty(4, fx_transport::sim::SimFault::StallOnChunk(2)).await;
        let store = FileStore::new("freeze");
        let r = tokio::time::timeout(
            std::time::Duration::from_secs(30),
            cam.import(
                None,
                false,
                false,
                store.clone(),
                Arc::new(Events::default()),
                ImportCancel::new(),
            ),
        )
        .await
        .expect("import must not hang on a frozen camera");
        assert!(r.is_err(), "{r:?}");
        assert_eq!(store.published.lock().unwrap().len(), 1);
        assert_eq!(store.aborted.lock().unwrap().len(), 1);
        std::fs::remove_dir_all(&store.dir).unwrap();
    }
}
