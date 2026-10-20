# Wi-Fi / PTP/IP (plan §10.5)

Facts observed on the X-T200 (firmware 1.16) over its own access point. Standard
PTP/IP framing is CIPA DC-005 (`fx_proto::ptpip`). Per-camera values are described
by shape only.

## Captures

| ID | Date | What | Notes |
| --- | --- | --- | --- |
| cap-wifi-20261017-probe1 | 2026-10-17 | `fxctl wifi probe --join` after `FujiFunctionRequest` = `03` (import) over BLE | Transcript: `captures/wifi/probe-1792254720/probe.txt` (git-ignored) |
| cap-wifi-20261018-live | 2026-10-18 | `fxctl wifi live --frames 60` (BLE function `04`) | 60 frames; samples in `captures/wifi/live/` (git-ignored) |
| cap-wifi-20261017-init | 2026-10-17 | Interactive init probes from the laptop (internet over USB tethering, `wlp2s0` joined to the camera) | Variants of the init request; camera screens photographed |

## Access point

| Fact | Value | Source |
| --- | --- | --- |
| SSID | `FUJIFILM-X-T200-NNNN` (also readable over BLE as `FujiWifiSsid`) | cap-ble-20261017-app, probe1 |
| Security | **Open** (no password) | user report 2026-10-17, probe1 joined without one |
| Start-up | Camera reports "ready" over BLE (`FujiFunctionStatus` = `01`); the SSID was **not** in the laptop's first scan 3 s later, but was in the second, about 8 s after "ready" | probe1 |
| Camera address | **192.168.0.1** | probe1 (TCP answered there while joined) |
| Client address | DHCP gave the laptop `192.168.23.2/16`, so the network is **192.168.0.0/16** | cap-wifi-20261017-init |
| Band / channel | 2.4 GHz **channel 6** (2437 MHz) | `tools/wifi_capture.sh find-channel`, init |

## Ports (before any session; 55741/55742 not re-checked during one)

| Port | State | Notes |
| --- | --- | --- |
| TCP 55740 | **open** | command channel (libfuji hint confirmed) |
| TCP 55741 | refused | libfuji hint: events; probably opened only after a session starts |
| TCP 55742 | refused | libfuji hint: live view; probably opened only after a session starts |
| TCP 15740 | refused | the CIPA default PTP/IP port is **not** used |

## Command-channel handshake

**A standard CIPA Init Command Request is rejected** (probe1):

```
-> 28 00 00 00  01 00 00 00  <16-byte GUID>  "fxctl" UTF-16LE + NUL  00 00 01 00
   length 40   InitCommandRequest            friendly name           version 1.0
<- 0c 00 00 00  05 00 00 00  1d 20 00 00
   length 12   InitFail      reason 0x0000201D
```

Then the camera closed the connection (12 ms later). So:

- The camera **uses CIPA packet framing** (length, type) on port 55740.
- It **rejected something in the init request**. The reason code `0x201D` is PTP's
  "Invalid Parameter" response code, reused as an InitFail reason.
- No prompt appeared on the camera, so the "press OK" step comes after a successful
  init.

### What the camera accepts (cap-wifi-20261017-init)

The working init request is **not** CIPA's layout. Its layout matches the hint in
libfuji (`lib/fuji.c`, `ptpip_fuji_connect_handshake`, MIT):

```
-> 52 00 00 00  01 00 00 00  f2 e4 53 8f  <16-byte GUID>  <name: 54 bytes, UTF-16LE, NUL, zero-padded>
   length 82    InitCommandRequest  version 0x8F53E4F2 (first, not last)
<- 44 00 00 00  02 00 00 00  00 00 00 00  <16-byte camera GUID>  "X-T200" UTF-16LE, zero-padded
   length 68    InitCommandAck  connection 0
```

After the ack the camera **keeps the connection open**. The name field is 54 bytes
(26 characters + NUL), the same limit as `FujiPairingClientName` over BLE; we sent
the registered client name. The camera's name in the ack is the GAP name `X-T200`.

**The session is single-shot.** One bad init (CIPA layout) put the camera into
**"NOT FOUND — Please check the app and select the function again"**. After that,
every later init got `InitFail 0x201D`, even correct ones, and a new BLE function
request did not report "ready". The camera's "WIRELESS COMMUNICATION — start up
FUJIFILM app … and select the function" screen was showing while it waited.
Pressing BACK until the shooting screen, then a fresh BLE `FujiFunctionRequest`
(`03`, "ready" after 1.8 s), then the Fuji-layout init worked first time.

