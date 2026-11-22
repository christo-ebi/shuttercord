//! Card import: copy camera files to `<YYYY-MM-DD>/<filename>` in an [`ImportSink`].
//!
//! Files already present with the same size are skipped, so re-running an import
//! only fetches what is new. A file only gets its final name once complete: the
//! filesystem sink ([`FsSink`]) writes `*.part` and renames it; Android's MediaStore
//! sink publishes a pending entry.
//! Files are read with GetPartialObject in [`CHUNK`] pieces so an import can be
//! cancelled between chunks without leaving the session mid-transaction.
//!
//! Over Wi-Fi a JPEG can instead be fetched as the camera's phone-sized copy
//! ([`PtpSession::fuji_download_resized`], about 2 MP) under its own name,
//! `DSCF0001_S.JPG` ([`phone_sized_name`]), so it never stands in for the original
//! or the other way round. Its size is only known once fetched, so the sink is asked
//! whether the name exists at any size; that is sound because a sink only ever
//! publishes complete files.

use std::{
    fs::{self, File},
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

use fx_proto::dataset::parse_ptp_datetime;
use fx_transport::PtpTransport;

use crate::{CameraEntry, PtpSession, SessionError};

/// GetPartialObject size. Each request costs ~100 ms on the camera; at 4 MiB the
/// Wi-Fi rate matches a whole-file GetObject.
pub const CHUNK: u32 = 4 << 20;

#[derive(Debug, Clone)]
pub struct ImportOptions {
    pub dest: PathBuf,
    /// Sort into per-day folders from the capture date.
    pub by_date: bool,
}

#[derive(Debug, Clone)]
pub enum ImportProgress {
    Started {
        index: usize,
        count: usize,
        path: String,
        size: u64,
    },
    Bytes {
        index: usize,
        done: u64,
        total: u64,
    },
    Skipped {
        index: usize,
        path: String,
    },
    Finished {
        index: usize,
        path: PathBuf,
    },
    Failed {
        index: usize,
        path: String,
        error: String,
    },
    /// Stopped on request before or while copying this file; its `.part` is removed.
    Cancelled {
        index: usize,
        path: String,
    },
}

#[derive(Debug, Default, Clone)]
pub struct ImportReport {
    pub copied: Vec<PathBuf>,
    pub skipped: usize,
    pub failed: Vec<(String, String)>,
    pub bytes: u64,
    pub cancelled: bool,
}

/// Where `entry` lands in a sink folder, kept on the filesystem: `opts.dest` joined
/// with [`relative_for`].
pub fn destination_for(entry: &CameraEntry, opts: &ImportOptions) -> PathBuf {
    opts.dest.join(relative_for(entry, opts.by_date))
}

/// `<YYYY-MM-DD>/<filename>` (or just the file name), with the camera's name made
/// safe: it can never climb out of the destination.
pub fn relative_for(entry: &CameraEntry, by_date: bool) -> PathBuf {
    let mut dir = PathBuf::new();
    if by_date {
        let day = parse_ptp_datetime(&entry.info.capture_date)
            .map(|(y, m, d, ..)| format!("{y:04}-{m:02}-{d:02}"))
            .unwrap_or_else(|| "undated".into());
        dir.push(day);
    }
    // Never trust a camera-supplied name as a path. Characters memory cards and
    // phone folders refuse become `_`.
    let name: String = entry
        .info
        .filename
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name = if name.is_empty() || name == "." || name == ".." {
        format!("object-{}", entry.handle)
    } else {
        shorten(&name, MAX_NAME_BYTES)
    };
    dir.join(name)
}

/// `2026-10-17/DSCF0001.JPG` → `2026-10-17/DSCF0001_S.JPG`: where a phone-sized
/// copy goes.
pub fn phone_sized_name(rel: &Path) -> PathBuf {
    let Some(name) = rel.file_name().map(|n| n.to_string_lossy().into_owned()) else {
        return rel.to_path_buf();
    };
    let name = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => format!("{stem}_S.{ext}"),
        _ => format!("{name}_S"),
    };
    rel.with_file_name(name)
}

