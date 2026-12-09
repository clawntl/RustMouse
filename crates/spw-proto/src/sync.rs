//! SiSync packets, sent with commands 0x7D (set/command) and 0x7E (get)
//! after the H field (spec §7).
//!
//! Source: siappdll x64 4.3.26171.3006 `0x180022e20` (get) and
//! `0x180023160` (set), SHA-256 `f15edf12…d362`.

use crate::codec::{DecodeError, Reader, Writer};

/// SiSync opcode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum Opcode {
    /// Command (no reply).
    Command = 1,
    /// Get (sent with 0x7E).
    Get = 2,
    /// Set (sent with 0x7D).
    Set = 3,
}

impl Opcode {
    /// Looks up an opcode.
    pub fn from_u32(v: u32) -> Option<Self> {
        match v {
            1 => Some(Self::Command),
            2 => Some(Self::Get),
            3 => Some(Self::Set),
            _ => None,
        }
    }
}

/// SiSync item codes.
#[allow(missing_docs)]
pub mod item {
    pub const VERSION: u32 = 0x01;
    pub const QUERY: u32 = 0x02;
    pub const NUM_FUNCTIONS: u32 = 0x04;
    pub const FUNCTION: u32 = 0x05;
    pub const BUTTON_ASSIGNMENT: u32 = 0x06;
    pub const BUTTON_ASSIGNMENT_ABSOLUTE: u32 = 0x07;
    pub const BUTTON_NAME: u32 = 0x08;
    pub const AXIS_LABEL: u32 = 0x09;
    pub const ORIENTATION: u32 = 0x0A;
    pub const FILTER: u32 = 0x0B;
    pub const AXES_STATE: u32 = 0x0C;
    pub const INFO_LINE: u32 = 0x0D;
    pub const SCALE_OVERALL: u32 = 0x0E;
    pub const SCALE_TX: u32 = 0x0F;
    pub const SCALE_TY: u32 = 0x10;
    pub const SCALE_TZ: u32 = 0x11;
    pub const SCALE_RX: u32 = 0x12;
    pub const SCALE_RY: u32 = 0x13;
    pub const SCALE_RZ: u32 = 0x14;
    pub const INVOKE_ABSOLUTE_FUNCTION: u32 = 0x15;
    pub const BUTTON_STATE: u32 = 0x16;
    pub const FILE_WRITING: u32 = 0x18;
    pub const INVOKE_ACTION_ID: u32 = 0x19;
    pub const CREATE_BUTTON_BANK: u32 = 0x1A;
    pub const DELETE_BUTTON_BANK: u32 = 0x1B;
    pub const CURRENT_BANK: u32 = 0x1C;
    pub const PREVIOUS_BANK: u32 = 0x1D;
    pub const NEXT_BANK: u32 = 0x1E;
    pub const SYNC_ID: u32 = 0x20;
    pub const BUTTON_ASSIGNMENT_V3DKEY: u32 = 0x2B;
    pub const INVOKE_ACTION_ID_WITH_ARG: u32 = 0x2C;
    pub const SET_TARGET: u32 = 0x2D;
    pub const SET_CURRENT_BANK_GROUP: u32 = 0x2E;
    pub const LED_INTENSITY: u32 = 0x2F;
    pub const LCD_BACKLIGHT_INTENSITY: u32 = 0x30;
}

/// Size of the fixed packet header (size, hashCode, opcode, item).
pub const HEADER_SIZE: usize = 16;

/// A SiSync packet (the bytes after H).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncPacket {
    /// Connection hash code (siappdll `conn+0x5A0`).
    pub hash_code: u32,
    /// Opcode.
    pub opcode: Opcode,
    /// Item code, see [`item`].
    pub item: u32,
    /// Item arguments.
    pub args: Vec<u8>,
}

impl SyncPacket {
    /// Encodes the packet; `size` counts the whole packet [inferred].
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.u32((HEADER_SIZE + self.args.len()) as u32)
            .u32(self.hash_code)
            .u32(self.opcode as u32)
            .u32(self.item)
            .bytes(&self.args);
        w.into_bytes()
    }

    /// Decodes a packet. Arguments end at `size`: siappdll pads get requests
    /// up to its reply-buffer size, and the padding is ignored [observed].
    pub fn decode(b: &[u8]) -> Result<Self, DecodeError> {
        let mut r = Reader::new(b);
        let size = r.u32()? as usize;
        let hash_code = r.u32()?;
        let opcode = Opcode::from_u32(r.u32()?).ok_or(DecodeError::Invalid("sync opcode"))?;
        let item = r.u32()?;
        let args_len = size
            .checked_sub(HEADER_SIZE)
            .ok_or(DecodeError::Invalid("sync size"))?;
        Ok(Self {
            hash_code,
            opcode,
            item,
            args: r.bytes(args_len)?.to_vec(),
        })
    }
}

