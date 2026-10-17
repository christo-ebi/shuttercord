# Module guide

A crate-by-crate tour: what each file does, the types you'll touch, and the
non-obvious details. Read [architecture.md](architecture.md) first for how the
pieces fit together.

```
crates/
├── fx-proto/       pure codecs, code tables, safety policy        (no I/O)
├── fx-transport/   PtpTransport seam · USB (nusb) · simulator
├── fx-session/     PTP transactions · browsing · import
├── fx-model/       per-model facts (X-T200)
├── fx-v4l/         V4L2 webcam capture
├── fxctl/          CLI
└── fx-desktop/     iced GUI (binary: xt200-companion)
spec/               protocol facts with sources (drives code generation)
packaging/udev/     USB permissions rule
```

---

## fx-proto: codecs, no I/O

Everything that turns bytes into types and back. No async, no sockets, no files.
Every decoder returns `Result<_, DecodeError>` and never panics on hostile input.

| File | Contents |
| --- | --- |
| `build.rs` | Reads `spec/ptp.yaml` and generates `codes.rs` (constants plus a `name(code)` lookup per section). A line parser keeps the build free of a YAML dependency, so **keep one entry per line** in the spec. |
| `lib.rs` | Module wiring; `codes::label(name, code)` falls back to hex for unknown codes |
| `codec.rs` | `Reader` (cursor) and `Writer` (builder) for PTP primitives: LE integers, PTP strings, `u16`/`u32` arrays. Array counts are checked against the remaining bytes before allocating. |
| `container.rs` | `ContainerHeader` (12-byte header), `Container` (command/response/event with ≤5 params), `data_header()` for outgoing data phases, `LENGTH_UNKNOWN` (>4 GiB marker) |
| `dataset.rs` | `DeviceInfo`, `StorageInfo`, `ObjectInfo`, `DevicePropDesc` (+ `PropValue`, `PropForm`, `datatype` codes), `parse_ptp_datetime`. Each one has `decode` **and** `encode`, so fixtures round-trip byte for byte. |
| `policy.rs` | `Policy { scratch_card }` and `Policy::check(code, first_param, has_data_out)`, which returns `Blocked`. See the table in [hardware.md §6](hardware.md#6-safety-things-that-can-hurt-the-camera-or-the-card). |
| `mjpeg.rs` | `FrameSplitter` (cuts a byte stream into JPEGs at SOI/EOI; for Wi-Fi live view later) and `ensure_huffman_tables` (inserts the ITU T.81 Annex K tables that UVC frames omit) |
| `ptpip.rs` | CIPA DC-005 `Packet` framing and the `init_command_request` builder. The Fuji-specific handshake is deliberately missing until captures confirm it. |

**Tests** (`cargo test -p fx-proto`) cover string layout against the ISO examples,
round-trips for every dataset and prop-desc form, the blocklist, and a check that
the default Huffman tables decode identically to an encoder's own tables.

---

## fx-transport: the seam and its implementations

| File | Contents |
| --- | --- |
| `lib.rs` | `PtpTransport` trait, `TransportError`, `AnyTransport` (runtime switch between USB and sim) |
| `usb.rs` | `list_cameras(vendor)` returns `Vec<UsbCamera>`, each with a `UsbMode` (`Ptp` or `Webcam`, judged by interface class). `UsbTransport::open(&UsbCamera)` claims the Still Image interface, finds the bulk endpoints, and implements `send`/`recv`. `reset()` sends the PTP class "Device Reset" (0x66) and clears endpoint halts. |
| `sim.rs` | `SimCamera::new(n)`: a PTP responder with `DCIM/100_FUJI/` holding *n* generated JPEGs (with thumbnails), one 3 MB RAF and one MOV. It supports the read operations, `DeleteObject`, and two properties. `log` records every operation it received, so tests can assert that blocked operations never arrive. |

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

## fx-session: protocol logic

| File | Contents |
| --- | --- |
| `ptp.rs` | `PtpSession<T: PtpTransport>`, the transaction engine and the operations built on it |
| `import.rs` | `import()`, `ImportOptions`, `ImportProgress`, `ImportReport`, `destination_for()` |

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
| `list_files()` | all of the above | Every file on every card, with paths rebuilt from parent handles, sorted. Skips stores reporting `StoreNotAvailable`. |

Transaction ID rules (ISO 15740): the ID is 0 until the session is open, then
increments from 1 and skips 0 when it wraps.

**Tests** (`cargo test -p fx-session`) run against `SimCamera`: open and list, a
multi-chunk download (and checking the next transaction still lines up), error
codes, the policy blocking delete *before* it reaches the camera, import plus
re-import (dedupe), and path-traversal filenames.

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

One file, `src/main.rs`, built on `clap`. Commands: `devices`, `info`, `props`,
`ls [-l]`, `get`, `import`, `thumb`, `rm`, `webcam list|snap`. Global flags: `--sim`,
`--any-vendor` (other PTP devices, handy for testing with a phone), `--device bus:addr`,
and `--scratch-card`.

`connect()` holds the device-selection logic, with clear messages for no camera,
webcam mode instead of card reader, and several cameras. `resolve()` accepts a
handle, a full camera path, or a bare filename. Logging goes to stderr; set
`RUST_LOG=debug` (or `trace` for every PTP command).

---

## fx-desktop: GUI

| File | Contents |
| --- | --- |
| `main.rs` | `App`: tabs, the simulator toggle, routing messages to the pages, CLI flags (`--sim`, `--webcam`, `--start`), and the `XT200_SCREENSHOT` dev hook |
| `card.rs` | `CardPage`: USB polling and auto-connect, connect/rescan/disconnect, the thumbnail stream, selection (All / None / New), import with a progress bar, "✓ imported" badges |
| `webcam.rs` | `WebcamPage`: device picker (prefers FUJIFILM), start/stop, an FPS counter, `stream_frames` subscription, and `capture_loop` on its own thread |

Each page follows the same pattern: a struct for state, a `Msg` enum,
`update(&mut self, Msg) -> Task<Msg>`, `view(&self) -> Element<Msg>`, and
`subscription()`. `App` wraps each page's messages in `Message::Card` /
`Message::Webcam`. To add a page, copy that shape.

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
| `spec/usb.md` | X-T200 USB facts still to capture (product IDs, DeviceInfo, UVC endpoint type) |
| `packaging/udev/60-fujifilm-xt200.rules` | `uaccess` for vendor 0x04CB. Narrow it to product IDs once they're known. |
