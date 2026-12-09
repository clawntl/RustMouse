//! Little-endian byte cursor used by every payload codec.

use std::fmt;

/// Payload decoding error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DecodeError {
    /// The buffer ended before the field.
    Truncated,
    /// A field held a value outside its valid range.
    Invalid(&'static str),
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Truncated => f.write_str("payload truncated"),
            Self::Invalid(what) => write!(f, "invalid {what}"),
        }
    }
}

impl std::error::Error for DecodeError {}

/// Width of the "H" (handle / pointer) fields on the wire (spec §3).
///
/// 8 bytes on 64-bit Windows, for both x64 clients and x86 clients under
/// WOW64 (which sign-extend); 4 bytes on 32-bit Windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum HandleWidth {
    /// 32-bit Windows.
    Four,
    /// 64-bit Windows.
    #[default]
    Eight,
}

/// Reads little-endian fields from a byte slice.
#[derive(Debug, Clone)]
pub struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    /// Starts at the beginning of `buf`.
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    /// Bytes not yet read.
    pub fn remaining(&self) -> &'a [u8] {
        &self.buf[self.pos..]
    }

    /// Current offset.
    pub fn position(&self) -> usize {
        self.pos
    }

    /// Takes `n` raw bytes.
    pub fn bytes(&mut self, n: usize) -> Result<&'a [u8], DecodeError> {
        let end = self.pos.checked_add(n).ok_or(DecodeError::Truncated)?;
        let s = self.buf.get(self.pos..end).ok_or(DecodeError::Truncated)?;
        self.pos = end;
        Ok(s)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N], DecodeError> {
        let mut a = [0u8; N];
        a.copy_from_slice(self.bytes(N)?);
        Ok(a)
    }

    /// Reads a u16.
    pub fn u16(&mut self) -> Result<u16, DecodeError> {
        Ok(u16::from_le_bytes(self.array()?))
    }

    /// Reads a u32.
    pub fn u32(&mut self) -> Result<u32, DecodeError> {
        Ok(u32::from_le_bytes(self.array()?))
    }

    /// Reads an i32.
    pub fn i32(&mut self) -> Result<i32, DecodeError> {
        Ok(i32::from_le_bytes(self.array()?))
    }

    /// Reads a u64.
    pub fn u64(&mut self) -> Result<u64, DecodeError> {
        Ok(u64::from_le_bytes(self.array()?))
    }

    /// Reads an H field, widened to u64. A 4-byte handle is sign-extended,
    /// as the WOW64 client does.
    pub fn handle(&mut self, w: HandleWidth) -> Result<u64, DecodeError> {
        match w {
            HandleWidth::Eight => self.u64(),
            HandleWidth::Four => Ok(i64::from(self.i32()?) as u64),
        }
    }

    /// Reads a fixed-size NUL-padded ANSI string field.
    pub fn cstr(&mut self, n: usize) -> Result<String, DecodeError> {
        let b = self.bytes(n)?;
        let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        Ok(String::from_utf8_lossy(&b[..end]).into_owned())
    }
}

/// Appends little-endian fields to a byte vector.
#[derive(Debug, Clone, Default)]
pub struct Writer {
    buf: Vec<u8>,
}

impl Writer {
    /// Empty writer.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the bytes written.
    pub fn into_bytes(self) -> Vec<u8> {
        self.buf
    }

    /// Bytes written so far.
    pub fn len(&self) -> usize {
        self.buf.len()
    }

    /// True if nothing was written.
    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    /// Appends raw bytes.
    pub fn bytes(&mut self, b: &[u8]) -> &mut Self {
        self.buf.extend_from_slice(b);
        self
    }

    /// Appends a u16.
    pub fn u16(&mut self, v: u16) -> &mut Self {
        self.bytes(&v.to_le_bytes())
    }

    /// Appends a u32.
    pub fn u32(&mut self, v: u32) -> &mut Self {
        self.bytes(&v.to_le_bytes())
    }

    /// Appends an i32.
    pub fn i32(&mut self, v: i32) -> &mut Self {
        self.bytes(&v.to_le_bytes())
    }

    /// Appends a u64.
    pub fn u64(&mut self, v: u64) -> &mut Self {
        self.bytes(&v.to_le_bytes())
    }

    /// Appends an H field (truncated to 4 bytes for [`HandleWidth::Four`]).
    pub fn handle(&mut self, w: HandleWidth, v: u64) -> &mut Self {
        match w {
            HandleWidth::Eight => self.u64(v),
            HandleWidth::Four => self.u32(v as u32),
        }
    }

    /// Appends a fixed-size NUL-padded ANSI string field (truncating).
    pub fn cstr(&mut self, s: &str, n: usize) -> &mut Self {
        let b = s.as_bytes();
        let k = b.len().min(n.saturating_sub(1));
        self.bytes(&b[..k]);
        self.buf.resize(self.buf.len() + (n - k), 0);
        self
    }
}

/// Encodes `s` as UTF-16 LE with a terminating NUL.
pub fn utf16z(s: &str) -> Vec<u8> {
    s.encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// Decodes UTF-16 LE bytes up to the first NUL.
pub fn from_utf16z(b: &[u8]) -> String {
    let units: Vec<u16> = b
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|&u| u != 0)
        .collect();
    String::from_utf16_lossy(&units)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handle_sign_extends() {
        let mut w = Writer::new();
        w.handle(HandleWidth::Four, 0xFFFF_FFF0);
        let b = w.into_bytes();
        assert_eq!(b.len(), 4);
        assert_eq!(
            Reader::new(&b).handle(HandleWidth::Four).unwrap(),
            0xFFFF_FFFF_FFFF_FFF0
        );
    }

    #[test]
    fn cstr_round_trip() {
        let mut w = Writer::new();
        w.cstr("SpaceMouse Pro", 128);
        let b = w.into_bytes();
        assert_eq!(b.len(), 128);
        assert_eq!(Reader::new(&b).cstr(128).unwrap(), "SpaceMouse Pro");
    }

    #[test]
    fn utf16_round_trip() {
        let b = utf16z("SolidCraft");
        assert_eq!(b.len(), 22);
        assert_eq!(from_utf16z(&b), "SolidCraft");
    }

    #[test]
    fn truncated() {
        assert_eq!(Reader::new(&[1, 2]).u32(), Err(DecodeError::Truncated));
    }
}
