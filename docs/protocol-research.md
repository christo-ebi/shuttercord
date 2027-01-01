# Protocol research

How to record and decode what the camera says, to add a feature or check a fact. You don't
need any of this to use or build ShutterCord.

What is already known is in [`spec/`](../spec/), and explained in
[How the camera talks](hardware.md).

- [Before you start](#before-you-start)
- [Explore over Bluetooth](#explore-over-bluetooth)
- [Explore over Wi-Fi](#explore-over-wi-fi)
- [Record the official app over Bluetooth](#record-the-official-app-over-bluetooth)
- [Record the official app over Wi-Fi](#record-the-official-app-over-wi-fi)
- [Write down what you found](#write-down-what-you-found)

## Before you start

- **Stay clean-room.** Watch the traffic; never decompile the app or the firmware. See
  [CONTRIBUTING.md](../CONTRIBUTING.md#1-clean-room).
- **Only record your own devices**, on a network and phone that belong to you.
- **Keep captures private.** They contain pairing tokens, addresses, serial numbers and
  sometimes your location. Save them under `captures/`, which git ignores.
- **Change one thing at a time**, and note the time of each action. Repeat it: bytes that
  differ between identical runs are counters, times or tokens.

The commands below assume `fxctl` is on your `PATH`. From the source folder, use
`cargo run -p fxctl --` instead.

## Explore over Bluetooth

List nearby FUJIFILM cameras and save what they advertise:

```bash
fxctl ble scan --json captures/ble/adv/pairing.json
```

List the camera's services and characteristics, without pairing:

```bash
fxctl ble gatt AA:BB:CC:DD:EE:FF --json captures/ble/gatt/map.json
```

Add `--no-read` to avoid reading values, which can make the camera show a pairing prompt.

Print notifications from one characteristic while you use the camera:

```bash
fxctl ble watch AA:BB:CC:DD:EE:FF CHARACTERISTIC_UUID
```

## Explore over Wi-Fi

You need a pairing first (`fxctl ble pair`).

```bash
fxctl wifi probe --join
```

This turns on the camera's Wi-Fi, joins it, records how the camera answers, and reconnects
your previous network. The transcript is saved under `captures/wifi/`.

With one Wi-Fi adapter, your computer is offline while it runs. To stay online, use a cable,
your phone's USB tethering, or a second adapter chosen with `--interface`.

To see what the camera offers for remote control, run this and change settings on the camera:

```bash
fxctl wifi remote-probe
```

## Record the official app over Bluetooth

Android can record all Bluetooth traffic to a file.

1. On the phone, open **Developer options** and turn on the **Bluetooth HCI snoop log**. Then
   turn Bluetooth off and on.
2. Use one feature in the official app.
3. Create a bug report on your computer:

   ```bash
   adb bugreport bugreport.zip
   ```

4. Find the log inside it. The path varies by phone:

   ```bash
   unzip -l bugreport.zip | grep -i btsnoop
   ```

5. Extract only that file, using the path you found:

   ```bash
   unzip -j bugreport.zip 'FS/data/misc/bluetooth/logs/btsnoop_hci.log' -d captures/ble/
   ```

6. **Delete `bugreport.zip`.** It holds a lot of unrelated personal data.
7. Decode the log, for your camera's address only:

   ```bash
   python3 -I tools/btsnoop_decode.py captures/ble/btsnoop_hci.log spec/gatt.yaml AA:BB:CC:DD:EE:FF
   ```

You get a timeline of every read, write and notification, using the names from the spec. Turn
the snoop log off when you're done.

## Record the official app over Wi-Fi

The camera's network isn't encrypted, so another Wi-Fi card can listen in. Your card must
support monitor mode, and your computer is offline while recording.

1. Pair the camera with the **phone** if your computer was paired last.
2. Run this, then start an import in the official app. It reports the camera's channel:

   ```bash
   tools/wifi_capture.sh find-channel
   ```

3. Record on that channel. When it says "Recording", use one feature on the phone, then press
   Ctrl-C. Your Wi-Fi is restored afterwards:

   ```bash
   sudo tools/wifi_capture.sh capture CHANNEL
   ```

4. Decode the recording:

   ```bash
   python3 -I tools/wifi_pcap_decode.py captures/wifi/app/FILE.pcap spec/ptp.yaml
   ```

## Write down what you found

1. Describe it in `spec/ble.md`, `spec/wifi.md` or `spec/usb.md`: what you did, what you saw,
   and how sure you are. Give the capture an ID such as `cap-wifi-20261020-app`.
2. Add the codes to `spec/ptp.yaml` or `spec/gatt.yaml`, using that ID as the `source`. See
   [Add a protocol fact](development.md#add-a-protocol-fact).
3. **Leave out private values**: tokens, addresses, serial numbers, network names and
   locations.
