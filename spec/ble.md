# Bluetooth LE (plan §10.4)

Facts observed on the X-T200. UUID tables live in `gatt.yaml`; this file holds the
observations behind them. **Never record pairing tokens, addresses or other
per-camera values here.** Describe their shape instead.

## Captures

| ID | Date | What | Camera state |
| --- | --- | --- | --- |
| cap-ble-20261017-scan | 2026-10-17 | `fxctl ble scan` (8 s), run twice | Bluetooth SETTINGS → PAIRING REGISTRATION |
| cap-ble-20261017-gatt | 2026-10-17 | `fxctl ble gatt --no-read` | Same session, connected without pairing |
| cap-ble-20261017-read | 2026-10-17 | `fxctl ble gatt` with reads | Fresh PAIRING REGISTRATION, not paired |
| cap-ble-20261017-read2 | 2026-10-17 | `fxctl ble gatt` with reads, SIG characteristics first | Not paired |
| cap-ble-20261017-functions | 2026-10-17 | Second snoop log: re-pair, time sync, "Live view shooting" (focus and shutter over Wi-Fi), two failed "Import images selected on app" | 20:56–21:02 |
| cap-ble-20261017-import | 2026-10-17 | Third snoop log: "Import images selected on app" from the home screen; 2 of 291 images imported (screenshots at 21:28) | 21:27:22–21:27:58 |
| fxctl-20261017-pair | 2026-10-17 | `fxctl ble pair` with request-driven time sync; camera screen photographed | PAIRING REGISTRATION → "PAIRING COMPLETE" |
| cap-ble-20261017-app | 2026-10-17 | Android HCI snoop log: FUJIFILM Camera Remote pairing, then live view, remote shutter and Wi-Fi transfer | Two connections: 20:40:14–20:41:11 and 20:42:20–20:42:55 |

Raw files: `captures/ble/adv/pairing.json`, `captures/ble/gatt/map-noread.json`,
`captures/ble/gatt/map-read.json`, `captures/ble/gatt/map-read2.json`,
`captures/ble/pairing/btsnoop_hci.log`, `captures/ble/functions/btsnoop_hci.log`,
`captures/ble/session3/btsnoop_hci.log` (all git-ignored). Decode the snoop log with
`python3 -I tools/btsnoop_decode.py <log> spec/gatt.yaml <camera address>`.

## Advertising

| Fact | Value | Source |
| --- | --- | --- |
| Manufacturer company ID | 0x04D8 (FUJIFILM) | cap-ble-20261017-scan |
| Manufacturer payload length (pairing registration) | 5 bytes | cap-ble-20261017-scan |
| Payload byte 0 (pairing registration) | `0x02` | cap-ble-20261017-scan; matches the plan §10.4 "type byte" hint |
| Payload bytes 1–4 | Identical across two scans in the same session. They look like the plan's 4-byte pairing token; whether they change between sessions is unconfirmed | cap-ble-20261017-scan |
| Advertised service UUID | `117c4142-edd4-4c77-8696-dd18eebb770a` | cap-ble-20261017-scan |
| Device name | `NNNNX-T200-NNNN` (same 4 digits twice), identical in BlueZ's Name and Alias, so it is the advertised name itself | cap-ble-20261017-scan, BlueZ properties |

## GATT map

All eight libfuji UUIDs (plan §3) are **services**. Listed in attribute order:

| Service | Chars | Flags | Notes |
| --- | --- | --- | --- |
| 0x1800 Generic Access | 3 | DeviceName r/w, Appearance r/w, 0x2A04 r | standard |
| 0x1801 Generic Attribute | 1 | ServiceChanged indicate | standard |
| `117c4142…` FujiAdvertisedService | 4 | read | the advertised UUID |
| `15ca59fe…` FujiLensFirmware | 2 | read | |
| `91f1de68…` FujiLegacyPairing | 6 | 5 write, 1 read/write (`7ede1988…`) | **legacy pairing flow** |
| `4e941240…` FujiWifiCredentials | 3 | read | read only after pairing? (to test) |
| `4c0020fe…` FujiNotifications | 6 | 3 read+indicate, 2 read+notify, 1 read | all notifying ones have a CCCD (0x2902) |
| `6514eb81…` FujiShutter | 6 | write | |
| `e872b11f…` FujiTime | 1 | write | |
| `3b46ec2b…` FujiGeotag | 1 | write | |
| 0x180A Device Information | 6 | read | standard; firmware revision should read 1.16 |

