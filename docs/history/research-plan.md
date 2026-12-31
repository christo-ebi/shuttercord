# X-T200 Companion App — Research & Plan

> **Historical document, not kept up to date.** See [History](README.md) and the current
> [documentation](../README.md).

*As of 17 Oct 2026 · Chris*

An open alternative to FUJIFILM Camera Remote for the **X-T200**: a Linux desktop app and an Android app that share one Rust core, talking to the camera over **USB, Bluetooth LE and Wi-Fi**.

---

## 1. Key findings

- **The X-T200's official app is FUJIFILM Camera Remote, not XApp.** Fujifilm's XApp chart doesn't list the X-T200. Its compatibility page lists only Camera Remote, PC AutoSave and two RAW converters. Camera Remote lists the X-T200 as supporting all 8 of its functions.
- **All three links are needed for parity.** USB and Bluetooth cover file transfer, webcam and remote shutter. Wi-Fi adds live-view remote shooting and wireless browsing.
- **Bluetooth LE is a control plane, not a data plane.** It handles pairing, time/location sync, the remote shutter, and waking the camera's Wi-Fi (SSID + password are handed over GATT). Live view, browsing and transfers then run as PTP/IP over the camera's own Wi-Fi network.
- **The X-T200's USB is limited.** USB MODE offers only USB CARD READER (standard PTP), USB WEBCAM (standard UVC) and OFF. There is no USB tether, no RAW conversion and no backup/restore over USB on this model.
- **The camera asks for OK at every Wi-Fi connect** (confirmed on Chris's camera). Unattended transfers aren't possible over this path, so the app shows a "Press OK on the camera" prompt and keeps the session alive after that one press.
- **Fujifilm's official SDK doesn't help.** It's Windows/macOS only, and its model list (X-T3, X-T4, X-Pro3, GFX) excludes the X-T200.
- **Approach: clean room against Fujifilm.** No Fujifilm source, decompiled app or firmware is ever looked at. Open-source projects built by black-box reverse engineering (libfuji, furble, fudge) are used as references, with their licences honoured, and every fact is confirmed on the real camera.
- **Shape:** a pure-Rust core shared by a Linux desktop app (**iced**) and an Android app. Kotlin owns only what Android forces it to own: permissions, the USB fd, the Wi-Fi network request, BLE, the camera/preview surfaces and UI.

---

## 2. Clean-room policy

**The wall is around Fujifilm's code.** Everything on the other side of it is fine to use.

| Allowed | Not allowed |
| --- | --- |
| Observing the X-T200 and the official Camera Remote app as black boxes (USB/BLE/Wi-Fi captures, screen recordings) | Decompiling or disassembling the Camera Remote APK, XApp or any Fujifilm desktop software |
| Open-source projects built by black-box methods: libfuji (MIT), libpict (Apache-2.0), fp (MIT), furble (MIT), fudge, fuji-bridge (MIT), vcam (LGPL-2.1, kept as a separate test tool) | Disassembling camera firmware (`FWUP*.DAT`) |
| Public standards: ISO 15740 (PTP), CIPA DC-005 (PTP/IP), USB Video Class, Bluetooth Core/GATT, Bluetooth SIG assigned numbers | Fujifilm Camera Control SDK headers, docs or binaries (licence terms not public; also not needed) |
| Fujifilm's public manuals and support pages | Committing any Fujifilm binary to the repo |

Practices:

- **Licences.** Port libfuji's logic to Rust with MIT attribution (keep its copyright notice in `THIRD_PARTY.md`). libpict is Apache-2.0: keep its NOTICE if any of its code is ported. vcam stays an external LGPL process, never linked.
- **Provenance check.** fudge's module tree states a black-box-only rule (packet captures + screen recordings, no decompiled code), and furble was built from Android HCI snoop logs. libfuji's README doesn't state its method explicitly, so ask its author or read its history before treating it as clean; until then, treat a libfuji fact as a hint that your own capture must confirm.
- **Spec as the record.** Every protocol fact in `spec/` cites its source: a capture ID from your corpus, and the open-source reference it matched, if any. Nothing goes into the code without a spec line.
- **Black-box method for anything new** (as fudge documents it): screen-record the official app, pull the btsnoop log or Wi-Fi capture, align packets with button presses.

---

## 3. What the X-T200 exposes

| Link | Camera mode | Protocol | What it gives you | Notes |
| --- | --- | --- | --- | --- |
| Bluetooth LE | Bluetooth SETTINGS → PAIRING REGISTRATION | Vendor GATT services | Pairing, client name, time + location sync, remote shutter (half/full press), Wi-Fi wake + credentials, auto-transfer trigger, lens/firmware info | Per libfuji: Fujifilm company ID 0x04D8 in manufacturer data; legacy (4-byte token) and secure (bonded) pairing variants |
| Wi-Fi (camera AP) | WIRELESS COMMUNICATION, or Bluetooth handover | Fuji-flavoured PTP/IP | Remote shooting with live view, exposure settings, browse + download JPEG/MOV, resize for smartphone | Per libfuji: camera at 192.168.0.1; commands on TCP 55740, events 55741, MJPEG live view 55742; ISO init handshake then USB-style PTP containers. SSID `FUJIFILM-*`. OK press on every connect |
| Wi-Fi (home network) | PC AUTO SAVE | HTTP-like discovery, then PTP/IP | Push of new images to a registered PC | Per libfuji: discovery on 51540–51542. Removed from newer bodies in 2022; still on the X-T200 |
| USB-C | USB CARD READER | Standard PTP (ISO 15740), VID 0x04CB | List, download, delete files | No remote control in this mode |
| USB-C | USB WEBCAM | UVC | Camera as a webcam | Linux `uvcvideo` handles it natively; many camera functions are disabled |

### Known BLE services (from libfuji, to confirm on the X-T200)

| Purpose | Service UUID |
| --- | --- |
| Legacy pairing (token + client name) | `91f1de68-dff6-466e-8b65-ff13b0f16fb8` |
| Secure pairing status | `123d8f06-62a1-4935-9322-833c531ee225` |
| Notifications / subscriptions (incl. Wi-Fi ready, geotag request) | `4c0020fe-f3b6-40de-acc9-77d129067b14` |
| Wi-Fi SSID / password and other notifications | `4e941240-d01d-46b9-a5ea-67636806830b` |
| Shutter (release / press / focus) and Wi-Fi trigger | `6514eb81-4e8f-458d-aa2a-e691336cdfac` |
| Geotag write | `3b46ec2b-48ba-41fd-b1b8-ed860b60d22b` |
| Time write | `e872b11f-d526-4ae1-9bb4-89a99d48fa59` |
| Lens name / firmware | `15ca59fe-620c-464d-a987-223fab660cde` |

---

## 4. Feature parity map

| # | Camera Remote feature | Transport | Open reference | Status |
| --- | --- | --- | --- | --- |
| 1 | Transfer images and movies to phone | BLE wake → Wi-Fi PTP/IP | libfuji download + remote-image-viewer mode | Known; confirm by capture |
| 2 | Browse the camera from phone | Wi-Fi PTP/IP | libfuji object handles + thumbnails | Known; confirm by capture |
| 3 | Download location data to camera | BLE (geotag service, written when the camera asks) | libfuji geotag struct (lat/lon/alt int32 + time) | Known; confirm by capture |
| 4 | Remote shooting | Wi-Fi: open-capture, MJPEG live view, device properties | libfuji live view (still being refined upstream) | Partly known; capture early |
| 5 | Easy transfer (auto-tag + seamless transfer) | BLE notification → Wi-Fi handover | libfuji BLE → Wi-Fi handover | Trigger semantics need captures |
| 6 | Sync date/time and location | BLE | libfuji time write on notification | Known; confirm by capture |
| 7 | Firmware update via phone | — | — | **Parked** (see §11) |
| 8 | Bluetooth remote shutter | BLE shutter characteristic | libfuji + furble (X-T200 confirmed by furble) | Known |

Beyond parity, cheap extras on both platforms: USB card-reader import, **USB webcam with an in-app live preview**, and a PC AutoSave receiver on Linux.

---

## 5. Prior art

| Project | What it is | Use for us | Licence |
| --- | --- | --- | --- |
| [libfuji](https://github.com/petabyt/libfuji) | ~5k lines of C: Fuji PTP/IP, BLE pairing (legacy + secure), PC AutoSave discovery, USB modes | Primary reference: GATT layout, packet structs, setup sequences, opcode/property table; differential-test oracle | MIT |
| [libpict](https://github.com/petabyt/libpict) | Generic PTP + PTP/IP library | Container format and transaction model (also in the ISO standard) | Apache-2.0 |
| [fudge](https://github.com/petabyt/fudge) | Android app (Compose) loading device modules via the libpak runtime | UX reference; CompanionDeviceManager connection without location permission | See repo |
| [fp](https://github.com/petabyt/fp) | Fuji film-simulation profile parser | Not needed: the X-T200 has no USB RAW conversion | MIT |
| [furble](https://github.com/gkoh/furble) | ESP32 BLE remote shutter + GPS | Independent confirmation of BLE shutter/pairing on the X-T200 | MIT |
| [vcam](https://github.com/petabyt/vcam) | PTP responder emulating cameras over USB and Wi-Fi | CI emulator, run as a separate process | LGPL-2.1 |
| [fuji-bridge](https://github.com/Th0rgal/fuji-bridge) | iOS/macOS import over USB and Wi-Fi with BLE wake | Second reference for Wi-Fi import quirks | MIT |
| [libgphoto2](https://github.com/gphoto/libgphoto2) | Generic camera library | Card-reader mode reference trace; Fuji property names | LGPL-2.1 (reference only) |

---

## 6. Official Fujifilm SDK

Not usable, and kept out of the project entirely:

- **OS:** Windows 7–10 and macOS 10.12–11 only.
- **Models:** X-T3, X-T4, X-Pro3, GFX 50S/50R/100/100S at launch. The X-T200 has never been listed.
- **Scope:** USB and TCP/IP over an access point; auto-transfer and basic remote control.
- **Access:** via a separate SDK site after contacting Fujifilm; terms not public.

---

## 7. Architecture

One Rust workspace owns every byte on the wire. Each platform supplies only the I/O handles the OS won't let Rust open itself.

```mermaid
flowchart TB
  subgraph Apps
    L["Linux desktop app (iced) + fxctl CLI"]
    A["Android app (Kotlin + Compose)"]
  end
  subgraph Core["Shared Rust core"]
    S[fx-session<br/>state machines]
    M[fx-model<br/>X-T200 capabilities]
    ST[fx-store<br/>pairings, settings]
    P[fx-proto<br/>codecs, no I/O]
    U[fx-uvc<br/>userspace UVC]
    T{{"Seam: PtpTransport · BleLink · NetBinder"}}
  end
  L -->|Rust calls| Core
  A -->|fx-ffi via UniFFI| Core
  Core --> LI["Linux I/O (Rust): nusb · tokio · bluer · zbus/NetworkManager · v4l"]
  Core --> AI["Android I/O (Kotlin): UsbManager fd · BluetoothGatt + CDM · WifiNetworkSpecifier · bindSocket"]
  LI --> CAM[("FUJIFILM X-T200<br/>USB-C · BLE · Wi-Fi AP")]
  AI --> CAM
```

**The rule that makes sharing work:** protocol and session logic never touch a socket, fd or GATT object directly. They use three async traits:

- `PtpTransport`: bulk in/out.
- `BleLink`: read, write and subscribe by UUID.
- `NetBinder`: "give me a socket routed over the camera's Wi-Fi".

Linux implements all three in Rust. Android implements `BleLink` and `NetBinder` in Kotlin and passes them in as UniFFI foreign traits.

| Crate | Responsibility | Key deps | Platforms |
| --- | --- | --- | --- |
| `fx-proto` | Pure codecs, no I/O: PTP containers, PTP/IP packets incl. Fuji init, opcode/property tables generated from `spec/`, BLE payloads (time, geotag, shutter, pairing), MJPEG frame splitter | `zerocopy` or `binrw` | All; fuzzed |
| `fx-transport` | The three traits + Rust impls: USB PTP over bulk endpoints, PTP/IP over TCP | `nusb` 0.2 (`Device::from_fd` on Android), `tokio` | All |
| `fx-ble-bluez` | `BleLink` for Linux, incl. bonding via a BlueZ agent | `bluer` | Linux |
| `fx-session` | Pairing (legacy/secure), Wi-Fi handover, OK-prompt wait, remote mode, gallery, download queue, live view, event pump, geotag/time sync | `tokio`, `tracing` | All |
| `fx-model` | Per-model capability table (X-T200 first), property labels, quirk flags | `serde` | All |
| `fx-store` | Paired cameras (BT address, token, client name), settings, download history | `rusqlite` | All |
| `fx-uvc` | Userspace UVC host for webcam mode: descriptors, probe/commit, streaming, MJPEG frames for the live preview | `nusb` for bulk endpoints; `rusb` (libusb on the Android fd) if the endpoint is isochronous, since nusb 0.2 has no public isochronous API | Android (Linux uses `uvcvideo`) |
| `fx-ffi` | Async facade exported to Kotlin; foreign traits for `BleLink` / `NetBinder` | `uniffi` | Android |
| `fxctl` | CLI over the same facade: pair, shoot, ls, get, geotag, webcam | `clap` | Linux (dev tool) |
| `fx-desktop` | Linux GUI | `iced` | Linux |

**Port, don't wrap.** Write the Rust from libfuji's behaviour (with attribution) instead of linking its C. FFI-wrapping it would drag libpak's runtime model, C threading and a second build system into Android. Keep the spec-first habit: property codes, enums and the GATT layout live as YAML in `spec/`, and a build script generates the Rust tables.

---

## 8. Platform specifics

### Linux

- **USB:** nusb on usbfs. Ship a udev rule for VID 0x04CB so users don't need root. Stop `gvfs`/`gphoto2` volume monitors, which grab PTP cameras on GNOME.
- **Webcam + live preview:** in USB WEBCAM mode the kernel's `uvcvideo` exposes `/dev/videoN`. The app opens it with the `v4l` crate and shows a live preview in iced (MJPEG frames decoded to an image widget). No protocol work needed.
- **Bluetooth:** `bluer` over BlueZ D-Bus, with an agent for the secure-pairing bond. BlueZ merges scan filters across D-Bus clients, so post-filter on the 0x04D8 manufacturer ID.
- **Wi-Fi:** join `FUJIFILM-*` through NetworkManager D-Bus (`zbus`). Bind sockets to that interface with `SO_BINDTODEVICE` so the home connection stays up on a second adapter.
- **PC AutoSave:** discovery listener + responder, following libfuji's documented flow and confirmed by capture.

### Android

| Gate | Kotlin does | Hands Rust |
| --- | --- | --- |
| USB host permission | `UsbManager.requestPermission`, `openDevice` | `UsbDeviceConnection.getFileDescriptor()` dup'd → `nusb::Device::from_fd` |
| Wi-Fi to camera AP | `WifiNetworkSpecifier` (SSID/pass from BLE) + `requestNetwork` | A `Network`; Rust sockets bound via `NetBinder` → `Network.bindSocket(fd)`, so mobile data keeps working |
| BLE | `CompanionDeviceManager` association (avoids location permission, as fudge does), `BluetoothGatt` ops, bonding | `BleLink` implemented in Kotlin, exported through a UniFFI foreign trait |
| UVC webcam | USB permission for the webcam device; a `TextureView`/`SurfaceView` for the live preview. First check whether the phone already exposes it as an external camera in Camera2, and use that when it does | The fd → `fx-uvc` streams frames → JPEG bytes back to the preview |
| Background work | Foreground service for transfers and auto-geotag; `FusedLocationProvider`; MediaStore writes | Location fixes and a writable fd per downloaded file |

**Why Kotlin BLE instead of btleplug on Android:** btleplug's Android backend works (API 24+), but it has no bonding API. The X-T200's secure pairing needs a bond plus CompanionDeviceManager.

**Live preview** (both the Wi-Fi remote live view and the USB webcam): Rust splits the MJPEG stream into JPEG frames and sends bytes over a channel. The UI side decodes them (`ImageDecoder` on Android, iced's image widget on Linux). Decoding in Rust would double the copy across FFI.

**OK prompt:** `fx-session` exposes an `AwaitingCameraConfirmation` state with a timeout. Both UIs show "Press OK on the camera". After acceptance, keep-alives hold the session so one OK lasts the whole visit.

---

## 9. Roadmap

Build the core against the CLI on Linux first. Both apps start only once parity works from `fxctl`.

| Phase | Scope | Gate |
| --- | --- | --- |
| **0 · Capture, spec and scaffold** | Capture every Camera Remote feature on your X-T200 (§10). Write `spec/`. Cargo workspace; `fx-proto` codecs; fuzz targets | Every captured frame round-trips byte for byte |
| **1 · USB on Linux** | nusb transport; `fxctl ls / get / rm` in card-reader mode; udev rule; webcam detection + live preview via `uvcvideo` | Import a full card from the X-T200 on Linux |
| **2 · Bluetooth LE on Linux** | Pairing (legacy/secure, bluer agent), client name, saved token + address; time and location sync; remote shutter | Pair, sync the clock and fire the shutter from `fxctl` |
| **3 · Wi-Fi PTP/IP** | BLE → Wi-Fi handover; OK-prompt state; gallery, thumbnails, download queue, resize-for-phone; remote mode with live view, exposure properties, capture; event pump; PC AutoSave receiver | Parity features 1–6 and 8 work from `fxctl` |
| **4a · Linux desktop app** | iced over the shared facade; live view, gallery, import, geotag log; webcam live preview; PC AutoSave daemon | Daily driver on your laptop |
| **4b · Android app** | `fx-ffi` via UniFFI, `cargo-ndk`; Kotlin `BleLink`, `NetBinder`, USB fd handoff; `fx-uvc` webcam with live preview; Compose UI; foreground transfer service | Same features on two phone brands |
| **5 · Hardening and release** | Reconnect and resume after Wi-Fi drops; OEM phone test matrix; crash-free soak runs; Linux packages and Android store builds | Tagged release on both platforms |

Phases 4a and 4b run in parallel on the same facade. Size each phase once Phase 0 shows how much capture work the X-T200 needs.

---

## 10. Reverse-engineering plan

Work from the easiest protocol to the hardest: USB, then Bluetooth LE, then Wi-Fi. libfuji already documents most of the Fuji protocol, so each session mostly confirms that the X-T200 behaves the same and fills in its model-specific values.

### 10.1 Ground rules and safety

- **Clean room against Fujifilm.** Captures, screen recordings and the camera's responses only. Never decompile the Camera Remote APK, disassemble firmware, or commit Fujifilm binaries.
- **Read-only until a command is understood.** GetDeviceInfo, GetDevicePropDesc, GetObjectInfo, GATT reads and notification subscriptions are safe. Writes come only after they appear in a capture or in an open-source reference *and* you understand them.
- **Blocklist from day one**, enforced in the probe tool, not by memory:
  - PTP property 0xD17F `ResetSetting`.
  - Opcodes 0x900C / 0x900D / 0x901D (they write files to the SD card), except on a scratch card.
  - Any unknown vendor opcode with a data phase.
  - `DeleteObject` outside the scratch card.
- **Scratch card:** a spare SD card with a few dozen test shots (JPEG, RAF, a short MOV). Keep your real card out during experiments.
- **Note your settings first.** The X-T200 has no settings backup, so photograph the menus you care about before probing properties.
- **Battery full, firmware fixed.** Confirm firmware 1.16 and keep it for the whole corpus so captures stay comparable.
- **Keep the official app working.** Pairing the laptop may move the camera's pairing destination. Re-select the phone under SELECT PAIRING DESTINATION before each official-app capture.
- **Private data.** Captures contain your Bluetooth address, pairing token, Wi-Fi password and GPS fixes. Redact before anything leaves your machine.

### 10.2 Capture rig

One Linux laptop records everything: USB directly, Bluetooth through the phone's HCI log, and Wi-Fi through a second adapter in monitor mode.

```
 Android phone (Camera Remote, HCI snoop on) <──BLE / Wi-Fi──> FUJIFILM X-T200
        │ adb over USB              ┊ monitor-mode sniff         │      │
        ▼                           ▼                            ▼      ▼
 ┌──────────────────────────── Linux laptop ──────────────────────────────┐
 │ adb + scrcpy │ Wi-Fi adapter 2 (monitor) │ Wi-Fi adapter 1 (client) │ BlueZ + usbmon │
 │       Wireshark: one timeline per session, aligned with actions.log + screen.mp4      │
 └───────────────────────────────────────────────────────────────────────────────────────┘
```

| Item | Why | Notes |
| --- | --- | --- |
| X-T200 on firmware 1.16 + scratch SD card | Device under test | Confirm the version on the camera first |
| Android phone with FUJIFILM Camera Remote | Reference client | The Play listing states Android 5.0–11; if a newer phone misbehaves, use an older spare. Enable Developer options, USB debugging, and **Bluetooth HCI snoop log → Enabled (full)** |
| Linux laptop | Recorder and probe host | Wireshark, `tshark`, `usbmon`, BlueZ (`bluetoothctl`, `btmon`), `adb`, `scrcpy`, Python with `bleak` and `pyusb`; libfuji's CLI built locally as a cross-check |
| Second USB Wi-Fi adapter with monitor mode | Sniff phone ↔ camera Wi-Fi | A chipset with good Linux monitor support (e.g. Atheros AR9271, MediaTek MT7612U); check the camera's band first |
| USB-C data cable | USB sessions | Data-capable, not charge-only |
| Optional: nRF52840 dongle + nRF Sniffer | Over-the-air BLE advertising and connection setup | Not required: the HCI log already shows decrypted GATT traffic |

**Timeline sync:** record the phone screen with `scrcpy --record` and keep a timestamped `actions.log`. Put laptop and phone on the same NTP time. Every capture then lines up three ways: packets, video, notes.

### 10.3 USB

USB is a one-evening job: there's no official phone client to sniff, so the camera's self-description is the whole spec.

**Card-reader mode (PTP)**

1. Set USB MODE → USB CARD READER and save `lsusb -v -d 04cb:` for each mode. Note the product ID: libfuji only knows 0x02D7 and 0x02C6, so the X-T200's IDs are new data.
2. Start `usbmon` (`modprobe usbmon`, capture `usbmonN` in Wireshark). Run `gphoto2 --summary`, `--list-files` and `--get-file` for a reference trace.
3. Dump `GetDeviceInfo`: supported operations, device properties, events. This is the ground truth for what the X-T200 accepts over USB.
4. For every property, call `GetDevicePropDesc` (read-only) and record type, value and range or enum. Cross-label against libfuji's `fujiptp.h`, and change settings on the body to confirm meanings.
5. Exercise objects on the scratch card: `GetObjectHandles`, `GetObjectInfo`, `GetThumb`, `GetPartialObject` with large chunks. Time the transfers.
6. Only then, on the scratch card, try the Fuji write opcodes (0x900C, 0x901D) with a harmless text file and check that it appears.

**Webcam mode (UVC)**

1. Set USB MODE → USB WEBCAM. Save descriptors and look for any interface besides Video Control / Video Streaming.
2. Run `v4l2-ctl --all --list-formats-ext` to get resolutions, frame rates, pixel formats and controls.
3. If a vendor extension unit appears, read its descriptors only.
4. **Record the streaming endpoint's transfer type (isochronous or bulk)**, max packet size and alternate settings. This decides between nusb and libusb in `fx-uvc`.
5. Capture `usbmon` while `ffplay /dev/videoN` streams. Its probe/commit requests and payload headers are the reference `fx-uvc` must reproduce.

**Outputs:** USB fixtures, an X-T200 property table for `fx-model`, product IDs per mode for the udev rule, and the UVC streaming spec.

### 10.4 Bluetooth LE

The phone's HCI snoop log is the key instrument. It records GATT traffic above link encryption, so even a bonded, secure-pairing session reads in plaintext.

**Passive recon (laptop, no pairing)**

1. Scan with `bluetoothctl` + `btmon` in four camera states: Bluetooth off, normal, PAIRING REGISTRATION screen, already paired. Diff the advertising data. Expect company ID 0x04D8 and, in pairing mode, a type byte plus a 4-byte token.
2. Record the advertised service UUIDs. libfuji filters on `117c4142…`, `a9d2b304…` and `af854c2e…`.

**GATT map**

1. Connect from the laptop with a `bleak` script, without pairing. Enumerate every service, characteristic, property flag and descriptor, and save it as JSON.
2. Diff against the table in §3. The presence of `91f1de68…` (legacy) or `123d8f06…` (secure) settles the pairing flow.
3. Read every readable characteristic once (device name, firmware string, lens info).

**Official-app sessions (one feature per capture)**

1. Turn the HCI snoop log on, toggle Bluetooth off and on, start `scrcpy` recording, do exactly one feature, then stop.
2. Pull the log with `adb bugreport` (look for `btsnoop_hci.log`; the path varies by phone maker), or from `/data/misc/bluetooth/logs/` where exposed.
3. Open it in Wireshark with the `btatt` filter. For each characteristic, record the UUID, direction, trigger, payload, and the on-screen action at that second.
4. **Known-value injection:** set a mock location (Developer options → mock location app) to a fixed point such as 51.477900, -0.001500 and find it in the geotag write. Set a distinctive phone time and find it in the time write.
5. Repeat each capture twice. Bytes that change between identical runs are counters, tokens or timestamps.

**Replay from the laptop**

1. Re-pair the camera to the laptop with BlueZ (agent for the bond if secure pairing is used) and point SELECT PAIRING DESTINATION at the laptop.
2. Replay the captured writes in order: client name, subscriptions, time sync, geotag, shutter half-press / full press / release, Wi-Fi wake.
3. Pass condition: the camera reacts exactly as it did for the phone, and its responses match byte for byte apart from the variable fields you identified.

### 10.5 Wi-Fi

Two passes: first the laptop talks to the camera directly (cheap, plaintext on your own interface), then sniff Camera Remote for anything the first pass can't reproduce.

**Pass 1: laptop as the client**

1. Start WIRELESS COMMUNICATION and join `FUJIFILM-…` from the laptop. Record SSID, security, channel and band (`iw dev <if> link`).
2. Capture on that interface while running libfuji's CLI against the camera. Every TCP byte to 192.168.0.1 is visible.
3. Walk the sequence step by step:
   1. PTP/IP init on 55740.
   2. OpenSession and the version properties.
   3. Camera-state check.
   4. **OK press on the camera** (time how long it waits).
   5. Gallery or remote mode.
4. Note the sockets that open: events on 55741, live view on 55742.
5. In remote mode, change one control at a time on the camera (aperture, shutter, ISO, exposure compensation, white balance, film simulation, drive, focus mode) and diff the event payloads. This builds the X-T200's property value tables.
6. Decode the live-view stream: find each JPEG start (FF D8) and work out the header in front of it.

**Pass 2: sniff Camera Remote**

1. Read the Wi-Fi password from the camera's screen, or from the BLE SSID/password characteristics.
2. Put the second adapter in monitor mode on the camera's channel.
3. Start capturing **before** the phone connects, so the WPA2 four-way handshake is recorded. Then enter the passphrase + SSID under IEEE 802.11 → Decryption keys in Wireshark.
4. One feature per session: browse, single download, multi-select download, resize on vs off, remote shooting with live view, Bluetooth-triggered auto transfer.
5. Diff against pass 1. Anything the official app sends that libfuji doesn't is new material for the spec.

**Quick try first:** PCAPdroid (no root, VPN-based) on the phone. It may miss traffic Android routes over the camera network outside the VPN, so treat an empty capture as inconclusive.

**PC AutoSave** needs no Fujifilm PC software. Run a discovery listener on the laptop, register it from PC AUTO SAVE SETTING on the camera, and capture on the home network.

### 10.6 Corpus and tooling

Every session ends as a fixture the Rust core can replay. A capture that doesn't become a fixture gets redone.

```
captures/
  {usb,ble,wifi}/<feature>/<YYYYMMDD>-<n>/
    capture.pcapng | btsnoop_hci.log
    screen.mp4
    actions.log        # timestamped steps
    session.json       # fw 1.16, phone model, app version, camera mode
spec/
  usb.md  ble.md  wifi.md  autosave.md
  properties.yaml  gatt.yaml   # generate Rust tables
```

| Tool | Purpose |
| --- | --- |
| Wireshark Lua dissector | Names Fuji PTP/IP packets and GATT characteristics from `spec/*.yaml`, so every capture reads at a glance |
| `fxprobe` (Rust, grows into `fxctl`) | Read-only probing with the blocklist built in: device info, property descriptors, GATT dump |
| `capture2fixture` | Turns a capture into golden request/response fixtures for `fx-proto` tests |
| `redact` | Replaces BT addresses, pairing tokens, Wi-Fi passwords and GPS fixes before anything is shared |

| Protocol | Hands the core |
| --- | --- |
| USB | Product IDs per mode, GetDeviceInfo dump, property descriptor table, transfer fixtures, UVC streaming details |
| Bluetooth LE | Advertising format per state, GATT map JSON, pairing flow (legacy or secure), payload structs for time, geotag, shutter and Wi-Fi wake |
| Wi-Fi | Session setup sequence incl. OK wait, property value tables, event formats, live-view frame header, download modes |

### 10.7 Testing

1. **Golden fixtures:** `fx-proto` round-trips every captured frame (`cargo test` + `cargo fuzz`).
2. **Replay:** fake `PtpTransport` / `BleLink` replay captures, so `fx-session` runs in CI with no camera.
3. **Emulator:** extend vcam with an X-T200 Wi-Fi profile (separate LGPL process) for end-to-end app tests.
4. **Differential:** run libfuji's CLI and `fxctl` against the real camera and diff the PTP traces.
5. **Hardware-in-the-loop:** one X-T200 on a hub with per-port power switching (`uhubctl`) for nightly USB + Wi-Fi runs.

### 10.8 Session checklist

**Setup**
- [ ] Camera on firmware 1.16; settings photographed; scratch card loaded
- [ ] Phone: Developer options, USB debugging, HCI snoop log (full); `scrcpy` recording works
- [ ] Laptop and phone on the same NTP time; monitor-mode adapter verified on the camera's channel

**USB**
- [ ] Descriptors and product ID in USB CARD READER mode
- [ ] Descriptors and product ID in USB WEBCAM mode; `v4l2-ctl` formats
- [ ] gphoto2 reference trace (summary, list, download)
- [ ] `GetDeviceInfo` dump + every property descriptor
- [ ] Object transfer timing on the scratch card
- [ ] Fuji write opcodes on the scratch card
- [ ] Webcam: endpoint transfer type + `usbmon` trace of `uvcvideo` streaming

**Bluetooth LE**
- [ ] Advertising in four states (off, normal, pairing, paired)
- [ ] GATT map JSON; legacy or secure pairing identified
- [ ] Official app: first-time pairing registration
- [ ] Official app: reconnect after camera power cycle
- [ ] Official app: time sync (distinctive phone clock)
- [ ] Official app: location sync (mock location at a known point)
- [ ] Official app: remote shutter (half-press, full press, release)
- [ ] Official app: auto image tagging + seamless transfer
- [ ] Replay from the laptop: pair, sync, shutter

**Wi-Fi**
- [ ] Laptop direct: init handshake and session setup
- [ ] Laptop direct: gallery browse and download
- [ ] Laptop direct: remote mode, one control change at a time
- [ ] Laptop direct: live-view frame header decoded
- [ ] OK prompt: how long the camera waits, and whether the BLE-triggered handover skips it
- [ ] Sniffed official app: browse, download, resize on/off
- [ ] Sniffed official app: remote shooting with live view
- [ ] Sniffed official app: Bluetooth-triggered auto transfer
- [ ] PC AutoSave registration and transfer on the home network

---

## 11. Risks

| Risk | Impact | Mitigation |
| --- | --- | --- |
| Android Wi-Fi handover is OEM-fragile (Camera Remote's own release notes mention Bluetooth bugs on OPPO, OnePlus, realme, vivo) | Connection failures on some phones | `WifiNetworkSpecifier` + per-socket binding; manual "join FUJIFILM-xxxx" fallback; test on a Samsung and a BBK-group phone |
| Camera asks for OK at every Wi-Fi connect | No unattended transfers; a dropped link means another trip to the camera | Clear prompt with timeout; keep-alives and resume so one OK lasts the session; test whether the BLE handover skips the prompt |
| Secure vs legacy BLE pairing | Pairing fails | libfuji implements both; detect by GATT service (`91f1de68…` legacy vs `123d8f06…` secure) |
| Live view on older PTP/IP bodies still being refined upstream | Remote shooting slips | Capture the open-capture sequence early; budget extra time in Phase 3 |
| UVC endpoint is isochronous | nusb can't stream it on Android | Fall back to `rusb`/libusb on the Android fd, or Camera2 external-camera support where the phone has it |
| Camera accepts one client at a time | "Connection denied" | Detect the refusal and tell the user which app to close |
| Provenance of an open-source reference is unclear | Weakens the clean-room claim | Prefer projects that state a black-box method; confirm every fact by your own capture; cite both in `spec/` |
| Legal: reverse engineering for interoperability | Takedown or ToS issues | No Fujifilm code or binaries, no decompiling; no Fujifilm trademarks in the app name. I'm not a lawyer; check Indian and app-store rules before publishing |

**Firmware update (parked).** Fujifilm documents no user recovery path: an incomplete update means repair at an authorised service centre. The X-T200's firmware has been at 1.16 (`FWUP0023.DAT`) since July 2022. If it's ever revisited, the safe version is staging the official file onto the SD card over USB, then letting the camera's own updater do the flash.

---

## 12. Decisions and open questions

**Decided**
- [x] Transports: USB, Bluetooth LE and Wi-Fi.
- [x] Desktop toolkit: iced.
- [x] Webcam with live preview on Linux and Android.
- [x] OK press is required at every Wi-Fi connect.
- [x] Clean room means no Fujifilm code; open-source black-box references are allowed.
- [x] Firmware update parked.

**Open**
- [x] Does the Bluetooth-triggered Wi-Fi handover skip the OK press? **Yes** for the import function: the session opened with no prompt (`spec/wifi.md`, 2026-10-17).
- [ ] Does auto-transfer ("seamless transfer") use the same handover as manual transfer?
- [ ] Is the X-T200's UVC streaming endpoint isochronous or bulk?
- [x] Which pairing flow (legacy or secure) does the X-T200 on 1.16 use? **Legacy** token registration over GATT (`spec/ble.md`, 2026-10-17).
- [ ] Was libfuji built entirely by black-box methods? Ask its author.

---

## Sources

- [petabyt/fudge](https://github.com/petabyt/fudge) · [petabyt/libfuji](https://github.com/petabyt/libfuji) (source read: `bluetooth.c`, `fuji.h`, `fujiptp.h`, `docs/`, `libfuji.json`) · [petabyt/libpict](https://github.com/petabyt/libpict) · [petabyt/fp](https://github.com/petabyt/fp) · [petabyt/modules](https://github.com/petabyt/modules) (black-box rules)
- [Fudge 1 year writeup](https://danielc.dev/blog/fudge1/)
- [gkoh/furble](https://github.com/gkoh/furble) · [petabyt/vcam](https://github.com/petabyt/vcam) · [Th0rgal/fuji-bridge](https://github.com/Th0rgal/fuji-bridge)
- [FUJIFILM Camera Remote on Google Play](https://play.google.com/store/apps/details?id=com.fujifilm_dsc.app.remoteshooter&hl=en_IN)
- [Fujifilm X-T200 compatibility page](https://www.fujifilm-x.com/en-gb/support/compatibility/cameras/x-t200/) · [XApp compatibility chart](https://www.fujifilm-x.com/global/?p=82343)
- [X-T200 manual: Connection Setting](https://app.fujifilm-dsc.com/en/manual/x-t200/menu_setup/connection_setting/index.html) · [X-T200 firmware page](https://www.fujifilm-x.com/en-sg/?p=80316) · [Fujifilm error messages and responses](https://www.fujifilm-x.com/en-us/support/download/error-message/)
- [Fujifilm Camera Control SDK announcement](https://www.fujifilm-x.com/en-au/news/fujifilm-releases-x-gfx-series-camera-control-sdk/) · [New: Fujifilm XApp (Fuji X Weekly)](https://fujixweekly.com/2023/05/24/new-fujifilm-xapp/)
- [deviceplug/btleplug](https://github.com/deviceplug/btleplug) · [nusb docs](https://docs.rs/nusb/latest/nusb/) (and nusb 0.2.8 source for `Device::from_fd`)
