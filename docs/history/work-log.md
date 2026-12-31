# To do

> **Historical document, not kept up to date.** See [History](README.md) and the current
> [documentation](../README.md).

Features still missing compared with FUJIFILM Camera Remote (the official app
for the X-T200; XApp does not support it), plus our own plans. Checked against
the App Store listing and FUJIFILM's wireless guide on 2026-11-21.

**Needs a capture** means one Android HCI snoop log of the official app doing it
(Developer options → Bluetooth HCI snoop log, then a bug report), decoded into
`spec/ble.md` the same way as `cap-ble-20261017-*`.

## Official app features

- [ ] **Import images selected on camera.** You mark photos on the camera
  (IMAGE TRANSFER ORDER) and the phone receives them. It's probably another
  `FujiFunctionRequest` code next to `03` (import selected on app) and `04` (live
  view). *Needs a capture.*
- [ ] **Auto-Transfer.** The camera sends marked or new photos in the background.
  The switch was on in the 2026-10-17 screenshots. This could reuse the
  location-sharing Bluetooth link (`fx_flow::geotag`) and the import pipeline.
  *Needs a capture:* leave Auto-Transfer on and take a photo.
- [ ] **Bluetooth Remote Release.** Built (0.5.5, Home → Bluetooth shutter): `01 00` then
  `02 00`/`03 00`/`00 00`, matching furble. **Test on the camera.** Was: A shutter button over Bluetooth only, with no
  Wi-Fi or live view. The likely message is `FujiShutter_7fcf` `01 00` then
  `00 00`, but the button was greyed out when recorded. *Needs a capture* of
  one press. The safety policy must allow the write first.
- [x] **Phone-sized or original downloads** (0.5.5, Settings → Saving → Photo size). Was: The camera's own transfers are
  resized to 3 MP by default (RESIZE IMAGE FOR SMARTPHONE 3M), while ours copy
  originals. Add a choice: original, or phone-sized using the camera's preview
  JPEG.
- [ ] **Movie transfer.** Gallery and viewer done (0.5.5): the length on the
  thumbnail and in the details (read from the movie's QuickTime header with a few
  small reads), no zoom, and a saved movie plays in the viewer (Media3). Tested
  with the simulator's real 3 s movie over simulated USB (UI test
  `movieLengthSaveAndPlay`). **Test on the camera:** does its Wi-Fi gallery list
  movies at all, where is the header in its MOV files, and a real import. A copy
  saved by an earlier install of the app is invisible to it (Android) unless
  access to photos and videos is allowed (Settings → Saving).
- [ ] ~~Firmware update from the phone~~: **not planned**. A failed update can
  leave the camera unusable, the protocol isn't recorded, and the safety policy
  blocks writes that change the camera. Update from the SD card.

## Our own plans (docs/android-plan.md)

- [x] Viewer details card (EXIF from the preview, when the camera keeps it) (0.5.0).
  Film simulation (2026-12-14) from Fujifilm's maker notes (`0x1401`, `0x1003`; the
  X-T200's values as checked in spec/wifi.md). If the preview lacks the maker notes,
  the original's Exif segment is read (first 70 KB). **Check on the camera:** does
  its Wi-Fi resized copy keep the maker notes?
- [x] Gallery grouped by day, filters including "New" (0.5.x). Sticky day headers, video/RAF badges (0.5.5).
- [x] Settings screen: theme (System/Light/Dark/Black), colours, save location for
  photos and videos (Pictures, DCIM, or any folder), folder layout, clock, location,
  simulator, forget camera, licences (0.5.0).
- [x] Skip Android's Wi-Fi approval dialog on later connects
  (CompanionDeviceManager association + BSSID, 0.5.5). **Check on the phone.**
- [x] USB import (A7, 0.5.0): USB CARD READER over the cable, permission, unplug
  handling; tested with the simulator only. **Check on the real camera and phone.**
- [ ] USB webcam (A8): the test phone (Motorola edge 50 fusion) has USB host but
  no `android.hardware.camera.external`, so the camera can't become a webcam for
  other apps there. Possible instead: live view in this app over the cable (PTP,
  as FUJIFILM X Webcam does for the X-T200).
- [x] Baseline profile (`baselineprofile/`, regenerate with `./gradlew :app:generateReleaseBaselineProfile`).
- [ ] Macrobenchmark for start-up and gallery scrolling, measured on a real phone (the emulator renders in software).
- [x] Two photos with one name and size from different cards: the import history keys on capture time too (0.5.5).
- [x] Import history (0.5.x): "Import new" skips files imported before even if deleted
  on the phone; gallery "New" filter; "N new" on Home. It lives in the app's files,
  so a reinstall starts it empty.
