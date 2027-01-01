# Documentation

New here? Start with the [project README](../README.md) for what ShutterCord is and what works.

## Using ShutterCord

| Page | What it covers |
| --- | --- |
| [Install](install.md) | Getting the app onto your phone or computer, and setting up the camera |
| [Android guide](user-guide.md) | Pairing, importing, remote shooting, location, troubleshooting |
| [Desktop guide](desktop-guide.md) | The Linux app and the `fxctl` command-line tool |
| [Privacy](../PRIVACY.md) | What the app stores, and why it needs each permission |

## Developing ShutterCord

Read these in order if you're new to the code:

| Page | What it covers |
| --- | --- |
| [Build](build.md) | Tools you need, building each program, signing a release |
| [Architecture](architecture.md) | The layers, how data flows, and why it's designed this way |
| [How the camera talks](hardware.md) | A primer on the X-T200's USB, Bluetooth and Wi-Fi protocols |
| [Module guide](modules.md) | What each crate and Android package contains |
| [Development](development.md) | Working without a camera, testing, adding features, conventions |
| [Protocol research](protocol-research.md) | Capturing and decoding the camera's traffic |
| [Contributing](../CONTRIBUTING.md) | Ground rules and how to send a change |
| [Roadmap](roadmap.md) | Known limits, what needs checking, and what's next |

## Reference

- [`spec/`](../spec/): every known protocol fact with its source, for
  [Bluetooth](../spec/ble.md), [Wi-Fi](../spec/wifi.md) and [USB](../spec/usb.md)
- [Third-party notices](../THIRD_PARTY.md)
- [History](history/README.md): the original plans and work log. Useful for *why* a
  decision was made, but not kept up to date.

## Glossary

| Term | Meaning |
| --- | --- |
| **PTP** | Picture Transfer Protocol (ISO 15740), how the camera shares files over USB |
| **PTP/IP** | PTP over a network. The X-T200 uses its own variant over Wi-Fi |
| **Container** | One PTP message: a 12-byte header plus its content |
| **Transaction** | One PTP request: a command, optional data, then a response |
| **Object handle** | The number PTP uses to identify a file or folder on the card |
| **Dataset** | A structured PTP payload, such as `DeviceInfo` or `ObjectInfo` |
| **BLE** | Bluetooth Low Energy, used for pairing, the clock, location and the shutter |
| **GATT** | How a BLE device organises its data: services containing characteristics |
| **UVC** | USB Video Class, the standard webcam protocol |
| **V4L2** | The Linux interface for webcams (`/dev/videoN`) |
| **UniFFI** | The tool that lets the Kotlin app call the Rust core |
| **Seam** | An interface that each platform implements in its own way, such as "join this Wi-Fi network" |
| **Simulated camera** | A fake X-T200 inside the core, for trying and testing everything without hardware |
