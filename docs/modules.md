# Module guide

A crate-by-crate tour: what each file does, the types you'll touch, and the
non-obvious details. Read [architecture.md](architecture.md) first for how the
pieces fit together.

```
crates/
├── fx-proto/       pure codecs, code tables, safety policy        (no I/O)
├── fx-transport/   PtpTransport + BleLink seams · USB (nusb) · simulator
├── fx-ble-bluez/   BleLink over BlueZ D-Bus (zbus)
├── fx-session/     PTP transactions · browsing · import · BLE camera protocol
├── fx-store/       saved pairings
├── fx-flow/        Portable flows: pair, sync, wake Wi-Fi, connect (shared with Android)
├── fx-linux/       Linux seams: BlueZ central, NetworkManager joiner, interface routing
├── fx-model/       per-model facts (X-T200)
├── fx-v4l/         V4L2 webcam capture
├── fxctl/          CLI
└── fx-desktop/     iced GUI (binary: xt200-companion)
spec/               protocol facts with sources (drives code generation)
packaging/udev/     USB permissions rule
tools/              capture tools: btsnoop decoder, Wi-Fi monitor capture + decoder
```

---

## fx-proto: codecs, no I/O

Everything that turns bytes into types and back. No async, no sockets, no files.
Every decoder returns `Result<_, DecodeError>` and never panics on hostile input.

