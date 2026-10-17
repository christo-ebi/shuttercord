# How the X-T200 talks to a computer

A primer for developers who haven't worked with camera protocols before. It
covers what the camera exposes, how each link works at the byte level, and which
parts this codebase already implements.

> **Confirmed vs. assumed.** Anything marked *(unconfirmed)* comes from open-source
> references (mainly libfuji) and still needs a capture on a real X-T200. See the
> plan, §10, for the capture workflow, and `spec/` for the current record.

---

## 1. The three links

| Link | Camera setting | Protocol | What it's good for | Status here |
| --- | --- | --- | --- | --- |
| **USB-C** | USB MODE → USB CARD READER | PTP (ISO 15740) | List, download, delete files | ✅ Implemented |
| **USB-C** | USB MODE → USB WEBCAM | UVC (USB Video Class) | Camera as a webcam | ✅ Preview via Linux `uvcvideo` |
| **Bluetooth LE** | Bluetooth SETTINGS → PAIRING REGISTRATION | Vendor GATT services | Pairing, clock/GPS sync, remote shutter, waking Wi-Fi | ⏳ Phase 2 |
| **Wi-Fi** | WIRELESS COMMUNICATION (camera is the access point) | Fuji-flavoured PTP/IP | Remote shooting with live view, wireless browsing | ⏳ Phase 3 |
| **Wi-Fi** | PC AUTO SAVE (camera joins your network) | Discovery + PTP/IP | Camera pushes new shots to a PC | ⏳ Phase 3 |

The camera does only **one USB mode at a time**, and the user picks it in the camera
menu (SET UP → CONNECTION SETTING → USB MODE). The software can't switch it. That's
why the app has separate "Card import" and "Webcam" tabs, and why it tells the user
which mode to select.

The X-T200 has **no USB tether**. Unlike higher-end Fuji bodies, it can't be remote
controlled, do RAW conversion, or back up settings over USB. Remote control only
works over Wi-Fi.

---

## 2. USB CARD READER mode: PTP

### 2.1 What the host sees

In this mode the camera enumerates as a USB device with vendor ID **0x04CB**
(FUJIFILM). The product ID for the X-T200 is not captured yet. It exposes one
interface of class **6 / subclass 1 / protocol 1** ("Still Image"), with three
endpoints:

| Endpoint | Direction | Used for |
| --- | --- | --- |
| Bulk OUT | host → camera | Commands and outgoing data |
| Bulk IN | camera → host | Incoming data and responses |
| Interrupt IN | camera → host | Asynchronous events (not used yet) |

Linux has no kernel driver for PTP. Programs talk to the device directly through
**usbfs** (`/dev/bus/usb/BBB/DDD`). We use the pure-Rust `nusb` crate for this, so
two practical things follow:

- **Permissions.** By default only root can open usbfs nodes. The udev rule in
  `packaging/udev/` gives the logged-in user access.
- **Contention.** Only one program can claim the interface. On GNOME,
  `gvfs-gphoto2-volume-monitor` grabs PTP cameras automatically, and the app shows
  a "camera is busy" error that names it.

### 2.2 The PTP transaction model

All PTP traffic is a series of **transactions**. Each transaction has three phases:

```
host                                         camera
 │── Command container (op code + ≤5 params) ──▶│
 │                                              │
 │◀──── Data container (optional, either way) ─▶│
 │                                              │
 │◀──────── Response container (code + params) ─│
```

- The **operation code** says what to do, for example `0x1009 GetObject`.
- At most one **data phase** goes in one direction. `GetObject` carries data
  camera → host, `SendObject` host → camera, and `DeleteObject` has none.
- The **response code** is `0x2001 OK` or an error such as
  `0x2009 InvalidObjectHandle`.
- Every container carries a **transaction ID**. `OpenSession` and anything sent
  before it use ID 0. After that the IDs count up from 1, and the response must
  echo the command's ID.

A **session** must be open (`OpenSession`) before most operations. Only
`GetDeviceInfo` works without one.

### 2.3 Container layout

Everything on the wire is little-endian:

```
offset  size  field
0       4     length            total bytes including this 12-byte header
4       2     type              1=Command 2=Data 3=Response 4=Event
6       2     code              operation / response / event code
8       4     transaction ID
12      …     payload           Command/Response: 0–5 × u32 params; Data: dataset bytes
```

USB framing details the transport has to get right:

- A container can span many bulk transfers. The reader reassembles it using the
  `length` field.
- A transfer ends with a **short packet**. If a container is an exact multiple of
  the endpoint's max packet size, the sender appends a **zero-length packet**
  (ZLP). `UsbTransport` sends ZLPs and skips the ones it receives.
- `length = 0xFFFFFFFF` means the object is larger than 4 GiB. That isn't
  supported yet, and the session returns a clear error for it.

### 2.4 Datasets

Data phases carry structured **datasets**. These primitives make them up:

- Integers: `u8/u16/u32/u64/u128`, little-endian
- **String**: 1-byte character count (including the terminating NUL), then UTF-16LE
- **Array**: `u32` count, then the elements
- **DateTime**: a string such as `20261017T154500`

