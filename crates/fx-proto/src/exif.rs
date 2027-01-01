//! Just enough EXIF to check what the camera did with a photo: ISO, exposure bias,
//! and the raw tags of Fujifilm's maker notes (white balance, film mode, focus
//! position, …). Reads the APP1 segment at the start of a JPEG, so the first few
//! hundred KB of a file are enough. Pure parsing; no I/O.

/// A tag's value: numbers for the numeric types, text for ASCII.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Numbers(Vec<f64>),
    Text(String),
    Bytes(Vec<u8>),
}

impl Value {
    pub fn first(&self) -> Option<f64> {
        match self {
            Value::Numbers(n) => n.first().copied(),
            _ => None,
        }
    }
}

impl std::fmt::Display for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Value::Numbers(n) => {
                let parts: Vec<String> = n.iter().map(|v| format!("{v}")).collect();
                f.write_str(&parts.join(" "))
            }
            Value::Text(s) => write!(f, "{s:?}"),
            Value::Bytes(b) if b.len() <= 16 => {
                let parts: Vec<String> = b.iter().map(|x| format!("{x:02x}")).collect();
                f.write_str(&parts.join(" "))
            }
            Value::Bytes(b) => write!(f, "[{} bytes]", b.len()),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Exif {
    /// IFD0 and the Exif sub-IFD, by tag.
    pub tags: Vec<(u16, Value)>,
    /// Fujifilm maker notes, by tag.
    pub fuji: Vec<(u16, Value)>,
}

pub mod tag {
    pub const MAKE: u16 = 0x010F;
    pub const ORIENTATION: u16 = 0x0112;
    pub const MODEL: u16 = 0x0110;
    pub const EXIF_IFD: u16 = 0x8769;
    pub const ISO: u16 = 0x8827;
    pub const EXPOSURE_BIAS: u16 = 0x9204;
    pub const DATE_TIME_ORIGINAL: u16 = 0x9003;
    pub const MAKER_NOTE: u16 = 0x927C;
}

impl Exif {
    pub fn get(&self, tag: u16) -> Option<&Value> {
        self.tags.iter().find(|(t, _)| *t == tag).map(|(_, v)| v)
    }

    pub fn fuji(&self, tag: u16) -> Option<&Value> {
        self.fuji.iter().find(|(t, _)| *t == tag).map(|(_, v)| v)
    }

    pub fn iso(&self) -> Option<u32> {
        self.get(tag::ISO)?.first().map(|v| v as u32)
    }

    pub fn exposure_bias(&self) -> Option<f64> {
        self.get(tag::EXPOSURE_BIAS)?.first()
    }
}

/// Maker-note tags that say which film simulation took a photo.
pub mod fuji_tag {
    /// Saturation; for monochrome simulations, which one (and its filter).
    pub const SATURATION: u16 = 0x1003;
    /// Film mode, for the colour simulations.
    pub const FILM_MODE: u16 = 0x1401;
}

/// Bytes from a JPEG's start that hold its whole Exif segment (at most 64 KB) with
/// the maker notes, and an APP0 before it.
pub const HEAD_WITH_MAKER_NOTES: u32 = 70 * 1024;

impl Exif {
    /// The film simulation, named as on the camera: "Classic Chrome", "Monochrome + R".
    /// The X-T200's values were checked against photos (spec/wifi.md); the other
    /// models' come from ExifTool's published Fujifilm tag table.
    pub fn film_simulation(&self) -> Option<&'static str> {
        let saturation = self.fuji(fuji_tag::SATURATION).and_then(Value::first);
        let mono = match saturation.map_or(-1, |v| v as i64) {
            0x300 => Some("Monochrome"),
            0x301 => Some("Monochrome + R"),
            0x302 => Some("Monochrome + Ye"),
            0x303 => Some("Monochrome + G"),
            0x310 => Some("Sepia"),
            0x500 => Some("ACROS"),
            0x501 => Some("ACROS + R"),
            0x502 => Some("ACROS + Ye"),
            0x503 => Some("ACROS + G"),
            _ => None,
        };
        mono.or_else(|| self.film_mode())
    }

    fn film_mode(&self) -> Option<&'static str> {
        Some(match self.fuji(fuji_tag::FILM_MODE)?.first()? as i64 {
            0x000 => "PROVIA / Standard",
            0x120 => "ASTIA / Soft",
            0x200 | 0x400 => "Velvia / Vivid",
            0x500 => "PRO Neg. Std",
            0x501 => "PRO Neg. Hi",
            0x600 => "Classic Chrome",
            0x700 => "ETERNA / Cinema",
            0x800 => "Classic Neg.",
            0x900 => "ETERNA Bleach Bypass",
            0xA00 => "Nostalgic Neg.",
            0xB00 => "REALA ACE",
            _ => return None,
        })
    }
}

