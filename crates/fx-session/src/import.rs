//! Card import: copy camera files into `<dest>/<YYYY-MM-DD>/<filename>`.
//!
//! Files already present with the same size are skipped, so re-running an import
//! only fetches what is new. Each file is written to `*.part` and renamed when complete.
//! Files are read with GetPartialObject in [`CHUNK`] pieces so an import can be
//! cancelled between chunks without leaving the session mid-transaction.

use std::{
    fs::{self, File},
    io::{BufWriter, Write},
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

pub fn destination_for(entry: &CameraEntry, opts: &ImportOptions) -> PathBuf {
    let mut dir = opts.dest.clone();
    if opts.by_date {
        let day = parse_ptp_datetime(&entry.info.capture_date)
            .map(|(y, m, d, ..)| format!("{y:04}-{m:02}-{d:02}"))
            .unwrap_or_else(|| "undated".into());
        dir.push(day);
    }
    // Never trust a camera-supplied name as a path.
    let name: String = entry
        .info
        .filename
        .chars()
        .map(|c| {
            if c == '/' || c == '\\' || c == '\0' {
                '_'
            } else {
                c
            }
        })
        .collect();
    let name = if name.is_empty() || name == "." || name == ".." {
        format!("object-{}", entry.handle)
    } else {
        name
    };
    dir.join(name)
}

/// Copy `entries`. Setting `cancel` stops after the current chunk; the session stays
/// usable.
pub async fn import<T: PtpTransport>(
    session: &mut PtpSession<T>,
    entries: &[CameraEntry],
    opts: &ImportOptions,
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
        let target = destination_for(entry, opts);
        let size = entry.info.compressed_size as u64;
        if fs::metadata(&target).is_ok_and(|m| m.len() == size) {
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
        match fetch_one(session, entry, &target, index, cancel, progress).await {
            Ok(None) => {
                report.cancelled = true;
                progress(ImportProgress::Cancelled {
                    index,
                    path: entry.path.clone(),
                });
                break;
            }
            Ok(Some(n)) => {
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

/// `Ok(None)` when cancelled.
async fn fetch_one<T: PtpTransport>(
    session: &mut PtpSession<T>,
    entry: &CameraEntry,
    target: &Path,
    index: usize,
    cancel: Option<&AtomicBool>,
    progress: &mut (dyn FnMut(ImportProgress) + Send),
) -> Result<Option<u64>, SessionError> {
    if let Some(dir) = target.parent() {
        fs::create_dir_all(dir)?;
    }
    let part = target.with_extension(format!(
        "{}.part",
        target.extension().and_then(|e| e.to_str()).unwrap_or("")
    ));
    let mut out = BufWriter::with_capacity(1 << 20, File::create(&part)?);
    let total = entry.info.compressed_size as u64;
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
    let finish = result.and_then(|done| match (done, write_err) {
        (_, Some(e)) => Err(e.into()),
        (None, None) => Ok(None),
        (Some(n), None) => {
            out.flush()?;
            out.into_inner().map_err(|e| e.into_error())?.sync_all()?;
            Ok(Some(n))
        }
    });
    match finish {
        Ok(Some(n)) => {
            fs::rename(&part, target)?;
            Ok(Some(n))
        }
        Ok(None) => {
            let _ = fs::remove_file(&part);
            Ok(None)
        }
        Err(e) => {
            let _ = fs::remove_file(&part);
            Err(e)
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
}
