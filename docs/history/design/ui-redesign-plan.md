# UI redesign plan: new look, save location, dark mode

> **Historical document, not kept up to date.** See [History](../README.md) and the current
> [documentation](../../README.md).

Status: **implemented in 0.5.0** (approved 2026-11-21 with the mockup defaults: Poppins,
colours from the latest photo, Remote as a tab). Differences from the plan:

- Theme is **System / Light / Dark / Black**; with System, "Black when the phone is dark".
- Settings stay in SharedPreferences (`AppSettings`) rather than DataStore.
- Colour schemes use MaterialKolor's `material-color-utilities` only (tonal spot), not the
  full MaterialKolor Compose library, to avoid its Compose Multiplatform dependencies.
- The gallery's "New since last import" filter is not done; filters are All / Photos / RAW / Videos.
- Not yet: predictive-back shrink of the viewer beyond the default, baseline profile and
  Macrobenchmark (D7).

Mockups (rendered from `mockup-src/*.html`):

| Board | What it shows |
| --- | --- |
| [01-main-screens.png](01-main-screens.png) | Home, Gallery (selection), Viewer, Remote: dark theme |
| [02-settings-storage-themes.png](02-settings-storage-themes.png) | Settings, "Save photos to" sheet, light mode, pure black (import screen) |
| [03-motion.png](03-motion.png) | The six main animations, plus the rules for motion |

## Direction

