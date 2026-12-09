//! `SiSpwEvent` as carried in ring records (spec §6.3).
//!
//! Layout from the 3Dconnexion SDK `si.h` `SiSpwEvent` / `SiSpwData`,
//! confirmed by the period scaling in `SiGetEvent` (siappdll x64
//! 4.3.26171.3006 `0x180049fe0`, SHA-256 `f15edf12…d362`).

use crate::codec::{DecodeError, Reader, Writer};
use crate::sync::SyncPacket;

/// SDK event types (`SiEventType`).
#[allow(missing_docs)]
pub mod kind {
    pub const BUTTON: u32 = 1;
    pub const MOTION: u32 = 2;
    pub const COMBO: u32 = 3;
    pub const ZERO: u32 = 4;
    pub const EXCEPTION: u32 = 5;
    pub const OUT_OF_BAND: u32 = 6;
    pub const ORIENTATION: u32 = 7;
    pub const KEYBOARD: u32 = 8;
    pub const LPFK: u32 = 9;
    pub const APP: u32 = 10;
    pub const SYNC: u32 = 11;
    pub const BUTTON_PRESS: u32 = 12;
    pub const BUTTON_RELEASE: u32 = 13;
    pub const DEVICE_CHANGE: u32 = 14;
    pub const MOUSE: u32 = 15;
    pub const JOYSTICK: u32 = 16;
    pub const CMD: u32 = 17;
    pub const MOTION_HID: u32 = 18;
    pub const SETTING_CHANGED: u32 = 19;
    pub const RECONNECT: u32 = 20;
}

/// Default motion period in milliseconds.
pub const DEFAULT_PERIOD: i32 = 16;

/// Size of the spaceball-data part of an event (type + bData + mData + period).
pub const SPW_DATA_SIZE: usize = 0x30;

/// A button/motion event (`SiSpwEvent` with `SiSpwData`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SpwEvent {
    /// Event type, see [`kind`].
    pub kind: u32,
    /// Button state: last, current, pressed, released.
    pub buttons: [u32; 4],
    /// TX, TY, TZ, RX, RY, RZ.
    pub motion: [i32; 6],
    /// Period in milliseconds.
    pub period: i32,
}

impl SpwEvent {
    /// A motion event with the default period.
    pub fn motion(motion: [i32; 6]) -> Self {
        Self {
            kind: kind::MOTION,
            motion,
            period: DEFAULT_PERIOD,
            ..Self::default()
        }
    }

    /// Encodes the 0x30-byte event.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.u32(self.kind);
        for b in self.buttons {
            w.u32(b);
        }
        for m in self.motion {
            w.i32(m);
        }
        w.i32(self.period);
        w.into_bytes()
    }

    /// Decodes an event; type-specific payloads other than button/motion
    /// are read through the same layout.
    pub fn decode(b: &[u8]) -> Result<Self, DecodeError> {
        let mut r = Reader::new(b);
        let mut e = Self {
            kind: r.u32()?,
            ..Self::default()
        };
        for v in &mut e.buttons {
            *v = r.u32()?;
        }
        for v in &mut e.motion {
            *v = r.i32()?;
        }
        e.period = r.i32()?;
        Ok(e)
    }
}

/// Size of a V3DCMD event record (type 0x11) as the stock server sends it.
pub const CMD_EVENT_SIZE: usize = 140;

/// Any event carried in a ring record (spec §6.3). Layouts of types 10, 11
/// and 17 were observed in oracle traces on 2026-12-09.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Button (1), motion (2), zero (4) and other `SiSpwData` events.
    Spw(SpwEvent),
    /// Application command (10): a profile button mapped to one of the
    /// app's own action IDs. `{u32 10, u32 pressed, NUL-terminated ASCII id}`.
    App {
        /// 1 on press, 0 on release.
        pressed: u32,
        /// Action ID, e.g. `ID_MENU_OPEN`.
        action_id: String,
    },
    /// Sync (11): a SiSync packet from the server, e.g. the query (item 2)
    /// sent when the app gains focus.
    Sync(SyncPacket),
    /// V3DCMD (17), for clients whose open hints ask for it:
    /// `{u32 17, u32 pressed, u32 function, zero padding}` (140 bytes).
    Cmd {
        /// 1 on press, 0 on release.
        pressed: u32,
        /// `V3DCMD_*` function (1 menu, 2 fit, 3 top, 5 right, 6 front,
        /// 9 roll, 13–16 keys 1–4 on the SpaceMouse Pro).
        function: u32,
    },
}

impl Event {
    /// Decodes a ring record payload.
    pub fn decode(b: &[u8]) -> Result<Self, DecodeError> {
        let mut r = Reader::new(b);
        match r.u32()? {
            kind::APP => {
                let pressed = r.u32()?;
                let rest = r.remaining();
                let end = rest.iter().position(|&c| c == 0).unwrap_or(rest.len());
                Ok(Self::App {
                    pressed,
                    action_id: String::from_utf8_lossy(&rest[..end]).into_owned(),
                })
            }
            kind::SYNC => Ok(Self::Sync(SyncPacket::decode(r.remaining())?)),
            kind::CMD => Ok(Self::Cmd {
                pressed: r.u32()?,
                function: r.u32()?,
            }),
            _ => Ok(Self::Spw(SpwEvent::decode(b)?)),
        }
    }

    /// Encodes the record payload the way the stock server does.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        match self {
            Self::Spw(e) => return e.encode(),
            Self::App { pressed, action_id } => {
                w.u32(kind::APP)
                    .u32(*pressed)
                    .bytes(action_id.as_bytes())
                    .bytes(&[0]);
            }
            Self::Sync(p) => {
                w.u32(kind::SYNC).bytes(&p.encode());
            }
            Self::Cmd { pressed, function } => {
                w.u32(kind::CMD).u32(*pressed).u32(*function);
                let mut v = w.into_bytes();
                v.resize(CMD_EVENT_SIZE, 0);
                return v;
            }
        }
        w.into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout() {
        let e = SpwEvent::motion([1, -2, 3, -4, 5, -6]);
        let b = e.encode();
        assert_eq!(b.len(), SPW_DATA_SIZE);
        assert_eq!(&b[0x14..0x18], &1i32.to_le_bytes());
        assert_eq!(&b[0x2C..0x30], &16i32.to_le_bytes());
        assert_eq!(SpwEvent::decode(&b).unwrap(), e);
    }
}
