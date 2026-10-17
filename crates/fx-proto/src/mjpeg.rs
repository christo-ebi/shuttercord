//! MJPEG helpers shared by the USB webcam preview and (later) the Wi-Fi live view.
//!
//! * [`FrameSplitter`] cuts a byte stream into JPEG frames (SOI `FFD8` … EOI `FFD9`).
//! * [`ensure_huffman_tables`] inserts the default Huffman tables (ITU T.81 Annex K.3),
//!   which UVC MJPEG frames routinely omit and most JPEG decoders require.

/// Incremental JPEG frame splitter.
#[derive(Default)]
pub struct FrameSplitter {
    buf: Vec<u8>,
    max_frame: usize,
}

impl FrameSplitter {
    pub fn new(max_frame: usize) -> Self {
        Self {
            buf: Vec::new(),
            max_frame,
        }
    }

    /// Feed bytes; returns every complete frame found so far.
    pub fn push(&mut self, data: &[u8]) -> Vec<Vec<u8>> {
        self.buf.extend_from_slice(data);
        let mut frames = Vec::new();
        loop {
            let Some(start) = find(&self.buf, &[0xFF, 0xD8]) else {
                // Keep a trailing 0xFF in case it starts the next SOI.
                let keep = usize::from(self.buf.last() == Some(&0xFF));
                self.buf.drain(..self.buf.len() - keep);
                break;
            };
            if start > 0 {
                self.buf.drain(..start);
            }
            match find(&self.buf[2..], &[0xFF, 0xD9]) {
                Some(end) => {
                    let end = end + 4;
                    frames.push(self.buf.drain(..end).collect());
                }
                None => {
                    if self.max_frame > 0 && self.buf.len() > self.max_frame {
                        // Lost sync; drop this SOI and rescan.
                        self.buf.drain(..2);
                        continue;
                    }
                    break;
                }
            }
        }
        frames
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

// ITU T.81 Annex K.3 typical Huffman tables.
const DC_LUMA_BITS: [u8; 16] = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
const DC_CHROMA_BITS: [u8; 16] = [0, 3, 1, 1, 1, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0];
const DC_VALS: [u8; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
const AC_LUMA_BITS: [u8; 16] = [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7D];
const AC_CHROMA_BITS: [u8; 16] = [0, 2, 1, 2, 4, 4, 3, 4, 7, 5, 4, 4, 0, 1, 2, 0x77];
const AC_LUMA_HEAD: [u8; 57] = [
    0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07,
    0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xA1, 0x08, 0x23, 0x42, 0xB1, 0xC1, 0x15, 0x52, 0xD1, 0xF0,
    0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0A, 0x16, 0x17, 0x18, 0x19, 0x1A, 0x25, 0x26, 0x27, 0x28,
    0x29, 0x2A, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3A,
];
const AC_CHROMA_HEAD: [u8; 58] = [
    0x00, 0x01, 0x02, 0x03, 0x11, 0x04, 0x05, 0x21, 0x31, 0x06, 0x12, 0x41, 0x51, 0x07, 0x61, 0x71,
    0x13, 0x22, 0x32, 0x81, 0x08, 0x14, 0x42, 0x91, 0xA1, 0xB1, 0xC1, 0x09, 0x23, 0x33, 0x52, 0xF0,
    0x15, 0x62, 0x72, 0xD1, 0x0A, 0x16, 0x24, 0x34, 0xE1, 0x25, 0xF1, 0x17, 0x18, 0x19, 0x1A, 0x26,
    0x27, 0x28, 0x29, 0x2A, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3A,
];

/// The tail of both AC tables is the run of codes `0xH2..=0xHA` (plus `0xH1` for some
/// rows); `first_low` gives the lowest low nibble for each high nibble 4..=F.
fn ac_vals(head: &[u8], first_low: [u8; 12]) -> Vec<u8> {
    let mut v = head.to_vec();
    for (i, lo) in first_low.iter().enumerate() {
        let hi = (i as u8 + 4) << 4;
        v.extend((*lo..=0xA).map(|l| hi | l));
    }
    v
}

fn default_dht() -> Vec<u8> {
    let ac_luma = ac_vals(&AC_LUMA_HEAD, [3, 3, 3, 3, 3, 2, 2, 2, 2, 2, 1, 1]);
    let ac_chroma = ac_vals(&AC_CHROMA_HEAD, [3, 3, 3, 3, 2, 2, 2, 2, 2, 2, 2, 2]);
    debug_assert_eq!(ac_luma.len(), 162);
    debug_assert_eq!(ac_chroma.len(), 162);
    let tables: [(u8, &[u8; 16], &[u8]); 4] = [
        (0x00, &DC_LUMA_BITS, &DC_VALS),
        (0x10, &AC_LUMA_BITS, &ac_luma),
        (0x01, &DC_CHROMA_BITS, &DC_VALS),
        (0x11, &AC_CHROMA_BITS, &ac_chroma),
    ];
    let body_len: usize = tables.iter().map(|(_, b, v)| 1 + b.len() + v.len()).sum();
    let mut out = vec![0xFF, 0xC4];
    out.extend_from_slice(&((body_len + 2) as u16).to_be_bytes());
    for (class_id, bits, vals) in tables {
        out.push(class_id);
        out.extend_from_slice(bits);
        out.extend_from_slice(vals);
    }
    out
}

/// Return `frame` with default Huffman tables inserted before SOS if it has none.
pub fn ensure_huffman_tables(frame: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    // Walk marker segments from SOI until SOS.
    let mut i = 2;
    while i + 4 <= frame.len() && frame[i] == 0xFF {
        let marker = frame[i + 1];
        if marker == 0xC4 {
            return frame.into();
        }
        if marker == 0xDA {
            let mut out = Vec::with_capacity(frame.len() + 432);
            out.extend_from_slice(&frame[..i]);
            out.extend_from_slice(&default_dht());
            out.extend_from_slice(&frame[i..]);
            return out.into();
        }
        let len = u16::from_be_bytes([frame[i + 2], frame[i + 3]]) as usize;
        i += 2 + len;
    }
    frame.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_jpeg() -> Vec<u8> {
        let img = image::RgbImage::from_fn(32, 16, |x, y| {
            image::Rgb([(x * 8) as u8, (y * 16) as u8, 128])
        });
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90)
            .encode_image(&img)
            .unwrap();
        out
    }

    /// Remove every DHT segment, as a UVC camera would send it.
    fn strip_dht(jpeg: &[u8]) -> Vec<u8> {
        let mut out = jpeg[..2].to_vec();
        let mut i = 2;
        loop {
            let marker = jpeg[i + 1];
            if marker == 0xDA {
                out.extend_from_slice(&jpeg[i..]);
                return out;
            }
            let len = u16::from_be_bytes([jpeg[i + 2], jpeg[i + 3]]) as usize;
            if marker != 0xC4 {
                out.extend_from_slice(&jpeg[i..i + 2 + len]);
            }
            i += 2 + len;
        }
    }

    #[test]
    fn default_tables_match_encoder_tables() {
        let jpeg = sample_jpeg();
        let stripped = strip_dht(&jpeg);
        assert!(stripped.len() < jpeg.len());
        let fixed = ensure_huffman_tables(&stripped);
        let a = image::load_from_memory(&jpeg).unwrap().to_rgb8();
        let b = image::load_from_memory(&fixed).unwrap().to_rgb8();
        assert_eq!(a, b);
        // Already-complete frames are untouched.
        assert!(matches!(
            ensure_huffman_tables(&jpeg),
            std::borrow::Cow::Borrowed(_)
        ));
    }

    #[test]
    fn splitter_handles_chunking_and_garbage() {
        let jpeg = sample_jpeg();
        let mut stream = vec![0x00, 0x11, 0xFF];
        stream.extend_from_slice(&jpeg);
        stream.extend_from_slice(&[0xAA; 7]);
        stream.extend_from_slice(&jpeg);
        let mut s = FrameSplitter::new(1 << 20);
        let mut frames = Vec::new();
        for chunk in stream.chunks(13) {
            frames.extend(s.push(chunk));
        }
        assert_eq!(frames, vec![jpeg.clone(), jpeg]);
    }
}