/// Whether the camera can send a phone-sized copy of this file: JPEGs only.
pub fn is_jpeg(info: &fx_proto::dataset::ObjectInfo) -> bool {
    use fx_proto::codes::object_formats as fmt;
    let ext = info
        .filename
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_uppercase());
    matches!(info.object_format, fmt::EXIF_JPEG | fmt::JFIF)
        || matches!(ext.as_deref(), Some("JPG" | "JPEG"))
}

/// Longest file name written, in UTF-8 bytes: phones allow 255, and the folder
/// sink adds `.part` while a file is in flight.
pub const MAX_NAME_BYTES: usize = 200;

/// `name` cut to at most `max` bytes at a character boundary, keeping a short extension.
fn shorten(name: &str, max: usize) -> String {
    if name.len() <= max {
        return name.to_string();
    }
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e)
        .filter(|e| !e.is_empty() && e.len() <= 8)
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    let mut stem = String::new();
    for c in name[..name.len() - ext.len()].chars() {
        if stem.len() + c.len_utf8() + ext.len() > max {
            break;
        }
        stem.push(c);
    }
    stem + &ext
}

/// Where imported files go. Every method may block briefly (local storage).
pub trait ImportSink: Send {
    /// An open, not yet visible file.
    type Part: Write + Send;
    /// Whether `rel` is already there (then it is skipped): with `size` bytes, or
    /// at any size unless `exact_size` (a phone-sized copy, whose size is not known
    /// before it is fetched; `size` is then the original's).
    fn exists(&mut self, rel: &Path, size: u64, exact_size: bool) -> io::Result<bool>;
    /// Start writing `rel`, a copy of a camera file of `size` bytes (a phone-sized
    /// copy is smaller).
    fn begin(&mut self, rel: &Path, size: u64) -> io::Result<Self::Part>;
    /// Make a complete file visible under its final name. Returns where it is: a
    /// filesystem path, or on Android a `content://` URI.
    fn commit(&mut self, part: Self::Part, rel: &Path) -> io::Result<PathBuf>;
    /// Throw away an incomplete file. Best effort.
    fn abort(&mut self, part: Self::Part, rel: &Path);
}

/// Files under a folder: `<root>/<rel>.part`, fsync, then rename.
pub struct FsSink {
    pub root: PathBuf,
}

/// An open `.part` file of an [`FsSink`].
pub struct FsPart {
    out: BufWriter<File>,
    part: PathBuf,
}

impl Write for FsPart {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.out.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.out.flush()
    }
}

fn part_path(target: &Path) -> PathBuf {
    target.with_extension(format!(
        "{}.part",
        target.extension().and_then(|e| e.to_str()).unwrap_or("")
    ))
}

impl ImportSink for FsSink {
    type Part = FsPart;

    fn exists(&mut self, rel: &Path, size: u64, exact_size: bool) -> io::Result<bool> {
        Ok(fs::metadata(self.root.join(rel)).is_ok_and(|m| !exact_size || m.len() == size))
    }

    fn begin(&mut self, rel: &Path, _size: u64) -> io::Result<FsPart> {
        let target = self.root.join(rel);
        if let Some(dir) = target.parent() {
            fs::create_dir_all(dir)?;
        }
        let part = part_path(&target);
        let out = BufWriter::with_capacity(1 << 20, File::create(&part)?);
        Ok(FsPart { out, part })
    }

    fn commit(&mut self, part: FsPart, rel: &Path) -> io::Result<PathBuf> {
        let FsPart { out, part } = part;
        let result = (|| {
            out.into_inner().map_err(|e| e.into_error())?.sync_all()?;
            let target = self.root.join(rel);
            fs::rename(&part, &target)?;
            Ok(target)
        })();
        if result.is_err() {
            let _ = fs::remove_file(&part);
        }
        result
    }

