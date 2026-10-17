//! Card import: copy camera files into `<dest>/<YYYY-MM-DD>/<filename>`.
//!
//! Files already present with the same size are skipped, so re-running an import
//! only fetches what is new. Each file is written to `*.part` and renamed when complete.

use std::{
    fs::{self, File},
    io::{BufWriter, Write},
    path::{Path, PathBuf},
};

use fx_proto::dataset::parse_ptp_datetime;
use fx_transport::PtpTransport;

use crate::{CameraEntry, PtpSession, SessionError};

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
}

#[derive(Debug, Default, Clone)]
pub struct ImportReport {
    pub copied: Vec<PathBuf>,
    pub skipped: usize,
    pub failed: Vec<(String, String)>,
    pub bytes: u64,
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

pub async fn import<T: PtpTransport>(
    session: &mut PtpSession<T>,
    entries: &[CameraEntry],
    opts: &ImportOptions,
    progress: &mut (dyn FnMut(ImportProgress) + Send),
) -> ImportReport {
    let mut report = ImportReport::default();
    for (index, entry) in entries.iter().enumerate() {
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
        match fetch_one(session, entry, &target, index, progress).await {
            Ok(n) => {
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

async fn fetch_one<T: PtpTransport>(
    session: &mut PtpSession<T>,
    entry: &CameraEntry,
    target: &Path,
    index: usize,
    progress: &mut (dyn FnMut(ImportProgress) + Send),
) -> Result<u64, SessionError> {
    if let Some(dir) = target.parent() {
        fs::create_dir_all(dir)?;
    }
    let part = target.with_extension(format!(
        "{}.part",
        target.extension().and_then(|e| e.to_str()).unwrap_or("")
    ));
    let mut out = BufWriter::with_capacity(1 << 20, File::create(&part)?);
    let mut done = 0u64;
    let mut write_err = None;
    let mut last_report = 0u64;
    let result = session
        .download(entry.handle, &mut |chunk, total| {
            if write_err.is_none()
                && let Err(e) = out.write_all(chunk)
            {
                write_err = Some(e);
            }
            done += chunk.len() as u64;
            if done - last_report >= 256 * 1024 || done == total {
                last_report = done;
                progress(ImportProgress::Bytes { index, done, total });
            }
        })
        .await;
    let finish = result.and_then(|()| match write_err {
        Some(e) => Err(e.into()),
        None => {
            out.flush()?;
            out.into_inner().map_err(|e| e.into_error())?.sync_all()?;
            Ok(())
        }
    });
    match finish {
        Ok(()) => {
            fs::rename(&part, target)?;
            Ok(done)
        }
        Err(e) => {
            let _ = fs::remove_file(&part);
            Err(e)
        }
    }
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
        let r = import(&mut s, &files, &opts, &mut |p| events.push(p)).await;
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

        let r = import(&mut s, &files, &opts, &mut |_| {}).await;
        assert_eq!((r.copied.len(), r.skipped), (0, 5));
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
