//! Corner cases and load: odd cards, empty cards, many calls at once, many
//! connections in a row, failing storage. Everything runs on the simulator.

use std::{
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use fx_proto::policy::Policy;
use fx_session::PtpSession;
use fx_transport::{AnyTransport, sim::SimCamera};

use crate::{
    Camera, CameraError, PlatformError,
    camera::{open_simulated_camera, open_simulated_usb_camera},
    import::{
        ImportCancel, ImportEvent, ImportListener, ImportSinkFfi,
        tests::{Events, FileStore},
    },
};

async fn usb(sim: SimCamera) -> Arc<Camera> {
    Camera::open_listed(PtpSession::new(AnyTransport::Sim(sim), Policy::default()))
        .await
        .unwrap()
}

async fn import_all(cam: &Camera, by_date: bool, store: Arc<FileStore>) -> crate::ImportSummary {
    cam.import(
        None,
        by_date,
        false,
        store,
        Arc::new(Events::default()),
        ImportCancel::new(),
    )
    .await
    .unwrap()
}

fn published(store: &FileStore) -> Vec<String> {
    let mut v: Vec<String> = store.published.lock().unwrap().keys().cloned().collect();
    v.sort();
    v
}

#[tokio::test]
async fn a_messy_card_lists_imports_and_reimports() {
    let cam = usb(SimCamera::messy_card()).await;
    // Three JPEGs, a RAF and a MOV in 100_FUJI; eight odd files in 101_FUJI.
    let n = cam.photo_count();
    assert_eq!(n, 13);
    for h in 1..=n {
        let info = cam.photo(h).await.unwrap();
        assert_eq!(info.handle, h);
        // No thumbnail, an empty file, not a JPEG: an error at worst, never a panic.
        let _ = cam.thumbnail(h).await;
        let _ = cam.preview(h).await;
    }
    for bad in [0, n + 1, u32::MAX] {
        assert!(matches!(
            cam.photo(bad).await,
            Err(CameraError::Failed { .. })
        ));
        assert!(matches!(
            cam.thumbnail(bad).await,
            Err(CameraError::Failed { .. })
        ));
    }
    // A camera clock that was never set gives no date rather than year 0.
    let mut undated = 0;
    for h in 1..=n {
        if cam.photo(h).await.unwrap().captured.is_none() {
            undated += 1;
        }
    }
    assert_eq!(undated, 2);

    let store = FileStore::new("messy");
    let r = import_all(&cam, true, store.clone()).await;
    assert_eq!((r.copied, r.skipped, r.failed.len()), (13, 0, 0), "{r:?}");
    let names = published(&store);
    // Same name, same size, same day: both kept, the older under the camera's name.
    assert!(
        names.contains(&"2026-10-17/DSCF0001.JPG".to_string()),
        "{names:?}"
    );
    assert!(
        names.contains(&"2026-10-17/DSCF0001-2.JPG".to_string()),
        "{names:?}"
    );
    assert!(
        names.contains(&"undated/DSCF0003.JPG".to_string()),
        "{names:?}"
    );
    assert!(
        names.contains(&"undated/DSCF0004.JPG".to_string()),
        "{names:?}"
    );
    assert!(
        names
            .iter()
            .all(|n| n.rsplit('/').next().unwrap().len() <= 200),
        "{names:?}"
    );
    assert_eq!(
        store.published.lock().unwrap()["2026-10-18/DSCF0005.JPG"],
        0
    );
    // The sink hears each file's capture time, so the app's import history keeps
    // the two DSCF0002s (one name, two times) apart; undated files say so.
    let mut card = Vec::new();
    for h in 1..=n {
        card.push(cam.photo(h).await.unwrap().captured);
    }
    {
        let at = store.captured.lock().unwrap();
        let (one, two) = (
            &at["2026-10-17/DSCF0002.JPG"],
            &at["2026-10-17/DSCF0002-2.JPG"],
        );
        assert!(one.is_some() && two.is_some() && one != two, "{at:?}");
        assert_eq!(at["undated/DSCF0003.JPG"], None);
        let mut seen: Vec<_> = at.values().cloned().collect();
        seen.sort();
        card.sort();
        assert_eq!(seen, card);
    }

    // Again: nothing new, nothing copied twice.
    let r = import_all(&cam, true, store.clone()).await;
    assert_eq!((r.copied, r.skipped), (0, 13), "{r:?}");

    // Without date folders every name still lands once.
    let flat = FileStore::new("messy-flat");
    let r = import_all(&cam, false, flat.clone()).await;
    assert_eq!(r.copied, 13);
    assert_eq!(published(&flat).len(), 13);
    let r = import_all(&cam, false, flat.clone()).await;
    assert_eq!((r.copied, r.skipped), (0, 13));
    cam.end_session().await;
    for s in [store, flat] {
        std::fs::remove_dir_all(&s.dir).unwrap();
    }
}

#[tokio::test]
async fn an_empty_card_is_fine() {
    let mut sim = SimCamera::new(0);
    sim.objects.retain(|o| o.data.is_empty());
    let cam = usb(sim).await;
    assert_eq!(cam.photo_count(), 0);
    assert!(cam.photo(1).await.is_err());
    let store = FileStore::new("empty");
    let r = import_all(&cam, true, store.clone()).await;
    assert_eq!(
        (r.copied, r.skipped, r.failed.len(), r.cancelled),
        (0, 0, 0, false)
    );
    cam.end_session().await;

    let cam = open_simulated_camera(0).await.unwrap();
    assert_eq!(cam.photo_count(), 0);
    let r = import_all(&cam, true, store.clone()).await;
    assert_eq!(r.copied, 0);
    cam.end_session().await;
    std::fs::remove_dir_all(&store.dir).unwrap();
}

#[tokio::test]
async fn thumbnails_and_an_import_share_the_camera() {
    let cam = open_simulated_camera(24).await.unwrap();
    let store = FileStore::new("together");
    let importing = {
        let cam = cam.clone();
        let store = store.clone();
        tokio::spawn(async move { import_all(&cam, true, store).await })
    };
    // A gallery scrolling while the import runs: many requests at once.
    let mut tasks = Vec::new();
    for round in 0..4 {
        for h in 1..=24 {
            let cam = cam.clone();
            tasks.push(tokio::spawn(async move {
                if round % 2 == 0 {
                    cam.thumbnail(h).await.map(|_| ())
                } else {
                    cam.photo(h).await.map(|_| ())
                }
            }));
        }
    }
    let all = async {
        for t in tasks {
            t.await.unwrap().unwrap();
        }
        importing.await.unwrap()
    };
    let r = tokio::time::timeout(Duration::from_secs(60), all)
        .await
        .expect("no deadlock");
    assert_eq!(r.copied, 24);
    cam.end_session().await;
    std::fs::remove_dir_all(&store.dir).unwrap();
}

#[tokio::test]
async fn many_connections_in_a_row() {
    for i in 0..60 {
        let cam = open_simulated_camera(2).await.unwrap();
        assert!(cam.thumbnail(1).await.is_ok());
        if i % 3 == 0 {
            // Forgotten without ending: dropping must clean up on its own.
            drop(cam);
        } else {
            cam.end_session().await;
            // Ended: calls fail cleanly, and ending twice is harmless.
            assert!(matches!(
                cam.photo(1).await,
                Err(CameraError::Disconnected { .. })
            ));
            cam.end_session().await;
        }
    }
    let usb = open_simulated_usb_camera(2).await.unwrap();
    usb.end_session().await;
}

/// Cancels the import once `after` files have finished.
struct CancelAfter {
    after: usize,
    done: AtomicUsize,
    cancel: Arc<ImportCancel>,
}

impl ImportListener for CancelAfter {
    fn on_event(&self, e: ImportEvent) {
        if let ImportEvent::Finished { .. } = e
            && self.done.fetch_add(1, Ordering::Relaxed) + 1 == self.after
        {
            self.cancel.cancel();
        }
    }
}

#[tokio::test]
async fn cancelled_then_resumed_copies_each_file_once() {
    let cam = open_simulated_camera(10).await.unwrap();
    let store = FileStore::new("resume");
    let cancel = ImportCancel::new();
    let listener = Arc::new(CancelAfter {
        after: 4,
        done: AtomicUsize::new(0),
        cancel: cancel.clone(),
    });
    let r = cam
        .import(None, true, false, store.clone(), listener, cancel)
        .await
        .unwrap();
    assert!(r.cancelled);
    // The fifth may have been fetched while the fourth was published.
    let copied = r.copied;
    assert!((4..=5).contains(&copied), "{r:?}");
    let r = import_all(&cam, true, store.clone()).await;
    assert_eq!((r.copied, r.skipped), (10 - copied, copied));
    assert_eq!(published(&store).len(), 10);
    cam.end_session().await;
    std::fs::remove_dir_all(&store.dir).unwrap();
}

/// Storage that misbehaves: a bad descriptor, then a refused publish.
struct BadStore {
    inner: Arc<FileStore>,
    begins: AtomicUsize,
    commits: AtomicUsize,
}

impl ImportSinkFfi for BadStore {
    fn exists(
        &self,
        r: String,
        size: u64,
        exact: bool,
        at: Option<String>,
    ) -> Result<bool, PlatformError> {
        self.inner.exists(r, size, exact, at)
    }
    fn begin(&self, r: String, size: u64, at: Option<String>) -> Result<i32, PlatformError> {
        match self.begins.fetch_add(1, Ordering::Relaxed) {
            0 => Ok(-1),
            _ => self.inner.begin(r, size, at),
        }
    }
    fn commit(&self, r: String) -> Result<String, PlatformError> {
        if self.commits.fetch_add(1, Ordering::Relaxed) == 0 {
            return Err(PlatformError::Failed {
                reason: "the phone's storage did not keep it".into(),
            });
        }
        self.inner.commit(r)
    }
    fn abort(&self, r: String) {
        self.inner.abort(r)
    }
}

#[tokio::test]
async fn failing_storage_fails_single_files_only() {
    let cam = open_simulated_camera(4).await.unwrap();
    let inner = FileStore::new("bad");
    let store = Arc::new(BadStore {
        inner: inner.clone(),
        begins: AtomicUsize::new(0),
        commits: AtomicUsize::new(0),
    });
    let r = cam
        .import(
            None,
            true,
            false,
            store,
            Arc::new(Events::default()),
            ImportCancel::new(),
        )
        .await
        .unwrap();
    assert_eq!(r.copied, 2, "{r:?}");
    assert_eq!(r.failed.len(), 2, "{r:?}");
    assert!(
        r.failed
            .iter()
            .any(|f| f.reason.contains("file descriptor"))
    );
    assert!(r.failed.iter().any(|f| f.reason.contains("did not keep")));
    // The refused file's pending copy is gone.
    assert_eq!(inner.aborted.lock().unwrap().len(), 1);
    assert!(cam.thumbnail(1).await.is_ok());
    cam.end_session().await;
    std::fs::remove_dir_all(&inner.dir).unwrap();
}

/// Not a benchmark: catches listing or lookup that grows faster than the card.
#[tokio::test]
async fn a_full_card_lists_quickly() {
    let mut sim = SimCamera::new(0);
    sim.objects.retain(|o| o.data.is_empty());
    let template = SimCamera::new(1)
        .objects
        .into_iter()
        .find(|o| o.info.filename == "DSCF0001.JPG")
        .unwrap();
    for i in 0..3000u32 {
        let mut o = template.clone();
        o.handle = 10_000 + i;
        o.info.filename = format!("DSCF{:04}.JPG", i + 1);
        o.info.capture_date = format!("2026{:02}{:02}T120000", 1 + i / 280, 1 + i % 28);
        sim.objects.push(o);
    }
    let t = Instant::now();
    let cam = usb(sim).await;
    assert_eq!(cam.photo_count(), 3000);
    let listed = t.elapsed();
    let t = Instant::now();
    for h in (1..=3000).step_by(97) {
        cam.photo(h).await.unwrap();
    }
    let looked_up = t.elapsed();
    assert!(listed < Duration::from_secs(20), "listing took {listed:?}");
    assert!(
        looked_up < Duration::from_secs(5),
        "lookups took {looked_up:?}"
    );
    let newest = cam.photo(1).await.unwrap();
    assert!(newest.captured.unwrap().starts_with("2026-11"));
    cam.end_session().await;
}

#[tokio::test]
async fn portrait_photos_report_their_orientation() {
    for cam in [
        open_simulated_camera(8).await.unwrap(),
        open_simulated_usb_camera(8).await.unwrap(),
    ] {
        let mut turned = Vec::new();
        for h in 1..=cam.photo_count() {
            let info = cam.photo(h).await.unwrap();
            let o = cam.orientation(h).await.unwrap();
            assert!((1..=8).contains(&o));
            if o == 6 {
                turned.push(info.name);
            }
        }
        // DSCF0003 and DSCF0008 (every fifth from the third); the rest upright.
        turned.sort();
        assert_eq!(turned, ["DSCF0003.JPG", "DSCF0008.JPG"], "{turned:?}");
        assert!(cam.orientation(cam.photo_count() + 1).await.is_err());
        cam.end_session().await;
    }
}

#[tokio::test]
async fn phone_sized_copies_are_smaller_named_apart_and_skipped_on_rerun() {
    let cam = open_simulated_camera(6).await.unwrap();
    let store = FileStore::new("small");
    let import = |phone_sized: bool| {
        cam.import(
            None,
            false,
            phone_sized,
            store.clone(),
            Arc::new(Events::default()),
            ImportCancel::new(),
        )
    };
    let r = import(true).await.unwrap();
    assert_eq!((r.copied, r.skipped, r.failed.len()), (6, 0, 0), "{r:?}");
    for h in 1..=6 {
        let p = cam.photo(h).await.unwrap();
        let name = p.name.replace(".JPG", "_S.JPG");
        let size = store.published.lock().unwrap()[&name];
        assert!(size < p.size / 2, "{name}: {size} of {}", p.size);
        let bytes = std::fs::read(store.pending(&name)).unwrap();
        assert_eq!(&bytes[..2], &[0xFF, 0xD8]);
        // A portrait photo's copy keeps its Exif orientation.
        let turned = cam.orientation(h).await.unwrap();
        assert_eq!(
            fx_proto::exif::orientation_from_head(&bytes).unwrap_or(1),
            turned
        );
    }
    assert_eq!(
        r.bytes,
        store.published.lock().unwrap().values().sum::<u64>()
    );

    // Already there at whatever size: skipped.
    let r = import(true).await.unwrap();
    assert_eq!((r.copied, r.skipped), (0, 6));
    // Originals go under their own names, beside the copies.
    let r = import(false).await.unwrap();
    assert_eq!((r.copied, r.skipped), (6, 0));
    assert_eq!(published(&store).len(), 12);
    cam.end_session().await;
    std::fs::remove_dir_all(&store.dir).unwrap();
}

#[tokio::test]
async fn phone_sized_keeps_raw_video_and_usb_files_whole() {
    // Over Wi-Fi, a card with a RAF and a MOV beside the JPEGs.
    let sim = SimCamera::new(2);
    let originals: std::collections::HashMap<String, u64> = sim
        .objects
        .iter()
        .map(|o| (o.info.filename.clone(), o.data.len() as u64))
        .collect();
    let cam = Camera::simulated_from(sim, &crate::ProgressSink::default())
        .await
        .unwrap();
    let store = FileStore::new("small-mixed");
    let r = cam
        .import(
            Some(vec![100, 101, 900, 901]),
            false,
            true,
            store.clone(),
            Arc::new(Events::default()),
            ImportCancel::new(),
        )
        .await
        .unwrap();
    assert_eq!((r.copied, r.failed.len()), (4, 0), "{r:?}");
    assert_eq!(
        published(&store),
        [
            "DSCF0001_S.JPG",
            "DSCF0002_S.JPG",
            "DSCF0003.RAF",
            "DSCF0004.MOV"
        ]
    );
    let sizes = store.published.lock().unwrap().clone();
    assert_eq!(sizes["DSCF0003.RAF"], originals["DSCF0003.RAF"]);
    assert_eq!(sizes["DSCF0004.MOV"], originals["DSCF0004.MOV"]);
    cam.end_session().await;
    std::fs::remove_dir_all(&store.dir).unwrap();

    // Over USB the camera has no resized download: originals only.
    let cam = open_simulated_usb_camera(3).await.unwrap();
    let store = FileStore::new("small-usb");
    let r = cam
        .import(
            None,
            false,
            true,
            store.clone(),
            Arc::new(Events::default()),
            ImportCancel::new(),
        )
        .await
        .unwrap();
    assert_eq!((r.copied, r.failed.len()), (5, 0), "{r:?}");
    assert!(published(&store).iter().all(|n| !n.contains("_S.")));
    cam.end_session().await;
    std::fs::remove_dir_all(&store.dir).unwrap();
}

#[tokio::test]
async fn a_phone_sized_import_stops_when_cancelled() {
    let cam = open_simulated_camera(8).await.unwrap();
    let store = FileStore::new("small-cancel");
    let cancel = ImportCancel::new();
    let listener = Arc::new(CancelAfter {
        after: 3,
        done: AtomicUsize::new(0),
        cancel: cancel.clone(),
    });
    let r = cam
        .import(None, false, true, store.clone(), listener, cancel)
        .await
        .unwrap();
    assert!(r.cancelled);
    // The fourth may have been fetched while the third was published.
    let copied = r.copied;
    assert!((3..=4).contains(&copied), "{r:?}");
    assert!(store.aborted.lock().unwrap().is_empty());
    // The session is fine afterwards, and the rest follow.
    let r = cam
        .import(
            None,
            false,
            true,
            store.clone(),
            Arc::new(Events::default()),
            ImportCancel::new(),
        )
        .await
        .unwrap();
    assert_eq!((r.copied, r.skipped), (8 - copied, copied));
    cam.end_session().await;
    std::fs::remove_dir_all(&store.dir).unwrap();
}
