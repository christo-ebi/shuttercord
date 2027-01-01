# Architecture

How ShutterCord is put together, how data moves through it, and why. If you haven't worked with
camera protocols before, read [How the camera talks](hardware.md) as well. For what's in
each folder, see the [module guide](modules.md).

- [The big picture](#the-big-picture)
- [Design goals](#design-goals)
- [Layers](#layers)
- [Platform seams](#platform-seams)
- [Following a tap: connect and import](#following-a-tap-connect-and-import)
- [Inside a PTP transaction](#inside-a-ptp-transaction)
- [Remote shooting](#remote-shooting)
- [Safety policy](#safety-policy)
- [The Android app](#the-android-app)
- [The desktop app](#the-desktop-app)
- [Protocol tables from the spec](#protocol-tables-from-the-spec)

## The big picture

One shared core, written in Rust, knows how to talk to the camera. Three programs use it:

```mermaid
flowchart TB
  A["Android app<br/>Kotlin, Compose"] --> FFI["fx-ffi<br/>Kotlin bindings"]
  D["Linux app<br/>fx-desktop"] --> LX["fx-linux<br/>Linux Bluetooth and Wi-Fi"]
  C["fxctl<br/>command line"] --> LX
  FFI --> CORE["Shared Rust core<br/>flows, sessions, transports, codecs"]
  LX --> CORE
  CORE --> CAM[("X-T200")]
```

The camera has three links, and each has its own job:

| Link | Used for |
| --- | --- |
| **Bluetooth** | Pairing, clock, location, the shutter, and turning on the camera's Wi-Fi |
| **Wi-Fi** | Browsing, importing, live view and remote shooting |
| **USB** | Browsing and importing by cable |

Bluetooth is too slow for photos, so a typical session starts there and moves to Wi-Fi.

## Design goals

1. **Write the protocol once.** Every byte sent to the camera comes from the shared core.
   The apps draw the screens and deal with their platform.
2. **Let the platform open connections.** Android doesn't let native code open USB devices
   or join networks. So the core doesn't open them either: it is *handed* a connection.
3. **Work without a camera.** A simulated camera sits behind the same interfaces, so
   tests and all three programs run anywhere.
4. **Be safe by construction.** Dangerous commands are blocked in code, and every protocol
   fact has a recorded source.

## Layers

Dependencies only point downwards:

```mermaid
flowchart TB
  subgraph Programs
    FFI[fx-ffi]
    DESK[fx-desktop]
    CTL[fxctl]
  end
  subgraph Flows["Multi-step flows"]
    FLOW["fx-flow<br/>pair, sync, wake Wi-Fi, connect"]
    STORE["fx-store<br/>saved pairings"]
  end
  subgraph Protocol
    SESS["fx-session<br/>transactions, import, remote control"]
    PROTO["fx-proto<br/>codecs and safety policy"]
  end
  subgraph Links
    TRANS["fx-transport<br/>USB, Wi-Fi, simulated camera"]
    BLUEZ["fx-ble-bluez<br/>Linux Bluetooth"]
  end
  FFI --> FLOW
  DESK --> LINUX["fx-linux"]
  CTL --> LINUX
  LINUX --> FLOW
  LINUX --> BLUEZ
  FLOW --> SESS
  FLOW --> STORE
  SESS --> TRANS
  SESS --> PROTO
  TRANS --> PROTO
  BLUEZ --> TRANS
```

The diagram leaves out a few direct shortcuts. Two small crates stand to the side:
`fx-model` holds facts about each camera model, and `fx-v4l` reads webcams on Linux.

Two rules keep the layers clean:

| Rule | Why |
| --- | --- |
| `fx-proto` does no I/O and has no async code | It can be tested with plain bytes, on any platform |
| `fx-session` only knows the `PtpTransport` trait, never a specific link | The same code runs over USB, Wi-Fi and the simulated camera |

## Platform seams

A *seam* is an interface that each platform fills in its own way. These are the only
places where platform code meets the core:

| Seam | What it does | Linux | Android |
| --- | --- | --- | --- |
| `BleCentral`, `BleLink` | Find a camera and talk over Bluetooth | BlueZ over D-Bus | `AndroidBle.kt` |
| `WifiJoiner` | Join the camera's network, and leave it again | NetworkManager | `AndroidWifi.kt` |
| `NetRoute` | Send traffic to the camera's network only | Bind to the interface | Bind to the Android network |
| `PtpTransport` | Exchange PTP messages | `nusb` or TCP | The same, with a USB handle from Android |
| `ImportSink` | Save an imported file | A folder | The media library or a chosen folder |

The two protocol seams are deliberately small:

```rust
pub trait PtpTransport: Send {
    fn send(&mut self, data: &[u8]) -> impl Future<Output = Result<(), TransportError>> + Send;
    fn recv(&mut self) -> impl Future<Output = Result<Vec<u8>, TransportError>> + Send;
    fn describe(&self) -> String;
}
```

- `send` writes one whole message.
- `recv` returns whatever bytes have arrived. The session puts messages back together
  using the length in their header, so USB and TCP both fit.

`BleLink` is similar: read, write and subscribe, addressed by characteristic UUID. That
keeps the core independent of both BlueZ and Android's Bluetooth classes.

**Why routing matters.** The camera is always at `192.168.0.1`, an address many home
routers also use. Binding each socket to the camera's network avoids confusing the two,
and lets a phone keep using mobile data.

## Following a tap: connect and import

What happens between tapping **Connect** and having photos on your phone:

```mermaid
sequenceDiagram
  participant App
  participant Core as Rust core
  participant Cam as X-T200
  App->>Core: connect
  Core->>Cam: Bluetooth: present the saved pairing token
  Core->>Cam: Bluetooth: please start Wi-Fi
  Cam-->>Core: Wi-Fi is ready
  Core->>App: join this network
  App-->>Core: joined
  Core->>Cam: Wi-Fi: greeting, open a session, enter the gallery
  Core-->>App: connected, with the number of photos
  App->>Core: import
  loop each new file
    Core->>Cam: read the file
    Core->>App: save it
  end
```

`fx-flow` runs the connection steps, and `fx-session` runs everything after that. If a step
fails, the core returns an error with a message that can be shown to the user as it is.

### Import guarantees

- **No half-finished photos.** A file is written under a temporary name, or as a hidden
  entry on Android, and only appears once it's complete.
- **No duplicates.** On Linux, a file is skipped if one with the same name and size is
  already there. The Android app also keeps an import history (name, size and capture time),
  so it doesn't bring back photos you've deleted.
- **Names are not trusted.** A file name from the camera can't escape the destination
  folder.
- **Little waiting.** On Android, each file is saved while the next one downloads. Files are
  still saved one at a time.
- **A broken link stops the import** instead of failing every remaining file.

## Inside a PTP transaction

All file access uses PTP, where every request is a *transaction*: a command, optional data,
then a response. This is `PtpSession::download`:

```mermaid
sequenceDiagram
  participant App
  participant S as PtpSession
  participant P as Policy
  participant T as Transport
  participant Cam as X-T200
  App->>S: download(handle)
  S->>P: is GetObject allowed?
  P-->>S: yes
  S->>T: command
  T->>Cam: send
  loop until all data has arrived
    Cam-->>T: bytes
    T-->>S: bytes
    S-->>App: chunk
  end
  Cam-->>S: response: OK
```

- **Data is streamed**, so a large video never has to fit in memory.
- **One transaction at a time.** The camera can't handle more, so the session sits behind a
  lock. Thumbnails and imports take turns, one request each.
- **A transaction is never cut in half.** Stopping in the middle would leave the link out of
  sync. On Android, a request that has started runs to its end even if the screen that asked
  for it is gone.
- **Errors are specific**, for example "camera answered InvalidObjectHandle (0x2009) to
  GetObjectInfo".

## Remote shooting

In remote mode the camera uses three connections: commands (TCP 55740), events (55741) and
a stream of JPEG frames (55742) of 640×480 pixels at about 30 frames a second.

`RemoteDriver` in `fx-session` runs the conversation. Between frames it sends waiting
commands (focus, take a photo, change a setting), reads the camera's state every half
second, and handles its events. The Android and Linux apps share this driver and only draw
the result.

The camera tells the app which values each setting can have right now, so the choices on
screen always match its current mode.

## Safety policy

The X-T200 can't back up its settings, and some undocumented commands write to the card. So
every command passes a check in `fx_proto::policy` **before** it is sent. A blocked command
never reaches the camera.

| Command | Normally | With card changes allowed |
| --- | --- | --- |
| Read anything: files, details, settings | ✅ | ✅ |
| Take a photo or focus | ✅ | ✅ |
| Set ISO, white balance or film simulation, in remote mode, to a value the camera offered | ✅ | ✅ |
| Delete or upload files, and known commands that write to the card | ❌ | ✅ |
| Change any other setting | ❌ | ❌ |
| Format the card or reset the camera | ❌ | ❌ |
| Any manufacturer command we haven't identified | ❌ | ❌ |

"Card changes allowed" means `--scratch-card` in `fxctl`, or the switch **Allow deleting
photos on the camera** in the Linux app. The Android app never allows them.

Bluetooth writes are stricter still: only the exact kinds of messages seen from the official
app are accepted.

The detailed list, with command codes, is in
[How the camera talks](hardware.md#6-safety-what-could-harm-the-camera-or-the-card).

## The Android app

```mermaid
flowchart TB
  UI["ui: Compose screens"] --> REPO["data: CameraRepository"]
  REPO --> LINK["link: Bluetooth, Wi-Fi, USB, location, services"]
  REPO --> CORE["fx-ffi: Rust core"]
  CORE -. "calls back into" .-> LINK
```

- **`CameraRepository` owns the camera connection** for the whole app, not one screen.
  Screens show its state and call its functions, so moving between screens or turning the
  phone doesn't drop the link.
- **`CameraLinkService`** is a foreground service. It keeps the app alive while it's
  connected, importing or shooting, and shows the notification. It has no logic of its own.
- **[UniFFI](https://mozilla.github.io/uniffi-rs/)** generates the Kotlin side of `fx-ffi`
  at build time. Rust `async` functions become Kotlin `suspend` functions.
- **Images cross as JPEG bytes**, and Kotlin decodes them.
- **Rust panics don't crash the app.** They come back as an ordinary `CameraError`.
- **`ShotTimer`** runs the self-timer and interval. Shots are due at fixed times from the
  start, so small delays don't add up, and a missed shot doesn't stop the rest.

## The desktop app

`fx-desktop` uses [iced](https://iced.rs). Each tab has its own state, messages, `update`
and `view`.

- **The interface never waits for the camera.** Camera work runs in background tasks, which
  send messages back.
- **USB is checked every two seconds.** A camera is connected as soon as it appears.
- **Webcam frames** are read and decoded on their own thread. If the window can't keep up,
  frames are dropped, so the picture never falls behind.

## Protocol tables from the spec

The protocol's codes aren't typed into the source. They come from two files:

```text
spec/ptp.yaml   →  fx-proto/build.rs  →  fx_proto::codes
spec/gatt.yaml  →  fx-proto/build.rs  →  fx_proto::ble
```

Each entry has a code, a name and **the source of the fact**. Adding one line makes a named
constant available in the code, so the clean-room record and the code can't drift apart. See
[Add a protocol fact](development.md#add-a-protocol-fact).

The other formats, such as the Bluetooth messages and the Wi-Fi greeting, are written by
hand in `fx-proto` and documented in [`spec/`](../spec/).