## Unregistered access (cap-ble-20261017-read)

| Fact | Value |
| --- | --- |
| Connection timing | Link up after 8.4 s; services resolved 4.7 s later (GATT cache from the earlier dump) |
| GAP DeviceName (0x2A00) | `X-T200` + NUL terminator (`58 2d 54 32 30 30 00`); differs from the advertised name |
| GAP Appearance (0x2A01) | `0x0000` (unknown) |
| GAP Peripheral Preferred Connection Parameters (0x2A04) | `ff ff ff ff 00 00 ff ff`: intervals and supervision timeout "no preference" (0xFFFF), latency 0. bluetoothd logs "Invalid Connection Parameters values" for this; harmless |
| First vendor read (`FujiAdv_9c72`) | **ATT error 0x0E UnlikelyError**, then the camera **closes the link**. Every later read failed with "Not connected" |
| Device Information (0x180A) | Readable unpaired (cap-ble-20261017-read2), see below |

### Device Information (cap-ble-20261017-read2)

Every value is a **fixed 30-byte ASCII string, NUL-padded**.

| Characteristic | Value | Notes |
| --- | --- | --- |
| Manufacturer Name (0x2A29) | `FUJIFILM` | |
| Model Number (0x2A24) | **`FUJIFILM X-A5`** | Not the X-T200. Fuji reuses the X-A5's Bluetooth firmware, so don't identify the body from this field; use the GAP Device Name (`X-T200`). Recorded in `fx-model` |
| Serial Number (0x2A25) | 4 ASCII digits | The same digits as in the advertised name `NNNNX-T200-NNNN` (value not recorded) |
| Hardware Revision (0x2A27) | `1.0` | |
| Firmware Revision (0x2A26) | `1.16` | **Confirms firmware 1.16** (plan §10.1) |
| Software Revision (0x2A28) | `1.16` | |

**Interpretation (to confirm):** the camera serves only the standard services to a
client that hasn't completed registration, and treats a vendor read as a reason to
disconnect. So the pairing writes (`FujiLegacyPairing`) must come first in a
connection, before any vendor read.

**Connections per registration session:** in the first session, the `--no-read`
dump connected, and the next attempt reached the link layer but never finished
service discovery. After restarting PAIRING REGISTRATION, a connection succeeded
again. That suggests one unregistered connection per registration session (or a
cool-down); not yet confirmed.

## Official app protocol (cap-ble-20261017-app)

The phone did a full GATT discovery on each connection (no cached handles).
Both connections then ran the same opening sequence. **Every value below was seen
in the capture**; per-camera values (token, serial, location, phone name) are
described by shape only.

### Pairing token comes from the advertisement

In PAIRING REGISTRATION, the camera advertises manufacturer data
`d8 04 | 02 | TT TT TT TT` (company 0x04D8 little-endian, type byte `0x02`, 4-byte
token). Once paired, the camera's advertisements carry **no manufacturer data**.
The phone wrote exactly those 4 token bytes to `FujiPairingToken`, and wrote the
**same token again on its second connection**, so the client stores the token and
presents it on every connection. **The token is new for every pairing
registration**: the re-pairing in cap-ble-20261017-functions used a different one.
This is the "legacy pairing" flow. None of the app's working connections use LE
pairing (SMP) or encryption.

**SMP is not the way in.** At 20:56:59 (cap-ble-20261017-functions) the phone
started LE pairing on its own. The camera answered as *NoInputNoOutput, no bonding,
no key distribution* (`PairingRsp 03 00 04 10 00 00`), completed Just Works,
allowed encryption, and then **terminated the link after 10 s** (reason 0x13)
without the token exchange. Clients must not start SMP.

### Opening sequence (both connections)

