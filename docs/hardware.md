# How the camera talks

A primer on the X-T200's protocols, for developers who haven't worked with cameras before.
It explains each link down to the bytes. The full evidence, with captures and dates, is in
[`spec/`](../spec/).

- [1. The three links](#1-the-three-links)
- [2. USB card reader mode: PTP](#2-usb-card-reader-mode-ptp)
- [3. USB webcam mode: UVC](#3-usb-webcam-mode-uvc)
- [4. Bluetooth LE](#4-bluetooth-le)
- [5. Wi-Fi](#5-wi-fi)
- [6. Safety: what could harm the camera or the card](#6-safety-what-could-harm-the-camera-or-the-card)

Anything marked *(unconfirmed)* hasn't been checked on a real X-T200 yet.

---

## 1. The three links

| Link | Camera setting | Protocol | Used for |
| --- | --- | --- | --- |
| **USB-C** | USB MODE → USB CARD READER | PTP (ISO 15740) | Listing, downloading and deleting files |
| **USB-C** | USB MODE → USB WEBCAM | UVC (USB Video Class) | The camera as a webcam |
| **Bluetooth LE** | Bluetooth SETTINGS → PAIRING REGISTRATION, once | FUJIFILM's own GATT services | Pairing, clock, location, the shutter, turning on Wi-Fi |
| **Wi-Fi** | None: Bluetooth turns it on | FUJIFILM's variant of PTP/IP | Browsing, live view and remote shooting |

The camera also has a PC AUTO SAVE mode, which sends photos to a computer on your home
network. ShutterCord doesn't support it.

Two limits shape the apps:

- **One USB mode at a time**, chosen in the camera's menu. Software can't switch it, so the
  apps tell you which mode to pick.
- **No remote control over USB.** Some other FUJIFILM cameras can do that. On the X-T200,
  remote control only works over Wi-Fi.

---

## 2. USB card reader mode: PTP

### 2.1 What the host sees

In this mode the camera enumerates as a USB device with vendor ID **0x04CB**
(FUJIFILM) and product ID **0x02E0**. It exposes one interface of class **6 / subclass 1 / protocol 1** ("Still Image"), with three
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

## 3. USB webcam mode: UVC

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

*(Unconfirmed)* Whether the X-T200 streams over an isochronous or a bulk endpoint. Linux
handles both.

---

## 4. Bluetooth LE

Bluetooth is a **control channel**. It is too slow for images, so it handles small messages:

- **Pairing**, with a 4-byte token.
- **Clock and location.** The camera asks, and the phone answers.
- **The shutter:** half-press, full press and release.
- **Turning on Wi-Fi.** The phone reads the network's name over Bluetooth, then asks the
  camera to start it.

These are the camera's own services, next to the standard Generic Access, Generic
Attribute and Device Information ones ([`spec/ble.md`](../spec/ble.md) has the details):

| Service | Characteristics (flags) | Purpose |
| --- | --- | --- |
| `117c4142…` advertised | 4 × read | Unknown; it's the UUID the camera advertises |
| `15ca59fe…` lens/firmware | 2 × read | Lens name, firmware |
| `91f1de68…` **legacy pairing** | 5 × write, 1 × read/write | Token + client name |
| `4e941240…` Wi-Fi details | 3 × read | Network name |
| `4c0020fe…` notifications | 3 × read/indicate, 2 × read/notify, 1 × read | Wi-Fi ready, geotag request |
| `6514eb81…` shutter | 6 × write | Release / press / focus, Wi-Fi trigger |
| `e872b11f…` time | 1 × write | Clock sync |
| `3b46ec2b…` geotag | 1 × write | Location sync |

**The X-T200 uses legacy pairing**: the secure-pairing service `123d8f06…` is
absent.

**How the official app pairs** (from an Android HCI snoop log, `spec/ble.md`):

1. In PAIRING REGISTRATION, the camera advertises a 4-byte **token** in its
   manufacturer data (`d8 04 02 TT TT TT TT`).
2. The app connects and writes that token to `FujiPairingToken`, then its name to
   `FujiPairingClientName`. No Bluetooth-level (SMP) pairing or encryption is
   involved.
3. The app keeps the token and repeats step 2 at the start of **every** later
   connection. That is what unlocks the vendor characteristics.
4. It then reads the Wi-Fi SSID and device info and subscribes to the notification
   service. The **camera then asks** for the time (`FujiTimeRequest` = `01`) and
   sometimes a location (`FujiGeotagRequest`). The app answers each request with
   `FujiTimeSet` / `FujiGeotagSet`, and keeps the link alive by reading
   SerialNumber every 5 s. During pairing the camera then shows "PAIRING
   COMPLETE" with the received time and asks "SET DATE/TIME FROM SMARTPHONE?"
   (the user presses OK). A client that writes the time unprompted gets a
   "date/time setting failed" message instead. `fxctl ble pair` reproduces the
   successful flow.
5. To use Wi-Fi it writes a function code to `FujiFunctionRequest` (`04` = live
   view shooting, `03` = import images selected on app). It waits for `01` on `FujiFunctionStatus`, then leaves
   Bluetooth and joins the camera's open AP.

The token is new for every PAIRING REGISTRATION. Standard Bluetooth (SMP) pairing
is not used: when the phone tried it, the camera allowed it and then hung up.

Two more behaviours matter for implementation:

- **Unregistered clients get only the standard services.** GAP and Device
  Information read fine (firmware `1.16`). The first read of a vendor
  characteristic returns ATT error `0x0E` and the camera disconnects. The pairing
  writes must therefore come first in a connection.
- **Device Information's model number says `FUJIFILM X-A5`**, because Fuji reuses
  the X-A5's Bluetooth firmware. Identify the body by the GAP Device Name
  (`X-T200`), as `fx_model::by_ble_gap_name` does.

### 4.1 Bluetooth LE in five terms

| Term | Meaning |
| --- | --- |
| **Advertisement** | A small broadcast packet the camera sends while discoverable: its address, maybe a name, service UUIDs, and **manufacturer data** (a company ID plus vendor bytes). FUJIFILM's company ID is 0x04D8. |
| **GATT** | The tree a connected device exposes: **services** containing **characteristics**, each with a 128-bit UUID |
| **Characteristic flags** | What you may do with it: `read`, `write`, `write-without-response`, `notify`, `indicate` |
| **Descriptor 0x2902 (CCCD)** | The switch a client writes to turn notifications on. BlueZ does this for us on `StartNotify`. |
| **Pairing / bonding** | Exchanging keys for an encrypted link and remembering them. Reading a protected characteristic can make BlueZ start pairing automatically, and the camera then shows a prompt. |

### 4.2 Bluetooth on Linux

```
fxctl ble …  →  fx-ble-bluez  →  D-Bus (system bus)  →  bluetoothd (BlueZ)  →  kernel HCI  →  adapter
```

BlueZ owns the radio. Every program asks it over D-Bus, through objects such as
`/org/bluez/hci0/dev_AA_BB_…/service000e/char000f`. Two consequences:

- **Scan filters are merged across programs.** A desktop applet scanning at the
  same time widens what we see, so we filter on company ID 0x04D8 ourselves.
- **RSSI disappears when discovery stops.** The scan snapshots devices *before*
  stopping and keeps only those heard in this window.

---

## 5. Wi-Fi

Everything here is confirmed on a real X-T200 ([`spec/wifi.md`](../spec/wifi.md)). This is
how a client reaches the photos:

```mermaid
sequenceDiagram
  participant L as Phone or computer
  participant C as X-T200
  L->>C: BLE: register token, FujiFunctionRequest = 03 (import)
  C-->>L: BLE: FujiFunctionStatus = 01 (Wi-Fi ready)
  Note over C: open AP FUJIFILM-X-T200-NNNN, channel 6, camera at 192.168.0.1
  L->>C: join the AP (DHCP gives 192.168.x.x/16)
  L->>C: TCP 55740: Fuji init (version 0x8F53E4F2, fixed client GUID, client name)
  C-->>L: InitCommandAck ("X-T200")
  L->>C: OpenSession (transaction ID 1), GetDeviceInfo
  L->>C: protocol properties: ClientState 5, RemoteVersion, CameraState 6, ClientState 11, DF25
  L->>C: GetObjectInfo(1..N), GetObject(handle)
```

What a developer needs to know:

- **The network is open**, and the SSID comes over Bluetooth, so no user input is
  needed. When Wi-Fi is started over Bluetooth, the session opens **without an OK
  press** on the camera.
- **The greeting is Fuji's, not standard PTP/IP.** CIPA framing (length, type) is
  used only for the init exchange. The init puts a magic version first and needs
  one specific client GUID; a random GUID is rejected. After the ack, the socket
  carries the **same 12-byte PTP containers as USB**, so `PtpSession` runs
  unchanged on `PtpIpTransport`.
- **One shot per request.** A rejected init leaves the camera showing "NOT FOUND —
  select the function again". The user then presses BACK, and the client must send
  a new Bluetooth function request.
- **The card is hidden until the client declares a mode.** Before that,
  `GetObjectInfo` answers `StoreNotAvailable`, and an incomplete or wrong mode
  makes the camera drop the link within seconds. Setting the client state can wait
  on a dialog on the camera, so that write gets a 90 s timeout.
- **Objects are numbered 1..N** (newest first). The listing is not a folder tree.
- **Live view** (Bluetooth function `04`): after ClientState 5 and RemoteVersion,
  `InitiateOpenCapture` makes the camera open TCP 55741 (events) and 55742 (live
  view). Port 55742 then streams **640×480 JPEGs at ~30 fps**, each behind an
  18-byte header (total length, frame counter). `TerminateOpenCapture` stops it.

---

## 6. Safety: what could harm the camera or the card

The camera has **no settings backup**, and some undocumented commands write to the card. The
rules below are enforced in code (`fx_proto::policy`). For why, and a shorter version, see
[Safety policy](architecture.md#safety-policy).

| Operation | Default | With `--scratch-card` |
| --- | --- | --- |
| Reads (`GetDeviceInfo`, `GetObject`, `GetDevicePropDesc`, …) | ✅ allowed | ✅ |
| `DeleteObject`, `SendObjectInfo`, `SendObject` | ❌ blocked | ✅ |
| Fuji vendor ops `0x900C`, `0x900D`, `0x901D` (write to SD) | ❌ blocked | ✅ |
| Identified vendor ops: remote focus `0x9026`/`0x9027`, capture `0x9022`, movie `0x9020`/`0x9021`, control list `0x902B`, MTP reads `0x9801–0x9805` | ✅ allowed | ✅ |
| Any other vendor op (`≥ 0x9000`), e.g. `0x902E` | ❌ blocked | ❌ blocked |
| `InitiateCapture` (takes a photo onto the card) | ✅ allowed | ✅ |
| `FormatStore`, `ResetDevice` | ❌ blocked | ❌ blocked |
| Writing property `0xD17F` (ResetSetting) | ❌ blocked | ❌ blocked |
| In Wi-Fi remote mode only: ISO, white balance, film simulation, **set to a value the camera itself offered** in its control list (`0x902B`) | ✅ allowed | ✅ |
| Writing any other property, e.g. a camera setting | ❌ blocked | ❌ blocked |
| Writing Fuji protocol-negotiation properties (`DF00`=6, `DF01`=2/5/11, `DF24`=`0x2000C`, `DF25`=5, `D226`=1/2) | ✅ allowed | ✅ |

A blocked operation never reaches the camera. The session rejects it before sending.
