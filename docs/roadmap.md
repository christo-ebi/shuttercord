# Roadmap

What's missing, what needs checking, and what may come next. There are no dates: this is a
spare-time project. For the detailed notes behind each item, see the
[work log](history/work-log.md).

## Needs checking on a real camera

These are built and tested with the simulated camera only. If you own an X-T200, trying one
and reporting back is a great way to help.

- [ ] **USB import on Android**
- [ ] **Bluetooth shutter:** does one press take exactly one photo?
- [ ] **Quick Settings tile:** connecting from the tile, and staying connected
- [ ] **Interval shooting:** the shortest interval the camera keeps up with, whether it
      stays awake, and whether it continues with the phone's screen off
- [ ] **Videos:** does the camera list them over Wi-Fi, and do they import and play?
- [ ] **Film simulation** in the viewer, over Wi-Fi
- [ ] **Connect without asking:** does Android skip its prompt?
- [ ] **Reconnecting over Bluetooth** after the camera has been asleep
- [ ] **USB webcam** preview on Linux

## Known limits

- **X-T200 only.** Other FUJIFILM cameras speak similar protocols, but none have been tried.
- **Android 16 or newer only**, and in English only.
- **No RAW over Wi-Fi.** The camera only seems to offer JPEGs. Use USB.
- **Wi-Fi import speed:** about 2.2 MB/s on the test phone, against 4.4 MB/s on a laptop.
- **Joining the camera's Wi-Fi** can take Android 15 to 30 seconds.
- **Exposure compensation is read-only** in Remote. How the official app sets it isn't fully
  understood.
- **Firmware updates won't be added.** A failed update could leave the camera unusable.

## Planned

- [ ] Import the photos you marked on the camera (needs a capture)
- [ ] Automatic transfer of new photos in the background (needs a capture)
- [ ] Video recording from Remote
- [ ] Translations
- [ ] Faster Wi-Fi imports

## Ideas

- Live view over USB on Android
- Packages for Linux distributions
- Publishing on an app store
- Support for other FUJIFILM cameras

"Needs a capture" means someone has to record the official app using the feature, so the
protocol can be understood. See [Protocol research](protocol-research.md).
