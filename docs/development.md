# Development guide

How to build, run, test and extend the project day to day.

---

## Setup

- **Rust 1.88+** (edition 2024). No system `-dev` packages are needed: USB uses
  usbfs through `nusb`, and Bluetooth uses D-Bus through `zbus`. Both are pure Rust.
- For Bluetooth: `bluetoothd` running and the adapter powered (`bluetoothctl show`).
- Debug builds compile dependencies at `opt-level = 2` (see the root `Cargo.toml`).
  Without that, JPEG decoding drops the webcam preview to about 3 fps. Our own crates
  stay unoptimised for debugging.

```bash
cargo build
```

```bash
cargo test --workspace
```

```bash
cargo clippy --workspace --all-targets
```

---

## Working without a camera

Most work never needs the X-T200:

| What | How |
| --- | --- |
| CLI against the simulator | `cargo run -p fxctl -- --sim ls -l` |
| GUI against the simulator | `cargo run -p fx-desktop -- --sim` |
| Webcam code | Any UVC webcam works: `cargo run -p fxctl -- webcam snap -v /dev/video0` |
| Session logic | Unit tests in `fx-session` use `SimCamera` |
| Another PTP device | `fxctl --any-vendor info` (many phones and other cameras speak PTP) |

### Checking the GUI headlessly

The app can screenshot itself and exit, which is useful for checking layout changes
or for CI:

```bash
XT200_SCREENSHOT=/tmp/shot.png XT200_SCREENSHOT_DELAY=4 cargo run -p fx-desktop -- --sim
```

Add `--webcam --start` to open the webcam tab and start the preview.

Two switches make the simulator behave like the camera over Wi-Fi:

| Variable | Effect |
| --- | --- |
| `XT200_SIM_LATENCY_MS=100` | Waits this long before each simulated request (Wi-Fi costs ~100 ms each), so the grid loads progressively |
| `XT200_SIM_WIFI=24` | Lays the card out like the Wi-Fi gallery: this many JPEGs as handles 1..=N, newest first, with the saved listing in use. Raise the number between runs to simulate new photos, lower it to simulate deletions |

```bash
XT200_SIM_WIFI=24 XT200_SIM_LATENCY_MS=100 cargo run -p fx-desktop -- --sim
```

Set `XDG_CACHE_HOME` to a scratch folder to start without saved thumbnails or listings.

`XT200_REMOTE_DEMO=1` opens the Live view tab with the remote controls over a still,
letterboxed frame and sample camera values, for checking their layout. No camera is
contacted and the buttons do nothing.

To check remote shooting on the real camera, `fxctl wifi remote-test` takes a photo per
setting (ISO, white balance, film simulation, focus points), reads each photo's
metadata back and compares it with what was asked for. It prints the plan and stops
unless given `--yes`, because every trial adds a photo to the card; `--only` picks
groups (`iso`, `ev`, `wb`, `film`, `focus`, `focus-sweep`). `fxctl exif FILE` prints a
JPEG's EXIF and Fujifilm maker-note tags.

---

## Working with the real camera