/// The EXIF orientation (1–8; 1 is upright, 6 and 8 are portrait) from the first
/// bytes of a JPEG. The tag sits in IFD0 right after the header, so a few KB do,
/// although the whole APP1 segment (with its embedded thumbnail) is far longer.
pub fn orientation_from_head(head: &[u8]) -> Option<u16> {
    if head.get(..2)? != [0xFF, 0xD8] {
        return None;
    }
    let mut pos = 2;
    while pos + 4 <= head.len() {
        if head[pos] != 0xFF {
            return None;
        }
        let marker = head[pos + 1];
        let len = u16::from_be_bytes([head[pos + 2], head[pos + 3]]) as usize;
        if marker == 0xE1 {
            let body = &head[pos + 4..(pos + 2 + len).min(head.len())];
            if let Some(tiff) = body.strip_prefix(b"Exif\0\0") {
                let o = from_tiff(tiff)?.get(tag::ORIENTATION)?.first()? as u16;
                return (1..=8).contains(&o).then_some(o);
            }
        }
        if marker == 0xDA {
            return None;
        }
        pos += 2 + len;
    }
    None
}

/// The start of a JPEG up to and including its APP1 Exif segment, closed with an
/// end-of-image marker: a tiny "JPEG" that EXIF readers accept. `None` if the
/// segment isn't whole in `head` (or there is none before the image data).
pub fn exif_only(head: &[u8]) -> Option<Vec<u8>> {
    if head.get(..2)? != [0xFF, 0xD8] {
        return None;
    }
    let mut pos = 2;
    while pos + 4 <= head.len() {
        if head[pos] != 0xFF || head[pos + 1] == 0xDA {
            return None;
        }
        let len = u16::from_be_bytes([head[pos + 2], head[pos + 3]]) as usize;
        let end = pos + 2 + len;
        let body = head.get(pos + 4..end)?;
        if head[pos + 1] == 0xE1 && body.starts_with(b"Exif\0\0") {
            let mut out = head[..end].to_vec();
            out.extend([0xFF, 0xD9]);
            return Some(out);
        }
        pos = end;
    }
    None
}

/// EXIF from the start of a JPEG file, if it has an APP1 Exif segment there.
pub fn from_jpeg(jpeg: &[u8]) -> Option<Exif> {
    if jpeg.get(..2)? != [0xFF, 0xD8] {
        return None;
    }
    let mut pos = 2;
    while pos + 4 <= jpeg.len() {
        if jpeg[pos] != 0xFF {
            return None;
        }
        let marker = jpeg[pos + 1];
        let len = u16::from_be_bytes([jpeg[pos + 2], jpeg[pos + 3]]) as usize;
        let body = jpeg.get(pos + 4..pos + 2 + len)?;
        if marker == 0xE1 && body.starts_with(b"Exif\0\0") {
            return from_tiff(&body[6..]);
        }
        if marker == 0xDA {
            return None; // image data: no EXIF before it
        }
        pos += 2 + len;
    }
    None
}

