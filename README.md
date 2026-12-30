# CamFX

An open companion app for the FUJIFILM X-T200 (formerly "X-T200 Companion"). See
[xt200-companion-plan.md](xt200-companion-plan.md) for the research and roadmap.

> CamFX is an independent project. It is not affiliated with, endorsed by or supported
> by FUJIFILM. FUJIFILM and X-T200 are trademarks of their owner, used here only to say
> which camera the app works with.

![Home, Gallery, the photo viewer and Remote in the Android app, shown with the simulated camera](docs/images/app-screens.png)

**Android app:** browse and import over Wi-Fi or USB, remote shooting with live
view, a Bluetooth shutter (also as a Quick Settings tile), a self-timer and interval shooting, location sharing and
clock sync, for Android 16+. Code in [android/](android/); how to use it in the
[user guide](docs/user-guide.md); what it stores in [PRIVACY.md](PRIVACY.md).

**New here?** Start with [docs/](docs/README.md): [hardware primer](docs/hardware.md),
[architecture](docs/architecture.md), [module guide](docs/modules.md),
[development guide](docs/development.md), [Android plan](docs/android-plan.md).

**Status:** Linux. USB is done (plan phase 1, plus an early phase 4a desktop shell).
Bluetooth LE (phase 2) pairs, syncs the clock and location, and starts the camera's
Wi-Fi, all built from captures of the official app (`spec/ble.md`). Pairing and
clock sync are confirmed on a real X-T200. Over Wi-Fi (phase 3), `fxctl --wifi`
lists and downloads photos, and `fxctl wifi live` streams live view (640×480 at
~30 fps) (`spec/wifi.md`). The Bluetooth
shutter is built but not yet checked on a real camera. What is still missing is in
[TODO.md](TODO.md).

Works now:

- USB CARD READER: list, thumbnails, download, import (new files only, per-day folders)
- USB WEBCAM: live preview via `uvcvideo` (MJPEG, YUYV fallback)
- BLE probe: scan, GATT map dump, watch notifications
- BLE pairing, clock and location sync, Wi-Fi start for live view or import
- Wi-Fi live view: `fxctl wifi live` (640×480 JPEG, ~30 fps)
- Wi-Fi: `fxctl --wifi info / ls / get / import` (BLE wake, join, Fuji handshake, gallery)
- Simulated camera for development without hardware

## Layout

| Crate | Role |
| --- | --- |
| `fx-proto` | Pure codecs: PTP containers/datasets, PTP/IP framing, MJPEG helpers, BLE identifiers, safety blocklist. Code tables are generated from `spec/ptp.yaml` and `spec/gatt.yaml`. |
| `fx-transport` | The `PtpTransport` and `BleLink` seams; USB via `nusb`; `sim` in-memory camera |
| `fx-ble-bluez` | `BleLink` over BlueZ's D-Bus API (pure-Rust `zbus`) |
| `fx-store` | Saved pairings (`~/.config/xt200-companion/pairings.json`, owner-only) |
| `fx-session` | Transactions, browsing, import (shared by CLI, desktop, later Android) |
| `fx-model` | Per-model facts (X-T200) |
| `fx-v4l` | Minimal V4L2 capture (direct kernel UAPI, no libv4l/bindgen) |
| `fxctl` | CLI dev tool |
| `tools/btsnoop_decode.py` | Turns an Android Bluetooth snoop log into an annotated ATT timeline |
| `tools/wifi_capture.sh`, `tools/wifi_pcap_decode.py` | Monitor-mode capture of the app's Wi-Fi traffic, decoded into a PTP/IP timeline |
| `fx-flow` | Portable flows shared with Android: pair, sync, wake Wi-Fi, connect over Wi-Fi (generic over `BleCentral`, `WifiJoiner`, `NetRoute`) |
| `fx-linux` | Linux implementations of those seams: BlueZ, NetworkManager, `SO_BINDTODEVICE` |
| `fx-desktop` | iced desktop app (`xt200-companion`): card import over USB or Wi-Fi, Bluetooth pairing and clock sync, live view from a USB webcam or over Wi-Fi |

## Build and run

Needs Rust 1.88+. No system `-dev` packages are required. Bluetooth needs a running
`bluetoothd` with a powered adapter.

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
fxctl ble scan [--all]        # FUJIFILM advertisers (company ID 0x04D8)
fxctl ble gatt ADDR --json F  # connect without pairing, dump the GATT map
fxctl ble watch ADDR UUID     # print notifications until Ctrl-C
fxctl ble pair                # pair with a camera in PAIRING REGISTRATION
fxctl ble sync [--lat --lon]  # set the camera clock (and location)
fxctl ble wifi live|import    # ask the camera to start its Wi-Fi
fxctl wifi probe --join       # wake Wi-Fi, join it, record how the camera answers
fxctl --wifi ls -l            # same commands over Wi-Fi (restores your Wi-Fi after)
fxctl --wifi get 1            # handle 1 = newest photo over Wi-Fi
fxctl wifi live --frames 60   # Wi-Fi live view: rate + sample frames
fxctl rm FILE --scratch-card  # card-changing ops need --scratch-card
```

Card-changing operations are blocked in `fx-proto::policy` unless `--scratch-card`
is given. `FormatStore`, `ResetDevice` and writes to property 0xD17F are always blocked.

## Clean room

No Fujifilm code, binaries or decompiled material. Every protocol fact lives in
`spec/` with its source (plan §2). See [THIRD_PARTY.md](THIRD_PARTY.md).

## Licence

[MIT](LICENSE). The bundled Poppins fonts are under the
[SIL Open Font License 1.1](android/app/src/main/assets/licenses/Poppins-OFL.txt).
