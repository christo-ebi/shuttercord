# Third-party notices

No third-party protocol code has been ported yet. The USB slice is built only from
public standards:

- ISO 15740 (PTP) and the USB Still Image Capture Device Definition
- CIPA DC-005 (PTP/IP generic framing)
- ITU T.81 Annex K (default JPEG Huffman tables)
- Linux kernel UAPI `linux/videodev2.h` (V4L2 struct layouts)

When logic from libfuji (MIT) or libpict (Apache-2.0) is ported (plan §2), add its
copyright notice and licence text here, and keep libpict's NOTICE.

Rust crate dependencies keep their own licences (see `cargo tree`).
