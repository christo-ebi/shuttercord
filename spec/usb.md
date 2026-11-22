# USB (plan §10.3)

Standard PTP facts are in `ptp.yaml` (source: ISO 15740). X-T200-specific facts go
here once captured; until then each is an open item.

| Fact | Value | Source |
| --- | --- | --- |
| Vendor ID | 0x04CB | plan §3 |
| Product ID, USB CARD READER | **0x02E0** | `fxctl devices`, 2026-10-18 |
| Product ID, USB WEBCAM | _todo_ | capture |
| GetDeviceInfo operations/properties | _todo_ | `fxctl info` → `captures/usb/deviceinfo/` |
| Property descriptors | _todo_ | `fxctl props` |
| UVC streaming endpoint type (iso/bulk) | _todo_ | `lsusb -v` in webcam mode (open question, plan §12) |
| UVC formats and sizes | _todo_ | `fxctl webcam list` |

## Speed (2026-10-18)

`fxctl bench` on a 5.21 MB JPEG, link USB 2.0 High Speed (480 Mbit/s):

| Method | Throughput | Per request |
| --- | --- | --- |
| GetObject | 11.9 MB/s | 0.44 s |
| GetPartialObject 64 KiB | 5.4 MB/s | 12 ms |
| GetPartialObject 256 KiB | 10.8 MB/s | 24 ms |
| GetPartialObject 1 MiB | 11.6 MB/s | 90 ms |
| GetPartialObject 4 MiB | 11.8 MB/s | 222 ms |

USB 2.0 manages ~35–40 MB/s in practice, so ~12 MB/s is the camera's limit (card
read and USB controller), not the link. Per-request overhead is ~8 ms (vs ~100 ms
over Wi-Fi), so 4 MiB chunks cost nothing on either link.

**GNOME:** `gvfsd-gphoto2` auto-mounts the camera when it is plugged in
(`gio mount -l` shows `gphoto2://04cb_USB_PTP_<serial>/`) and holds the interface, so
opening it fails with "busy" until it is unmounted (`gio mount -u <uri>`).

## Android (0.5.0)

The app opens the camera through `UsbManager`: the system grants permission (or the
user opens the app from the "USB device attached" prompt, filtered on vendor 0x04CB
class 6), `UsbDeviceConnection.getFileDescriptor()` is duplicated and handed to Rust,
and `UsbTransport::from_fd` claims the still-image interface with `nusb`
(`Device::from_fd`, no kernel driver to detach on Android). A device with only a video
interface is reported as USB WEBCAM mode. Files are listed once with
GetObjectHandles + GetObjectInfo, sorted newest first by capture date, and numbered
1..N like the Wi-Fi gallery. Previews over USB are the original JPEGs (decoded scaled
down), since the Wi-Fi resized download is not available. Untested on hardware.
