//! QuickTime (`.MOV`) and MP4 atoms: just enough to read a movie's length from its
//! header without downloading the whole file.
//!
//! A movie is a list of top-level atoms (`ftyp`, `wide`, `mdat`, `moov`…), each
//! starting with its size and four-letter type. The length is in `moov/mvhd`, which
//! may come before or after the media data. Callers walk the top-level atoms with
//! [`atom_header`] (16 bytes at each offset) and pass the start of `moov` to
//! [`moov_duration_ms`].

/// One atom's header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Atom {
    pub kind: [u8; 4],
    /// Header length: 8, or 16 with a 64-bit size.
    pub header: u8,
    /// Whole atom, header included; `None` for the last atom, which runs to the end
    /// of the file.
    pub size: Option<u64>,
}

impl Atom {
    pub fn is(&self, kind: &[u8; 4]) -> bool {
        &self.kind == kind
    }
}

/// Read the header at the start of `b` (pass 16 bytes for 64-bit sizes). `None` if
/// it is cut short or not a valid atom.
pub fn atom_header(b: &[u8]) -> Option<Atom> {
    let size = u32::from_be_bytes(b.get(0..4)?.try_into().ok()?);
    let kind: [u8; 4] = b.get(4..8)?.try_into().ok()?;
    if !kind.iter().all(|c| c.is_ascii_graphic() || *c == b' ') {
        return None;
    }
    match size {
        0 => Some(Atom {
            kind,
            header: 8,
            size: None,
        }),
        1 => {
            let large = u64::from_be_bytes(b.get(8..16)?.try_into().ok()?);
            (large >= 16).then_some(Atom {
                kind,
                header: 16,
                size: Some(large),
            })
        }
        s if s >= 8 => Some(Atom {
            kind,
            header: 8,
            size: Some(s as u64),
        }),
        _ => None,
    }
}

/// The movie's length in milliseconds, from the body of a `moov` atom (the bytes
/// after its header; the first few KB are enough, as `mvhd` comes first). `None`
/// if there is no `mvhd` in `body` or it gives no length.
pub fn moov_duration_ms(body: &[u8]) -> Option<u64> {
    let mut at = 0usize;
    while at + 8 <= body.len() {
        let atom = atom_header(&body[at..])?;
        let start = at + atom.header as usize;
        if atom.is(b"mvhd") {
            return mvhd_duration_ms(body.get(start..)?);
        }
        at = at.checked_add(usize::try_from(atom.size?).ok()?)?;
    }
    None
}

/// `mvhd` body: version, flags, then times, time scale and duration (32-bit fields
/// in version 0, 64-bit times and duration in version 1).
fn mvhd_duration_ms(b: &[u8]) -> Option<u64> {
    let u32_at = |i: usize| Some(u32::from_be_bytes(b.get(i..i + 4)?.try_into().ok()?));
    let (scale, duration) = match *b.first()? {
        0 => (u32_at(12)?, u32_at(16).filter(|d| *d != u32::MAX)? as u64),
        1 => (
            u32_at(20)?,
            u64::from_be_bytes(b.get(24..32)?.try_into().ok()?),
        ),
        _ => return None,
    };
    if scale == 0 || duration == u64::MAX {
        return None;
    }
    Some((duration as u128 * 1000 / scale as u128) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn atom(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut v = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        v.extend_from_slice(kind);
        v.extend_from_slice(body);
        v
    }

    fn mvhd_v0(scale: u32, duration: u32) -> Vec<u8> {
        let mut b = vec![0u8; 4 + 8];
        b.extend_from_slice(&scale.to_be_bytes());
        b.extend_from_slice(&duration.to_be_bytes());
        b.extend_from_slice(&[0u8; 80]);
        atom(b"mvhd", &b)
    }

    #[test]
    fn headers() {
        let a = atom_header(&atom(b"ftyp", b"qt  ")).unwrap();
        assert!(a.is(b"ftyp"));
        assert_eq!((a.header, a.size), (8, Some(12)));
        // 64-bit size.
        let mut big = 1u32.to_be_bytes().to_vec();
        big.extend_from_slice(b"mdat");
        big.extend_from_slice(&(5u64 << 32).to_be_bytes());
        assert_eq!(atom_header(&big).unwrap().size, Some(5 << 32));
        // To the end of the file.
        assert_eq!(
            atom_header(&[0, 0, 0, 0, b'm', b'd', b'a', b't'])
                .unwrap()
                .size,
            None
        );
        // Too short, a size below the header, or not text: not an atom.
        assert_eq!(atom_header(&[0, 0, 0, 8, b'm']), None);
        assert_eq!(atom_header(&[0, 0, 0, 4, b'm', b'd', b'a', b't']), None);
        assert_eq!(atom_header(&[0, 0, 0, 8, 0, 1, 2, 3]), None);
    }

    #[test]
    fn duration_version_0() {
        // 12.5 s at the 1000 Hz scale; a track atom before mvhd is skipped.
        let mut body = atom(b"udta", &[1, 2, 3]);
        body.extend(mvhd_v0(1000, 12_500));
        assert_eq!(moov_duration_ms(&body), Some(12_500));
        // 90 kHz.
        assert_eq!(
            moov_duration_ms(&mvhd_v0(90_000, 90_000 * 61)),
            Some(61_000)
        );
    }

    #[test]
    fn duration_version_1() {
        let mut b = vec![1u8, 0, 0, 0];
        b.extend_from_slice(&[0u8; 16]);
        b.extend_from_slice(&600u32.to_be_bytes());
        b.extend_from_slice(&(600u64 * 3600).to_be_bytes());
        assert_eq!(moov_duration_ms(&atom(b"mvhd", &b)), Some(3_600_000));
    }

    #[test]
    fn no_length() {
        assert_eq!(moov_duration_ms(&mvhd_v0(0, 100)), None);
        assert_eq!(moov_duration_ms(&mvhd_v0(1000, u32::MAX)), None);
        assert_eq!(moov_duration_ms(&atom(b"trak", &[0; 20])), None);
        // Cut short.
        assert_eq!(moov_duration_ms(&mvhd_v0(1000, 5000)[..20]), None);
        assert_eq!(moov_duration_ms(&[]), None);
    }
}
