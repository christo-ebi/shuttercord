# Documentation

Read these in order if you're new to the project:

| Doc | Read it to learn |
| --- | --- |
| [hardware.md](hardware.md) | How the X-T200 talks to a computer: USB modes, PTP transactions and containers, UVC webcam, BLE and Wi-Fi, and the safety blocklist |
| [architecture.md](architecture.md) | How the code is layered, the transport seam, transaction and import flows, the desktop runtime model, and where future phases plug in |
| [modules.md](modules.md) | A crate-by-crate, file-by-file tour with key types and gotchas |
| [development.md](development.md) | Building, working with or without a camera, adding protocol facts, operations and transports, and conventions |
| [remote-control-plan.md](remote-control-plan.md) | Proposal for focus, shutter and exposure controls in live view: what the camera exposes, how to identify the rest, safety and phases |

Using the Android app: [user-guide.md](user-guide.md). What it stores and why:
[../PRIVACY.md](../PRIVACY.md).

Background and roadmap: [../xt200-companion-plan.md](../xt200-companion-plan.md).

## Glossary

| Term | Meaning |
| --- | --- |
| **PTP** | Picture Transfer Protocol (ISO 15740), the camera's file-access protocol over USB |
| **PTP/IP** | PTP over TCP (CIPA DC-005), which Fuji uses over Wi-Fi |
| **Container** | One PTP message: a 12-byte header plus a payload (command, data, response or event) |
| **Transaction** | Command, then optional data, then response, all sharing one transaction ID |
| **Object handle** | PTP's numeric ID for a file or folder on the card |
| **Dataset** | A structured payload such as `DeviceInfo` or `ObjectInfo` |
| **UVC** | USB Video Class, the standard webcam protocol, handled by Linux's `uvcvideo` driver |
| **V4L2** | Video4Linux2, the Linux API for `/dev/videoN` |
| **MJPEG** | A video stream where every frame is a JPEG |
| **ZLP** | Zero-length packet, which marks the end of a USB transfer that fills its last packet exactly |
| **GATT** | The BLE attribute protocol: services and characteristics identified by UUID |
| **Scratch card** | A spare SD card for experiments; required for any card-changing command |
| **Seam** | A trait (`PtpTransport`, later `BleLink` and `NetBinder`) separating platform I/O from shared logic |