    fn abort(&mut self, part: FsPart, _rel: &Path) {
        let FsPart { out, part } = part;
        drop(out);
        let _ = fs::remove_file(&part);
    }
}

/// Copy `entries` into `opts.dest` on the filesystem. Setting `cancel` stops after
/// the current chunk; the session stays usable.
pub async fn import<T: PtpTransport>(
    session: &mut PtpSession<T>,
    entries: &[CameraEntry],
    opts: &ImportOptions,
    cancel: Option<&AtomicBool>,
    progress: &mut (dyn FnMut(ImportProgress) + Send),
) -> ImportReport {
    let mut sink = FsSink {
        root: opts.dest.clone(),
    };
    import_into(
        session,
        entries,
        &mut sink,
        opts.by_date,
        false,
        cancel,
        progress,
    )
    .await
}

/// Copy `entries` into `sink`, by day if `by_date`. With `phone_sized` (Wi-Fi only:
/// the camera has no resized download over USB) JPEGs are fetched as the camera's
/// phone-sized copy, named by [`phone_sized_name`]; other files are always copied
/// whole. Setting `cancel` stops after the current chunk; the session stays usable.
pub async fn import_into<T: PtpTransport, S: ImportSink>(
    session: &mut PtpSession<T>,
    entries: &[CameraEntry],
    sink: &mut S,
    by_date: bool,
    phone_sized: bool,
    cancel: Option<&AtomicBool>,
    progress: &mut (dyn FnMut(ImportProgress) + Send),
) -> ImportReport {
    let mut report = ImportReport::default();
    let cancelled = || cancel.is_some_and(|c| c.load(Ordering::Relaxed));
    for (index, entry) in entries.iter().enumerate() {
        if cancelled() {
            report.cancelled = true;
            progress(ImportProgress::Cancelled {
                index,
                path: entry.path.clone(),
            });
            break;
        }
        let small = phone_sized && is_jpeg(&entry.info);
        let rel = relative_for(entry, by_date);
        let rel = if small { phone_sized_name(&rel) } else { rel };
        let size = entry.info.compressed_size as u64;
        if sink.exists(&rel, size, !small).unwrap_or(false) {
            report.skipped += 1;
            progress(ImportProgress::Skipped {
                index,
                path: entry.path.clone(),
            });
            continue;
        }
        progress(ImportProgress::Started {
            index,
            count: entries.len(),
            path: entry.path.clone(),
            size,
        });
        let fetched = if small {
            fetch_small(session, entry, sink, &rel, index, progress).await
        } else {
            fetch_one(session, entry, sink, &rel, index, cancel, progress).await
        };
        match fetched {
            Ok(None) => {
                report.cancelled = true;
                progress(ImportProgress::Cancelled {
                    index,
                    path: entry.path.clone(),
                });
                break;
            }
            Ok(Some((n, target))) => {
                report.bytes += n;
                report.copied.push(target.clone());
                progress(ImportProgress::Finished {
                    index,
                    path: target,
                });
            }
            Err(e) => {
                report.failed.push((entry.path.clone(), e.to_string()));
                progress(ImportProgress::Failed {
                    index,
                    path: entry.path.clone(),
                    error: e.to_string(),
                });
                if matches!(e, SessionError::Transport(_)) {
                    // The link is gone or out of sync; further files would fail the same way.
                    break;
                }
            }
        }
    }
    report
}

