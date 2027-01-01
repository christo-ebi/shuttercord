# Android guide

How to use ShutterCord on your phone. Not installed yet? See the [install guide](install.md).

- [Try it without a camera](#try-it-without-a-camera)
- [Pair your camera](#pair-your-camera)
- [Import photos](#import-photos)
- [Browse and view](#browse-and-view)
- [Shoot from your phone](#shoot-from-your-phone)
- [Location and clock](#location-and-clock)
- [Settings](#settings)
- [If something goes wrong](#if-something-goes-wrong)

## Try it without a camera

On **Home**, tap **Explore with a simulated camera**. It behaves like an X-T200, so you
can try every screen.

## Pair your camera

You only do this once.

1. On the camera, open **MENU/OK → SET UP → CONNECTION SETTING → Bluetooth SETTINGS →
   PAIRING REGISTRATION**, and leave it on that screen.
2. In the app, tap **Pair a camera**, then **Start**. Keep the camera close to the phone.
3. If the camera asks to set its clock from the phone, press **OK** on the camera.

From now on the app finds the camera by itself. To undo it, use
**Settings → Forget this camera**.

## Import photos

### Over Wi-Fi

1. Turn the camera on.
2. Tap **Connect** on Home, or open the **Gallery** tab. The phone joins the camera's own
   Wi-Fi, and your mobile data keeps working.
3. Android asks to join the network the first time. To skip this next time, use
   **Settings → Connect without asking**.
4. Tap **Import new photos** on Home to copy everything you haven't imported before.

### By USB cable

This is faster than Wi-Fi, and it's the way to get RAW files.

1. On the camera, set **USB MODE** to **USB CARD READER**.
2. Plug it into the phone, tap the **USB** button on Home, and allow access.

### What "new" means

The app remembers what it has imported, so **Import new photos** skips those files even if
you've deleted them from the phone since. To start again, use
**Settings → Forget import history**.

To copy only some photos, long-press one in the Gallery, select the others, then save them.

## Browse and view

**In the Gallery**, photos are grouped by day. Filters show only new files, photos,
videos or RAW files.

**In the viewer:**

- Swipe to move between photos. Pinch or double-tap to zoom; the full-size photo loads as
  you zoom in.
- The details show the exposure, lens, film simulation and where the photo was taken.
- **Save to phone** copies the photo. Once it's saved, you can **Share** it, or delete the
  phone's copy with the bin button.
- Videos play in the app once they're saved to the phone.

Deleting only ever affects the copy on your phone. The app never deletes anything from the
camera.

## Shoot from your phone

There are two ways, depending on whether you need to see through the camera:

| | Remote | Bluetooth shutter |
| --- | --- | --- |
| **Open it from** | The **Remote** tab | The **Bluetooth shutter** card on Home |
| **Connection** | Wi-Fi | Bluetooth only |
| **Live view** | Yes | No |
| **You can** | Tap to focus, take photos, set ISO, white balance and film simulation | Take photos; hold the button for a burst in continuous mode |

### Shutter in Quick Settings

Take a photo without opening the app: edit your Quick Settings panel and drag in the
**Shutter** tile.

The first tap connects, which takes a few seconds. The camera must be on; if it's asleep,
half-press its shutter. The connection then stays up for three minutes, so further taps
are instant.

### Self-timer and interval shooting

The **Timer** button is on both the Remote and Bluetooth shutter screens.

1. Choose a **delay** (2, 5 or 10 seconds), an **interval** (a photo every 2 seconds to
   5 minutes), or both.
2. For an interval, choose how many photos (10 to 300), or keep going until you stop it.
3. Press the shutter to start. Press it again to stop.

For long time-lapses:

- Use the **Bluetooth shutter**. It carries on with the phone's screen off or while you use
  other apps, and its notification has a **Stop timer** button. On Remote, the timer ends
  when you leave the screen.
- Turn off **auto power off** on the camera.

## Location and clock

- **Share location** sends your phone's position to the camera, which writes it into new
  photos. It keeps working in the background, with a notification, until you turn it off.
- **Camera clock → Sync now** sets the camera's clock from the phone. You can also have it
  sync every time the app connects.

## Settings

| Setting | What it does |
| --- | --- |
| **Save photos to**, **Save videos to** | Pictures, the camera folder, or any folder you choose, including an SD card |
| Folders | One per day, one per month, or everything together |
| **Photo size** | Full-size originals, or smaller copies (about 2 MP) that import faster over Wi-Fi |
| **Appearance** | Light, dark or black theme, with colours from your latest photo, your wallpaper or a fixed palette |
| **App icon** | Two icons to choose from. The home screen changes when you leave the app; if you had placed the icon there yourself, you may need to add it again |
| **Connect without asking** | Joins the camera's Wi-Fi without Android's prompt |
| **Copies from before a reinstall** | Lets the app see photos it saved before it was reinstalled |

## If something goes wrong

**The camera doesn't answer.**
It may be asleep, which often happens after a Wi-Fi session. Half-press the camera's
shutter button. The app keeps trying in the meantime.

**Connecting over Wi-Fi is slow.**
Android can take 15 to 30 seconds to find the camera's network. If the camera shows a
message, press **OK** on it.

**The camera says "NOT FOUND".**
Press **BACK** on the camera, then connect again.

**Photos are imported again after reinstalling the app, or old videos won't play.**
Android hides files from a reinstalled app. Allow access under **Settings → Saving →
Copies from before a reinstall**.

**New photos have no location.**
On the camera, open **Bluetooth SETTINGS → SMARTPHONE SYNC. SETTING** and choose an option
that includes **LOCATION**. Location sharing also pauses while you use the camera's Wi-Fi.

**RAW files are missing.**
Connect by [USB cable](#by-usb-cable). Over Wi-Fi the camera only seems to offer JPEGs.

**Something else.**
Use **Settings → Share diagnostics** to create a log you can attach to a bug report. It
contains no photos and no location, but it does include file names, your phone model, and
the camera's Bluetooth address and Wi-Fi name. Read it before posting it publicly.

What the app stores, and why, is in [PRIVACY.md](../PRIVACY.md).