| # | Op | Characteristic | Value |
| --- | --- | --- | --- |
| 1 | MTU exchange | | camera asks 515, phone answers 517 |
| 2 | write req | `FujiPairingToken` | the 4 token bytes |
| 3 | write req | `FujiPairingClientName` | ASCII client name + NUL: the phone model plus `-NN`, where the 2 digits change at each pairing (`…-33`, then `…-88` after re-pairing; app screenshots, 2026-10-17) |
| 4 | write req | `FujiPairing_eb41` | `02 00` |
| 5 | read | DeviceName, SerialNumber | `X-T200`, 4 digits |
| 6 | write req | `FujiPairingClientName` | same name again |
| 7 | read | `FujiWifiSsid` | `FUJIFILM-X-T200-NNNN`, 30-byte NUL-padded |
| 8 | read | `FujiWifi_bd45`, `FujiWifi_8814` | `00 00`; `01 00` then `02 00` next session |
| 9 | read | FirmwareRevision, `FujiLensNameVersion`, `FujiLensVersion` | `1.16`; lens strings (NUL-terminated, junk after) |
| 10 | read | `FujiAdv_9c72`, `FujiAdv_4bf1`, `FujiPairing_7ede`, `FujiNotify_34d8`, `FujiAdv_cae8`, `FujiAdv_3893` | `00 00`; 4 bytes that change every connection; `00 00`; `01 00`; `00`; `02 00` |
| 11 | CCCD writes, in this order | `FujiFunctionStatus` (indicate `02 00`), `FujiNotify_bd17` (indicate), `FujiTimeRequest` (notify `01 00`), `FujiGeotagRequest` (notify), `FujiNotify_049e` (indicate) | camera then notifies `01 00` on `FujiTimeRequest` (and `FujiGeotagRequest`) when it wants them |
| 12 | write req | `FujiTimeSet` | **in answer to each `FujiTimeRequest`**, 3–6 ms later: current local time (see below) |
| 13 | write req | `FujiGeotagSet` | in answer to `FujiGeotagRequest`: current location fix (see below) |

**The camera asks; the client answers.** Every `FujiTimeSet` in the captures follows
a `FujiTimeRequest` notification (20:40:26, 20:40:32, 20:42:33, 21:01:48, 21:02:01).
In the 21:27 session the camera sent no request and the app wrote no time. Writing
the time **without** subscribing first was tried by `fxctl ble pair` on 2026-10-17:
the write was accepted, but the camera's pairing screen reported that setting the
date/time failed. So during pairing the camera expects its own request to be
answered.

**Confirmed with `fxctl` (fxctl-20261017-pair).** Subscribing in the app's order,
the camera sent **two** `FujiTimeRequest`s, and `fxctl` answered each one with
`FujiTimeSet`. The camera screen then showed:

```
PAIRING REGISTRATION
<client name>
PAIRING COMPLETE
2026.10.17  9:51 PM
SET DATE/TIME FROM SMARTPHONE?
OK SET   BACK CANCEL
```

So the camera displays the client name we sent, shows the time received in answer
to its request, and **asks the user to confirm it** (OK). The earlier unprompted
write produced a "date/time setting failed" message instead. Pairing, the token,
the client name and request-driven time sync are all reproduced independently of
the official app.

After step 2, the vendor reads that failed for the unregistered laptop
(ATT 0x0E + disconnect) succeed, which confirms the token write is what
registers a client.

### Keep-alive

While connected the app reads **SerialNumber every 5 s**.

### Payload formats