/// `Ok(None)` when cancelled; otherwise the byte count and where the file is.
async fn fetch_one<T: PtpTransport, S: ImportSink>(
    session: &mut PtpSession<T>,
    entry: &CameraEntry,
    sink: &mut S,
    rel: &Path,
    index: usize,
    cancel: Option<&AtomicBool>,
    progress: &mut (dyn FnMut(ImportProgress) + Send),
) -> Result<Option<(u64, PathBuf)>, SessionError> {
    let total = entry.info.compressed_size as u64;
    let mut out = sink.begin(rel, total)?;
    let mut write_err = None;
    let mut last_report = 0u64;
    let result = download_chunked(session, entry.handle, total, cancel, &mut |chunk, done| {
        if write_err.is_none()
            && let Err(e) = out.write_all(chunk)
        {
            write_err = Some(e);
        }
        if done - last_report >= 256 * 1024 || done == total {
            last_report = done;
            progress(ImportProgress::Bytes { index, done, total });
        }
    })
    .await;
    match (result, write_err) {
        (Ok(Some(n)), None) => match out.flush() {
            Ok(()) => Ok(Some((n, sink.commit(out, rel)?))),
            Err(e) => {
                sink.abort(out, rel);
                Err(e.into())
            }
        },
        (Ok(None), None) => {
            sink.abort(out, rel);
            Ok(None)
        }
        (Err(e), _) => {
            sink.abort(out, rel);
            Err(e)
        }
        (Ok(_), Some(e)) => {
            sink.abort(out, rel);
            Err(e.into())
        }
    }
}

/// A JPEG's phone-sized copy, fetched whole (about 0.5 MB, one transaction) and then
/// written to `sink`. A copy that arrived is kept even if cancelled meanwhile, as a
/// file whose last chunk arrived is.
async fn fetch_small<T: PtpTransport, S: ImportSink>(
    session: &mut PtpSession<T>,
    entry: &CameraEntry,
    sink: &mut S,
    rel: &Path,
    index: usize,
    progress: &mut (dyn FnMut(ImportProgress) + Send),
) -> Result<Option<(u64, PathBuf)>, SessionError> {
    let data = session.fuji_download_resized(entry.handle).await?;
    if data.is_empty() {
        return Err(SessionError::Protocol("camera sent an empty copy".into()));
    }
    let n = data.len() as u64;
    progress(ImportProgress::Bytes {
        index,
        done: n,
        total: n,
    });
    let mut out = sink.begin(rel, entry.info.compressed_size as u64)?;
    match out.write_all(&data).and_then(|()| out.flush()) {
        Ok(()) => Ok(Some((n, sink.commit(out, rel)?))),
        Err(e) => {
            sink.abort(out, rel);
            Err(e.into())
        }
    }
}

