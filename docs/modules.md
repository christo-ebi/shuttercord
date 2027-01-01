# Module guide

Where to find things in the code. Read the [architecture](architecture.md) first to see how
the pieces fit together.

- [Repository layout](#repository-layout)
- [Shared core](#shared-core)
- [Linux programs](#linux-programs)
- [Android app](#android-app)
- [Spec and tools](#spec-and-tools)

## Repository layout

```text
android/             Android app (Kotlin, Jetpack Compose)
  app/                 the app itself
  baselineprofile/     generates the start-up profile
crates/              Rust code: shared core and Linux programs
spec/                protocol facts, with sources
docs/                documentation
packaging/udev/      USB permission rule for Linux
tools/               scripts for capturing and decoding camera traffic
.github/workflows/   automatic checks
```

| Crate | In one line | Used on |
| --- | --- | --- |
| [`fx-proto`](#fx-proto-codecs-and-policy) | Turns bytes into types and back; the safety policy | Both |
| [`fx-transport`](#fx-transport-connections) | USB, Wi-Fi and Bluetooth interfaces; the simulated camera | Both |
| [`fx-session`](#fx-session-protocol-logic) | Transactions, listing, importing, remote control | Both |
| [`fx-flow`](#fx-flow-multi-step-flows) | Pair, sync, turn on Wi-Fi, connect | Both |
| [`fx-store`](#fx-store-and-fx-model) | Saved pairings | Both |
| [`fx-model`](#fx-store-and-fx-model) | Facts about each camera model | Both |
| [`fx-ffi`](#fx-ffi-the-bridge-to-android) | The core's interface for Kotlin | Android |
| [`fx-linux`](#fx-linux-and-fx-ble-bluez) | Joining Wi-Fi and finding cameras on Linux | Linux |
| [`fx-ble-bluez`](#fx-linux-and-fx-ble-bluez) | Bluetooth through BlueZ | Linux |
| [`fx-v4l`](#fx-v4l-webcams) | Webcam capture | Linux |
| [`fxctl`](#fxctl-command-line-tool) | Command-line tool | Linux |
| [`fx-desktop`](#fx-desktop-linux-app) | Linux app; the program is called `xt200-companion` | Linux |

## Shared core

### `fx-proto`: codecs and policy

No I/O and no async code. Decoders return an error on bad input and never panic.

| File | Contents |
| --- | --- |
| `build.rs` | Generates the code tables from `spec/*.yaml` |
| `codec.rs`, `container.rs` | PTP's basic types and its 12-byte message header |
| `dataset.rs` | `DeviceInfo`, `ObjectInfo`, `StorageInfo`, `DevicePropDesc` |
| `ptpip.rs` | Wi-Fi message framing and FUJIFILM's greeting |
| `ble.rs`, `ble_payload.rs` | Bluetooth identifiers; token, time, location, shutter and Wi-Fi messages |
| `fuji_remote.rs` | Names and values for ISO, white balance, film simulation and focus points |
| `policy.rs` | The [safety policy](architecture.md#safety-policy) |
| `exif.rs`, `mov.rs` | Photo metadata, including FUJIFILM's own tags; video length |
| `mjpeg.rs` | Adds the tables that webcam JPEGs leave out |

### `fx-transport`: connections

| File | Contents |
| --- | --- |
| `lib.rs` | The `PtpTransport` trait, and `AnyTransport` for choosing one at runtime |
| `ble.rs` | The `BleCentral` and `BleLink` traits |
| `usb.rs` | `UsbTransport`: finds a camera on Linux, or takes an open handle on Android |
| `ptpip.rs` | `PtpIpTransport`, `LiveViewStream` and `EventStream` for Wi-Fi |
| `tcp.rs` | `NetRoute`: keeps connections on the camera's network |
| `sim.rs`, `sim_ble.rs` | The simulated camera: a card with photos, one RAW file and one video; remote mode; Bluetooth |
| `sim_photos/` | Its 48 pictures, drawn by `examples/sim_photos.rs` (no real photographs) |

Good to know:

- USB reads are large (512 KiB), which is what makes downloads fast.
- A read that times out is cancelled cleanly, so the connection stays usable.
- The simulated camera logs every command it receives. Tests use that to prove that blocked
  commands never arrive.

### `fx-session`: protocol logic

| File | Contents |
| --- | --- |
| `ptp.rs` | `PtpSession`: runs transactions, and has a method for each camera operation |
| `import.rs` | Importing: naming, skipping, progress; the `ImportSink` trait |
| `remote.rs` | `RemoteDriver`: remote shooting between live view frames |
| `ble.rs` | `CameraBle`: registering, clock, location, turning on Wi-Fi |

The most used `PtpSession` methods:

| Method | What it does |
| --- | --- |
| `open()`, `close()` | Start and end a session over USB |
| `open_fuji_wifi()`, `fuji_wifi_enter_gallery()` | The same over Wi-Fi, then make the card visible |
| `list_files()`, `list_files_by_index()` | List the card over USB, or over Wi-Fi |
| `object_info()`, `thumbnail()`, `download()` | Read one file's details, thumbnail or contents |
| `transaction()` | The base of all the others: check the policy, send, stream, check the reply |

Good to know:

- Over Bluetooth, registering must be the first thing on every connection. Otherwise the
  camera disconnects.
- During pairing, only send the time when the camera asks. An unrequested time makes it
  report a failure.

### `fx-flow`: multi-step flows

The sequences shared by every program, written against the
[platform seams](architecture.md#platform-seams).

| Function | What it does |
| --- | --- |
| `pair` | Find the camera, register, answer its questions, save the pairing |
| `connect_paired` | Reconnect to a saved camera |
| `sync` | Set the clock, and optionally a location |
| `wake_wifi`, `connect_wifi` | Turn on the camera's Wi-Fi, join it and open a session |
| `geotag::share_location` | Keep a Bluetooth link open for location and the shutter |

### `fx-store` and `fx-model`

- **`fx-store`** saves pairings in a JSON file that only the user can read. The token in it
  works like a password, so it's never logged.
- **`fx-model`** holds facts about each camera model, such as USB product IDs. Over
  Bluetooth, identify the camera by its device name: its model number says `X-A5`, because
  FUJIFILM reused that camera's Bluetooth firmware.

### `fx-ffi`: the bridge to Android

What Kotlin sees of the core, exported with UniFFI.

| File | Contents |
| --- | --- |
| `companion.rs` | `CompanionCore`: saved cameras, pairing, clock, location, connecting |
| `camera.rs` | `Camera`: a connected gallery, with photos, thumbnails, downloads and imports |
| `live.rs` | `LiveRemote`: live view and remote shooting |
| `import.rs` | Imports into a Kotlin `ImportSinkFfi`, saving one file while the next downloads |
| `ble.rs`, `wifi.rs` | Adapters for the Kotlin side of the seams |
| `error.rs` | `CameraError`, with messages the app can show as they are |
| `log.rs`, `fault.rs` | The diagnostics log; simulated faults for tests |
| `stress.rs` | Tests for lost links, cancelling and slow storage |

## Linux programs

### `fx-linux` and `fx-ble-bluez`

- **`fx-linux`** joins the camera's Wi-Fi with NetworkManager (`nm.rs`), and restores the
  previous network when the returned `WifiGuard` goes away.
- **`fx-ble-bluez`** talks to BlueZ over D-Bus in pure Rust, so no Bluetooth development
  packages are needed. It leaves alone any connection that another program opened.

### `fx-v4l`: webcams

Reads webcams through the kernel's V4L2 interface, without extra libraries. Checks at compile
time make sure its data structures match the kernel's.

### `fxctl`: command-line tool

| File | Contents |
| --- | --- |
| `main.rs` | All commands except those below |
| `wifi.rs` | `fxctl wifi …`: probing and live view |
| `remote_test.rs` | `fxctl wifi remote-test`: checks remote shooting on a real camera |

How to use it: [Desktop guide](desktop-guide.md#fxctl).

### `fx-desktop`: Linux app

| File | Contents |
| --- | --- |
| `main.rs` | The window, tabs and start-up options |
| `card.rs` | Card import tab |
| `viewer.rs` | The photo viewer |
| `listing_cache.rs` | Remembers a card's listing, so Wi-Fi reconnects are quick |
| `bluetooth.rs` | Bluetooth tab |
| `webcam.rs`, `remote.rs` | Live view tab; remote shooting |

To add a tab, copy the shape of an existing one: state, messages, `update` and `view`.

## Android app

Everything is under `android/app/src/main/kotlin/dev/chris/xt200companion/`.

### `data`: state and logic

| File | Contents |
| --- | --- |
| `CameraRepository.kt` | Owns the camera connection and all app state. **Start reading here** |
| `ImportState.kt` | Import progress |
| `MediaStoreSink.kt`, `FolderSink.kt` | Save files to the media library, or to a chosen folder |
| `ImportIndex.kt`, `ImportHistory.kt` | Which files have been imported before |
| `SavedCopies.kt`, `MediaAccess.kt` | Find copies already on the phone |
| `LiveSession.kt` | A remote shooting session |
| `ShotTimer.kt` | Self-timer and interval |
| `AppIcon.kt` | The two launcher icons: one manifest entry each, switched as the user leaves the app |
| `Settings.kt`, `Diagnostics.kt` | Preferences; the log for bug reports |

### `link`: Android's side of the seams

| File | Contents |
| --- | --- |
| `AndroidBle.kt` | Bluetooth, one request at a time |
| `AndroidWifi.kt`, `CameraWifiAccess.kt` | Joining the camera's Wi-Fi, and doing it without a prompt |
| `AndroidUsb.kt` | USB permission and connection |
| `PhoneLocation.kt` | The phone's position |
| `CameraLinkService.kt` | The foreground service and its notification |
| `ShutterTileService.kt` | The Quick Settings tile |

### `ui`: screens

`XtApp.kt` holds navigation. Each screen has its own package: `home`, `gallery`, `viewer`,
`remote`, `shutter`, `importing`, `pairing` and `settings`. Shared parts are in `components`,
and colours and fonts in `theme`.

### Tests

| Where | Contents |
| --- | --- |
| `app/src/test` | Unit tests for the import history and the timer |
| `app/src/androidTest` | `SimulatedCameraTest`: whole features, on an emulator only |

> ⚠️ The UI tests delete imported photos. Read [Android UI tests](development.md#android-ui-tests)
> before running them.

## Spec and tools

| Path | Contents |
| --- | --- |
| `spec/ptp.yaml`, `spec/gatt.yaml` | Codes and identifiers. The build turns these into Rust |
| `spec/usb.md`, `spec/ble.md`, `spec/wifi.md` | What was observed on each link, and how |
| `tools/btsnoop_decode.py` | Decodes an Android Bluetooth log |
| `tools/wifi_capture.sh`, `tools/wifi_pcap_decode.py` | Record and decode the camera's Wi-Fi traffic |

How to use the tools: [Protocol research](protocol-research.md).