Inspired by the *style* of [ArchiveTune](https://github.com/rukamori/ArchiveTune):

- Material 3 Expressive, with colours taken from the content.
- Warm, tinted dark surfaces.
- Big rounded "bento" cards.
- Icon badges in Material shapes (cookie, clover, flower).
- Pill chips and buttons.
- A floating pill navigation bar.
- Full-bleed hero images that fade into the background.

ArchiveTune is GPL-3.0 and its name and logo are not licensed: **we copy no code and no branding**, only the general visual language.

What it means here:

| ArchiveTune | X-T200 Companion |
| --- | --- |
| Album art sets the colour scheme | **The latest photo sets the colour scheme** (seed colour from the newest imported or viewed photo) |
| Hero artist / album header | Home hero: latest photo as backdrop, camera status pill, big Connect / Open gallery button |
| Stats bento tiles | Photos on card, New to import, Remote, Location tiles |
| Player on a blurred art background | Viewer on a blurred, colour-matched photo backdrop |
| Grouped settings with shaped badges | Same (Appearance, Saving, Camera, About) |

## 1. Theme and dark mode

- **Theme:** System / Light / Dark, shown as a connected button group in Settings → Appearance.
- **Pure black:** an option for OLED screens. Surfaces become black and near-black, and the accents stay.
- **Colours:**
  - **From your latest photo** (default).
  - **Wallpaper** (Material You `dynamicDark/LightColorScheme`).
  - **Fixed palette**: four presets.
- **Implementation:**
  - [MaterialKolor](https://github.com/jordond/MaterialKolor) (Apache-2.0) builds a full M3 scheme from one seed colour (style `Expressive`) and animates between schemes.
  - The seed colour is picked from the photo's thumbnail. It is stored, so the app opens in the same colours.
  - All colours animate when the seed changes (600 ms).
  - Status and navigation bar icons follow light or dark mode.
  - The splash screen gets a dark variant.
- **Typography:** Poppins (OFL), bundled at 3 weights (about 480 KB) and listed in `THIRD_PARTY.md`. The M3 Expressive type scale, with emphasised styles for the large titles.
- **Shapes:**
  - Cards 28 dp, chips and buttons fully rounded.
  - Icon badges use `MaterialShapes` (Cookie9Sided, Clover4Leaf, Flower, Pentagon, Puffy).
  - Grids round only the outer corners of each block.

## 2. Save photos and videos to a custom location

A "Save photos to" bottom sheet (board 2) with three choices:

| Option | Where | Permission | In Google Photos |
| --- | --- | --- | --- |
| Pictures (default, today's behaviour) | `Pictures/X-T200/…` | none | yes |
| Camera folder | `DCIM/X-T200/…` | none | yes |
| Choose a folder… | Any folder via the system folder picker, including SD card or USB drive | the user grants that folder (persisted) | only if the folder is scanned media storage |

The sheet also offers:

- **Inside it:** By day (`2026-11-21/`, default), By month (`2026-11/`) or One folder, with a live example path.
- **Videos somewhere else:** an optional separate destination for videos. Otherwise videos follow photos (`Movies/` or `DCIM/` when using media storage).

Implementation:

- `SaveTarget` = `Media(root: Pictures|DCIM, layout)` or `Folder(treeUri, layout)`.
- The existing `MediaStoreSink` takes the root and layout.
- A new `FolderSink` uses `DocumentsContract`:
  - It writes `.<name>.part` through `openFileDescriptor("w")` + `detachFd`, then renames on commit and deletes on abort.
  - It skips duplicates by listing the destination folder once per import (name + size).
- No Rust changes: both sinks implement the existing `ImportSinkFfi`.
- The folder grant is kept with `takePersistableUriPermission`. If it is revoked (folder deleted, SD card removed), the import stops with "Can't write to <folder>; choose it again" and Settings shows the problem.
- The destination is always shown on the import screen.
- Changing the location affects new imports only; nothing is moved.

## 3. New layout and screens (board 1)

- **Navigation:**
  - Four top-level destinations in a floating pill bar: **Home, Gallery, Remote, Settings**. Each has its own back stack (Navigation 3).
  - The bar hides while scrolling down and returns on scroll up.
  - Viewer, Import and Pairing are full-screen on top of it.
  - Gallery and Remote, when not connected, show an empty state with a Connect button that connects in place.
- **Home:**
  - Hero with the latest photo, a status pill, a two-line title and the main action button (Connect, then Open gallery).
  - Clock and location are round status badges next to the button; tapping one opens its sheet.
  - Bento grid, and a strip of recent photos.
  - Everything the current Home has stays, regrouped.
- **Gallery:**
  - Grouped by day with sticky headers.
  - Filter chips: All, New since last import, Photos, Videos.
  - Video badge with duration.
  - Selection: hold, then drag to select a run. A floating action pill offers Save, Select all and Close.
- **Viewer:**
  - Shared-element zoom from the thumbnail; blurred backdrop.
  - Pager dots; "Save to phone" pill, Share, Zoom.
  - Details card: exposure, lens, film simulation, location.
    - **Needs EXIF** from the preview JPEG (Android `ExifInterface` on the bytes; there is no protocol work for this).
- **Remote:**
  - Full-bleed live view with a LIVE pill.
  - Connected button group for ISO / WB / film simulation.
  - Cookie-shaped shutter in a floating toolbar, with a last-shot thumbnail.
- **Import:**
  - The photo being copied sits in a cookie shape, ringed by a wavy progress indicator.
  - Saved / Already here / Failed tiles, and the destination folder.
- **Settings:**
  - Appearance: theme, pure black, colours.
  - Saving: photos, videos, layout.
  - Camera: clock on connect, location sharing, forget camera.
  - About: version, licences, simulator.

## 4. Motion (board 3)

All motion uses `MotionScheme.expressive()` springs. With "Remove animations" turned on in Android, motion becomes simple fades.

| # | Animation | How |
| --- | --- | --- |
| 1 | Thumbnail → viewer | `SharedTransitionLayout`; corners 10→28 dp; backdrop blur fades in; predictive back shrinks the viewer with your finger |
| 2 | Connect button | Pill morphs into a rotating cookie (`MaterialShapes` morph + `LoadingIndicator`) with step text, then springs out as "Open gallery". On failure: a shake and the error colour |
| 3 | Colours | Seed change animates every colour (600 ms) |
| 4 | Nav bar | Indicator pill stretches to the new tab, then snaps in; icon fills; hides on scroll |
| 5 | Selection | Cell shrinks and rounds; the tick pops in with overshoot; drag to select; the count rolls like an odometer |
| 6 | Shutter | Cookie squashes to a circle while held (haptic), white flash on release, spins back; the shot flies to the corner tile |

Also:

- Home cards stagger in (40 ms apart).
- Thumbnails fade and scale in from 0.96.
- Numbers count up.
- The status dot pulses while searching.

Performance target: 120 Hz with no dropped frames. A baseline profile and a Macrobenchmark for gallery scrolling are in phase D7.

## 5. Phases

| Phase | Content | Check |
| --- | --- | --- |
| D1 | Settings store (DataStore, migrating the existing prefs); theme mode, pure black, Poppins, MaterialKolor, photo-seeded colours | Screenshot tests light / dark / black; existing UI tests still pass |
| D2 | Settings screen + "Save photos to" sheet; `MediaStoreSink` roots and layouts; `FolderSink` | Import to Pictures, DCIM and a chosen folder on the emulator; revoked folder message |
| D3 | Navigation shell (floating bar, four tabs) + new Home | UI tests updated |
| D4 | Gallery: day groups, filters, drag-select, selection pill, video badges | Selection and download tests |
| D5 | Viewer: shared element, backdrop, details card (EXIF) | Zoom and download tests |
| D6 | Remote and Import restyle | Remote and import tests |
| D7 | Motion polish, reduced-motion path, baseline profile, Macrobenchmark | Frame timing on the emulator; release smoke test |

Each phase ends with passing tests, a release build smoke test and a commit; versions go 0.5.0 → 0.6.0.

## Decisions needed before starting

1. **Font:** Poppins (as in the mockups) or the phone's system font (Roboto Flex)?
2. **Default colours:** from the latest photo (as mocked), or the phone's wallpaper (Material You)?
3. **Remote as a tab** in the nav bar (as mocked), or only from Home?
4. **Scope of the first step:** do D1 + D2 first (dark mode and save location, the two concrete asks), or the whole redesign in one go?