/// Read `size` bytes of an object with GetPartialObject in [`CHUNK`] pieces, passing
/// each piece and the running total to `sink`. `cancel` is checked before every
/// chunk; returns `Ok(None)` when it stopped early.
pub async fn download_chunked<T: PtpTransport>(
    session: &mut PtpSession<T>,
    handle: u32,
    size: u64,
    cancel: Option<&AtomicBool>,
    sink: &mut (dyn FnMut(&[u8], u64) + Send),
) -> Result<Option<u64>, SessionError> {
    let mut done = 0u64;
    while done < size {
        if cancel.is_some_and(|c| c.load(Ordering::Relaxed)) {
            return Ok(None);
        }
        let before = done;
        let max = (size - done).min(CHUNK as u64) as u32;
        session
            .download_partial(handle, done as u32, max, &mut |chunk, _| {
                done += chunk.len() as u64;
                sink(chunk, done);
            })
            .await?;
        if done == before {
            return Err(SessionError::Protocol(format!(
                "camera sent no data at offset {done} of {size}"
            )));
        }
    }
    Ok(Some(done))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fx_proto::policy::Policy;
    use fx_transport::sim::SimCamera;

    #[tokio::test]
    async fn import_then_reimport_skips() {
        let dir = std::env::temp_dir().join(format!("fx-import-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut s = PtpSession::new(SimCamera::new(3), Policy::default());
        s.open().await.unwrap();
        let files = s.list_files().await.unwrap();
        let opts = ImportOptions {
            dest: dir.clone(),
            by_date: true,
        };

        let mut events = Vec::new();
        let r = import(&mut s, &files, &opts, None, &mut |p| events.push(p)).await;
        assert_eq!(r.copied.len(), 5);
        assert!(r.failed.is_empty());
        let jpg = dir.join("2026-10-17/DSCF0001.JPG");
        assert_eq!(
            fs::read(&jpg).unwrap(),
            s.transport()
                .objects
                .iter()
                .find(|o| o.handle == 100)
                .unwrap()
                .data
        );
        assert!(
            events
                .iter()
                .any(|e| matches!(e, ImportProgress::Bytes { .. }))
        );

        let r = import(&mut s, &files, &opts, None, &mut |_| {}).await;
        assert_eq!((r.copied.len(), r.skipped), (0, 5));
        // The 3 MiB RAF needs one partial read; nothing used a whole-file GetObject.
        let log = &s.transport().log;
        assert!(!log.contains(&fx_proto::codes::operations::GET_OBJECT));
        fs::remove_dir_all(&dir).unwrap();
    }

    /// A sink that keeps files in memory and can be told to fail writes.
    #[derive(Default)]
    struct MemSink {
        files: std::collections::HashMap<PathBuf, Vec<u8>>,
        aborted: Vec<PathBuf>,
        fail_writes_to: Option<String>,
    }

    struct MemPart {
        data: Vec<u8>,
        fail: bool,
    }

    impl Write for MemPart {
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            if self.fail {
                return Err(io::Error::other("disk full"));
            }
            self.data.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl ImportSink for MemSink {
        type Part = MemPart;
        fn exists(&mut self, rel: &Path, size: u64, exact_size: bool) -> io::Result<bool> {
            Ok(self
                .files
                .get(rel)
                .is_some_and(|d| !exact_size || d.len() as u64 == size))
        }
        fn begin(&mut self, rel: &Path, _size: u64) -> io::Result<MemPart> {
            let fail = self
                .fail_writes_to
                .as_deref()
                .is_some_and(|n| rel.ends_with(n));
            Ok(MemPart {
                data: Vec::new(),
                fail,
            })
        }
        fn commit(&mut self, part: MemPart, rel: &Path) -> io::Result<PathBuf> {
            self.files.insert(rel.to_path_buf(), part.data);
            Ok(PathBuf::from("mem://").join(rel))
        }
        fn abort(&mut self, _part: MemPart, rel: &Path) {
            self.aborted.push(rel.to_path_buf());
        }
    }

    #[tokio::test]
    async fn custom_sink_commits_skips_and_aborts() {
        let mut s = PtpSession::new(SimCamera::new(3), Policy::default());
        s.open().await.unwrap();
        let files = s.list_files().await.unwrap();
        let mut sink = MemSink {
            fail_writes_to: Some("DSCF0002.JPG".into()),
            ..Default::default()
        };

        let r = import_into(&mut s, &files, &mut sink, false, false, None, &mut |_| {}).await;
        // A write error fails that file only; the camera link is fine, so the rest go on.
        assert_eq!(r.copied.len(), 4);
        assert_eq!(r.failed.len(), 1);
        assert!(r.failed[0].1.contains("disk full"));
        assert_eq!(sink.aborted, vec![PathBuf::from("DSCF0002.JPG")]);
        assert!(!sink.files.contains_key(Path::new("DSCF0002.JPG")));
        assert_eq!(
            sink.files[Path::new("DSCF0001.JPG")],
            s.transport()
                .objects
                .iter()
                .find(|o| o.handle == 100)
                .unwrap()
                .data
        );
        assert!(r.copied.contains(&PathBuf::from("mem://DSCF0001.JPG")));

        sink.fail_writes_to = None;
        let r = import_into(&mut s, &files, &mut sink, false, false, None, &mut |_| {}).await;
        assert_eq!((r.copied.len(), r.skipped), (1, 4));
    }

    #[tokio::test]
    async fn cancel_removes_part_and_keeps_session() {
        let dir = std::env::temp_dir().join(format!("fx-import-cancel-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut s = PtpSession::new(SimCamera::new(1), Policy::default());
        s.open().await.unwrap();
        let mut files = s.list_files().await.unwrap();
        // Make the RAF span several chunks.
        let raf = files.iter().position(|f| f.handle == 900).unwrap();
        let big = vec![7u8; CHUNK as usize * 2 + 5];
        let obj = s
            .transport_mut()
            .objects
            .iter_mut()
            .find(|o| o.handle == 900)
            .unwrap();
        obj.info.compressed_size = big.len() as u32;
        obj.data = big;
        files[raf].info.compressed_size = CHUNK * 2 + 5;
        files.swap(0, raf);
        let opts = ImportOptions {
            dest: dir.clone(),
            by_date: false,
        };

        let cancel = AtomicBool::new(false);
        let mut events = Vec::new();
        let r = import(&mut s, &files, &opts, Some(&cancel), &mut |p| {
            if let ImportProgress::Bytes { done, .. } = p
                && done >= CHUNK as u64
            {
                cancel.store(true, Ordering::Relaxed);
            }
            events.push(p);
        })
        .await;
        assert!(r.cancelled);
        assert!(r.copied.is_empty() && r.failed.is_empty());
        assert!(matches!(
            events.last(),
            Some(ImportProgress::Cancelled { index: 0, .. })
        ));
        assert_eq!(
            fs::read_dir(&dir).unwrap().count(),
            0,
            "no .part left behind"
        );

        // The session still works, and an un-cancelled import completes.
        let r = import(&mut s, &files, &opts, None, &mut |_| {}).await;
        assert_eq!(r.copied.len(), files.len());
        assert!(!r.cancelled);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn hostile_filenames_stay_inside_dest() {
        let entry = CameraEntry {
            handle: 7,
            path: "x".into(),
            info: fx_proto::dataset::ObjectInfo {
                filename: "../../etc/passwd".into(),
                ..Default::default()
            },
        };
        let p = destination_for(
            &entry,
            &ImportOptions {
                dest: "/tmp/d".into(),
                by_date: false,
            },
        );
        assert_eq!(p, PathBuf::from("/tmp/d/.._.._etc_passwd"));
        let entry = CameraEntry {
            info: fx_proto::dataset::ObjectInfo {
                filename: "..".into(),
                ..Default::default()
            },
            ..entry
        };
        assert_eq!(
            destination_for(
                &entry,
                &ImportOptions {
                    dest: "/tmp/d".into(),
                    by_date: false
                }
            ),
            PathBuf::from("/tmp/d/object-7")
        );
    }

    #[test]
    fn odd_names_are_made_safe_and_short() {
        let named = |n: &str| CameraEntry {
            handle: 9,
            path: n.into(),
            info: fx_proto::dataset::ObjectInfo {
                filename: n.into(),
                capture_date: "00000000T000000".into(),
                ..Default::default()
            },
        };
        let p = relative_for(&named("a:b*c?.JPG"), true);
        assert_eq!(p, PathBuf::from("undated/a_b_c_.JPG"));
        let long = format!("{}.JPG", "写".repeat(120));
        let p = relative_for(&named(&long), false);
        let n = p.to_str().unwrap();
        assert!(n.len() <= MAX_NAME_BYTES && n.ends_with("写.JPG"), "{n}");
        let p = relative_for(&named(&"x".repeat(400)), false);
        assert_eq!(p.to_str().unwrap().len(), MAX_NAME_BYTES);
    }

    #[test]
    fn phone_sized_copies_get_their_own_name() {
        let n = |p: &str| phone_sized_name(Path::new(p));
        assert_eq!(
            n("2026-10-17/DSCF0001.JPG"),
            PathBuf::from("2026-10-17/DSCF0001_S.JPG")
        );
        assert_eq!(n("DSCF0001-2.JPG"), PathBuf::from("DSCF0001-2_S.JPG"));
        assert_eq!(n("README"), PathBuf::from("README_S"));
    }
}