| File | Contents |
| --- | --- |
| `build.rs` | Reads `spec/ptp.yaml` and `spec/gatt.yaml` and generates `codes.rs` and `gatt.rs` (constants plus a `name(value)` lookup per section). 16-bit SIG UUIDs are expanded onto the Bluetooth base UUID. A line parser keeps the build free of a YAML dependency, so **keep one entry per line** in the spec. |
| `lib.rs` | Module wiring; `codes::label(name, code)` falls back to hex for unknown codes |
| `codec.rs` | `Reader` (cursor) and `Writer` (builder) for PTP primitives: LE integers, PTP strings, `u16`/`u32` arrays. Array counts are checked against the remaining bytes before allocating. |
| `container.rs` | `ContainerHeader` (12-byte header), `Container` (command/response/event with ≤5 params), `data_header()` for outgoing data phases, `LENGTH_UNKNOWN` (>4 GiB marker) |
| `dataset.rs` | `DeviceInfo`, `StorageInfo`, `ObjectInfo`, `DevicePropDesc` (+ `PropValue`, `PropForm`, `datatype` codes), `parse_ptp_datetime`. Each one has `decode` **and** `encode`, so fixtures round-trip byte for byte. |
| `ble_payload.rs` | Captured X-T200 BLE payloads: `PairingToken::from_advert` (manufacturer data `02` + 4 bytes; `Debug` hides the value), `client_name()`, `PAIRING_EB41_VALUE`, `BleDateTime` (7-byte time, plus `from_unix_utc`), `GeoFix` (23-byte geotag), `WifiFunction` (`04` live view, `03` import), `FUNCTION_READY` |
| `ble.rs` | BLE identifiers: the generated tables (`company_ids::FUJIFILM`, `sig_services`, `sig_characteristics`, `fuji_services`, `fuji_characteristics`), `parse_uuid` (full form or `0xNNNN`), `uuid_to_string`, `uuid_name`, `uuid_short`, `hex`. UUIDs are plain `u128`, with no uuid crate. Payload layouts (time, geotag, shutter) belong here once captured. |
| `policy.rs` | `Policy { scratch_card }` and `Policy::check(code, first_param, data_out)` for PTP (SetDevicePropValue goes through `check_prop_write`, an allowlist of Fuji protocol properties/values), plus `check_ble_write(characteristic, data)`; all return `Blocked`. See the table in [hardware.md §6](hardware.md#6-safety-things-that-can-hurt-the-camera-or-the-card). |
| `mjpeg.rs` | `FrameSplitter` (cuts a byte stream into JPEGs at SOI/EOI; for Wi-Fi live view later) and `ensure_huffman_tables` (inserts the ITU T.81 Annex K tables that UVC frames omit) |
| `ptpip.rs` | CIPA DC-005 `Packet` framing, plus `ptpip::fuji`: the X-T200's init request (`init_request`, magic version, required `CLIENT_GUID`, 54-byte name) and `decode_init_reply` (`InitAck` / `Fail(reason)`) |

**Tests** (`cargo test -p fx-proto`) cover string layout against the ISO examples,
round-trips for every dataset and prop-desc form, the blocklist, and a check that
the default Huffman tables decode identically to an encoder's own tables.

---

## fx-transport: the seam and its implementations

| File | Contents |
| --- | --- |
| `lib.rs` | `PtpTransport` trait, `TransportError`, `AnyTransport` (runtime switch between USB and sim) |
| `ble.rs` | `BleLink` trait, `BleError`, `WriteKind`, `Notifications` (an mpsc receiver) |
| `ptpip.rs` | `PtpIpTransport::connect(ip, interface, client_name)`: Fuji handshake, then `PtpTransport` over the TCP stream; `CAMERA_IP`. `TransportError::InitRejected` explains the one-shot rule. `LiveViewStream` (TCP 55742: 18-byte header + JPEG per frame) and `EventStream` (TCP 55741) |
| `tcp.rs` | `connect(ip, port, interface, timeout)`: TCP bound to one interface with `SO_BINDTODEVICE` (no root needed on Linux ≥ 5.7), because the camera AP and many home networks share 192.168.0.0/24 |
| `usb.rs` | `list_cameras(vendor)` returns `Vec<UsbCamera>`, each with a `UsbMode` (`Ptp` or `Webcam`, judged by interface class). `UsbTransport::open(&UsbCamera)` claims the Still Image interface, finds the bulk endpoints, and implements `send`/`recv`. `reset()` sends the PTP class "Device Reset" (0x66) and clears endpoint halts. |
| `sim.rs` | `SimCamera::new(n)`: a PTP responder with `DCIM/100_FUJI/` holding *n* generated JPEGs (with thumbnails), one 3 MB RAF and one MOV (a real 3 s H.264 movie, `sim_movie.mov`, made with ffmpeg's test pattern). It supports the read operations, `DeleteObject`, and two properties. `log` records every operation it received, so tests can assert that blocked operations never arrive. |

`UsbTransport` details:

- **Reads** are 512 KiB, rounded to a multiple of the max packet size (nusb
  requires that). Large reads are what make `GetObject` fast.
- **Zero-length packets.** `send` appends a ZLP when needed. `recv` silently skips
  empty transfers.
- **Timeouts** (15 s default, `set_timeout`) cancel the pending transfer and wait for
  it to come back before returning `Timeout`, so the endpoint stays usable.
- **Friendly errors.** `PermissionDenied` points to the udev rule, and `Busy` points
  to gvfs and gphoto2.

The `sim` feature is on by default (it pulls in `image` to generate JPEGs).
`fx-session` turns default features off and enables `sim` only for its tests.

---

## fx-ble-bluez: BLE on Linux

Implements `BleLink` by talking to `bluetoothd` over the system D-Bus with `zbus`
(pure Rust, no libdbus). See the deviation note in
[architecture.md](architecture.md#the-ble-seam).

| File | Contents |
| --- | --- |
| `lib.rs` | `Bluez` (adapter handle): `new(adapter)`, `scan(duration)` returning `Vec<Advert>`, `devices()`, and `connect(address)` returning `BluezLink`. `BluezLink`: `gatt_map(read_values)` returning `Vec<GattService>` (serde-serialisable), `disconnect()`, and the `BleLink` impl. `parse_device()` turns a `Device1` property map into an `Advert`. |
| `values.rs` | Lenient helpers that pull strings, bools, byte arrays and `a{qv}` maps out of D-Bus variants, unwrapping BlueZ's nested variants |

Behaviour worth knowing:

- **Everything goes through `GetManagedObjects`.** One call returns every BlueZ
  object, and we filter by path prefix (`/org/bluez/hci0/dev_…/`). Proxies are
  built with property caching off, so every read is fresh.
- **`connect`** scans for 5 s first if BlueZ doesn't know the address yet. It
  retries `Connect` once, then waits up to 20 s for `ServicesResolved`. It never
  pairs on its own (but see "reads" below).
- **`disconnect`** is a no-op if the device was already connected before we
  connected. The probe never drops a link that another program (or the user's
  phone pairing) set up.
- **Reads.** `gatt_map(true)` reads every characteristic flagged `read`. If the
  camera requires encryption for one of them, BlueZ may start pairing and the
  camera shows a prompt. Use `--no-read` to avoid that.
- **`subscribe`** registers for `PropertiesChanged` *before* `StartNotify`, so no
  early notification is lost. A background task forwards `Value` changes into the
  channel and calls `StopNotify` when the receiver is dropped.
- **Duplicate UUIDs.** When the same characteristic UUID appears twice, the lowest
  object path wins (roughly the lowest handle).

**Tests** parse synthetic BlueZ property maps, including nested-variant
`ManufacturerData`.

---

## fx-session: protocol logic

| File | Contents |
| --- | --- |
| `ptp.rs` | `PtpSession<T: PtpTransport>`, the transaction engine and the operations built on it |
| `import.rs` | `import()`, `ImportOptions`, `ImportProgress`, `ImportReport`, `destination_for()` |
| `ble.rs` | `CameraBle<L: BleLink>`: `register(token, name)` (must be first on every connection), `model()`, `firmware()`, `wifi_ssid()`, `subscribe_events()` (returns `CameraEvents`, subscribed in the app's order), `serve_requests(events, local_now, location, window, always_set_time)` (answers the camera's time/location requests, returns `Served`), `start_wifi(events, function, timeout)`, `keepalive()`. `set_time()` / `set_location()` exist, but the camera expects the time **in answer to its request**: an unprompted write during pairing made the camera report a date/time failure. Every write passes `check_ble_write` |

### `PtpSession` API

| Method | PTP operations | Notes |
| --- | --- | --- |
| `open()` | GetDeviceInfo, OpenSession | Reuses a session left open by a crashed run (`SessionAlreadyOpen`) |
| `close()` | CloseSession | |
| `transaction(code, params, data_out, sink)` | any | The core. Runs the policy check, then send, then streams data to `sink`, then checks the response. |
| `get_data(code, params)` | any | `transaction` buffered into a `Vec` |
| `storage_ids()`, `storage_info(id)` | GetStorageIDs, GetStorageInfo | |
| `object_handles(storage, parent)` | GetObjectHandles | `parent = 0` means everything |
| `object_info(h)`, `thumbnail(h)` | GetObjectInfo, GetThumb | |
| `download(h, sink)` | GetObject | Streaming |
| `delete(h)` | DeleteObject | Needs `Policy { scratch_card: true }` |
| `prop_desc(code)` | GetDevicePropDesc | Read-only |
| `open_fuji_wifi()` | OpenSession (tid 1), GetDeviceInfo (tid 2) | Fuji over Wi-Fi, right after the init handshake |
| `fuji_events()` | GetDevicePropValue `0xD212` | Fuji event list as (property, value) pairs |
| `fuji_wifi_enter_gallery()` | allowlisted SetDevicePropValue writes | Makes the card visible over Wi-Fi; returns the object count (see `spec/wifi.md`) |
| `list_files_by_index(n)` | GetObjectInfo 1..=n | Wi-Fi listing (no folder tree) |
| `fuji_wifi_enter_remote()` | ClientState 5, RemoteVersion | Remote/live view mode over Wi-Fi |
| `initiate_open_capture()` / `terminate_open_capture(tid)` | InitiateOpenCapture / TerminateOpenCapture | Starts/stops live view; opens the camera's event and video sockets |
| `set_prop_u16/u32()` | SetDevicePropValue | Only values that pass `check_prop_write` |
| `list_files()` | all of the above | Every file on every card, with paths rebuilt from parent handles, sorted. Skips stores reporting `StoreNotAvailable`. |

Transaction ID rules (ISO 15740): the ID is 0 until the session is open, then
increments from 1 and skips 0 when it wraps.

**Tests** (`cargo test -p fx-session`) run against `SimCamera`: open and list, a
multi-chunk download (and checking the next transaction still lines up), error
codes, the policy blocking delete *before* it reaches the camera, import plus
re-import (dedupe), and path-traversal filenames.

---

## fx-flow: portable camera flows

The multi-step flows shared by every app, generic over the platform seams:
`BleCentral` (scan + connect, in `fx-transport::ble`), `WifiJoiner` (join the
camera's open AP; the returned `JoinedNetwork` gives the `NetRoute` sockets use and
restores the previous network when dropped). Progress goes through a `Say`
callback (`&mut dyn FnMut(&str) + Send`). The pairing store path is passed in.

| Item | Contents |
| --- | --- |
| `pair` | Scan for the advertised token, register, answer the camera's time request, save to the store |
| `find_pairing`, `connect_paired` | Load a saved pairing; connect and present its token |
| `sync` | Time, optional location |
| `wake_wifi` | BLE function request, wait for "Wi-Fi ready" |
| `connect_wifi` | Wake, join, Fuji init, `open_fuji_wifi` |
| `clock.rs` | `local_now` (for `FujiTimeSet`) and `utc_now` (for geotag fixes) |

## fx-linux: Linux seams for the apps

| File | Contents |
| --- | --- |
| `camera.rs` | `Bluez` as `BleCentral` (in `fx-ble-bluez`), `NmJoiner` (NetworkManager) returning a `WifiGuard` whose route is `NetRoute::Interface`; wrappers with the old signatures (`pair`, `sync`, `wake_wifi`, `connect_wifi`) using the default store path; `default_client_name(app)` |
| `nm.rs` | `nmcli` wrappers: first Wi-Fi device, active connection, wait-then-join an open AP, restore, link summary. They block; `camera.rs` calls them through `spawn_blocking` |

`WifiGuard::restore().await` reconnects the previous network without blocking the
runtime. Dropping a guard restores too, synchronously, as a fallback.

---

## fx-store: saved pairings

`Store` holds `Pairing`s (address, token, client name, model, firmware, Wi-Fi SSID,
time) in `~/.config/xt200-companion/pairings.json`. It writes atomically
(temp file + rename) with mode 0600, because the token lets anyone nearby act as
this client. `Debug` output never includes the token. `find(None)` returns the only
pairing when there is exactly one, which is what `fxctl` uses by default.

---

## fx-model: per-model facts

`FUJIFILM_VID = 0x04CB`, plus a `Model` table with `X_T200`. Product IDs are empty
on purpose until they're captured (plan §10.3). `by_name()` matches the
`DeviceInfo` model string. New facts go here only with a source in `spec/`.

---

## fx-v4l: webcam capture

A minimal V4L2 client written directly against the kernel's `videodev2.h`, with no
libv4l, bindgen or clang needed at build time.

| File | Contents |
| --- | --- |
| `sys.rs` | Hand-written structs and ioctl numbers. **Compile-time asserts** check every struct size and several ioctl values against the x86_64 kernel, so a layout mistake fails the build rather than corrupting memory. |
| `lib.rs` | `list_devices()` returns capture-capable nodes only, with formats and sizes, and finds the USB vendor/product through sysfs (that's how FUJIFILM devices get flagged). `Capture::start(path, max_size)` prefers MJPEG and falls back to YUYV, using 4 mmap buffers. `next_frame(timeout)` returns `Frame::Jpeg` or `Frame::Rgba`. `Drop` stops streaming and unmaps the buffers. |

Frames are copied out of the mmap buffer before re-queueing, so a `Frame` never
aliases kernel memory.

---

## fxctl: CLI

Built on `clap`. Commands: `devices`, `info`, `props`, `getprop`, `objinfo`,
`ls [-l]`, `get`, `import`, `thumb`, `rm`, `webcam list|snap`, `wifi probe|live`,
`ble scan|gatt|watch|pair|paired|forget|sync|wifi` (with `--adapter hciN`).
`wifi.rs` holds `fxctl wifi probe` (wake over BLE, join with `nmcli`, port check,
CIPA init request, timestamped transcript under `captures/wifi/`, restore the
previous connection). `wake_wifi()` in `main.rs` is the shared BLE wake-up.
`connect_paired()` loads the saved pairing and presents its token; `local_now()`
reads the local clock with `localtime_r` for `FujiTimeSet`. Global flags: `--sim`,
`--any-vendor` (other PTP devices, handy for testing with a phone), `--device bus:addr`,
`--scratch-card`, and `--wifi` / `--wifi-interface`. With `--wifi`, `connect()` returns
a `Connection` holding a `WifiGuard` that reconnects the previous network when dropped,
and `Connection::files()` enters the Wi-Fi gallery before listing.

`connect()` holds the device-selection logic, with clear messages for no camera,
webcam mode instead of card reader, and several cameras. `resolve()` accepts a
handle, a full camera path, or a bare filename. Logging goes to stderr; set
`RUST_LOG=debug` (or `trace` for every PTP command).

---

## fx-desktop: GUI

| File | Contents |
| --- | --- |
| `main.rs` | `App`: tabs (Card import, Bluetooth, Live view), the simulator toggle, routing messages to the pages, CLI flags (`--sim`, `--bluetooth`, `--live`/`--webcam`, `--start`), and the `XT200_SCREENSHOT` dev hook |
| `card.rs` | `CardPage`: USB / Wi-Fi source. USB: polling, auto-connect, unplug detection. Wi-Fi: `fx_linux::camera::connect_wifi` (import function), gallery entry, step messages in the status line; the `WifiGuard` lives in `Conn` and is restored on disconnect. The Wi-Fi grid appears as soon as the object count is known and fills in progressively (`load_handles`): details then thumbnails in batches of 12, shimmering placeholders, thumbnail fade-in. Shared: thumbnail stream with a disk cache, selection, import with progress, "✓ imported" badges |
| `listing_cache.rs` | The last Wi-Fi listing per camera (keyed by a hash of the serial): the first entries as ObjectInfo datasets plus the card's photo count, saved after every batch so an interrupted load still counts. On reconnect two GetObjectInfo requests check it still holds; then only new photos and any not yet saved are fetched |
| `remote.rs` | Remote shooting over Wi-Fi: `Worker` runs between live view frames (commands from the page, capture events on 55741, `D212` poll every 0.5 s; photo = InitiateCapture, `0x9022` on event `0xC001`, then CaptureComplete) and `Remote` keeps the page's state (readout, focus box, tap to focus, last shot, setting controls built from `0x902B`, undo to the values at start). The worker re-reads `0x902B` every 5 s and opens the session's `RemoteSettings` tier with it. `picture_rows` finds the letterboxed picture inside the 640×480 frame |
| `bluetooth.rs` | `BluetoothPage`: saved pairing (never the token), Pair (`fx_linux::camera::pair`, progress log), Sync clock with optional location (`camera::sync`), Forget with confirmation |
| `webcam.rs` | `WebcamPage` (the Live view tab): USB webcams via V4L2 plus "X-T200 over Wi-Fi". The Wi-Fi worker runs in its own task: remote mode, InitiateOpenCapture, live view socket, JPEG decode off the UI thread. Dropping the subscription fires a stop signal, so the worker terminates capture, closes the session and restores the previous Wi-Fi |

Each page follows the same pattern: a struct for state, a `Msg` enum,
`update(&mut self, Msg) -> Task<Msg>`, `view(&self) -> Element<Msg>`, and
`subscription()`. `App` wraps each page's messages in `Message::Card` /
`Message::Bluetooth` / `Message::Webcam`. To add a page, copy that shape.

Long-running work never blocks `update`:

- One-shot async work uses `Task::perform`.
- Work that reports progress uses `Task::stream(iced::stream::channel(..))`.
- Blocking calls (USB enumeration, V4L2 probing) go through
  `tokio::task::spawn_blocking`.

---

## spec/ and packaging/

| Path | Purpose |
| --- | --- |
| `spec/ptp.yaml` | Operation, response, event, property and object-format codes, each with `source`. Generates `fx_proto::codes`. |
| `spec/gatt.yaml` | Company IDs, SIG services and characteristics, and the X-T200's Fuji services and characteristics (from cap-ble-20261017-gatt; characteristic names are placeholders). Generates `fx_proto::ble`. |
| `tools/wifi_capture.sh` | `find-channel` (camera AP channel) and `sudo … capture CHANNEL` (monitor-mode tcpdump of data frames, always restores Wi-Fi) |
| `tools/wifi_pcap_decode.py` | Monitor-mode pcap → 802.11 → IPv4/TCP reassembly → PTP/IP / PTP timeline with spec names (standard-library Python) |
| `tools/btsnoop_decode.py` | Decodes an Android HCI snoop log into an ATT timeline with spec names (standard-library Python; run with `-I`) |
| `spec/ble.md` | BLE observations per capture (advertising payload shape, pairing flow). No tokens or addresses. |
| `spec/usb.md` | X-T200 USB facts still to capture (product IDs, DeviceInfo, UVC endpoint type) |
| `packaging/udev/60-fujifilm-xt200.rules` | `uaccess` for vendor 0x04CB. Narrow it to product IDs once they're known. |