**`FujiTimeSet`, 7 bytes, local time.** Example: `ea 07 0a 11 14 28 1a` =
2026-10-17 20:40:26 (matches the phone's clock, IST).

| Bytes | Field |
| --- | --- |
| 0–1 | year, u16 LE |
| 2 | month (1–12) |
| 3 | day |
| 4 | hour |
| 5 | minute |
| 6 | second |

**`FujiGeotagSet`, 23 bytes.**

| Bytes | Field | Notes |
| --- | --- | --- |
| 0–3 | latitude, i32 LE, degrees × 10⁷ | |
| 4–7 | longitude, i32 LE, degrees × 10⁷ | |
| 8–11 | altitude, i32 LE, metres | ~200 m in both writes |
| 12–15 | u32 LE, unknown | `1` in the first write, `0` in the second |
| 16–22 | date-time of the fix, same 7-byte layout as `FujiTimeSet` but **UTC** | 5 h 30 min behind the time writes |

### App functions (Camera Remote home screen, X-T200)

"Import images selected on camera", "Live view shooting", "Import images selected
on app", "Remote Release" (greyed out in the screenshots), and an "Auto-Transfer"
switch (ON).

### Function requests

The app asks for a Wi-Fi function by writing a code to `FujiFunctionRequest`. The
camera brings up its AP and indicates `01 00` on `FujiFunctionStatus`. The app then
drops Bluetooth (about 20 s later) and continues over Wi-Fi.

| Code | Function | Evidence |
| --- | --- | --- |
| `04 00` | **Live view shooting** | **Confirmed**: cap-ble-20261017-functions, 21:02:24 (status `01` after 2.7 s; BLE dropped 21:02:45). Also 20:40:47 and 20:42:34 in cap-ble-20261017-app, where live view was used |
| `03 00` | **Import images selected on app** (browse and import) | **Confirmed**: cap-ble-20261017-import, 21:27:42 (status `01` after 2.6 s; BLE dropped 21:27:58; app screenshots at 21:28 show browsing and importing over Wi-Fi). Also 20:41:02 in cap-ble-20261017-app |

In cap-ble-20261017-functions, "Import images selected on app" was tapped twice
**after** the phone had left Bluetooth for live view. No `03 00` request appeared,
and the import failed both times. So the app likely needs a fresh BLE function
request to switch the camera from live view to transfer. Starting the import fresh
from the home screen (cap-ble-20261017-import) sent `03 00` and worked.

That connection skipped the time and geotag writes; the app seems to send them
only when it has not synced recently.

`FujiShutter_7fcf` = `01 00` then `00 00` 0.5 s apart (cap-ble-20261017-app,
20:40:59), with `FujiFunctionStatus` → `00 00`, still looks like a press and
release ("Remote Release"). Unconfirmed: Remote Release was greyed out in the later
screenshots.

**The camera's Wi-Fi AP is open.** No password was read over BLE, and the phone
joined `FUJIFILM-X-T200-NNNN` without one (Chris, 2026-10-17). The SSID from
`FujiWifiSsid` is all a client needs. `FujiWifi_bd45` = `00 00` may be the security
type ("none"); unconfirmed.

**Pairing flow: legacy.** `91f1de68…` is present and the secure-pairing service
`123d8f06…` is absent (answers the plan §12 open question).

Characteristic UUIDs are in `gatt.yaml` under `fuji_characteristics`; those whose
role is still unknown keep placeholder names `<service>_<first 4 hex>`.

## Still to capture

- [x] `fxctl ble gatt` with reads: GAP reads work unpaired; vendor reads get 0x0E and a disconnect
- [x] Device Information values: firmware 1.16 confirmed; model number reads `FUJIFILM X-A5`
- [ ] Advertising with Bluetooth on but **not** in pairing registration, and when already paired: does byte 0 change, and does the payload disappear?
- [x] Pairing registration in a fresh session: the token differed from the earlier laptop scan, so it is generated per registration
- [ ] One unregistered connection per PAIRING REGISTRATION session? Connect twice in a row in one fresh session with `--no-read`
- [ ] The PAIRING REGISTRATION screen shows a QR code next to "USE LATEST FUJIFILM Camera Remote APP". Contents unknown: probably an app download link, but check whether it carries pairing data (a token, address or SSID)
- [x] Official app (HCI snoop log): token and client-name characteristics, time and geotag formats (cap-ble-20261017-app)
- [x] `FujiFunctionRequest` `04` = Live view shooting
- [x] `FujiFunctionRequest` `03` = Import images selected on app (cap-ble-20261017-import)
- [x] Pairing and time sync from the laptop: "PAIRING COMPLETE" + "SET DATE/TIME FROM SMARTPHONE?" (fxctl-20261017-pair)
- [ ] `FujiGeotagRequest`: confirm the camera accepts `fxctl ble sync --lat --lon` (check a new photo's EXIF GPS)
- [ ] `FujiShutter_7fcf`: capture one "Remote Release" press (why was it greyed out?)
- [x] Does the camera's Wi-Fi network have a password? No: open network
- [ ] `FujiPairing_eb41` = `02 00`: meaning? (Android client? protocol version?)
- [ ] Geotag bytes 12–15 (`1` then `0`)
