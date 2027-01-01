# Install guide

How to get ShutterCord running and set up your camera.

- [Android app](#android-app)
- [Linux app and fxctl](#linux-app-and-fxctl)
- [Camera settings](#camera-settings)
- [Troubleshooting](#troubleshooting)

## Android app

**You need** a phone with Android 16 or newer and Bluetooth, and a FUJIFILM X-T200.
Importing by cable also needs a phone that supports USB accessories (USB host), as most do.

### Install

1. Get the APK named `arm64-v8a`:
   - from the project's **Releases** page on GitHub, if one has been published, or
   - by [building it yourself](build.md#android-app).
2. Open the APK on your phone. Android asks once to allow installs from the app you
   opened it with.
3. Open **ShutterCord**.

### Update

Install the newer APK over the old one. Your pairing, settings and import history are
kept.

If Android says the app **conflicts with an existing package**, the two APKs were signed
with different keys, for example a release and one you built yourself. You have to
uninstall the old one first. That erases the pairing, settings and import history, but
not your imported photos.

### Check that an APK is genuine

Official builds are signed with this certificate:

```text
SHA-256: 9354aeb981a3c56f3c7bf2f1a0d220e17695e1994216cd3ef0b21ad3e7a78d58
```

Compare it with the output of this command, from the Android SDK build tools:

```bash
apksigner verify --print-certs ShutterCord.apk
```

Next: [pair your camera](user-guide.md#pair-your-camera).

## Linux app and fxctl

There are no ready-made packages yet, so you build it from source. You need:

- [Rust](https://rustup.rs) 1.88 or newer and a C compiler
- **NetworkManager**, for Wi-Fi features
- **BlueZ** (`bluetoothd`), for Bluetooth features

### Install

```bash
cargo build --release
```

This creates two programs in `target/release/`: `xt200-companion` (the desktop app) and
`fxctl` (the command-line tool). Run them from there, or copy them to a folder on your
`PATH`:

```bash
install -Dm755 -t ~/.local/bin target/release/xt200-companion target/release/fxctl
```

### Allow access to the camera over USB

By default, only root can talk to a USB camera. This rule gives the logged-in user
access. After installing it, unplug the camera and plug it back in:

```bash
sudo cp packaging/udev/60-fujifilm-xt200.rules /etc/udev/rules.d/ && sudo udevadm control --reload
```

### GNOME: stop the file manager grabbing the camera

GNOME mounts cameras automatically, and only one program can use the camera at a time.
If ShutterCord says the camera is **busy**, stop GNOME's monitor until you next log in:

```bash
systemctl --user stop gvfs-gphoto2-volume-monitor
```

Then unplug the camera and plug it back in.

Next: the [desktop guide](desktop-guide.md).

## Camera settings

All of these are on the camera, under **MENU/OK → SET UP → CONNECTION SETTING**.

| To do this | Set |
| --- | --- |
| Pair with a phone or computer | **Bluetooth SETTINGS → PAIRING REGISTRATION** |
| Import by cable | **USB MODE → USB CARD READER** |
| Use the camera as a webcam (Linux) | **USB MODE → USB WEBCAM** |

Things to know:

- **The camera remembers one paired device.** Pairing a computer may replace your
  phone, and the other way round. Pair again to switch back.
- **Wi-Fi needs no setup.** ShutterCord turns it on over Bluetooth once you're paired.
- **Use a data cable.** Some USB-C cables only charge.

ShutterCord was developed with camera firmware 1.16.

## Troubleshooting

| Problem | Try this |
| --- | --- |
| The app can't be installed on the phone | Check for Android 16 or newer, and that you have the `arm64-v8a` APK |
| No camera found over USB | Set **USB MODE → USB CARD READER**, use a data cable, then unplug and replug |
| "Permission denied" on Linux | Install the [udev rule](#allow-access-to-the-camera-over-usb), then replug |
| "Camera is busy" on Linux | [Stop GNOME's camera monitor](#gnome-stop-the-file-manager-grabbing-the-camera), or close other photo apps |
| No Bluetooth on Linux | Check that the adapter is on: `bluetoothctl show` should say `Powered: yes` |

More for the Android app: [If something goes wrong](user-guide.md#if-something-goes-wrong).
