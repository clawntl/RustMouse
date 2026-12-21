//! Per-connection event ring and window-message notifications (spec §6).
//!
//! Source: s80trans 3.10.26171.3006 event send `0x180002190`
//! (SHA-256 `056e9d6e…3f72`); siappdll x64 4.3.26171.3006 ring read
//! `0x18001d130` / `0x18001d380`, notification decode `0x180025d70`
//! (`f15edf12…d362`).

use crate::codec::DecodeError;
use crate::names::RING_SIZE;

/// Offset of the head index (written by the server) in the event map.
pub const HEAD: usize = 0;
/// Offset of the tail index (written by the client).
pub const TAIL: usize = 4;
/// Offset of the ring data.
pub const DATA: usize = 8;
/// Size of a record header (`u16 seq, u16 len`).
pub const RECORD_HEADER: u32 = 4;
/// Largest record payload.
pub const MAX_RECORD: u16 = 0x400;

/// Client error for a record whose sequence is behind the expected one.
pub const ERR_STALE: i32 = -0x12;
/// Client error for a corrupt record (triggers a resync with 0xC9).
pub const ERR_CORRUPT: i32 = -0x11;

/// One ring record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// Sequence number.
    pub seq: u16,
    /// Raw `SiSpwEvent` bytes.
    pub data: Vec<u8>,
}

/// View over the ring area of a per-connection map, with wrap-around.
///
/// `ring` is the `RING_SIZE` bytes at [`DATA`]; head and tail are byte
/// offsets into it.
#[derive(Debug)]
pub struct Ring<'a> {
    ring: &'a mut [u8],
}

impl<'a> Ring<'a> {
    /// Wraps the ring bytes (must be [`RING_SIZE`] long).
    pub fn new(ring: &'a mut [u8]) -> Result<Self, DecodeError> {
        if ring.len() != RING_SIZE as usize {
            return Err(DecodeError::Invalid("ring size"));
        }
        Ok(Self { ring })
    }

    fn put(&mut self, mut at: u32, bytes: &[u8]) -> u32 {
        for &b in bytes {
            self.ring[at as usize] = b;
            at = (at + 1) % RING_SIZE;
        }
        at
    }

    fn get(&self, mut at: u32, out: &mut [u8]) -> u32 {
        for b in out {
            *b = self.ring[at as usize];
            at = (at + 1) % RING_SIZE;
        }
        at
    }

    /// Free bytes between `head` (writer) and `tail` (reader). One byte is
    /// kept free so that head == tail means empty [inferred].
    pub fn free(head: u32, tail: u32) -> u32 {
        (tail + RING_SIZE - head - 1) % RING_SIZE
    }

    /// Server side: appends a record at `head`; returns the new head, or
    /// `None` if it does not fit (the server then posts `seq - 1`).
    pub fn push(&mut self, head: u32, tail: u32, seq: u16, data: &[u8]) -> Option<u32> {
        let len = u16::try_from(data.len())
            .ok()
            .filter(|&l| l <= MAX_RECORD)?;
        if RECORD_HEADER + u32::from(len) > Self::free(head, tail) {
            return None;
        }
        let at = self.put(head % RING_SIZE, &seq.to_le_bytes());
        let at = self.put(at, &len.to_le_bytes());
        Some(self.put(at, data))
    }

    /// Client side: reads the record at `tail`; returns it and the new tail.
    pub fn pop(&self, head: u32, tail: u32) -> Result<Option<(Record, u32)>, DecodeError> {
        if head == tail {
            return Ok(None);
        }
        let used = (head + RING_SIZE - tail) % RING_SIZE;
        if used < RECORD_HEADER {
            return Err(DecodeError::Truncated);
        }
        let mut hdr = [0u8; 4];
        let at = self.get(tail % RING_SIZE, &mut hdr);
        let seq = u16::from_le_bytes([hdr[0], hdr[1]]);
        let len = u16::from_le_bytes([hdr[2], hdr[3]]);
        if len > MAX_RECORD || RECORD_HEADER + u32::from(len) > used {
            return Err(DecodeError::Invalid("record length"));
        }
        let mut data = vec![0u8; len as usize];
        let at = self.get(at, &mut data);
        Ok(Some((Record { seq, data }, at)))
    }
}

