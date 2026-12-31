# Android app plan

> **Historical document, not kept up to date.** See [History](README.md) and the current
> [documentation](../README.md).

Status (2026-11-21): A0–A5 done in code; untested on real hardware. The app
pairs, syncs the clock, connects over Wi-Fi to the gallery or remote, imports
into MediaStore, and keeps the link alive with a foreground service. It runs on
the phone's Bluetooth (`AndroidBle.kt`, a one-at-a-time GATT queue) and Wi-Fi
(`AndroidWifi.kt`, `WifiNetworkSpecifier` + `Network.bindSocket`), or on the
simulated camera. Instrumented UI tests cover pair → gallery → viewer, pair →
remote → back to the gallery, and import twice (the second skips everything).
Next: the first session on the real X-T200 and phone (A6), then hardening.

The goal is a **rock-solid, stable Android app that replaces FUJIFILM Camera
Remote** for the X-T200, with a UI that is fluid, smooth, clean, organised and
modern. This page turns plan §8 and phase 4b of
[research-plan.md](research-plan.md) into concrete steps.

## Decisions

| Topic | Decision |
| --- | --- |
| Platform | **Android 16 (API 36) and later** only. `minSdk = 36`, `targetSdk`/`compileSdk` = latest stable |
| UI | Kotlin, Jetpack Compose, **Material 3 Expressive** (`MaterialExpressiveTheme`, expressive motion scheme, dynamic colour) |
| Transport order | **Wi-Fi first** (pairing, clock/location sync, gallery, import, remote and live view). USB card reader later; USB webcam last and optional |
| Location | `android/` at the repo root, one Gradle build |
| App ID | `dev.chris.xt200companion` (confirmed); no Fujifilm trademark (plan §11). The UI names the camera by model only, e.g. "X-T200" |
| Core | Every byte on the wire stays in the shared Rust core; Kotlin only opens handles and draws |

Because the floor is Android 16 we can rely on: edge-to-edge and predictive back
(both enforced), the `BLUETOOTH_SCAN`/`BLUETOOTH_CONNECT` permissions with
`neverForLocation`, `WifiNetworkSpecifier`, CompanionDeviceManager presence
observation, user-initiated data transfer jobs, and per-app photo picker /
MediaStore without storage permissions. No compatibility code for older versions.

## Architecture

```
┌──────────────────────────── android/ ────────────────────────────┐
│ :app   Compose UI (M3 Expressive), navigation, view models       │
│ :core  CameraRepository · BleLink (BluetoothGatt) · NetBinder    │
│        (Network.bindSocket) · WifiJoiner (WifiNetworkSpecifier)  │
│        · camera service · MediaStore sink · generated bindings   │
└──────────────────────────────┬───────────────────────────────────┘
                     UniFFI (async, foreign traits)
┌──────────────────────────────┴───────────────────────────────────┐
│ fx-ffi   facade: Companion, Camera, Gallery, Remote, LiveView    │
│ fx-flow  pair · sync · wake Wi-Fi · connect (portable sequences) │
│ fx-session · fx-transport (PTP/IP, NetRoute) · fx-proto · fx-model│
└──────────────────────────────────────────────────────────────────┘
```

Seams Kotlin implements, each handed to Rust as a UniFFI foreign trait:

