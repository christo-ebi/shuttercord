# Architecture

This page covers how the code is layered, why it's built that way, and how data
moves through it. For the hardware background, read [hardware.md](hardware.md)
first. For each crate's internals, see [modules.md](modules.md).

---

## 1. Goals that shape the design

1. **One core, two apps.** A Linux desktop app and (later) an Android app share the
   same Rust code for every byte on the wire.
2. **Platform code only opens handles.** Android doesn't let Rust open USB devices,
   Wi-Fi networks or BLE connections directly. So the core never opens anything
   itself. It is *handed* a transport.
3. **Testable without a camera.** A simulated camera sits behind the same seam, so
   tests, the CLI and the GUI all run on any machine.
4. **Clean room and safety by construction.** Protocol facts live in `spec/` with
   sources. Dangerous operations are blocked in code.

---

## 2. Layers

```mermaid
flowchart TB
  subgraph Apps["Apps (Linux)"]
    D["fx-desktop<br/><i>iced GUI · binary: xt200-companion</i>"]
    C["fxctl<br/><i>CLI dev tool</i>"]
  end

  subgraph Core["Shared core (platform-neutral)"]
    S["fx-session<br/><i>transactions · browse · import</i>"]
    P["fx-proto<br/><i>pure codecs · policy · no I/O</i>"]
    M["fx-model<br/><i>per-model facts</i>"]
  end

  T{{"fx-transport :: PtpTransport<br/><i>the seam</i>"}}

  subgraph IO["Linux I/O implementations"]
    U["UsbTransport<br/><i>nusb / usbfs</i>"]
    SIM["SimCamera<br/><i>in-memory responder</i>"]
    V["fx-v4l<br/><i>V4L2 webcam capture</i>"]
  end

  SPEC[("spec/ptp.yaml")] -. build.rs generates tables .-> P

  D --> S
  C --> S
  D --> V
  C --> V
  S --> P
  S --> T
  T --> U
  T --> SIM
  SIM --> P
  D --> M
  C --> M
  U --> CAM[("X-T200<br/>USB CARD READER")]
  V --> UVC[("X-T200<br/>USB WEBCAM via uvcvideo")]
```

Dependencies only point downward. Two rules keep the layers honest:

| Rule | Why |
| --- | --- |
| `fx-proto` has **no I/O** and no async | Codecs can be unit-tested, fuzzed, and reused on any platform |
| `fx-session` depends only on the `PtpTransport` **trait**, never on `nusb` | The same session runs over USB, the simulator, and later TCP (Wi-Fi) or an Android fd |

`fx-v4l` sits outside the PTP stack. Webcam mode is plain UVC, which the Linux
kernel already handles, so the apps use `fx-v4l` directly.

---

## 3. The transport seam

```rust
pub trait PtpTransport: Send {
    fn send(&mut self, data: &[u8]) -> impl Future<Output = Result<(), TransportError>> + Send;
    fn recv(&mut self) -> impl Future<Output = Result<Vec<u8>, TransportError>> + Send;
    fn describe(&self) -> String;
}
```

- `send` writes **one whole container**. The transport handles link framing, for
  example USB zero-length packets.
- `recv` returns **some bytes**. Chunk boundaries carry no meaning. The session
  reassembles containers from their `length` headers, so a stream transport (TCP)
  fits the same trait.

| Implementation | Where | Notes |
| --- | --- | --- |
| `UsbTransport` | `fx-transport/src/usb.rs` | Claims the Still Image interface, finds the bulk endpoints, 512 KiB reads, timeouts, stall recovery |
| `SimCamera` | `fx-transport/src/sim.rs` | Parses commands and queues responses; feature `sim` |
| `AnyTransport` | `fx-transport/src/lib.rs` | Enum that dispatches to either, so apps can switch at runtime |
| *PTP/IP over TCP* | — | Phase 3 |
| *Android USB fd* | — | Phase 4b: `nusb::Device::from_fd` into the same `UsbTransport` logic |

