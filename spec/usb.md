# USB (plan §10.3)

Standard PTP facts are in `ptp.yaml` (source: ISO 15740). X-T200-specific facts go
here once captured; until then each is an open item.

| Fact | Value | Source |
| --- | --- | --- |
| Vendor ID | 0x04CB | plan §3 |
| Product ID, USB CARD READER | _todo_ | capture: `lsusb -v -d 04cb:` |
| Product ID, USB WEBCAM | _todo_ | capture |
| GetDeviceInfo operations/properties | _todo_ | `fxctl info` → `captures/usb/deviceinfo/` |
| Property descriptors | _todo_ | `fxctl props` |
| UVC streaming endpoint type (iso/bulk) | _todo_ | `lsusb -v` in webcam mode (open question, plan §12) |
| UVC formats and sizes | _todo_ | `fxctl webcam list` |