- [x] Copies from before a reinstall (2026-12-14): Android hides them from a
  reinstalled app. Optional access to photos and videos (Settings → Saving, or the
  import result when an import ran into such copies) lets the app see them: "Import
  new" skips them without downloading, saved videos play, and the history is
  rebuilt from the X-T200 folders when access is granted. UI test
  `earlierCopiesAfterAReinstall`. **Before a Play Store release:** Google limits
  READ_MEDIA_IMAGES/VIDEO to apps whose core purpose needs them and asks for a
  declaration; drop these three permissions if it's refused (the app works without).
- [x] Zoom to full resolution in the viewer (0.5.5). **Check speed on the camera.**
- [x] Landscape and wide screens (0.5.5): the bar becomes a rail at the side; the
  viewer, Remote and Bluetooth shutter put their controls beside the picture;
  pairing and import use a short title bar; text and buttons stop at a readable
  width on tablets. UI test `landscape`. Checked on the emulator only.
- [x] Accessibility checks on every screen the UI tests reach; 48 dp touch targets.
- [x] Share and delete the phone's copy from the viewer (2026-12-14): once a file
  is saved, Share opens Android's share sheet and the bin deletes the phone's copy
  (Android asks first; a chosen folder gets our own question). The camera's file is
  never touched. Phone-sized copies (`_S`) count as saved. UI test `shareAndDeleteSavedCopy`.
- [x] Quick Settings shutter tile (2026-12-14): a tap takes one photo over
  Bluetooth without opening the app; the first tap connects (up to 20 s), then the
  link stays up 3 minutes ("Shutter ready" notification with Stop). Starting the
  foreground service from a tile tap is allowed by Android. UI test
  `quickSettingsShutter`. **Check on the camera.**
- [x] Self-timer and interval shooting (2026-12-23, 0.6.0): a Timer button on Remote
  and the Bluetooth shutter. Shots are due at fixed times from the start; one that
  can't be taken counts as missed and the next goes ahead. Over Bluetooth it holds
  the link and a wake lock and goes on in the background ("Stop timer" in the
  notification). Unit tests `ShotTimerTest`; UI tests `intervalOverBluetooth`,
  `timerOnRemote`. **Check on the camera:** that a 250 ms Bluetooth press takes one
  photo after focusing, how short an interval it keeps up with, and whether the
  link keeps it from powering off.
- [x] Release build (2026-12-13): the release key lives outside git in
  `~/.android/xt200-release.jks`, its passwords in
  `~/.android/xt200-release.properties` (or the file named by `XT200_SIGNING`);
  `./gradlew :app:assembleRelease` signs with it, and falls back to the debug key
  on machines without it. **Back both files up:** updates must be signed with
  this key. New launcher icon: a retro rangefinder drawn flat, with a themed
  (one-colour) version.

## Found testing on a real phone (2026-11-22)

- [ ] Wi-Fi imports run at ~2.2 MB/s on the phone (with a low-latency Wi-Fi lock;
  1.5 without) against 4.4 MB/s from a laptop. Find the per-file overhead.
  Done without the camera (2026-12-14): the core logs each file's time split
  between the camera and the phone ("imported DSCF0001.JPG: 7.05 MB in 1.62 s ·
  4.35 MB/s (phone 0.06 s: check, create, write, finish)") and a total for the
  import; share a diagnostics report after an import. On the emulator the phone's
  part is ~40 ms a file (finish ~25, create ~12, check ~5), a few percent of a
  7 MB photo, so the gap is more likely the phone's Wi-Fi. Reads now go straight
  into the session's buffer (no zeroed 256 KB buffer per read: ~20 % less CPU
  receiving on the emulator). Since 2026-12-23 each file is flushed and published
  while the next one downloads (one at a time), so "finish … alongside" no longer
  adds to the import unless "after waiting" shows the phone falling behind.
- [ ] Joining the camera's network takes Android 15–30 s (scanning).
- [ ] After a Wi-Fi session, or while its screen sleeps, the camera stops answering
  over Bluetooth until woken (half-press). Retries now wait for its advertisement
  (0.5.5) and reconnect at once. **Check on the camera.**
- [x] Remote: the ISO row's current value (12800) was off screen; rows now open on
  it. The shutter greys out until live (0.5.5).
- [ ] The phone caps apps at 120 Hz although the screen does 144 Hz; apps can't
  read the cap.

## Check on the real camera

- [x] Location sharing: new photos get EXIF GPS (latitude, longitude, altitude,
  time; checked 2026-11-22). Still open: is the unprompted send after 10 s needed,
  and the battery cost of the always-on link?
- [ ] Sync now after a Wi-Fi session: does the automatic retry fix the "fails
  once"? If not, capture the error text or logcat.
- [ ] Gallery connect while location sharing is on: is the 0.8 s Bluetooth
  hand-over enough?
