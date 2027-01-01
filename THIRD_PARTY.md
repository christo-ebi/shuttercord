# Third-party notices

ShutterCord itself is [MIT licensed](LICENSE). This page credits the standards, projects and
components it builds on. No protocol code has been copied from another project.

## Public standards

- ISO 15740 (PTP) and the USB Still Image Capture Device Definition
- CIPA DC-005 (PTP/IP)
- ITU T.81 Annex K (default JPEG Huffman tables)
- Linux kernel headers: `linux/videodev2.h` (V4L2)
- Bluetooth SIG Assigned Numbers, and the BlueZ D-Bus API documentation

## Projects that provided protocol facts

Facts from these projects were used as hints. The `source` and `note` fields in
[`spec/`](spec/) say which ones, and what has been confirmed on an X-T200.

### furble (MIT)

https://github.com/gkoh/furble: the shape of the Bluetooth shutter messages.

### ExifTool

https://exiftool.org: the published tables of FUJIFILM's photo metadata tags, used to read
the film simulation. No ExifTool code is used.

### libfuji (MIT)

From https://github.com/petabyt/libfuji (read 2026-10-17, commit 34af78a), each
confirmed on an X-T200 before use ([`spec/wifi.md`](spec/wifi.md)):

- The PTP/IP init request layout on port 55740: version `0x8F53E4F2` first, then a
  16-byte GUID, then a fixed 54-byte UTF-16LE client name (82 bytes in total), and
  retrying the init after an `InitFail` (`lib/fuji.c`, `lib/fujiptp.h`).
- After the init, USB-style PTP containers on the command socket; OpenSession with
  transaction ID 1 (`lib/fuji.c`, libpict `PTP_IP_USB`).
- The protocol properties `D212`, `D222`, `DF00`, `DF01`, `DF21`–`DF25`, the client
  mode values and the gallery/remote sequences (`lib/fuji.c`, `lib/fujiptp.h`).
- Live view: InitiateOpenCapture, ports 55741/55742, and the 18-byte frame header
  whose first u32 is the frame length (`ptp_fuji_read_liveview_frame`).

No libfuji source code is copied. libfuji's licence:

    MIT License — Copyright (c) 2026 Daniel Cook.
    Permission is hereby granted, free of charge, to any person obtaining a copy of
    this software … (full text: https://github.com/petabyt/libfuji/blob/master/LICENSE)

If code from libfuji (MIT) or libpict (Apache-2.0) is ever ported, its copyright notice and
licence text must be added here, along with libpict's NOTICE file.

## Bundled components

Rust crate dependencies keep their own licences (see `cargo tree --format "{p} {l}"`). Most are
MIT or Apache-2.0.

- **UniFFI** (Mozilla), Mozilla Public License 2.0: connects the Rust core to the Android app. Used unmodified; source: <https://github.com/mozilla/uniffi-rs>.
- **option-ext**, Mozilla Public License 2.0: used by the Linux app. Used unmodified; source: <https://github.com/soc/option-ext>.
- **Poppins** (Indian Type Foundry), SIL Open Font License 1.1: `android/app/src/main/res/font/poppins_*.ttf`, subset to Latin, punctuation and symbols (fontTools `pyftsubset`) to keep the app small; other scripts fall back to the system font. Licence text: `android/app/src/main/assets/licenses/Poppins-OFL.txt` (also shipped inside the app) and `docs/history/design/mockup-src/fonts/OFL.txt`.
- **material-color-utilities** (Kotlin port by MaterialKolor, of Google's Material Color Utilities), Apache License 2.0: colour schemes from a photo's colour.
- **Material Icons** (Google), Apache License 2.0: the `m-*.svg` icons on the website, `site/assets/icons/`.
- **Blowfish** (Nuno Coração), MIT License: the website's Hugo theme, a submodule in `site/themes/blowfish`. Its other icons are from Font Awesome Free, CC BY 4.0.
- The app's look is inspired by the general style of ArchiveTune (GPL-3.0). No code, assets or branding from it are used.