Sequence that worked: BLE ready → laptop joined the AP 8 s later (fourth scan) →
port 55740 open → init → ack within milliseconds.

**The GUID matters.** The successful attempt used libfuji's fixed GUID
(`ad a5 48 5d 87 b2 7f 0b d3 d5 de d0 00 00 00 00`). In an identical clean state
(fresh BLE request, "ready" after 1.6 s, joined, port open), a **random** GUID got
`InitFail 0x201D` at once and put the camera back into "NOT FOUND". So the camera
expects that particular value (presumably the one the official app sends; a Wi-Fi
capture of the app would confirm it).

## Session (cap-wifi-20261017-init, second clean run)

After the init ack, the command socket carries **USB-style PTP containers** (the
same 12-byte header as on USB; libfuji calls this `PTP_IP_USB`), **not** CIPA
OperationRequest packets. Observed, with libfuji's GUID:

| t | Direction | Bytes | Meaning |
| --- | --- | --- | --- |
| 0.002 s | -> | init (82 bytes) | |
| 0.004 s | <- | InitCommandAck (68 bytes) | |
| 0.054 s | -> | `10 00 00 00 01 00 02 10 01 00 00 00 01 00 00 00` | OpenSession, **transaction ID 1**, session 1 (sent 50 ms after the ack, as libfuji does) |
| 0.057 s | <- | `0c 00 00 00 03 00 01 20 01 00 00 00` | OK |
| 0.057 s | -> | GetDeviceInfo, tid 2 | |
| 0.061 s | <- | Data (285 bytes), then OK | DeviceInfo below |
| 0.061 s | -> | CloseSession, tid 3 | OK |