/// EXIF from a TIFF structure (the APP1 payload after "Exif\0\0").
pub fn from_tiff(t: &[u8]) -> Option<Exif> {
    let le = match t.get(..4)? {
        [b'I', b'I', 42, 0] => true,
        [b'M', b'M', 0, 42] => false,
        _ => return None,
    };
    let r = R { b: t, le };
    let mut exif = Exif::default();
    let ifd0 = r.u32(4)? as usize;
    let entries = r.ifd(ifd0, 0)?;
    let sub = entries
        .iter()
        .find(|e| e.0 == tag::EXIF_IFD)
        .and_then(|e| e.1.first())
        .map(|o| o as usize);
    exif.tags.extend(entries);
    if let Some(sub) = sub
        && let Some(entries) = r.ifd(sub, 0)
    {
        if let Some((_, Value::Bytes(note))) = entries.iter().find(|e| e.0 == tag::MAKER_NOTE) {
            exif.fuji = fuji_maker_note(note).unwrap_or_default();
        }
        exif.tags
            .extend(entries.into_iter().filter(|e| e.0 != tag::MAKER_NOTE));
    }
    Some(exif)
}

/// Fujifilm maker notes: "FUJIFILM", a little-endian u32 offset to an IFD, offsets
/// inside it relative to the start of the note.
fn fuji_maker_note(note: &[u8]) -> Option<Vec<(u16, Value)>> {
    if !note.starts_with(b"FUJIFILM") {
        return None;
    }
    let r = R { b: note, le: true };
    let ifd = r.u32(8)? as usize;
    r.ifd(ifd, 0)
}

struct R<'a> {
    b: &'a [u8],
    le: bool,
}