| Dataset | Returned by | Contains |
| --- | --- | --- |
| `DeviceInfo` | `GetDeviceInfo` | Model, firmware, serial, and the lists of supported operations, events and properties |
| `StorageInfo` | `GetStorageInfo` | Card capacity, free space, label |
| `ObjectInfo` | `GetObjectInfo` | File name, format, size, dimensions, capture date, parent folder |
| `DevicePropDesc` | `GetDevicePropDesc` | One setting's type, current/default value, and allowed range or enum |

**`DeviceInfo` is the camera's self-description and the ground truth** for what the
X-T200 supports over USB. `fxctl info` prints it.

### 2.5 How files are found

PTP identifies files and folders by numeric **object handles**, not paths:

1. `GetStorageIDs` returns the card(s), for example `0x10000001`.
2. `GetObjectHandles(storage, 0, 0)` returns every handle on that card.
3. `GetObjectInfo(handle)` gives each object's name and its **parent handle**.
   Folders have format `0x3001 Association`.
4. Following the parent handles rebuilds paths like `DCIM/100_FUJI/DSCF0001.JPG`.

`PtpSession::list_files` does exactly this. Thumbnails come from `GetThumb` as small
JPEGs, and full files from `GetObject`, streamed in chunks.

---

## 3. USB WEBCAM mode: UVC

In this mode the camera presents a standard **USB Video Class** interface
(class `0x0E`). Linux's `uvcvideo` kernel driver claims it automatically and creates
`/dev/videoN`, so no protocol work is needed on Linux:

1. Open `/dev/videoN` and ask for its formats. UVC cameras usually offer **MJPEG**
   (each frame is a JPEG) and/or **YUYV** (raw 4:2:2 pixels).
2. Set a format and size (`VIDIOC_S_FMT`), map a few kernel buffers (`mmap`), and
   start streaming.
3. Repeatedly **dequeue** a filled buffer, copy the frame out, and **re-queue** the
   buffer.

One quirk: UVC MJPEG frames often **omit the JPEG Huffman tables** (the DHT
segment), because the UVC spec allows the default tables. Most decoders then
reject them. `fx_proto::mjpeg::ensure_huffman_tables` inserts the standard tables
from ITU T.81 Annex K before decoding.

Many camera functions are disabled in webcam mode. It's a video source, nothing more.

*(Unconfirmed)* Whether the X-T200's streaming endpoint is isochronous or bulk.
That doesn't matter on Linux, but it will on Android, where we'd have to do UVC in
userspace (plan §8).

---

## 4. Bluetooth LE *(Phase 2 — not implemented)*

BLE is a **control plane**. It is too slow for images, so it handles small commands:

- **Pairing.** The camera advertises with manufacturer company ID **0x04D8**. There
  are two variants: legacy (a 4-byte token) and secure (a bonded link).
- **Time and location sync.** The phone writes the clock and GPS fixes to
  characteristics when the camera asks.
- **Remote shutter.** Half-press, full press and release.
- **Wi-Fi handover.** The camera hands over its SSID and password over GATT, then
  brings up its access point.

The GATT service UUIDs known from libfuji are listed in the plan, §3
*(unconfirmed on the X-T200)*.

---

## 5. Wi-Fi *(Phase 3 — not implemented)*

When the camera runs its own access point (SSID `FUJIFILM-…`) *(unconfirmed details
from libfuji)*:

| Port | Purpose |
| --- | --- |
| TCP 55740 | Commands: a PTP/IP init handshake, then the same PTP containers as USB |
| TCP 55741 | Events |
| TCP 55742 | Live view: an MJPEG stream |

The camera is at `192.168.0.1`. **The X-T200 asks the user to press OK on every Wi-Fi
connection** (confirmed). So the session has an "awaiting confirmation" state with
a timeout, and keep-alives so one press lasts the whole visit.

Because Fuji's PTP/IP reuses the USB container layout after its handshake, the same
`PtpSession` engine will run over TCP. Only a new `PtpTransport` is needed. This is
the reason for the transport seam (see [architecture.md](architecture.md)).

---

## 6. Safety: things that can hurt the camera or the card

The camera has **no settings backup**, and some vendor commands write to the SD card.
The code enforces a blocklist (`fx_proto::policy`) instead of relying on memory:

| Operation | Default | With `--scratch-card` |
| --- | --- | --- |
| Reads (`GetDeviceInfo`, `GetObject`, `GetDevicePropDesc`, …) | ✅ allowed | ✅ |
| `DeleteObject`, `SendObjectInfo`, `SendObject` | ❌ blocked | ✅ |
| Fuji vendor ops `0x900C`, `0x900D`, `0x901D` (write to SD) | ❌ blocked | ✅ |
| Any other vendor op (`≥ 0x9000`) **with a data-out phase** | ❌ blocked | ❌ blocked |
| `FormatStore`, `ResetDevice` | ❌ blocked | ❌ blocked |
| Writing property `0xD17F` (ResetSetting) | ❌ blocked | ❌ blocked |

A blocked operation never reaches the camera. The session rejects it before sending.
