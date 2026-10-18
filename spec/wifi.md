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
- [ ] Remote shooting over Wi-Fi: shutter, exposure properties, what flows on 55741
- [x] Download speed: link-limited at ~4.5–5 MB/s with ≥4 MiB requests
- [x] Camera-side resize over Wi-Fi: 0xD226 = 1 → 2048×1152
- [ ] Are RAF files visible over Wi-Fi?
- [ ] When ports 55741/55742 open, and what flows on them
- [x] AP channel and band: 2.4 GHz channel 6
- [ ] How long the camera keeps the AP up without a client
