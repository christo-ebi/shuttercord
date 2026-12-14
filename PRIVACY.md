# Privacy

X-T200 Companion talks to your camera and nothing else. It has no account, no
ads, no analytics and no servers. Nothing leaves your phone unless you send it.

## What the app uses, and why

| Permission | Used for | When |
| --- | --- | --- |
| Nearby devices (Bluetooth) | Finding, pairing with and waking the camera; the Bluetooth shutter | While you use those features |
| Wi-Fi state and network | Joining the camera's own Wi-Fi to browse and import | While connected; your other connections stay up |
| Internet | Talking to the camera at its address on its own Wi-Fi (PTP/IP) | Only to the camera; no other address is contacted |
| Location (optional) | Sending the phone's position to the camera so it tags new photos | Only while "Share location" is on |
| Notifications | The ongoing notice while connected, importing, sharing location or holding the shutter | While that runs |
| Photos and videos (optional) | Seeing copies the app saved before it was reinstalled, so they aren't downloaded again | Only if you allow it in Settings → Saving |
| USB | Importing over a cable when the camera is in USB CARD READER mode | When you plug the camera in |

## What stays on your phone

- **Your photos and videos**, copied from the camera to the folder you chose
  (Pictures, DCIM, or one you picked). The camera's own files are never changed
  or deleted by the app.
- **The paired camera**: its model, firmware version, Bluetooth address and Wi-Fi
  network name, so the app can reconnect.
- **The import history**: names, sizes and capture times of the files imported,
  so "Import new" can skip them.
- **Settings**: theme, colours, where to save, and similar.
- **A diagnostics log** of what the app did (connections, imports, errors). It
  includes the camera's Bluetooth address and Wi-Fi name, file names and your phone
  model, not your location or your photos. It leaves the phone only if you tap
  *Share diagnostics* in Settings and choose where to send it.

Your location goes only to the camera, over Bluetooth, while sharing is on. The
app doesn't store it, and the camera writes it into the photos you take (EXIF GPS),
as it does with the official app.

The app's data is not backed up to the cloud (Android backup is off). Uninstalling
the app deletes everything above except the photos and videos you imported.
