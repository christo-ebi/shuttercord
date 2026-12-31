# Desktop guide

How to use the Linux app and the `fxctl` command-line tool. To build and set them up, see
the [install guide](install.md#linux-app-and-fxctl).

- [Desktop app](#desktop-app)
- [fxctl](#fxctl)
- [Where files are kept](#where-files-are-kept)

## Desktop app

Start it with `xt200-companion`, or try it without a camera:

```bash
xt200-companion --sim
```

It has three tabs.

### Card import

Pick a **source**, USB or Wi-Fi, then browse the card and import. Photos go to
`Pictures/X-T200`, in one folder per day, and files you already have are skipped.

- **USB:** set the camera to **USB CARD READER** and plug it in. It connects by itself.
- **Wi-Fi:** [pair](#bluetooth) first. The computer leaves its current Wi-Fi to join the
  camera's, and goes back when you disconnect.

**Deleting photos from the camera** is possible here but off by default. You have to turn
on **Allow deleting photos on the camera**, and confirm each deletion. Deleted photos can't
be recovered. Deleting over Wi-Fi has never been tested.

### Bluetooth

Pair the camera (put it in **PAIRING REGISTRATION** first), sync its clock, and optionally
send it a location.

> The camera remembers one paired device, so pairing your computer may replace your phone.

### Live view

- **X-T200 over Wi-Fi:** live view with remote shooting. Click the picture to focus, press
  **Space** to take a photo, and change ISO, white balance and film simulation. **Undo
  changes** puts the settings back.
- **USB webcam:** a preview of any webcam, including the camera in **USB WEBCAM** mode.

## fxctl

A command-line tool for scripts, testing and protocol research. Every command has help:

```bash
fxctl --help
```

Add `--sim` to use the simulated camera instead of a real one:

```bash
fxctl --sim ls -l
```

### Files

These use USB. Add `--wifi` before the command to use Wi-Fi instead, which needs a
[pairing](#pairing-clock-and-wi-fi):

| Command | What it does |
| --- | --- |
| `fxctl devices` | List connected cameras and webcams |
| `fxctl info` | Show the camera's details and free space |
| `fxctl ls -l` | List the files on the card |
| `fxctl import` | Import new files to `~/Pictures/X-T200`, by day |
| `fxctl import --dest DIR --flat` | Import to another folder, without day folders |
| `fxctl get DSCF0001.JPG -o DIR` | Download one file, by name, path or handle |
| `fxctl thumb DSCF0001.JPG -o t.jpg` | Save a file's thumbnail |
| `fxctl --wifi get 1` | Over Wi-Fi, handle 1 is the newest photo |

### Pairing, clock and Wi-Fi

| Command | What it does |
| --- | --- |
| `fxctl ble pair` | Pair with a camera that is in PAIRING REGISTRATION |
| `fxctl ble paired` | List saved pairings |
| `fxctl ble sync` | Set the camera's clock from this computer |
| `fxctl ble sync --lat=LAT --lon=LON` | Also send a location |
| `fxctl ble forget ADDRESS` | Delete a saved pairing |
| `fxctl wifi live --frames 60` | Receive live view, save a few frames and report the speed |

> With a single Wi-Fi adapter, Wi-Fi commands take your computer offline while they run.
> Your previous network is restored afterwards.

### Webcam

| Command | What it does |
| --- | --- |
| `fxctl webcam list` | List webcams and their formats |
| `fxctl webcam snap` | Stream briefly, report the frame rate and save a frame |

### Deleting files

Commands that change the card are blocked unless you add `--scratch-card`:

```bash
fxctl --scratch-card rm DSCF0001.JPG
```

The name is a warning: only use it with a card whose photos you can afford to lose.

The research commands (`ble scan`, `ble gatt`, `wifi probe` and others) are covered in
[Protocol research](protocol-research.md).

## Where files are kept

| What | Where |
| --- | --- |
| Imported photos | `~/Pictures/X-T200/YYYY-MM-DD/` |
| Pairings | `~/.config/xt200-companion/pairings.json`, readable only by you |
| Thumbnails and card listings | `~/.cache/xt200-companion/`, safe to delete |

Keep the pairings file private: it contains the token that lets a computer act as your
paired device.