The plan (§7) defines two more seams for later phases: `BleLink` (GATT
read/write/subscribe by UUID) and `NetBinder` ("give me a socket routed over the
camera's Wi-Fi").

---

## 4. A transaction, end to end

Here is `PtpSession::download(handle, sink)` over USB:

```mermaid
sequenceDiagram
  participant App as App (CLI/GUI)
  participant S as PtpSession
  participant Pol as Policy
  participant T as UsbTransport
  participant Cam as Camera

  App->>S: download(handle, sink)
  S->>Pol: check(GetObject, params, data_out?)
  Pol-->>S: Ok
  S->>T: send(Command 0x1009, tid=N, [handle])
  T->>Cam: bulk OUT (+ ZLP if needed)
  loop until payload complete
    Cam-->>T: bulk IN chunk
    T-->>S: recv() bytes
    S->>App: sink(chunk, total_len)
  end
  Cam-->>T: Response container
  T-->>S: recv() bytes
  S->>S: check tid == N and code == OK
  S-->>App: Ok(())
```

Key points in `fx-session/src/ptp.rs`:

- **Streaming.** Data goes to a `sink(chunk, total)` callback rather than being
  buffered, so a 4 GB movie never sits in memory. `get_data` is the buffering
  convenience for small datasets.
- **Leftover buffer.** If a `recv` returns bytes past the end of one container, they
  are kept for the next read.
- **Errors are typed.** `SessionError::Response { code, name, op }` gives readable
  messages ("camera answered InvalidObjectHandle (0x2009) to GetObjectInfo"), and
  `response_code()` lets callers branch on specific codes.

---

## 5. Import flow

`fx_session::import` is shared by `fxctl import` and the GUI's import buttons:

```
for each CameraEntry:
    target = dest / YYYY-MM-DD / sanitised filename
    if target exists with the same size  → Skipped
    else download → target.EXT.part  →  fsync  →  rename to target
progress callback: Started / Bytes (every 256 KiB) / Finished / Skipped / Failed
a transport error stops the run (the link is gone or out of sync)
```

The design choices behind it:

- **Idempotent.** Re-running copies only new files. The "already imported" check is
  a file-size comparison, with no database yet. `fx-store` (SQLite history) is
  planned.
- **Crash-safe.** A partial file never has the final name.
- **Untrusted names.** A camera-supplied filename can't escape the destination
  folder: `/`, `\` and `..` are neutralised.

---

## 6. Desktop app runtime model

`fx-desktop` uses **iced** (Elm architecture: `State → view → Message → update`).

```mermaid
flowchart LR
  subgraph UI["UI thread (iced)"]
    U[update / view]
  end
  subgraph RT["tokio executor"]
    CONN["connect / list / thumbnails / import<br/>(hold Arc&lt;Mutex&lt;PtpSession&gt;&gt;)"]
    POLL["USB poll every 2 s"]
  end
  subgraph TH["webcam-capture thread"]
    CAP["V4L2 dequeue → JPEG decode → RGBA"]
  end
  U -- Task::perform / Task::stream --> CONN
  CONN -- Msg --> U
  POLL -- Msg::Listed --> U
  CAP -- "mpsc (cap. 2)" --> U
```

- **One session, shared.** The open `PtpSession` lives in `Arc<tokio::Mutex<…>>`.
  Thumbnail loading and import each take the lock **per operation**, so they
  interleave safely, because PTP allows only one transaction at a time.
- **Hot-plug.** A subscription polls USB every 2 s. It auto-connects when exactly one
  FUJIFILM PTP device appears, and drops the connection when that device
  disappears.
- **Webcam preview.** Capture runs on a dedicated OS thread, because V4L2 calls
  block. JPEG decoding also happens there, so the UI thread only uploads RGBA. The
  channel holds two frames: if the UI falls behind, the thread blocks, V4L2's
  buffers fill, and the driver drops frames instead of building up latency.
  Leaving the tab drops the subscription, which drops the channel, which stops
  the thread and stream.

---

## 7. Spec-driven code tables

```
spec/ptp.yaml  ──(fx-proto/build.rs)──▶  $OUT_DIR/codes.rs  ──▶  fx_proto::codes::{operations, responses, events, properties, object_formats}
```

Each YAML entry has a `code`, `name` and `source`. The build script turns names into
constants (`GetObjectHandles` → `GET_OBJECT_HANDLES`) and a `name(code)` lookup for
display. **Adding a protocol fact means adding a spec line**, which keeps the
clean-room record and the code in sync. See [development.md](development.md#adding-a-protocol-fact).

---

## 8. What's next, and where it plugs in

| Phase (plan §9) | New pieces | Plugs in at |
| --- | --- | --- |
| 2 · BLE on Linux | `fx-ble-bluez` (`bluer`), `BleLink` trait, `spec/gatt.yaml`, pairing/time/geotag/shutter in `fx-session` | New seam beside `PtpTransport` |
| 3 · Wi-Fi PTP/IP | TCP `PtpTransport`, Fuji init handshake in `fx_proto::ptpip`, OK-prompt state, event pump, live view via `mjpeg::FrameSplitter` | Existing `PtpSession` unchanged |
| 4b · Android | `fx-ffi` (UniFFI), `fx-uvc` (userspace UVC) | Kotlin supplies fds / `BleLink` / `NetBinder` |
| — | `fx-store` (SQLite: pairings, import history) | Replaces the size-based dedupe |
