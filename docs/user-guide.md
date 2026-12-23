# Using CamFX (Android)

An app for the FUJIFILM X-T200: browse and import the card over Wi-Fi or a cable,
shoot remotely with live view, press the shutter over Bluetooth, and tag photos
with your location. Android 16 or newer.

No camera at hand? On Home, tap **Explore with a simulated camera**: it behaves
like an X-T200, so you can try everything.

## Pair once

1. On the camera: **MENU/OK → SET UP → CONNECTION SETTING → Bluetooth SETTINGS →
   PAIRING REGISTRATION**, and leave it on that screen.
2. In the app: **Pair a camera → Start**, with the camera near the phone.
3. If the camera asks to set its clock from the phone, press **OK** on the camera.

After that the app finds the camera by itself. **Settings → Forget this camera**
undoes it.

## Browse and import

- **Connect** (Home) or the **Gallery** tab joins the camera's own Wi-Fi. Your
  mobile data keeps working. Android asks once to join; **Settings → Connect
  without asking** stops that.
- **By cable**: set the camera's **USB MODE** to **USB CARD READER**, plug it in
  and tap the USB button. It's faster than Wi-Fi.
- The gallery groups photos by day. Filters show new files, photos, videos or
  RAW files. Long-press to select several, then save them.
- **Import new photos** (Home) copies everything not imported before, even files
  you have since deleted from the phone. **Settings → Forget import history**
  starts again.
- **Settings → Saving** chooses where files go (Pictures, the camera folder, or a
  folder you pick), how they're sorted (by day, by month, or one folder), and the
  photo size (original, or the camera's phone-sized copy over Wi-Fi).

## The viewer

- Swipe between photos; pinch or double-tap to zoom (the full-resolution file
  loads as you zoom in).
- The details show the exposure, the lens, the **film simulation** and where the
  photo was taken.
- **Save to phone** copies it. Once it's on the phone, **Share** sends the phone's
  copy to another app and the bin deletes the phone's copy. Android asks first.
  The camera keeps its file.
- Videos show their length. Saved to the phone, they play right there.

## Shoot

- **Remote** (Wi-Fi): live view, tap to focus, the shutter, and ISO, white balance
  and film simulation.
- **Bluetooth shutter** (Home): a shutter button with no Wi-Fi and no live view.
  Hold the button to keep the shutter pressed (a burst in continuous mode).
- **Quick Settings tile**: add **Shutter** to your Quick Settings (edit the panel,
  drag it in). A tap takes a photo without opening the app. The first tap connects
  (a few seconds; the camera must be on, or wake it with a half-press). Then the
  connection stays up for three minutes, so later taps are instant.

- **Self-timer and interval**: the **Timer** button on Remote and on the Bluetooth
  shutter sets a delay (2, 5 or 10 seconds) and an interval (a photo every 2
  seconds to 5 minutes, 10 to 300 photos or until stopped). Press the shutter to
  start, and again to stop. Over Bluetooth the interval goes on when you leave the
  screen or turn the phone's screen off; the notification has a **Stop timer**
  button. On Remote it ends when you leave Remote. For long intervals, turn off the
  camera's auto power off.

## Location and clock

- **Share location** sends the phone's position to the camera over Bluetooth, and
  the camera writes it into new photos. It stays on in the background (with a
  notification) until you turn it off.
- **Camera clock → Sync now** sets the camera's clock from the phone. It can also
  sync every time the app connects.

## If something goes wrong

- **The camera doesn't answer over Bluetooth**: it may be asleep after a Wi-Fi
  session or auto power-off. Half-press its shutter. The app keeps trying.
- **Photos you saved before reinstalling the app are imported again, or videos
  won't play**: Android hides files from a reinstalled app. Allow access in
  **Settings → Saving → Copies from before a reinstall**.
- **Anything else**: **Settings → Share diagnostics** creates a log of what the
  app did (no photos, no location) to send with a bug report.

See [PRIVACY.md](../PRIVACY.md) for what the app stores and why.