**No OK prompt on the camera.** When Wi-Fi is started by a BLE function request,
the session opens without user confirmation (answers plan §12, "Does the
Bluetooth-triggered Wi-Fi handover skip the OK press?", for function `03`).

### DeviceInfo over Wi-Fi (function 03, import)

| Field | Value |
| --- | --- |
| Manufacturer / model / version | `FUJIFILM`, `X-T200`, `1.16` |
| Vendor extension | `fujifilm.co.jp: 1.0; ` |
| Operations (26) | 1001–100B, 100F, 1014, 1015, 1016, 101B; 9801, 9802, 9803, 9805; 900C, 900D, 901D; 9040, 9041, 9042 |
| Events (7) | 4002, 4003, 4004, 4005, 4006, 4008, 4009 |
| Properties (8) | 5001, 5005, 5007, 500A, 5010, D407, D406, D303 |

`0x100B DeleteObject`, `0x100F FormatStore` and the `0x900C/0x900D/0x901D` writes
are listed, so the PTP blocklist (`fx_proto::policy`) applies over Wi-Fi exactly as
over USB. The `0x98xx` codes match MTP's object-property operations; `0x9040–9042`
and `D303/D406/D407` are not yet identified.

## Gallery: making the card visible (cap-wifi-20261017-init, later runs)

Right after OpenSession, `GetObjectHandles` returns **an empty list** and
`GetObjectInfo` answers **`StoreNotAvailable` (0x2013)**, although the event list
already reports the photos. The client has to declare its mode first.

Read-only state after OpenSession (`GetDevicePropValue`):

| Property | Value | Notes |
| --- | --- | --- |
| `0xD212` event list | 6 entries | `DF00`=6, `D220`=291, `D222`=291, `D52F`=1, `D400`=1, `D401`=291 |
| `0xDF00` camera state | **6** (libfuji: remote access) | even for function `03` (import) |
| `0xD222` object count | **291** | = photos on the card |
| `0xDF21` / `DF22` / `DF24` / `DF25` | 3 / 5 / **0x20009** / 1 | version properties |

Direct reads of `DF01`, `D220`, `D222` return junk (`18 f0 9f e5`) and `DF00` returns
`IncompleteTransfer`; use the event list for those.

What happened when writing (`check_prop_write` allowlist):

| Attempt | Result |
| --- | --- |
| `DF01` (ClientState) = 2 "view all images" | Accepted, but the store stayed unavailable, and the camera **dropped the connection ~3 s later** |
| `DF01` = 5 with a 15 s timeout | **Timed out**: libfuji notes that setting the client state can open an accept dialog on the camera |
| **libfuji's sequence**, 90 s timeout on ClientState writes: `DF01`=5, `DF24`=`0x2000C`, `DF00`=6, `DF01`=11, `DF25`=5, reading `D212` after each | **Works**: `GetObjectInfo` succeeds and the gallery is open |

libfuji also opens and closes live view (InitiateOpenCapture + event/video sockets)
between the version and gallery steps; that was **not needed** here. Whether the
camera showed a prompt for `DF01`=5 was not recorded.

### Objects

- Handles are simply **1..=N** (N = `D222`); `GetObjectHandles` is not used (libfuji
  does the same). **Handle 1 is the newest photo**, N the oldest.
- `ObjectInfo` over Wi-Fi: format ExifJpeg, real size and dimensions, capture date,
  filename (`DSCFnnnn.JPG`), thumbnail size; `parent_object` 0; storage ID
  `0x10000001` (while `GetStorageIDs` reports `0x00010001`).
- DeviceInfo lists only ExifJpeg as an image format: RAF files are not offered in
  this mode (to confirm).
- Listing costs one `GetObjectInfo` per photo, measured at **~116 ms each** (291
  photos ≈ 34 s), so the desktop app fills its grid progressively.
- The MTP property ops in DeviceInfo give **no bulk listing** in this mode (`fxctl
  --wifi proplist-test`, X-T200 firmware 1.16):
  - `GetObjectPropsSupported` (`0x9801`, JPEG) gets no reply at all (15 s timeout).
  - `GetObjectPropList` (`0x9805`, handle 1, all props, depth 0) answers in 18 ms
    with the 4 bytes `ff ff ff ff` and then Response OK, so there's no list. The
    `fx-session` parser reads those bytes as a container length and loses sync:
    the next request reuses the transaction ID and every later one gets
    InvalidTransactionID (`0x2004`), so the other parameter variants went
    untested. A single property (`0xDC07`, filename) is also untested.

### Download

`GetObject` on handle 1 returned **7,054,403 bytes**, exactly the ObjectInfo size; a
valid JPEG with FUJIFILM X-T200 EXIF. Measured **0.4 MB/s** end to end (2.4 GHz,
256 KiB reads); worth tuning, e.g. with `GetPartialObject` chunks as libfuji does.

## Live view (cap-wifi-20261018-live)

Sequence that works (libfuji hint, confirmed):

1. BLE `FujiFunctionRequest` = `04` (live view), "ready", join, Fuji init,
   OpenSession (tid 1), GetDeviceInfo.
2. Read `D212`; `DF01` (ClientState) = **5**; read `D212`; `DF24` = `0x2000C`;
   read `D212`. No prompt was reported on the camera.
3. **InitiateOpenCapture(0, 0)** (`0x101C`). On Fuji this enters remote mode and
   opens the extra sockets; it does not take a picture.
4. Read `D212`, wait 50 ms, then plain TCP connections (no handshake) to **55741**
   (events) and **55742** (live view).
5. Frames stream immediately: the first arrived **0.04 s** after connecting.
6. Stop: **TerminateOpenCapture(tid of step 3)**, CloseSession.

Each live view frame on TCP 55742:

```
3c 4a 00 00   00 00 00 00   04 00 00 00   00 00 00 00 00 00   FF D8 … FF D9
total length  zero          frame counter zero                 JPEG (length − 18 bytes)
(header+JPEG)               (+1 per frame)
```

| Measure | Value |
| --- | --- |
| Frame size | **640×480** baseline JPEG, Huffman tables included |
| Rate | **29.8 fps** (60 frames in 2.0 s) |
| Average frame | ~21 KB (~5 Mbit/s) |
| Counter | started at 4 and rose by exactly 1 per frame |
| Event socket | nothing arrived during the 60 frames |

libfuji's comment shows `… fe 7f` at the end of the header on other models; on the
X-T200 bytes 12–17 were always zero.

## Remote mode state (2026-10-18, `fxctl wifi remote-probe`)

After the live view sequence (ClientState 5, RemoteVersion, InitiateOpenCapture):

- **The camera hands control to the client.** Its screen goes blank and its dials
  and buttons do nothing until the session ends.
- **DeviceInfo is unchanged**: the same 26 operations and 8 properties as in import
  mode. InitiateOpenCapture (`0x101C`) works but is not listed; InitiateCapture
  (`0x100E`) is not listed either.
- **GetDevicePropDesc answers IncompleteTransfer (`0x2007`)** for every listed
  property except `D406` (an empty string, rw), and for every code in
  `0x5001–0x5020` and `0xD001–0xD3FF`. Property descriptions (types, ranges,
  allowed values) are therefore not available over Wi-Fi.
- **The `D212` event list carries the remote state**, 24 entries:

| Code | Snapshot 1 (dials: P) | Snapshot 2 (dials: M, f/8, 1/250 s, ISO 800, Daylight) | Notes |
| --- | --- | --- | --- |
| `500E` ExposureProgramMode | 2 | 2 | 2 = P (PTP) |
| `5010` ExposureBiasCompensation | `0x3E8` | `0x3E8` | +1.0 EV (signed thousandths, see below) |
| `5005` WhiteBalance | 2 | 2 | 2 = Auto (PTP) |
| `500A` FocusMode | `0x8001` | `0x8001` | vendor range |
| `500C` FlashMode | 2 | 2 | |
| `5012` CaptureDelay | 0 | 0 | |
| `5001` BatteryLevel | 1 | 1 | |
| `D001` | 1 | 1 | film simulation? |
| `D018` | 2 | 2 | image quality? |
| `D028` | 0 | 0 | |
| `D02A` | `0x80000C80` | `0x80000C80` | ISO? (flag + 3200 = Auto, max 3200?) |
| `D02B` | `0xFFFFFFFF` | `0xFFFFFFFF` | |
| `D17C` | `0x10090502` | `0x10090405` | **changed**: focus point? |
| `D209` | 0 | 0 | AF status? |
| `D21B` | 0 | 0 | |
| `D229` / `D22A` | `0x563` / `0x705` | same | |
| `D241` / `D242` / `D245` / `D246` | `0xB` / 2 / 2 / 0 | same | |
| `DF26` / `DF27` / `DF41` | 1 / 1 / 0 | same | |

  The camera's own dial settings are **not** reflected: changing the mode dial,
  aperture, shutter speed, ISO and white balance between the snapshots left these
  values unchanged. Remote mode appears to run on its own shooting settings, which
  the client sets. The meanings in the Notes column are guesses until a capture of
  the official app, or a write and read-back, confirms them.
- Nothing arrived on the event socket (55741) during a 150 s watch.

## The official app in remote mode (cap-wifi-20261020-app)

Captured with the laptop's AX200 in monitor mode (`tools/wifi_capture.sh`, via a
separate `mon0` interface, channel 6) while Camera Remote ran remote shooting.
PCAPdroid on the phone cannot do this: Camera Remote pins its sockets to the camera's
network, and Android refuses that inside a VPN (`setNetworkForSocket … failed`), so
the app cannot connect while PCAPdroid captures. About 1.4 % of frames had a bad FCS
and some segments were missed; `tools/wifi_pcap_decode.py` drops the former and marks
the gaps. The capture started after the app had connected, so the BLE and init steps
are not in it.

