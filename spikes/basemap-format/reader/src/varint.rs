//! LEB128 unsigned varints and zigzag signed integers. Std only.

/// Appends `v` as an unsigned LEB128 varint.
pub fn put_u(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let byte = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(byte);
            return;
        }
        out.push(byte | 0x80);
    }
}

/// Appends `v` zigzag encoded, so that small negative numbers stay short.
pub fn put_i(out: &mut Vec<u8>, v: i64) {
    put_u(out, zigzag(v));
}

pub fn zigzag(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

pub fn unzigzag(u: u64) -> i64 {
    ((u >> 1) as i64) ^ -((u & 1) as i64)
}

/// A cursor over a byte slice that reads varints, failing cleanly at the end.
pub struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Truncated;

impl<'a> Cursor<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    pub fn pos(&self) -> usize {
        self.pos
    }

    pub fn at_end(&self) -> bool {
        self.pos == self.bytes.len()
    }

    pub fn take(&mut self, n: usize) -> Result<&'a [u8], Truncated> {
        let end = self.pos.checked_add(n).ok_or(Truncated)?;
        let s = self.bytes.get(self.pos..end).ok_or(Truncated)?;
        self.pos = end;
        Ok(s)
    }

    pub fn u8(&mut self) -> Result<u8, Truncated> {
        Ok(self.take(1)?[0])
    }

    #[inline]
    pub fn u(&mut self) -> Result<u64, Truncated> {
        let mut v: u64 = 0;
        let mut shift = 0u32;
        loop {
            let b = *self.bytes.get(self.pos).ok_or(Truncated)?;
            self.pos += 1;
            if shift >= 64 {
                return Err(Truncated);
            }
            v |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Ok(v);
            }
            shift += 7;
        }
    }

    #[inline]
    pub fn i(&mut self) -> Result<i64, Truncated> {
        Ok(unzigzag(self.u()?))
    }

    /// A length or count, refused when it could not fit in what is left.
    pub fn count(&mut self) -> Result<usize, Truncated> {
        let n = self.u()?;
        let n = usize::try_from(n).map_err(|_| Truncated)?;
        if n > self.bytes.len() - self.pos {
            return Err(Truncated);
        }
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsigned_round_trip() {
        for v in [
            0u64,
            1,
            127,
            128,
            300,
            16_383,
            16_384,
            u32::MAX as u64,
            u64::MAX,
        ] {
            let mut b = Vec::new();
            put_u(&mut b, v);
            let mut c = Cursor::new(&b);
            assert_eq!(c.u(), Ok(v));
            assert!(c.at_end());
        }
    }

    #[test]
    fn small_values_take_one_byte() {
        let mut b = Vec::new();
        put_i(&mut b, -64);
        put_i(&mut b, 63);
        assert_eq!(b.len(), 2);
    }

    #[test]
    fn signed_round_trip() {
        for v in [
            0i64,
            -1,
            1,
            -64,
            64,
            i32::MIN as i64,
            i32::MAX as i64,
            i64::MIN,
            i64::MAX,
        ] {
            assert_eq!(unzigzag(zigzag(v)), v);
            let mut b = Vec::new();
            put_i(&mut b, v);
            assert_eq!(Cursor::new(&b).i(), Ok(v));
        }
    }

    #[test]
    fn truncated_input_fails() {
        assert_eq!(Cursor::new(&[0x80]).u(), Err(Truncated));
        assert_eq!(Cursor::new(&[]).u8(), Err(Truncated));
        assert_eq!(Cursor::new(&[5, 1]).count(), Err(Truncated));
    }
}
