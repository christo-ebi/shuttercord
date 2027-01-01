# ShutterCord

**An open-source companion app for the FUJIFILM X-T200.** Browse and import your
photos, shoot remotely with live view, and tag photos with your location, without
the official app.

![Home, Gallery, photo viewer and Remote screens in the Android app](docs/images/app-screens.png)

*The Android app, shown with its built-in simulated camera.*

> ShutterCord is an independent project. It is not affiliated with, endorsed by or
> supported by FUJIFILM. FUJIFILM and X-T200 are trademarks of their owner, used
> here only to say which camera the app works with.

## Features

- **Browse and import** over the camera's Wi-Fi or a USB cable. "Import new" copies
  only what you don't have yet. (RAW files need the cable: over Wi-Fi the camera only
  seems to offer JPEGs.)
- **Remote shooting** with live view: tap to focus, take a photo, and set ISO, white
  balance and film simulation.
- **Bluetooth shutter** without Wi-Fi, also as a Quick Settings tile.
- **Self-timer and interval shooting** for time-lapses.
- **Location and clock**: the camera tags photos with your phone's position and keeps
  the right time.
- **Private by design**: no account, no ads, no analytics, no servers. See
  [PRIVACY.md](PRIVACY.md).

The project has three programs built on one shared Rust core:

| Program | Runs on | What it's for |
| --- | --- | --- |
| **ShutterCord for Android** | Android 16 or newer | The main app, with everything above |
| **ShutterCord for Linux** | Linux desktop | Import, clock sync, live view and remote shooting |
| **`fxctl`** | Linux terminal | Scripting, testing and protocol research |

## Get started

**Use the app:** follow the [install guide](docs/install.md), then the
[Android guide](docs/user-guide.md) or the [desktop and `fxctl` guide](docs/desktop-guide.md).

**Try it without a camera:** in the Android app, tap **Explore with a simulated
camera**. On Linux, with [Rust](https://rustup.rs) 1.88 or newer:

```bash
cargo run --release -p fx-desktop -- --sim
```

**Build it yourself:** see the [build guide](docs/build.md).

## What works today

ShutterCord supports the **X-T200 only**. This table separates what has been used with a
real camera from what has only been tested with the simulated one.

| Feature | Android | Linux |
| --- | --- | --- |
| Pairing and clock sync over Bluetooth | ✅ Real camera | ✅ Real camera |
| Browse and import JPEGs over Wi-Fi | ✅ Real camera | ✅ Real camera |
| Live view and remote shooting over Wi-Fi | ✅ Real camera | ✅ Real camera |
| Location in new photos | ✅ Real camera | – |
| Import over USB | 🧪 Simulated only | ✅ Real camera |
| Bluetooth shutter, tile, self-timer and interval | 🧪 Simulated only | – |
| Video import and playback | 🧪 Simulated only | 🧪 Simulated only |
| USB webcam preview | – | 🧪 Other webcams only |

Known limits and what's planned next are in the [roadmap](docs/roadmap.md).

## Documentation

| I want to… | Read |
| --- | --- |
| Install the app and set up the camera | [Install guide](docs/install.md) |
| Learn the Android app | [Android guide](docs/user-guide.md) |
| Use the Linux app or `fxctl` | [Desktop guide](docs/desktop-guide.md) |
| Build from source | [Build guide](docs/build.md) |
| Understand how it works | [Architecture](docs/architecture.md) |
| See what's new | [Changelog](CHANGELOG.md) |
| Contribute | [CONTRIBUTING.md](CONTRIBUTING.md) |

Everything else is in the [documentation index](docs/README.md).

## Safe for your camera

The Android app never deletes or changes files on the camera's card. In every program,
a built-in safety policy checks each command before it is sent: formatting the card and
resetting the camera are always blocked, and so are commands we don't understand.
[How the policy works](docs/architecture.md#safety-policy).

## Clean-room project

ShutterCord contains no FUJIFILM code. The protocol was worked out by watching the traffic
between the camera and the official app, from public standards, and with the help of
other open-source projects. Every protocol fact is recorded in [`spec/`](spec/) with its
source. Credits are in [THIRD_PARTY.md](THIRD_PARTY.md).

## Licence

[MIT](LICENSE). The bundled Poppins fonts are under the
[SIL Open Font License 1.1](android/app/src/main/assets/licenses/Poppins-OFL.txt).
