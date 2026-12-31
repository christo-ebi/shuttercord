# Remote control plan: focus, shutter and exposure

> **Historical document, not kept up to date.** See [History](README.md) and the current
> [documentation](../README.md).

Status (2026-10-20): phases 1–3 done and tested on the camera with
`fxctl wifi remote-test` (photos checked against their metadata): readout, tap to
focus, taking a photo, and ISO, white balance and film simulation. Exposure
compensation is read-only until `0x902E` is understood. Phases 4–5 are proposals. Based on a
capture of the official app (cap-wifi-20261020-app). The evidence is in [spec/wifi.md](../../spec/wifi.md), in
"Remote mode state" and "The official app in remote mode".

## Goal

Make the Live view tab a remote: take a picture, record a video, focus (tap the
preview), and set the exposure (compensation, ISO, white balance, film
simulation, and aperture or shutter speed where the camera's mode allows), with
the result appearing in the app right after.

## What we know

- **In remote mode the camera hands over control.** Its screen goes blank and
  its dials do nothing while live view runs.
- **The camera lists its remote controls.** Fuji operation `0x902B` returns one
  standard DevicePropDesc per control: type, writable or not, and every allowed
  value. GetDevicePropDesc refuses (IncompleteTransfer), but this list is what
  Camera Remote uses. It reflects the camera's dial: in P mode it has no
  aperture or shutter speed.
- **Current values come from the `D212` event list**, polled a few times a
  second; it includes focus status and shots remaining.
- **Every control has been seen in use.** Settings are plain
  SetDevicePropValue writes. Focus, shutter and movie use small Fuji
  operations. The shutter is the standard InitiateCapture over Wi-Fi, so
  Bluetooth is not needed.
- **Events on 55741** mark captures (`0xC004` start, `CaptureComplete` end) and
  focus (`0xC005`), each carrying the transaction ID that caused it.

## Features and how each works

| Feature | Commands (observed) | Confidence |
| --- | --- | --- |
| Take a photo | `InitiateCapture` (0, 0), then `0x9022`; wait for `CaptureComplete` | **Working**: complete within 1 s |
| Show the new photo | After `CaptureComplete`: object count rises; fetch handle 1 resized (`D226` = 1) | High (same path as the viewer) |
| Tap to focus | `0x9026`(point) → camera focuses, `D209` = 1, event `0xC005`; `0x9027` releases | **Working** (corners confirmed) |
| Exposure compensation | `5010` = EV × 1000 (−5 … +5, ⅓ steps). The app used `0x902E`(0) per step down; a direct write is untested | Medium |
| ISO | `SetDevicePropValue D02A` (Auto ceilings, L/H, 200–12800) | High |
| White balance | `SetDevicePropValue 5005` (10 values) | High; labels for the vendor values needed |
| Film simulation | `SetDevicePropValue D001` (1–11) | High; labels needed |
| Self-timer | `5012` (0, 2, 4) | Medium |
| Movie mode, record | `D246` = 1; `0x9020`(0, 0) to start, `0x9021`(start tid) to stop | High |
| Aperture, shutter speed | Should appear in `0x902B` in A, S or M mode | Unknown until a capture in those modes |
| Focus mode | Not offered in P mode (`500A` is reported but not listed) | Unknown |
| Readout and overlays | `D212` values, shots remaining (`D229`); grid and histogram from the preview | High |

## Safety design

- **A `RemoteSettings` policy tier** in `fx_proto::policy`, active only while
  the session is in remote mode:
  - **Property writes:** only codes on an allowlist of identified controls
    (`5010`, `D02A`, `5005`, `D001`, `5012`, `D246`, and aperture or shutter
    speed once seen). The value must be one the camera itself offered in its
    latest `0x902B` list, which fits the X-T200's exact options in its current
    mode.
  - **Operations:** InitiateCapture, `0x9020`, `0x9021`, `0x9022`, `0x9026`,
    `0x9027`, and `0x902B` (read).
  - `0x902E` stays blocked until its parameter is understood.
- **Snapshot and restore.** Record the remote settings when live view starts.
  Offer "Restore camera settings" on disconnect, and check whether the values
  persist after a session.
- Captures add files and never delete. The SD-card blocklist (DeleteObject
  without the scratch-card flag, FormatStore, `900C`/`900D`/`901D`) is
  unchanged.

## UI sketch (Live view tab, Wi-Fi)

- **Preview:** click to focus there, with a drawn focus box; green when
  `D209` = 1. Optional grid and histogram.
- **Shutter bar:**
  - a large shutter button (Space);
  - a photo/movie switch, with a record button in movie mode;
  - a thumbnail of the last shot, which opens the viewer.
- **Settings strip:** exposure compensation, ISO, white balance, film
  simulation and self-timer, plus aperture and shutter speed when the mode
  allows. Each is a stepper or menu built from `0x902B`, so only valid values
  appear.
- **Status:** shots remaining, battery, and "The camera is controlled by this
  app; its screen is off."

## Phases

| Phase | Work | Done when |
| --- | --- | --- |
| 1. Session plumbing | `fx-session`: `remote_props()` (`0x902B` decode), `D212` poll with names, an event reader for 55741; desktop readout | The readout matches the app's values during a session |
| 2. Shutter and focus | InitiateCapture with `CaptureComplete` wait; tap to focus (`0x9026`/`0x9027`); fetch and show the new photo | A click takes a photo that appears within ~1 s; tapping refocuses |
| 3. Settings | `RemoteSettings` policy tier; steppers from `0x902B`; snapshot and restore | Each control changes the next photo's EXIF as expected |
| 4. Movie | `D246`, start and stop, recording timer | A video records and appears in the gallery |
| 5. Gaps | Capture A, S and M modes; focus point corners; `0x902E` up; labels for white balance and film simulation | Aperture and shutter speed work in those modes |

Phases 1–4 need no further captures. Phase 5 needs one more session with
Camera Remote, in A, S and M modes.

## Open questions

- Do A, S and M modes add aperture (`5007`?) and shutter speed (`500D`?) to
  `0x902B`, and with which encodings?
- Is a direct `5010` write accepted, or must compensation go through `0x902E`?
- The focus point's coordinate layout (tap the four corners in a capture).
- What `0x9022`, `D245` and `D019` do.
- Do remote settings persist on the camera after the session?