**Polling.** Camera Remote reads `D212` every 0.2–3 s and `0x902B` (22 times in
2 min). The event socket 55741 carries events around captures.

**`0x902B` lists the remote controls.** u32 count, then for each entry a u32 byte
length and a standard DevicePropDesc. This is how the app learns types, writability
and allowed values; GetDevicePropDesc itself answers IncompleteTransfer. In P mode
(camera dial) it listed:

| Property | Type | Access | Allowed values | Meaning |
| --- | --- | --- | --- | --- |
| `5010` ExposureBiasCompensation | u16 (used signed) | rw | −5000 … +5000 in 31 steps | EV × 1000: −5 to +5 EV in ⅓ steps |
| `D02A` | u32 | rw | 27 values | ISO; `0x80000000` set = Auto up to that ISO (400–6400); `0x40000000` = extended (L100, H25600, H51200); else 200–12800 |
| `5005` WhiteBalance | u16 | rw | 2, 4, 6, `0x8001–0x8003`, `0x8006`, `0x800A–0x800C` | 2 = Auto |
| `D001` | u16 | rw | 1–11 | film simulation |
| `5012` CaptureDelay | u16 | rw | 0, 2, 4 | self-timer? |
| `500C` FlashMode | u16 | rw | 2 | |
| `D17C` | u32 | rw | range 0 … `0x10090D07` | focus point (low two bytes) |
| `D245` | u8 | rw | 0–3 | unknown |
| `D246` | u8 | rw | 0, 1 | 0 = stills, 1 = movie |
| `D019` | u16 | ro | 0, 1 | unknown |