| Seam | Rust trait | Kotlin implementation |
| --- | --- | --- |
| BLE scan + connect | `fx_transport::ble::BleCentral` | `BluetoothLeScanner` (or CDM association), `connectGatt` |
| BLE GATT | `fx_transport::ble::BleLink` | `BluetoothGatt` read / write / notify, one op at a time (Android's GATT queue) |
| Join the camera's AP | `fx_flow::WifiJoiner` | `WifiNetworkSpecifier` + `ConnectivityManager.requestNetwork`; releasing the request is the "restore" |
| Socket routing | `fx_transport::tcp::NetBinder` | `Network.bindSocket(fd)`, so mobile data keeps working while on the camera's AP |
| Saving files | import sink (A4) | App storage, then publish to MediaStore (`Pictures/X-T200`) |

Live view: Rust hands over each JPEG frame as bytes; Kotlin decodes with
`ImageDecoder`/`BitmapFactory` into a reused bitmap. 640×480 at ~30 fps is
~1–1.5 MB/s across FFI, which is fine.

## Toolchain (A0)

| Piece | Version | Where |
| --- | --- | --- |
| Android SDK command-line tools | 23.0 | `~/Android/Sdk/cmdline-tools/latest` |
| Platform (compileSdk) | android-37.0 | `~/Android/Sdk/platforms` |
| Build tools | 37.0.0 | |
| NDK | r30 (30.0.16248370) | `~/Android/Sdk/ndk/30.0.16248370` |
| Emulator + image | 37.3.10, Android 16 (API 36) Play x86_64 | AVD `xt200-api36` (Pixel 9a) |
| Gradle (bootstrap only; the project uses its wrapper) | 9.9.2 | `~/.local/share/gradle/gradle-9.9.2` |
| Rust targets | `aarch64-linux-android`, `x86_64-linux-android` | rustup |
| cargo-ndk | 4.1.2 | `~/.cargo/bin` |
| JDK | 25 | system |

Environment used by the build:

```bash
export ANDROID_HOME=$HOME/Android/Sdk
export ANDROID_NDK_HOME=$ANDROID_HOME/ndk/30.0.16248370
export PATH=$PATH:$ANDROID_HOME/platform-tools:$ANDROID_HOME/emulator
```

Build the core for Android and generate the Kotlin bindings:

```bash
cargo ndk -t arm64-v8a -t x86_64 -P 36 build -p fx-ffi --release
cargo run -p fx-ffi --features bindgen --bin uniffi-bindgen -- \
  generate --library target/debug/libfx_ffi.so --language kotlin --out-dir <dir>
```

## Core refactor needed first (A1)

| Problem | Fix |
| --- | --- |
| Pair / sync / wake / connect sequences are written against BlueZ and NetworkManager in `fx-linux/src/camera.rs` | New crate **`fx-flow`** holding them, generic over `BleCentral` + `WifiJoiner`; `fx-linux` provides the BlueZ and NetworkManager implementations |
| Sockets are pinned with `SO_BINDTODEVICE`, which needs root on Android | **`NetRoute`** in `fx-transport::tcp`: system default, a Linux interface, or a `NetBinder` callback |
| The remote-mode loop (property polling, events, command queue) lives in `fx-desktop/src/remote.rs` | Move the UI-free part into `fx-session` as a `RemoteDriver` |
| `fx-store` picks its own path | Callers pass the path (Android: `filesDir`) |
| Import writes straight to a folder | Sink abstraction so Android can publish to MediaStore |

Each step leaves `fxctl` and the desktop app working exactly as before.

## Phases

| Phase | Work | Done when |
| --- | --- | --- |
| **A0 · Toolchain** | Android SDK + NDK, `cargo-ndk`, Rust targets `aarch64-linux-android` and `x86_64-linux-android` (emulator), Gradle | Shared crates build for `arm64-v8a` |
| **A1 · Core refactor** | `NetRoute`, `fx-flow`, store path, `RemoteDriver`, import sink | Linux apps unchanged; `cargo check --target aarch64-linux-android -p fx-flow` passes |
| **A2 · Skeleton on the simulator** | `fx-ffi` (UniFFI); `android/` project; theme, navigation, gallery against the simulated camera | The app browses the simulated card with thumbnails, smoothly |
| **A3 · Bluetooth** | Kotlin `BleCentral`/`BleLink`, pairing flow, clock + location sync, CDM association and presence | Pair the X-T200 from the phone; the clock syncs |
| **A4 · Wi-Fi gallery and import** | `WifiJoiner`, `NetBinder`, gallery, viewer, import to MediaStore as a user-initiated transfer, resume | Import new photos over Wi-Fi; mobile data keeps working |
| **A5 · Remote and live view** | Live view, tap to focus, shutter, ISO / WB / film simulation, show the new shot | Parity with the desktop Live view tab |
| **A6 · Hardening** | Reconnects, OK-prompt timeouts, cancel everywhere, soak tests, two phone brands, baseline profiles | Hours of use without a crash or a stuck state |
| **A7 · USB card reader** | USB permission, fd → `nusb` | Import a full card over USB-C |
| **A8 · USB webcam (optional)** | Camera2 external camera first; `fx-uvc` only if needed | Webcam preview |

## Stability rules

- **One state machine, in Rust.** Connection state (`Idle → Waking → Joining →
  AwaitingOk → Connected → Lost`) is owned by the core and pushed to Kotlin as a
  flow. The UI never guesses.
- **Everything cancellable, everything times out.** Each FFI call maps to a
  coroutine; cancelling it drops the Rust future. Cleanup (closing the session,
  releasing the network) never depends on the UI staying alive.
- **No panics across FFI.** Errors are typed (`CameraError`) with a user-facing
  message and a recovery hint ("Press BACK on the camera…").
- **The camera allows one client.** Detect "connection denied" and say which app
  to close.
- **The camera service owns the link**, not a screen. Rotation, backgrounding or
  navigation never drop a transfer.
- **Simulator in debug builds** for UI work and automated UI tests.
- **Safety policy unchanged**: card-changing operations stay blocked unless
  explicitly enabled (`fx_proto::policy`).

## UI direction (Material 3 Expressive)

Fluid, clean and organised: few screens, each with one job, and motion that
explains what's happening.

| Screen | Content |
| --- | --- |
| **Home** | One camera card: name, battery/connection state, last sync. Big expressive actions: *Remote*, *Gallery*, *Import new*. Pairing onboarding when no camera is saved |
| **Pairing** | Step-by-step guide with camera illustrations ("Open PAIRING REGISTRATION"), live progress with `LoadingIndicator`, clear failure recovery |
| **Gallery** | Edge-to-edge grid grouped by day, sticky headers, placeholders that fill in, multi-select, "new since last import" filter; shared-element transition into the viewer |
| **Viewer** | Pager with zoom, EXIF sheet, download original / resized |
| **Remote** | Full-bleed live view, tap to focus with a morphing focus box, floating toolbar with a large shutter button, settings in a sheet with button groups; shot preview slides in |
| **Settings** | Auto time sync, auto geotag, import folder and naming, forget camera, about / licences |

Polish targets: 120 Hz scrolling with no jank (baseline profiles, Macrobenchmark),
haptics on shutter and focus lock, dynamic colour with a tuned fallback palette,
dark theme, large-screen / foldable layouts.

## Notes for the app

- The simulated companion's pairing token is `5A172000`.
- Exposure compensation is read-only in the safety policy, so `RemoteState.controls`
  holds three controls (ISO, white balance, film simulation).
- The 640×480 live view frame letterboxes the 3:2 picture; `focusAt` and
  `FocusBox` use fractions of the picture, not the frame.
- UniFFI naming: no field called `message` (clashes with `Throwable.message`), no
  exported method called `close` or `destroy` (UniFFI objects are `AutoCloseable`).
- Camera transactions are shielded from coroutine cancellation in `fx-ffi`: a
  cancelled call abandons its result, but the transaction always completes.
- Each simulated connect starts a fresh card; shots taken in the simulated remote
  only carry over through `LiveRemote.openGallery()`.
- Leaving Remote switches the same connection to the gallery
  (`LiveRemote.openGallery()`) rather than closing it, to spare a second OK on
  the camera.
- Imports are deduplicated by asking MediaStore for the same folder, name and
  size. MediaStore only shows an app its own files (without `READ_MEDIA_*`), and
  uninstalling orphans them, so after a reinstall the first import copies
  everything again (as `DSCF0001 (1).JPG`). Fine for now; a fix would be an
  explicit "already imported" index, or the media read permission.
- `CameraLinkService` (foreground, `connectedDevice`) only mirrors the
  repository's `link` flow; all state lives in `CameraRepository`.
- Simulated and real pairings live in separate stores (`files/simulator`,
  `files/phone`).
- Location sharing (`fx_flow::geotag`, `CompanionCore.shareLocation`, a
  `LocationFeed` that Kotlin fills from `LocationManager`): a long-lived BLE link
  that answers `FujiGeotagRequest`/`FujiTimeRequest`, keeps alive every 5 s, sends
  newer fixes (≥ 10 s apart) and refreshes every 60 s once the camera has asked,
  and sends one fix unprompted after 10 s. The unprompted send and the resends go
  beyond the captures: verify on the camera (EXIF GPS of a new photo). The
  repository pauses the link for Wi-Fi connects, clock syncs and pairing (the
  camera takes one Bluetooth client) and reconnects with a 5–60 s backoff. While
  on, the service adds the `location` type, which only works if sharing was
  started while the app was visible. Altitude is above sea level
  (`AltitudeConverter` when the fix has only the GPS height).

## Running it from the command line

```bash
emulator -avd xt200-api36 -no-window -no-audio -no-boot-anim &   # headless Android 16
cd android
./gradlew assembleDebug                  # Rust core + bindings + app
./gradlew connectedDebugAndroidTest      # UI tests on the emulator
adb install -r app/build/outputs/apk/debug/app-debug.apk
adb exec-out screencap -p > shot.png
```

## Open questions

To check in the first session with the real camera:

- GATT on the phone: MTU 185, notification order, and whether the camera
  needs Write Requests or Write Commands where `fx-flow` chooses.
- Whether the camera's access point is open, as `AndroidWifi.kt` assumes
  (`WifiNetworkSpecifier` with no passphrase).
- How long the system Wi-Fi approval dialog and the camera's OK prompt take,
  against the 60 s join timeout.

- Does a CompanionDeviceManager association, or an earlier approval, skip the
  system Wi-Fi approval dialog on later connects? Verify on the phone.
- Does the BLE Wi-Fi handover avoid the camera's OK prompt? (plan §11)
- Location sharing: does the X-T200 accept the geotag (EXIF GPS on new photos), is
  the unprompted send needed or harmful, and what does the link cost in battery?
  CDM presence could start sharing when the camera is near instead of holding a
  link while it is off.
