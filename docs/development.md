# Development

Day-to-day work on ShutterCord. Set up your tools with the [build guide](build.md) first, and see
[CONTRIBUTING.md](../CONTRIBUTING.md) for the ground rules.

- [Work without a camera](#work-without-a-camera)
- [Work with a real camera](#work-with-a-real-camera)
- [Testing](#testing)
- [Common changes](#common-changes)
- [Conventions](#conventions)

## Work without a camera

Most work doesn't need an X-T200:

| To work on | Run |
| --- | --- |
| The command line | `cargo run -p fxctl -- --sim ls -l` |
| The Linux app | `cargo run -p fx-desktop -- --sim` |
| The Android app | Install it on an emulator, then tap **Explore with a simulated camera** |
| Webcam code | `cargo run -p fxctl -- webcam snap -v /dev/video0`, with any webcam |

### Make the simulated camera behave like Wi-Fi

These work with the Linux app and `--sim`:

| Variable | Effect |
| --- | --- |
| `XT200_SIM_LATENCY_MS=100` | Delays every request; about 100 ms is typical over Wi-Fi |
| `XT200_SIM_WIFI=24` | Shows the card as the Wi-Fi gallery does, with 24 photos. Change the number between runs to simulate new or deleted photos |

```bash
XT200_SIM_WIFI=24 XT200_SIM_LATENCY_MS=100 cargo run -p fx-desktop -- --sim
```

Set `XDG_CACHE_HOME` to an empty folder to start without saved thumbnails.

### Change the simulated camera's pictures

The photos, the live view and the video's frames are drawn by a small program, so the
project contains no real photographs. To change a scene, edit
`crates/fx-transport/examples/sim_photos.rs` and run it again (about a minute):

```bash
cargo run --release -p fx-transport --example sim_photos
```

Give it a folder to get the video's frames too; it then prints the `ffmpeg` command that
turns them into `sim_movie.mov`.

### Check a layout quickly

The Linux app can take a screenshot of itself and exit:

```bash
XT200_SCREENSHOT=/tmp/shot.png XT200_SCREENSHOT_DELAY=4 cargo run -p fx-desktop -- --sim
```

Use `--bluetooth` or `--live` to open another tab. `XT200_REMOTE_DEMO=1` shows the remote
controls with sample values, without a camera.

## Work with a real camera

1. [Set up USB access](install.md#allow-access-to-the-camera-over-usb), then run
   `fxctl devices` to check that the camera is found.
2. **Use an SD card you can afford to lose** for anything beyond reading.
3. To log every command, set `RUST_LOG`:

   ```bash
   RUST_LOG=fx_session=trace cargo run -p fxctl -- info
   ```

If a transfer is interrupted, disconnect and reconnect. The link may be out of sync.

**Check remote shooting:** `fxctl wifi remote-test` changes one setting at a time, takes a
photo, and compares its metadata with what was asked for. Without `--yes` it only prints the
plan, because each step adds a photo to the card.

## Testing

### Run before every change

From the repository root:

```bash
cargo fmt --all --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
```

In `android/`:

```bash
./gradlew :app:testDebugUnitTest :app:lintDebug
```

CI runs both on every push and pull request, and builds a debug APK. See
[`ci.yml`](../.github/workflows/ci.yml).

### Android UI tests

> ⚠️ **Only run these on an emulator, never on your own phone.** They delete the `X-T200`
> folders in Pictures, DCIM and Movies, along with the photos in them, and forget the paired
> camera.

With an emulator running Android 16 or newer, in `android/`:

```bash
ANDROID_SERIAL=emulator-5554 ./gradlew :app:connectedDebugAndroidTest
```

They take about eight minutes. Close other heavy programs first: a slow emulator can make
them fail.

### What covers what

| Layer | Tested by |
| --- | --- |
| Encoding and decoding, safety policy | Unit tests in `fx-proto` |
| Sessions, imports and remote control | `fx-session`, against the simulated camera |
| Pairing and connecting | `fx-flow`, against a simulated Bluetooth camera |
| Android bindings, cancelling and lost links | `fx-ffi`, including stress tests |
| Import history and timer logic | Android unit tests |
| Whole features on screen | `SimulatedCameraTest`, on an emulator |
| Real hardware | By hand. See [what needs checking](roadmap.md#needs-checking-on-a-real-camera) |

### Baseline profile

The release app includes a profile that makes it start and scroll faster. After large
interface changes, regenerate it in `android/`, with an emulator running:

```bash
./gradlew :app:generateReleaseBaselineProfile
```

## Common changes

### Add a protocol fact

No protocol fact goes into the code without a line in the spec saying where it came from.

1. Add one line to `spec/ptp.yaml`, or `spec/gatt.yaml` for Bluetooth:

   ```yaml
   - { code: 0xD212, name: FujiEventsList, source: cap-wifi-20261017-init, note: "matches libfuji" }
   ```

   The `source` is a capture or a public standard. Other projects go in `note`, as hints.
   Keep each entry on a single line; the build script needs that.
2. Build. The constant is now available, for example
   `fx_proto::codes::properties::FUJI_EVENTS_LIST`.
3. If you decoded a new format, add a test with example bytes, and describe it in `spec/`.

### Add a camera command

1. Add its code to `spec/ptp.yaml`.
2. If it changes anything on the camera, decide its rule in `fx_proto::policy` **first**, and
   test that rule.
3. Add a method to `PtpSession`.
4. Teach the simulated camera (`fx-transport/src/sim.rs`) to answer it, and test it in
   `fx-session`.
5. Use it from `fxctl`, the Linux app or `fx-ffi`.

### Add something to the Android app

1. If it needs new camera behaviour, add that to the core and expose it in `fx-ffi`. The
   Kotlin bindings are regenerated by the next Gradle build.
2. Put state and logic in `CameraRepository` or a class next to it, and keep screens free of
   connection logic.
3. Add a UI test to `SimulatedCameraTest`.

### Add a new kind of connection

Implement `PtpTransport` for it. `recv` can return any number of bytes. If the link wraps
messages in its own format, unwrap them there, so the session only sees PTP messages.

## Conventions

- **Error messages say what to do**, not just what failed: "Set USB MODE → USB CARD READER".
- **Libraries** use typed errors (`thiserror`); programs use `anyhow`.
- **Nothing from the camera is trusted.** Check sizes before allocating, and clean up file
  names.
- **Blocking calls** in async code go through `spawn_blocking`.
- **No panics across the Android boundary.** Return a `CameraError`.
- **Format** with `cargo fmt`, and keep Clippy and Android lint free of new warnings.
- **Write plainly** in code comments, messages and docs.