/// hashCode as the client computes it in `SiSyncSendQuery` (siappdll x64
/// 4.3.26171.3006 `0x180049660`): the sum of `toupper` over the ANSI module
/// base name of the process, plus the app's HWND (the dword at
/// `conn+0x1430`). Wrapping u32 arithmetic.
pub fn client_hash_code(module_base_name: &[u8], hwnd: u32) -> u32 {
    module_base_name
        .iter()
        .take_while(|&&c| c != 0)
        .fold(0u32, |h, &c| {
            h.wrapping_add(u32::from(c.to_ascii_uppercase()))
        })
        .wrapping_add(hwnd)
}

/// hashCode as the server uses it: the low 16 bits of
/// [`client_hash_code`]. The server sends it in its query sync event and the
/// client uses it from then on [observed in oracle traces of 3DxTest,
/// actions_settings_sample and 3DxViewer10, 2026-12-09].
pub fn server_hash_code(module_base_name: &[u8], hwnd: u32) -> u32 {
    client_hash_code(module_base_name, hwnd) & 0xFFFF
}

/// Status the server returns when the client's reply buffer is too small.
pub const STATUS_BUFFER_TOO_SMALL: i32 = 0x14;

/// Reply to a 0x7E SiSync get (spec §7.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncReply {
    /// Status 0 and the reply packet.
    Ok(SyncPacket),
    /// Buffer too small: the size needed.
    TooSmall(u32),
    /// Any other non-zero status.
    Error(i32),
}

impl SyncReply {
    /// Encodes the reply payload.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        match self {
            Self::Ok(p) => {
                w.i32(0).bytes(&p.encode());
            }
            Self::TooSmall(n) => {
                w.i32(STATUS_BUFFER_TOO_SMALL).u32(*n);
            }
            Self::Error(e) => {
                w.i32(*e);
            }
        }
        w.into_bytes()
    }

    /// Decodes the reply payload.
    pub fn decode(b: &[u8]) -> Result<Self, DecodeError> {
        let mut r = Reader::new(b);
        let status = r.i32()?;
        match status {
            0 => {
                let size = Reader::new(r.remaining()).u32()? as usize;
                let packet = r.bytes(size)?;
                Ok(Self::Ok(SyncPacket::decode(packet)?))
            }
            STATUS_BUFFER_TOO_SMALL if b.len() == 8 => Ok(Self::TooSmall(r.u32()?)),
            e => Ok(Self::Error(e)),
        }
    }
}

/// Reads a NUL-terminated UTF-16 string argument at `offset` into a packet.
pub fn wstr_at(packet: &[u8], offset: usize) -> Option<String> {
    packet.get(offset..).map(crate::codec::from_utf16z)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let p = SyncPacket {
            hash_code: 0xABCD,
            opcode: Opcode::Set,
            item: item::AXES_STATE,
            args: 0x3Fu32.to_le_bytes().to_vec(),
        };
        let b = p.encode();
        assert_eq!(b.len(), 20);
        assert_eq!(&b[0..4], &20u32.to_le_bytes());
        assert_eq!(SyncPacket::decode(&b).unwrap(), p);
    }

    #[test]
    fn bad_opcode() {
        let mut b = SyncPacket {
            hash_code: 0,
            opcode: Opcode::Get,
            item: 1,
            args: vec![],
        }
        .encode();
        b[8] = 9;
        assert!(SyncPacket::decode(&b).is_err());
    }

    #[test]
    fn hash() {
        // 3DxViewer10 trace: the client sent 0x00530BB8, the server used 0x0BB8.
        assert_eq!(
            client_hash_code(b"3DxViewer10.exe\0", 0x0053_07A6),
            0x0053_0BB8
        );
        assert_eq!(server_hash_code(b"3DxViewer10.exe", 0x0053_07A6), 0x0BB8);
    }

    #[test]
    fn reply_round_trip() {
        let p = SyncPacket {
            hash_code: 7,
            opcode: Opcode::Get,
            item: item::VERSION,
            args: [4u32.to_le_bytes(), 1u32.to_le_bytes()].concat(),
        };
        for r in [
            SyncReply::Ok(p),
            SyncReply::TooSmall(0x40),
            SyncReply::Error(-3),
        ] {
            assert_eq!(SyncReply::decode(&r.encode()).unwrap(), r);
        }
    }

    #[test]
    fn wstr() {
        let mut b = vec![0u8; 0x14];
        b.extend(crate::codec::utf16z("Bank 1"));
        assert_eq!(wstr_at(&b, 0x14).unwrap(), "Bank 1");
    }
}
