//! Little-endian PTP primitive encoding (ISO 15740 §5.3).

use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum DecodeError {
    #[error("truncated: needed {needed} bytes at offset {offset}, have {have}")]
    Truncated {
        offset: usize,
        needed: usize,
        have: usize,
    },
    #[error("invalid {what}: {detail}")]
    Invalid { what: &'static str, detail: String },
}

/// Cursor over a PTP dataset.
pub struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    pub fn position(&self) -> usize {
        self.pos
    }

    pub fn remaining(&self) -> &'a [u8] {
        &self.buf[self.pos..]
    }

    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], DecodeError> {
        if self.buf.len() - self.pos < n {
            return Err(DecodeError::Truncated {
                offset: self.pos,
                needed: n,
                have: self.buf.len() - self.pos,
            });
        }
        let out = &self.buf[self.pos..self.pos + n];
        self.pos += n;
        Ok(out)
    }

    pub fn u8(&mut self) -> Result<u8, DecodeError> {
        Ok(self.bytes(1)?[0])
    }
    pub fn u16(&mut self) -> Result<u16, DecodeError> {
        Ok(u16::from_le_bytes(self.bytes(2)?.try_into().unwrap()))
    }
    pub fn u32(&mut self) -> Result<u32, DecodeError> {
        Ok(u32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }
    pub fn u64(&mut self) -> Result<u64, DecodeError> {
        Ok(u64::from_le_bytes(self.bytes(8)?.try_into().unwrap()))
    }
    pub fn u128(&mut self) -> Result<u128, DecodeError> {
        Ok(u128::from_le_bytes(self.bytes(16)?.try_into().unwrap()))
    }

    /// PTP string: u8 character count (including the NUL), then UTF-16LE.
    pub fn string(&mut self) -> Result<String, DecodeError> {
        let n = self.u8()? as usize;
        if n == 0 {
            return Ok(String::new());
        }
        let raw = self.bytes(n * 2)?;
        let units: Vec<u16> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .take_while(|&u| u != 0)
            .collect();
        Ok(String::from_utf16_lossy(&units))
    }

    pub fn u16_array(&mut self) -> Result<Vec<u16>, DecodeError> {
        let n = self.u32()? as usize;
        self.check_count(n, 2)?;
        (0..n).map(|_| self.u16()).collect()
    }

    pub fn u32_array(&mut self) -> Result<Vec<u32>, DecodeError> {
        let n = self.u32()? as usize;
        self.check_count(n, 4)?;
        (0..n).map(|_| self.u32()).collect()
    }

    fn check_count(&self, n: usize, size: usize) -> Result<(), DecodeError> {
        let have = self.buf.len() - self.pos;
        if n.saturating_mul(size) > have {
            return Err(DecodeError::Truncated {
                offset: self.pos,
                needed: n * size,
                have,
            });
        }
        Ok(())
    }
}

/// Builder for PTP datasets.
#[derive(Default)]
pub struct Writer {
    pub buf: Vec<u8>,
}

impl Writer {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn u8(&mut self, v: u8) -> &mut Self {
        self.buf.push(v);
        self
    }
    pub fn u16(&mut self, v: u16) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn u32(&mut self, v: u32) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn u64(&mut self, v: u64) -> &mut Self {
        self.buf.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn bytes(&mut self, v: &[u8]) -> &mut Self {
        self.buf.extend_from_slice(v);
        self
    }
    pub fn string(&mut self, s: &str) -> &mut Self {
        if s.is_empty() {
            return self.u8(0);
        }
        let units: Vec<u16> = s
            .encode_utf16()
            .chain(std::iter::once(0))
            .take(255)
            .collect();
        self.u8(units.len() as u8);
        for u in units {
            self.u16(u);
        }
        self
    }
    pub fn u16_array(&mut self, v: &[u16]) -> &mut Self {
        self.u32(v.len() as u32);
        for &x in v {
            self.u16(x);
        }
        self
    }
    pub fn u32_array(&mut self, v: &[u32]) -> &mut Self {
        self.u32(v.len() as u32);
        for &x in v {
            self.u32(x);
        }
        self
    }
    pub fn finish(self) -> Vec<u8> {
        self.buf
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn string_round_trip() {
        for s in ["", "X-T200", "DSCF0001.JPG", "Fujifilm ✓"] {
            let mut w = Writer::new();
            w.string(s);
            let buf = w.finish();
            let mut r = Reader::new(&buf);
            assert_eq!(r.string().unwrap(), s);
            assert!(r.remaining().is_empty());
        }
    }

    #[test]
    fn string_layout_matches_iso() {
        let mut w = Writer::new();
        w.string("AB");
        assert_eq!(w.finish(), [3, b'A', 0, b'B', 0, 0, 0]);
    }

    #[test]
    fn truncated_array_is_an_error() {
        let buf = [0xFF, 0xFF, 0xFF, 0x0F, 1, 0];
        assert!(matches!(
            Reader::new(&buf).u16_array(),
            Err(DecodeError::Truncated { .. })
        ));
    }
}