1. Install the udev rule (see the [README](../README.md#one-time-setup-for-the-real-camera)), then replug the camera.
2. Stop `gvfs-gphoto2-volume-monitor` on GNOME.
3. Set the USB MODE on the camera, then run `fxctl devices` to confirm what the host sees.
4. Use `RUST_LOG=fx_session=trace` to log every PTP command with its transaction ID.

**Keep a scratch SD card in the camera** for anything beyond reads. Card-changing
commands need `--scratch-card`, and some are never allowed
([hardware.md §6](hardware.md#6-safety-things-that-can-hurt-the-camera-or-the-card)).

If a transfer is interrupted (cable pulled, timeout), the PTP stream may be out of
sync. Disconnect and reconnect. `UsbTransport::reset()` exists for automatic
recovery but isn't wired into the session yet.

---

## Probing the camera over Bluetooth LE

This is the laptop half of plan §10.4. Everything here is read-only apart from
notification subscriptions.

1. Put the camera in **Bluetooth SETTINGS → PAIRING REGISTRATION**, then save
   what it advertises:
   ```bash
   cargo run -p fxctl -- ble scan --json captures/ble/adv/pairing.json
   ```
   Repeat with Bluetooth off, normal and already-paired, and diff the
   `manufacturer_data` for company 0x04D8.
2. Dump the GATT map without pairing:
   ```bash
   cargo run -p fxctl -- ble gatt AA:BB:CC:DD:EE:FF --json captures/ble/gatt/map.json
   ```
   Add `--no-read` first if you'd rather not risk a pairing prompt. (Done for the
   X-T200: legacy pairing, see `spec/ble.md`.)
3. Watch a notifying characteristic while doing things on the camera:
   ```bash
   cargo run -p fxctl -- ble watch AA:BB:CC:DD:EE:FF 4c0020fe-f3b6-40de-acc9-77d129067b14
   ```
4. Record what you learn in `spec/ble.md`. When a capture shows what a
   characteristic does, rename its placeholder in `spec/gatt.yaml` (e.g.
   `FujiTime_b9bf` → `FujiTimeWrite`); the compiler then flags every use.

### Pairing the laptop

```bash
cargo run -p fxctl -- ble pair
```
Put the camera in **Bluetooth SETTINGS → PAIRING REGISTRATION** first. The camera
keeps a single pairing destination, so this may replace your phone; pair the
phone again from Camera Remote afterwards if needed. After pairing, `ble sync` and
`ble wifi live|import` work without the pairing screen.

### Probing the camera over Wi-Fi (plan §10.5, pass 1)

```bash
cargo run -p fxctl -- wifi probe --join
```
Needs a saved pairing (`ble pair`). This wakes the camera's Wi-Fi over BLE, joins
its open network with NetworkManager, checks TCP 55740/55741/55742/15740, sends a
standard CIPA Init Command Request, and logs every byte the camera returns. If the
camera asks, press OK. Then it reconnects your previous Wi-Fi and saves a
transcript under `captures/wifi/probe-*/`.

- With **one Wi-Fi adapter**, `--join` drops your internet connection for the
  minute it runs. Run it from a terminal, not from a remote session.
- For interactive work, give the laptop internet another way (USB tethering from a
  phone, Ethernet) or add a second Wi-Fi adapter, then pass `--interface`. Sockets
  are bound to that interface, so the camera's `192.168.0.1` can't be confused with
  a home router at the same address.
- NetworkManager keeps a saved profile for the camera's network; remove it with
  `nmcli connection delete FUJIFILM-X-T200-NNNN` if you like.

### Capturing the official app over Wi-Fi (plan §10.5, pass 2)

The camera's access point is open, so a monitor-mode capture is plaintext. The
laptop's own card does the sniffing (Intel AX200 supports monitor mode); it has no
network connection while capturing.

1. Make sure the **phone** is the camera's pairing destination (re-pair from Camera
   Remote if the laptop was paired last).
2. Find the camera AP's channel. Run this, then start "Import images selected on
   app" on the phone:
   ```bash
   tools/wifi_capture.sh find-channel
   ```
3. Capture on that channel. Once it says "Recording", import **one** photo on the
   phone, then press Ctrl-C:
   ```bash
   sudo tools/wifi_capture.sh capture CHANNEL
   ```
   The script always restores managed mode and your previous Wi-Fi connection.
4. Decode:
   ```bash
   python3 -I tools/wifi_pcap_decode.py captures/wifi/app/<file>.pcap spec/ptp.yaml
   ```
   This prints a timeline of TCP connections to 192.168.0.1 and every PTP/IP packet
   (CIPA framing, or USB-style PTP containers where the stream switches to them).

### Decoding an Android HCI snoop log

1. Capture following plan §10.4: turn on the HCI snoop log, restart Bluetooth,
   use Camera Remote, then run `adb bugreport` and save the zip.
2. Extract **only** the log from the zip into `captures/` (git ignores both the
   zip and the log):
   ```bash
   unzip -l bugreport.zip | grep -i btsnoop
   ```
   ```bash
   unzip -o -j bugreport.zip 'FS/data/misc/bluetooth/logs/btsnoop_hci.log' -d captures/ble/<feature>/
   ```
3. Decode it, following just the camera:
   ```bash
   python3 -I tools/btsnoop_decode.py captures/ble/<feature>/btsnoop_hci.log spec/gatt.yaml AA:BB:CC:DD:EE:FF
   ```
   This prints a timeline of advertisements, connections, and every ATT
   read/write/notify with spec names. Match the times against what you did on
   the phone, then record the findings in `spec/ble.md`.

Delete the bug report zip once the log is extracted: it holds a lot of
unrelated personal data from the phone.

Any BlueZ device works for exercising this code: a connected mouse or watch shows
standard services such as Device Information and Battery.

---

## Adding a protocol fact

The clean-room rule (plan §2): **no protocol fact enters the code without a spec
line that says where it came from.**

1. Add the entry to `spec/ptp.yaml`, one entry per line:
   ```yaml
   - { code: 0xD212, name: FujiFilmSimulation, source: capture-usb-20261020-1, note: "matches libfuji" }
   ```
   For `source`, use a capture ID from `captures/…` or a public standard. A
   reference project such as libfuji goes in `note` as a hint, not as the source.
2. Build. The constant appears as `fx_proto::codes::properties::FUJI_FILM_SIMULATION`,
   and `name(0xD212)` returns `"FujiFilmSimulation"`.
3. Add a golden-bytes test in `fx-proto` if the fact involves a payload layout.

BLE identifiers go in `spec/gatt.yaml` the same way (`uuid: 0xNNNN` for SIG
numbers or the full 36-character form). They appear in `fx_proto::ble`.

Model-specific values (product IDs, quirks) go in `fx-model`, with the source noted
in `spec/usb.md` (or `ble.md` / `wifi.md` later).

## Adding a PTP operation to the session

1. Make sure its code is in `spec/ptp.yaml`.
2. If it changes camera state, decide its policy in `fx_proto::policy::Policy::check`
   **first**, and add a test case for it.
3. Add a method on `PtpSession` that wraps `transaction` or `get_data` and decodes
   the result with a dataset type.
4. Teach `SimCamera::handle_command` to answer it, then test it in `fx-session`.
5. Expose it in `fxctl` and/or the GUI.

## Adding a transport

Implement `PtpTransport` (three methods). `recv` may return any chunking. If the
link has its own framing (as PTP/IP does), strip it there so the session sees plain
PTP containers. Add a variant to `AnyTransport` if the apps should offer it.

---

## Conventions

- **Errors.** Library crates use `thiserror` enums. Apps use `anyhow`. Messages
  should tell the user what to do ("set USB MODE → USB CARD READER"), not only what
  failed.
- **Async.** Traits use native `async fn` / `impl Future + Send`, with no
  `async-trait`. Blocking OS calls in async code go through `spawn_blocking`.
- **Untrusted input.** Everything from the camera is untrusted: decoders bound
  allocations, and filenames are sanitised before they touch the filesystem.
- **Formatting.** Run `cargo fmt --all`, and keep clippy clean.

## Testing layers (plan §10.7)

| Layer | Today | Planned |
| --- | --- | --- |
| Codec round-trips | ✅ `fx-proto` | Golden fixtures from real captures, `cargo fuzz` |
| Session against a fake camera | ✅ `SimCamera` | Replaying recorded captures through a fake transport and a fake `BleLink` |
| BlueZ parsing | ✅ synthetic `Device1` maps | Real advertising captures as fixtures |
| End to end | Manual, plus the screenshot hook | vcam emulator (separate LGPL process), hardware-in-the-loop with `uhubctl` |
| Android unit tests and lint | ✅ `./gradlew :app:testDebugUnitTest :app:lintDebug` | |
| Android UI tests | ✅ `SimulatedCameraTest` against the simulated camera | |

`.github/workflows/ci.yml` runs `cargo fmt --check`, `cargo clippy -D warnings`,
`cargo test`, and the Android unit tests, lint and a debug build on every push.
The Android UI tests need an emulator and are run by hand:

```bash
ANDROID_SERIAL=emulator-5554 ./gradlew :app:connectedDebugAndroidTest
```

**Run them on an emulator only.** They delete the `X-T200` folders under Pictures,
DCIM and Movies and forget the paired camera, so on a real phone they would remove
your imported photos.