No aperture, shutter speed or program mode: the camera's dial was on P, which the
app cannot change (`500E` stays 2).

**What each action sent** (times from the start of the capture):

| Action in the app | Commands | Effect in `D212` / events |
| --- | --- | --- |
| Exposure compensation down | `0x902E`(0), six times | `5010`: +3.0 → +1.0 EV, ⅓ EV per call |
| ISO | `SetDevicePropValue D02A` = `0x80000C80`, then `0x80000640` | `D02A` follows |
| White balance | `SetDevicePropValue 5005` = `0x800A`, `0x8006`, then 2 | `5005` follows |
| Film simulation | `SetDevicePropValue D001` = 1 (u16) | `D001`: 5 → 1 |
| Tap the preview | `0x9026`(`0x10090505`); later `0x9027`, then `0x9026`(`0x10090305`) | `D17C` takes the value, `D209` → 1; event `0xC005`; after `0x9027` `D209` → 0 |
| Take a photo | `InitiateCapture` (`0x100E`, params 0, 0; works although not in DeviceInfo), then `0x9022` | events `0xC004`(tid), `0xC001`(tid, tid, `0xB362`), `CaptureComplete`(tid); `D229` 0x561 → 0x560; `D209` → 0 |
| Movie mode | `SetDevicePropValue D246` = 1 (u8) | `D246` → 1, `5010` → 0 |
| Record a video | `0x9020`(0, 0) … `0x9021`(tid of the `0x9020`) | `0xC004`(tid) at the start, `CaptureComplete`(tid) at the end |
| Gallery | `TerminateOpenCapture`(tid of InitiateOpenCapture), `DF00` = 6, `DF01` = 11, `DF25` | as in "Gallery" above |
| Back to remote | `DF00` = 6, `DF01` = 5, `DF24` = `0x2000C`, `InitiateOpenCapture`, `D246` = 0 | |

Event parameters carry the transaction ID of the command that caused them (as with
PTP's CaptureComplete). **Focus point:** byte 1 is the column (0–13) and byte 0 the
row (0–7) of a grid over the visible picture (the 16:9 area inside the letterboxed
640×480 live view); the upper half (`0x1009`) is sent back unchanged. Confirmed from
this app by tapping the four corners (2026-10-20). Whether `0x902E` with another
parameter steps upwards is unconfirmed.

## Remote settings checked against the photos (2026-10-20)

`fxctl wifi remote-test` changes one setting (or the focus point) per photo, then
reads each photo's EXIF and Fujifilm maker notes back (first 256 KB, in gallery
mode). Two runs, 86 trials; reports in `captures/wifi/remote-test*/` (not committed:
the maker notes hold serial numbers).

- **Busy after a change.** Right after a setting change or a photo, InitiateCapture
  answers **DeviceBusy (`0x2019`)** for up to a few seconds. Retrying every 0.3 s
  works (`fx-session` retries for up to 8 s).
- **ISO (`D02A`)**: 200, 800 and 3200 match EXIF ISO; Auto up to 1600 gave ISO 1600.
- **Exposure compensation (`5010`)**: a direct SetDevicePropValue is refused with
  **IncompleteTransfer (`0x2007`)** and the photo keeps the old bias. The official
  app uses `0x902E` instead (param 0 = −⅓ EV); the step up is not known yet.
- **White balance (`5005`)** → maker note `0x1002`:

| `5005` | `0x1002` | Name |
| --- | --- | --- |
| 2 | 0 | Auto |
| 4 | `0x100` | Daylight |
| 6 | `0x400` | Incandescent |
| `0x8001` / `0x8002` / `0x8003` | `0x300` / `0x301` / `0x302` | Fluorescent 1 / 2 / 3 |
| `0x8006` | `0x200` | Shade |
| `0x800A` | `0x600` | Underwater |
| `0x800B` | `0xFF0` | Colour temperature |
| `0x800C` | `0xF00` | Custom |

- **Film simulation (`D001`)** → maker notes `0x1401` (film mode) or, for
  monochrome, `0x1003`. libgphoto2's numbering does **not** match the X-T200:

| `D001` | Maker note | Name |
| --- | --- | --- |
| 1 | `0x1401` = 0 | PROVIA / Standard |
| 2 | `0x1401` = `0x200` | Velvia / Vivid |
| 3 | `0x1401` = `0x120` | ASTIA / Soft |
| 4 | `0x1003` = `0x300` | Monochrome |
| 5 | `0x1003` = `0x310` | Sepia |
| 6 | `0x1401` = `0x501` | PRO Neg. Hi |
| 7 | `0x1401` = `0x500` | PRO Neg. Std |
| 8 | `0x1003` = `0x302` | Monochrome + Ye |
| 9 | `0x1003` = `0x301` | Monochrome + R |
| 10 | `0x1003` = `0x303` | Monochrome + G |
| 11 | `0x1401` = `0x600` | Classic Chrome |

  (Maker-note values read with the meanings in ExifTool's published Fujifilm tag
  table; the names agree with how the live view looked.)
- **Focus point (`D17C`)**, photo position from maker note `0x1023` (px on
  6000 × 3376):
  - Points are **1-based**: column 0 or row 0 is rejected and the camera resets to
    the centre (7, 4); column 14 wrapped to 1; row 8 gave 0.
  - Columns 4–10 on row 4 sit **404 px apart, centred** (column 7 at 2996 px);
    rows 1–4 on column 7 sit **400 px apart** (row 1 at 485, row 4 at 1680), and
    (1, 1) focused at 562, 485. So the 13 × 7 grid covers about 81 % × 83 % of the
    picture, centred.
  - Rows 5 and 6 focused one row lower than that spacing predicts (2468, 2869), and
    columns 1–3 and 11–13 on row 4 and the corners (13, 1), (1, 7), (13, 7) produced
    photos focused at the exact image centre (3003, 1688) although the camera kept
    the point and reported focus. The scene there was a plain wall; a sweep over a
    textured target should tell whether the camera falls back to the centre when
    contrast detection finds nothing.

## Speed and resized images (2026-10-18)

`fxctl --wifi bench 1` on a 7.05 MB JPEG; link: channel 6, signal −51 dBm, PHY
rx 65 / tx 26 Mbit/s (802.11n, one stream):

| Method | Throughput | Per request |
| --- | --- | --- |
| GetObject | 4.6 MB/s | 1.54 s |
| GetPartialObject 64 KiB | 0.57 MB/s | 114 ms |
| GetPartialObject 256 KiB | 1.78 MB/s | 147 ms |
| GetPartialObject 1 MiB (libfuji's size) | 3.59 MB/s | 281 ms |
| GetPartialObject 4 MiB | **5.07 MB/s** | 696 ms |

Each request costs ~100 ms on the camera; with large requests the link is
saturated (typical TCP goodput of a 65 Mbit/s 1×1 link). One session and one
transaction at a time, so parallel downloads are not possible. A full import
measured 4.4 MB/s.

**Camera-side resize** (`fxctl --wifi resize-test 1`): writing `0xD226`
(FujiCompressSmall) = 1 makes GetObject return a **2048×1152 JPEG of 530,691 bytes in
0.11 s** instead of 6000×3376 / 7,054,403 bytes in 1.53 s. While it is set,
ObjectInfo reports the resized byte size but the original dimensions. Writing 2
restores originals. Direct reads of `0xD226` return junk (`18 f0`).

**Bluetooth after a session:** for a while after a Wi-Fi session, and after the
camera's auto power-off, the camera does not advertise; connecting then fails
with "device not found" until it does.

## Still to capture

- [x] Init request layout (cap-wifi-20261017-init; matches libfuji)
- [x] Random GUID accepted? **No**: InitFail 0x201D; libfuji's GUID is required
- [ ] Confirm that GUID against the official app (monitor-mode capture)
- [x] After the ack: OpenSession (tid 1), no OK prompt, GetDeviceInfo, CloseSession
- [x] Object listing and download over Wi-Fi (function `03`)
- [x] Live view (function `04`): 640×480 JPEG at ~30 fps on 55742
- [x] Remote shooting over Wi-Fi: shutter, exposure properties, what flows on 55741
  (cap-wifi-20261020-app, in P mode)
- [ ] Remote controls in A, S and M modes (aperture, shutter speed in `0x902B`?)
- [ ] `0x902E` upward step; focus point corners; `D245`, `D019`, `0x9022`
- [x] Download speed: link-limited at ~4.5–5 MB/s with ≥4 MiB requests
- [x] Camera-side resize over Wi-Fi: 0xD226 = 1 → 2048×1152
- [ ] Are RAF files visible over Wi-Fi?
- [ ] When ports 55741/55742 open, and what flows on them
- [x] AP channel and band: 2.4 GHz channel 6
- [ ] How long the camera keeps the AP up without a client