/// What a notification's `kind` (high word of lParam) means.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifyKind {
    /// A ring record with this sequence is ready.
    Ring(u16),
    /// Inline event of this type, no ring record (0xFC).
    Inline(u16),
    /// Reconnect event, type 0x14 (0xFD).
    Reconnect,
    /// Resync acknowledged (0xFE).
    ResyncAck,
    /// Server shutting down (0xFF).
    Shutdown,
    /// Any other value >= 0xF0.
    Other(u16),
}

/// A posted notification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Notification {
    /// Per-connection map number (low byte of wParam).
    pub map_num: u8,
    /// wParam bits 8 and up. Bits 8–15 are an 8-bit counter passed in by the
    /// event producer; in the traces it advanced on motion and zero events
    /// and was shared across connections [observed]. It is the bit index
    /// of the period watermark (spec §6.3).
    pub flags: usize,
    /// Low word of lParam.
    pub seq: u16,
    /// High word of lParam.
    pub kind: u16,
}

impl Notification {
    /// Decodes wParam / lParam.
    pub fn from_params(wparam: usize, lparam: isize) -> Self {
        let l = lparam as usize;
        Self {
            map_num: (wparam & 0xFF) as u8,
            flags: wparam >> 8,
            seq: (l & 0xFFFF) as u16,
            kind: ((l >> 16) & 0xFFFF) as u16,
        }
    }

    /// Encodes wParam / lParam.
    pub fn to_params(&self) -> (usize, isize) {
        let w = usize::from(self.map_num) | (self.flags << 8);
        let l = usize::from(self.seq) | (usize::from(self.kind) << 16);
        (w, l as isize)
    }

    /// A notification for a ring record.
    pub fn ring(map_num: u8, seq: u16) -> Self {
        Self {
            map_num,
            flags: 0,
            seq,
            kind: 0,
        }
    }

    /// Interprets `kind`.
    pub fn meaning(&self) -> NotifyKind {
        match self.kind {
            k if k < 0xF0 => NotifyKind::Ring(self.seq),
            0xFC => NotifyKind::Inline(self.seq),
            0xFD => NotifyKind::Reconnect,
            0xFE => NotifyKind::ResyncAck,
            0xFF => NotifyKind::Shutdown,
            k => NotifyKind::Other(k),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_pop_wraps() {
        let mut buf = vec![0u8; RING_SIZE as usize];
        let mut ring = Ring::new(&mut buf).unwrap();
        let (mut head, mut tail) = (RING_SIZE - 10, RING_SIZE - 10);
        for seq in 0..100u16 {
            let data = vec![seq as u8; 0x30];
            head = ring.push(head, tail, seq, &data).unwrap();
            let (rec, t) = ring.pop(head, tail).unwrap().unwrap();
            assert_eq!(rec.seq, seq);
            assert_eq!(rec.data, data);
            tail = t;
        }
        assert_eq!(ring.pop(head, tail).unwrap(), None);
    }

    #[test]
    fn full_ring_refuses() {
        let mut buf = vec![0u8; RING_SIZE as usize];
        let mut ring = Ring::new(&mut buf).unwrap();
        let mut head = 0;
        let mut n = 0;
        while let Some(h) = ring.push(head, 0, n, &[0; 0x30]) {
            head = h;
            n += 1;
        }
        assert_eq!(u32::from(n), (RING_SIZE - 1) / 0x34);
    }

    #[test]
    fn notifications() {
        let n = Notification::from_params(0x0103, 0xFF_0000);
        assert_eq!(n.map_num, 3);
        assert_eq!(n.flags, 1);
        assert_eq!(n.meaning(), NotifyKind::Shutdown);
        assert_eq!(n.to_params(), (0x0103, 0xFF_0000));
        assert_eq!(
            Notification::from_params(0, 0xFC_0013).meaning(),
            NotifyKind::Inline(0x13)
        );
        assert_eq!(Notification::ring(2, 9).meaning(), NotifyKind::Ring(9));
    }
}
