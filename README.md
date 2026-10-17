# X-T200 Companion

An open alternative to FUJIFILM Camera Remote for the X-T200. See
[xt200-companion-plan.md](xt200-companion-plan.md) for the research and roadmap.

**New here?** Start with [docs/](docs/README.md): [hardware primer](docs/hardware.md),
[architecture](docs/architecture.md), [module guide](docs/modules.md),
[development guide](docs/development.md).

**Status:** Linux, USB slice (plan phase 1, plus an early phase 4a desktop shell).
Bluetooth LE and Wi-Fi come next and depend on the capture sessions in plan §10.

| Works now | Waiting on captures |
| --- | --- |
| USB CARD READER: list, thumbnails, download, import (new files only, per-day folders) | X-T200 USB product IDs (udev rule matches the whole FUJIFILM vendor ID for now) |
| USB WEBCAM: live preview via `uvcvideo` (MJPEG, YUYV fallback) | BLE pairing, time/location sync, remote shutter |
| Simulated camera for development without hardware | Wi-Fi PTP/IP: remote shooting, live view, wireless import |

## Layout

| Crate | Role |
| --- | --- |
| `fx-proto` | Pure codecs: PTP containers/datasets, PTP/IP framing, MJPEG helpers, safety blocklist. Code tables are generated from `spec/ptp.yaml`. |
| `fx-transport` | The `PtpTransport` seam; USB via `nusb`; `sim` in-memory camera |
| `fx-session` | Transactions, browsing, import (shared by CLI, desktop, later Android) |
| `fx-model` | Per-model facts (X-T200) |
| `fx-v4l` | Minimal V4L2 capture (direct kernel UAPI, no libv4l/bindgen) |
| `fxctl` | CLI dev tool |
| `fx-desktop` | iced desktop app (`xt200-companion`) |

## Build and run

Needs Rust 1.85+. No system `-dev` packages are required.

```bash
cargo build --release
```

```bash
./target/release/xt200-companion
```

```bash
./target/release/fxctl devices
```

Try everything without the camera by adding `--sim` (CLI) or turning on the
**Simulated camera** switch (desktop).

### One-time setup for the real camera

1. Install the udev rule so you don't need root, then replug the camera:
   ```bash
   sudo cp packaging/udev/60-fujifilm-xt200.rules /etc/udev/rules.d/ && sudo udevadm control --reload
   ```
2. On GNOME, stop the gvfs gphoto2 monitor, which grabs PTP cameras:
   ```bash
   systemctl --user stop gvfs-gphoto2-volume-monitor
   ```
3. On the camera: **SET UP → CONNECTION SETTING → USB MODE** → USB CARD READER (files) or USB WEBCAM (preview).

### fxctl

```
fxctl devices                 # USB cameras and video devices
fxctl info | props | ls -l    # read-only
fxctl import [--dest DIR]     # new files → DIR/YYYY-MM-DD/
fxctl get DSCF0001.JPG -o .   # by file name, camera path or handle
fxctl webcam snap             # stream 30 frames, report fps, save one
fxctl rm FILE --scratch-card  # card-changing ops need --scratch-card
```

Card-changing operations are blocked in `fx-proto::policy` unless `--scratch-card`
is given. `FormatStore`, `ResetDevice` and writes to property 0xD17F are always blocked.

## Clean room

No Fujifilm code, binaries or decompiled material. Every protocol fact lives in
`spec/` with its source (plan §2). See [THIRD_PARTY.md](THIRD_PARTY.md).
