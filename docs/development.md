# Development guide

How to build, run, test and extend the project day to day.

---

## Setup

- **Rust 1.85+** (edition 2024). No system `-dev` packages are needed for the USB slice.
  Phase 2 (BLE via `bluer`) will need `pkg-config` and `libdbus-1-dev`.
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
| Session against a fake camera | ✅ `SimCamera` | Replaying recorded captures through a fake transport |
| End to end | Manual, plus the screenshot hook | vcam emulator (separate LGPL process), hardware-in-the-loop with `uhubctl` |
