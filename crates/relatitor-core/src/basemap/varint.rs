//! LEB128 unsigned varints and zigzag signed integers, and a cursor that reads
//! them from untrusted bytes without panicking. Std only.

use super::rbt::ReadError;

/// Appends `v` as an unsigned LEB128 varint.
#[cfg(test)]
pub(crate) fn put_u(out: &mut Vec<u8>, mut v: u64) {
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
#[cfg(test)]
pub(crate) fn put_i(out: &mut Vec<u8>, v: i64) {
    put_u(out, zigzag(v));
}

/// Maps 0, -1, 1, -2, 2 … to 0, 1, 2, 3, 4 ….
#[cfg(test)]
pub(crate) fn zigzag(v: i64) -> u64 {
    ((v << 1) ^ (v >> 63)) as u64
}

/// The inverse of [`zigzag`].
pub(crate) fn unzigzag(u: u64) -> i64 {
    ((u >> 1) as i64) ^ -((u & 1) as i64)
}

/// A cursor over a byte slice. Every read checks what is left, so a short or
/// damaged file gives an error, never a panic.
pub(crate) struct Cursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    /// The number of bytes not read yet.
    pub(crate) fn remaining(&self) -> usize {
        self.bytes.len() - self.pos
    }

    pub(crate) fn at_end(&self) -> bool {
        self.remaining() == 0
    }

    /// The next `n` bytes.
    pub(crate) fn take(&mut self, n: usize) -> Result<&'a [u8], ReadError> {
        let end = self.pos.checked_add(n).ok_or(ReadError::Truncated)?;
        let s = self.bytes.get(self.pos..end).ok_or(ReadError::Truncated)?;
        self.pos = end;
        Ok(s)
    }

    /// The next `N` bytes, as an array.
    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N], ReadError> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }

    pub(crate) fn u8(&mut self) -> Result<u8, ReadError> {
        let [b] = self.array::<1>()?;
        Ok(b)
    }

    /// An unsigned varint. One longer than ten bytes, or whose tenth byte
    /// holds more than the last bit of a `u64`, is refused.
    pub(crate) fn u(&mut self) -> Result<u64, ReadError> {
        let mut v: u64 = 0;
        let mut shift = 0u32;
        loop {
            let b = *self.bytes.get(self.pos).ok_or(ReadError::Truncated)?;
            self.pos += 1;
            if shift == 63 && b > 1 {
                return Err(ReadError::BadVarint);
            }
            v |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Ok(v);
            }
            shift += 7;
        }
    }

    /// A zigzag encoded signed varint.
    pub(crate) fn i(&mut self) -> Result<i64, ReadError> {
        Ok(unzigzag(self.u()?))
    }

    /// A length or count. Every counted item takes at least one byte, so a
    /// count larger than what is left is refused before anything is
    /// allocated for it.
    pub(crate) fn count(&mut self) -> Result<usize, ReadError> {
        let n = self.u()?;
        match usize::try_from(n) {
            Ok(n) if n <= self.remaining() => Ok(n),
            _ => Err(ReadError::Truncated),
        }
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
            u64::from(u32::MAX),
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
            i64::from(i32::MIN),
            i64::from(i32::MAX),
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
        assert_eq!(Cursor::new(&[0x80]).u(), Err(ReadError::Truncated));
        assert_eq!(Cursor::new(&[]).u8(), Err(ReadError::Truncated));
        assert_eq!(Cursor::new(&[5, 1]).count(), Err(ReadError::Truncated));
        assert_eq!(Cursor::new(&[1, 2]).take(3), Err(ReadError::Truncated));
    }

    #[test]
    fn a_count_that_fits_is_read() {
        let mut c = Cursor::new(&[2, 7, 8]);
        assert_eq!(c.count(), Ok(2));
        assert_eq!(c.take(2), Ok(&[7u8, 8][..]));
        assert!(c.at_end());
    }

    #[test]
    fn overlong_varints_are_refused() {
        // Ten bytes whose last holds more than the 64th bit.
        let mut b = vec![0xff; 9];
        b.push(0x02);
        assert_eq!(Cursor::new(&b).u(), Err(ReadError::BadVarint));
        // Eleven bytes.
        let mut b = vec![0xff; 10];
        b.push(0x01);
        assert_eq!(Cursor::new(&b).u(), Err(ReadError::BadVarint));
        // The longest valid one is u64::MAX.
        let mut b = vec![0xff; 9];
        b.push(0x01);
        assert_eq!(Cursor::new(&b).u(), Ok(u64::MAX));
    }
}