impl R<'_> {
    fn u16(&self, at: usize) -> Option<u16> {
        let x: [u8; 2] = self.b.get(at..at + 2)?.try_into().ok()?;
        Some(if self.le {
            u16::from_le_bytes(x)
        } else {
            u16::from_be_bytes(x)
        })
    }

    fn u32(&self, at: usize) -> Option<u32> {
        let x: [u8; 4] = self.b.get(at..at + 4)?.try_into().ok()?;
        Some(if self.le {
            u32::from_le_bytes(x)
        } else {
            u32::from_be_bytes(x)
        })
    }

    /// The entries of the IFD at `at` (offsets relative to `base`).
    fn ifd(&self, at: usize, base: usize) -> Option<Vec<(u16, Value)>> {
        let n = self.u16(at)? as usize;
        if n > 1000 {
            return None;
        }
        let mut out = Vec::with_capacity(n);
        for i in 0..n {
            let e = at + 2 + 12 * i;
            let (tag, typ, count) = (self.u16(e)?, self.u16(e + 2)?, self.u32(e + 4)? as usize);
            let size: usize = match typ {
                1 | 2 | 6 | 7 => 1,
                3 | 8 => 2,
                4 | 9 | 11 => 4,
                5 | 10 | 12 => 8,
                _ => continue,
            };
            let total = size.checked_mul(count)?;
            let data_at = if total <= 4 {
                e + 8
            } else {
                base + self.u32(e + 8)? as usize
            };
            let Some(data) = self.b.get(data_at..data_at + total) else {
                continue; // points past what we have (e.g. a cut-off file)
            };
            let sub = R {
                b: data,
                le: self.le,
            };
            let nums = |f: &dyn Fn(usize) -> Option<f64>| -> Value {
                Value::Numbers((0..count).filter_map(f).collect())
            };
            let value = match typ {
                1 => nums(&|i| Some(data[i] as f64)),
                2 => Value::Text(
                    String::from_utf8_lossy(data)
                        .trim_end_matches('\0')
                        .trim()
                        .to_string(),
                ),
                3 => nums(&|i| sub.u16(2 * i).map(|v| v as f64)),
                4 => nums(&|i| sub.u32(4 * i).map(|v| v as f64)),
                8 => nums(&|i| sub.u16(2 * i).map(|v| v as i16 as f64)),
                9 => nums(&|i| sub.u32(4 * i).map(|v| v as i32 as f64)),
                5 => nums(&|i| {
                    let (n, d) = (sub.u32(8 * i)?, sub.u32(8 * i + 4)?);
                    (d != 0).then_some(n as f64 / d as f64)
                }),
                10 => nums(&|i| {
                    let (n, d) = (sub.u32(8 * i)? as i32, sub.u32(8 * i + 4)? as i32);
                    (d != 0).then_some(n as f64 / d as f64)
                }),
                _ => Value::Bytes(data.to_vec()),
            };
            out.push((tag, value));
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A JPEG start: SOI, then an APP1 claiming 60 KB, of which only the head is here.
    fn head_with_orientation(le: bool, o: u16) -> Vec<u8> {
        let mut t: Vec<u8> = if le {
            b"II*\0".to_vec()
        } else {
            b"MM\0*".to_vec()
        };
        let u16b = |v: u16| if le { v.to_le_bytes() } else { v.to_be_bytes() };
        let u32b = |v: u32| if le { v.to_le_bytes() } else { v.to_be_bytes() };
        t.extend(u32b(8));
        t.extend(u16b(2));
        // Make: ASCII, 9 bytes at offset 200 (past the cut); Orientation: SHORT inline.
        t.extend(u16b(0x010F));
        t.extend(u16b(2));
        t.extend(u32b(9));
        t.extend(u32b(200));
        t.extend(u16b(0x0112));
        t.extend(u16b(3));
        t.extend(u32b(1));
        t.extend(u16b(o));
        t.extend([0, 0]);
        t.extend(u32b(0));
        let mut j = vec![0xFF, 0xD8, 0xFF, 0xE1];
        j.extend(60_000u16.to_be_bytes());
        j.extend(b"Exif\0\0");
        j.extend(t);
        j
    }

    #[test]
    fn orientation_from_a_cut_off_header() {
        assert_eq!(
            orientation_from_head(&head_with_orientation(true, 6)),
            Some(6)
        );
        assert_eq!(
            orientation_from_head(&head_with_orientation(false, 8)),
            Some(8)
        );
        assert_eq!(
            orientation_from_head(&head_with_orientation(true, 1)),
            Some(1)
        );
        assert_eq!(orientation_from_head(&head_with_orientation(true, 0)), None);
        assert_eq!(orientation_from_head(&head_with_orientation(true, 9)), None);
        let h = head_with_orientation(true, 6);
        assert_eq!(orientation_from_head(&h[..20]), None);
        assert_eq!(orientation_from_head(b"RIFF"), None);
        assert_eq!(orientation_from_head(&[]), None);
        // An APP0 (JFIF) before the APP1 is skipped over.
        let mut jfif = vec![0xFF, 0xD8, 0xFF, 0xE0, 0, 16];
        jfif.extend([0u8; 14]);
        jfif.extend(&h[2..]);
        assert_eq!(orientation_from_head(&jfif), Some(6));
    }

    /// A little-endian TIFF with ISO 800, bias −2/3 and a Fujifilm note with two tags.
    fn sample() -> Vec<u8> {
        let mut note = b"FUJIFILM".to_vec();
        note.extend(12u32.to_le_bytes());
        note.extend(2u16.to_le_bytes());
        // 0x1401 SHORT 1 = 0x600; 0x1023 SHORT 2 = 3000, 2000 (fits in 4 bytes)
        note.extend([0x01, 0x14, 3, 0, 1, 0, 0, 0, 0x00, 0x06, 0, 0]);
        note.extend([0x23, 0x10, 3, 0, 2, 0, 0, 0, 0xB8, 0x0B, 0xD0, 0x07]);
        note.extend(0u32.to_le_bytes());

        let mut t = b"II*\0".to_vec();
        t.extend(8u32.to_le_bytes());
        // IFD0 at 8: one entry, the Exif IFD pointer.
        let exif_at = 8 + 2 + 12 + 4;
        t.extend(1u16.to_le_bytes());
        t.extend([0x69, 0x87, 4, 0, 1, 0, 0, 0]);
        t.extend((exif_at as u32).to_le_bytes());
        t.extend(0u32.to_le_bytes());
        // Exif IFD: ISO, bias (SRATIONAL at data), maker note (UNDEFINED at data).
        let data_at = exif_at + 2 + 3 * 12 + 4;
        let note_at = data_at + 8;
        t.extend(3u16.to_le_bytes());
        t.extend([0x27, 0x88, 3, 0, 1, 0, 0, 0, 0x20, 0x03, 0, 0]);
        t.extend([0x04, 0x92, 10, 0, 1, 0, 0, 0]);
        t.extend((data_at as u32).to_le_bytes());
        t.extend([0x7C, 0x92, 7, 0]);
        t.extend((note.len() as u32).to_le_bytes());
        t.extend((note_at as u32).to_le_bytes());
        t.extend(0u32.to_le_bytes());
        t.extend((-2i32).to_le_bytes());
        t.extend(3i32.to_le_bytes());
        t.extend(note);
        t
    }

    #[test]
    fn iso_bias_and_fuji_note() {
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE1];
        let tiff = sample();
        jpeg.extend(((2 + 6 + tiff.len()) as u16).to_be_bytes());
        jpeg.extend(b"Exif\0\0");
        jpeg.extend(tiff);
        jpeg.extend([0xFF, 0xDA, 0, 2]);
        let e = from_jpeg(&jpeg).unwrap();
        assert_eq!(e.iso(), Some(800));
        assert!((e.exposure_bias().unwrap() + 2.0 / 3.0).abs() < 1e-9);
        assert_eq!(e.fuji(0x1401), Some(&Value::Numbers(vec![1536.0])));
        assert_eq!(e.fuji(0x1023), Some(&Value::Numbers(vec![3000.0, 2000.0])));
        assert!(from_jpeg(b"not a jpeg").is_none());
        // 0x1401 = 0x600, no saturation tag.
        assert_eq!(e.film_simulation(), Some("Classic Chrome"));
        // Cut down to the Exif segment, it still reads the same.
        let mut long = jpeg.clone();
        long.extend([0xAB; 100]);
        let only = exif_only(&long).unwrap();
        assert_eq!(only.len(), jpeg.len() - 4 + 2);
        assert!(only.ends_with(&[0xFF, 0xD9]));
        assert_eq!(from_jpeg(&only), Some(e.clone()));
        assert_eq!(exif_only(&jpeg[..20]), None);
    }

    fn with_fuji(tags: &[(u16, f64)]) -> Exif {
        Exif {
            tags: vec![],
            fuji: tags
                .iter()
                .map(|(t, v)| (*t, Value::Numbers(vec![*v])))
                .collect(),
        }
    }

    /// The X-T200's simulations as its photos record them (spec/wifi.md).
    #[test]
    fn film_simulations() {
        let colour = |mode: u32| {
            with_fuji(&[(0x1003, 0x8000 as f64), (0x1401, mode as f64)]).film_simulation()
        };
        assert_eq!(colour(0), Some("PROVIA / Standard"));
        assert_eq!(colour(0x200), Some("Velvia / Vivid"));
        assert_eq!(colour(0x120), Some("ASTIA / Soft"));
        assert_eq!(colour(0x501), Some("PRO Neg. Hi"));
        assert_eq!(colour(0x500), Some("PRO Neg. Std"));
        assert_eq!(colour(0x600), Some("Classic Chrome"));
        assert_eq!(colour(0x123), None);
        let mono = |sat: u32| with_fuji(&[(0x1003, sat as f64)]).film_simulation();
        assert_eq!(mono(0x300), Some("Monochrome"));
        assert_eq!(mono(0x310), Some("Sepia"));
        assert_eq!(mono(0x302), Some("Monochrome + Ye"));
        assert_eq!(mono(0x301), Some("Monochrome + R"));
        assert_eq!(mono(0x303), Some("Monochrome + G"));
        // A monochrome photo may still carry a film mode; the filter wins.
        assert_eq!(
            with_fuji(&[(0x1003, 0x301 as f64), (0x1401, 0.0)]).film_simulation(),
            Some("Monochrome + R")
        );
        // Nothing to go on.
        assert_eq!(with_fuji(&[]).film_simulation(), None);
    }
}
