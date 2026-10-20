//! The last Wi-Fi listing, so reconnecting skips GetObjectInfo (~100 ms per photo).
//!
//! Over Wi-Fi handles are positions (1 = newest), so new photos push the old ones
//! down. What is saved is the first `m` entries (handles 1..=m) of a card that then
//! held `total` photos; a load cut short saves the part it got. When the camera now
//! reports `n >= total` photos, `k = n - total` of them are new, and the saved
//! entries still hold if handles `k + 1` and `k + m` match the first and last of
//! them. Then only handles `1..=k` and `k + m + 1..=n` are fetched. Anything else
//! (deletions, a different card) fails the check and the card is listed again.

use std::{
    hash::{DefaultHasher, Hash, Hasher},
    path::PathBuf,
};

use fx_proto::dataset::ObjectInfo;

const MAGIC: &[u8; 8] = b"XTLIST02";

/// The first entries of a listing, in handle order (index 0 = handle 1, the newest).
#[derive(Debug, Default, PartialEq)]
pub struct Saved {
    /// Photos on the card when this was saved.
    pub total: u32,
    pub infos: Vec<ObjectInfo>,
}

/// Cache file name for a camera, from a hash of its serial number (the serial
/// itself is not written anywhere).
pub fn camera_key(serial: &str) -> String {
    let mut h = DefaultHasher::new();
    serial.hash(&mut h);
    format!("{:016x}", h.finish())
}

fn path(camera: &str) -> Option<PathBuf> {
    let dir = directories::BaseDirs::new()?
        .cache_dir()
        .join("xt200-companion")
        .join("listings");
    Some(dir.join(format!("{camera}.bin")))
}

pub fn load(camera: &str) -> Saved {
    path(camera)
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| decode(&b))
        .unwrap_or_default()
}

pub fn save(camera: &str, total: u32, infos: &[ObjectInfo]) {
    let Some(path) = path(camera) else { return };
    let tmp = path.with_extension("tmp");
    let saved = path
        .parent()
        .map_or(Ok(()), std::fs::create_dir_all)
        .and_then(|_| std::fs::write(&tmp, encode(total, infos)))
        .and_then(|_| std::fs::rename(&tmp, &path));
    if let Err(e) = saved {
        tracing::debug!("saving the listing cache: {e}");
    }
}

/// With `count` photos now on the camera: how many are new, and the two handles to
/// compare with the first and last saved entries.
pub fn probe(saved: &Saved, count: u32) -> Option<(u32, [u32; 2])> {
    let m = u32::try_from(saved.infos.len()).ok()?;
    if m == 0 || m > saved.total || count < saved.total {
        return None;
    }
    let new = count - saved.total;
    Some((new, [new + 1, new + m]))
}

fn encode(total: u32, infos: &[ObjectInfo]) -> Vec<u8> {
    let mut out = MAGIC.to_vec();
    out.extend(total.to_le_bytes());
    out.extend((infos.len() as u32).to_le_bytes());
    for i in infos {
        let b = i.encode();
        out.extend((b.len() as u32).to_le_bytes());
        out.extend(b);
    }
    out
}

fn decode(b: &[u8]) -> Option<Saved> {
    let rest = b.strip_prefix(MAGIC)?;
    let u32_at = |b: &[u8]| Some(u32::from_le_bytes(b.get(..4)?.try_into().ok()?) as usize);
    let total = u32_at(rest)? as u32;
    let n = u32_at(rest.get(4..)?)?;
    let mut rest = &rest[8..];
    let mut out = Vec::with_capacity(n.min(100_000));
    for _ in 0..n {
        let len = u32_at(rest)?;
        let item = rest.get(4..4 + len)?;
        out.push(ObjectInfo::decode(item).ok()?);
        rest = &rest[4 + len..];
    }
    rest.is_empty().then_some(Saved { total, infos: out })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn info(name: &str) -> ObjectInfo {
        ObjectInfo {
            object_format: 0x3801,
            compressed_size: 5_000_000,
            filename: name.into(),
            capture_date: "20261018T120000".into(),
            ..ObjectInfo::default()
        }
    }

    fn saved(total: u32, m: usize) -> Saved {
        Saved {
            total,
            infos: vec![info("A.JPG"); m],
        }
    }

    #[test]
    fn round_trip() {
        let infos = vec![info("DSCF0002.JPG"), info("DSCF0001.JPG")];
        assert_eq!(
            decode(&encode(291, &infos)),
            Some(Saved { total: 291, infos })
        );
        assert_eq!(decode(&encode(0, &[])), Some(Saved::default()));
        let mut bad = encode(1, &[info("A.JPG")]);
        bad.pop();
        assert_eq!(decode(&bad), None);
        assert_eq!(decode(b"nonsense"), None);
    }

    #[test]
    fn probes() {
        // Same card, nothing new: check the newest and the oldest.
        assert_eq!(probe(&saved(291, 291), 291), Some((0, [1, 291])));
        // Three new photos: the old newest is now handle 4.
        assert_eq!(probe(&saved(291, 291), 294), Some((3, [4, 294])));
        // A load cut short after 40: those 40 are checked where they now are.
        assert_eq!(probe(&saved(291, 40), 291), Some((0, [1, 40])));
        assert_eq!(probe(&saved(291, 40), 293), Some((2, [3, 42])));
        // Fewer photos than saved, or nothing saved: list again.
        assert_eq!(probe(&saved(291, 291), 290), None);
        assert_eq!(probe(&saved(10, 0), 10), None);
    }
}
