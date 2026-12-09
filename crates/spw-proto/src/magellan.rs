//! The legacy Magellan window-message transport.
//!
//! Apps such as `Cube3D.exe` predate siappdll. They find the hidden window
//! of class `MAGELLAN_3D_CONTROLLER` that the server creates, and they talk to
//! it through eight registered window messages plus `WM_COPYDATA`. The full
//! description is `docs/spec/magellan.md`.
//!
//! Provenance: `UdTrans\mwmtrans.dll` 2.8.26171.3006, SHA-256
//! `c3e6c7e363cfa89acecf7dddaef2de806d5f19b563026e0a7b189cc26f744018`
//! (3DxWare 10.9.14). Addresses below are VAs at image base 0x180000000.
//! Shapes marked [trace] were checked against a capture of Cube3D taken with
//! `tools/oracle/mwmtrace.js`.

use crate::sync::{Opcode, SyncPacket, item};

/// Window class of the hidden server window (`UdTransInit`, 0x180003a10).
pub const WINDOW_CLASS: &str = "MAGELLAN_3D_CONTROLLER";
/// Title of the hidden server window.
pub const WINDOW_TITLE: &str = "Magellan 3D Controller";

/// The registered message names, as passed to `RegisterWindowMessageW`
/// (0x180003a10). Their ids differ per session; look them up by name.
pub mod message {
    /// Control messages in both directions; wParam is a [`super::command`] code.
    pub const COMMAND: &str = "CommandEvent";
    /// Server to app: one motion sample (see [`super::Motion`]).
    pub const MOTION: &str = "MotionEvent";
    /// Server to app: wParam = button number, lParam = `1 << (n - 1)`.
    pub const BUTTON_PRESS: &str = "ButtonPressEvent";
    /// Server to app: wParam = button number, lParam = 0.
    pub const BUTTON_RELEASE: &str = "ButtonReleaseEvent";
    /// SiSync opcode 1 (command) as a message.
    pub const SYNC_COMMAND: &str = "SyncCommandEvent";
    /// SiSync opcode 2 (get) as a message, app to server.
    pub const SYNC_GET: &str = "SyncGetEvent";
    /// SiSync opcode 3 (set, also the server's reply to a get) as a message.
    pub const SYNC_SET: &str = "SyncSetEvent";
    /// Registered, but V3DCMDs travel as `WM_COPYDATA` (see [`super::COPYDATA_V3DCMD`]).
    pub const V3DCMD: &str = "V3DCMDEvent";

    /// All eight, in registration order.
    pub const ALL: [&str; 8] = [
        COMMAND,
        MOTION,
        BUTTON_PRESS,
        BUTTON_RELEASE,
        SYNC_COMMAND,
        SYNC_GET,
        SYNC_SET,
        V3DCMD,
    ];
}

/// `WM_COPYDATA`. The server lets it, and the four app-to-server registered
/// messages, through UIPI with `ChangeWindowMessageFilter` (0x180008bd0).
pub const WM_COPYDATA: u32 = 0x4A;

/// `COPYDATASTRUCT::dwData` of a `WM_COPYDATA` whose payload is a whole
/// SiSync packet, in either direction (window procedure 0x1800082f0,
/// `UdTransSendSync` 0x180004ab0).
pub const COPYDATA_TAG: u64 = 0x6C3F;

/// dwData of the server's V3DCMD `WM_COPYDATA` (0x180007670): cbData 0x88,
/// payload {u32 pressed, u32 function, 128 zero bytes} [trace: SolidWorks].
pub const COPYDATA_V3DCMD: u64 = 0x11;

/// dwData of the server's app-action `WM_COPYDATA` (0x180007950): payload
/// {u32 pressed, ASCII action id, NUL}, cbData = id length + 5.
pub const COPYDATA_APP_ACTION: u64 = 10;

/// wParam codes of [`message::COMMAND`].
pub mod command {
    /// App to server, lParam = the app's window: register it, or re-register
    /// on focus. The server answers with a sync query [trace].
    pub const REGISTER_WINDOW: u32 = 0x6C2F;
    /// App to server; mwmtrans 10.9.14 does not handle it (falls through to
    /// `DefWindowProc`). Cube3D sends lParam = f32 bits (0.5, 1.0) [trace].
    pub const UNHANDLED_6C30: u32 = 0x6C30;
    /// App to server; only logged (string 0x1a). Cube3D sends small integers.
    pub const LOGGED_6C31: u32 = 0x6C31;
    /// App to server; only logged (string 0x12).
    pub const LOGGED_6C32: u32 = 0x6C32;
    /// App to server, lParam = hashCode << 16 | flag: enable (flag != 0) or
    /// disable the app's connection (callback at 0x180043f58).
    pub const SET_ENABLED: u32 = 0x6C35;
    /// Server broadcast (`HWND_BROADCAST`) at start-up, lParam 0 (0x180008d30).
    pub const SERVER_STARTED: u32 = 0x6C38;
    /// Server to app, lParam = device type (0x180009b00). Dassault apps
    /// (CNEXT, 3DEXPERIENCE, DELMIA) get 0xC629 for any newer device.
    pub const DEVICE_TYPE: u32 = 0x6C39;
    /// App to server, lParam = the app's window: request [`DEVICE_TYPE`].
    pub const GET_DEVICE_TYPE: u32 = 0x6C3A;
    /// App to server, lParam = the app's window: request [`DEVICE_PORT`].
    pub const GET_DEVICE_PORT: u32 = 0x6C3B;
    /// Server to app, lParam = 0x10000 always (0x18000a080) [trace].
    pub const DEVICE_PORT: u32 = 0x6C3C;
}

/// [`command::DEVICE_PORT`]'s constant lParam.
pub const DEVICE_PORT_LPARAM: u32 = 0x10000;

/// Translation and rotation limits of a [`Motion`] word: x and y are 11-bit
/// fields, z a 10-bit field.
const XY_MIN: i32 = -0x400;
const XY_MAX: i32 = 0x3FF;
const Z_MIN: i32 = -0x200;
const Z_MAX: i32 = 0x1FF;

/// One `MotionEvent`: translation in wParam, rotation in lParam, each three
/// signed fields: bits 0–10 x, 11–21 y, 22–31 z.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Motion {
    /// Tx, Ty, Tz as delivered.
    pub translation: [i32; 3],
    /// Rx, Ry, Rz as delivered.
    pub rotation: [i32; 3],
}

fn sext(v: u32, bits: u32) -> i32 {
    let shift = 32 - bits;
    ((v << shift) as i32) >> shift
}

fn pack(t: [i32; 3]) -> u32 {
    // 0x180006640: (x & 0x7ff ^ y << 11) & 0x3fffff | z << 22
    (((t[0] as u32) & 0x7FF) | ((t[1] as u32) << 11)) & 0x3F_FFFF | ((t[2] as u32) << 22)
}

fn unpack(w: u32) -> [i32; 3] {
    [sext(w, 11), sext(w >> 11, 11), sext(w >> 22, 10)]
}

/// Scale a triple down so every component fits, keeping its direction
/// (0x180006450): each out-of-range component in turn sets the factor
/// `limit / value` for all three, truncating like a C `(int)` cast.
fn scale_into_range(v: &mut [i32; 3]) {
    let limits = [(XY_MIN, XY_MAX), (XY_MIN, XY_MAX), (Z_MIN, Z_MAX)];
    for (i, (lo, hi)) in limits.into_iter().enumerate() {
        for bound in [lo, hi] {
            let out = if bound < 0 {
                v[i] < bound
            } else {
                v[i] > bound
            };
            if out {
                let f = f64::from(bound) / f64::from(v[i]);
                for c in v.iter_mut() {
                    *c = (f64::from(*c) * f) as i32;
                }
            }
        }
    }
}

impl Motion {
    /// Decode the two message parameters.
    pub fn decode(wparam: u32, lparam: u32) -> Self {
        Self {
            translation: unpack(wparam),
            rotation: unpack(lparam),
        }
    }

    /// Encode to (wParam, lParam). Components must already be in range
    /// (see [`Motion::from_device`]).
    pub fn encode(&self) -> (u32, u32) {
        (pack(self.translation), pack(self.rotation))
    }

    /// What mwmtrans makes of a device motion sample `[tx, ty, tz, rx, ry,
    /// rz]` (`SiSpwEvent::mData`, 0x180006640): Tz and Rz negated, each
    /// triple scaled into range keeping its direction, then clamped.
    pub fn from_device(m: [i32; 6]) -> Self {
        let mut t = [m[0], m[1], m[2].wrapping_neg()];
        let mut r = [m[3], m[4], m[5].wrapping_neg()];
        for v in [&mut t, &mut r] {
            scale_into_range(v);
            v[0] = v[0].clamp(XY_MIN, XY_MAX);
            v[1] = v[1].clamp(XY_MIN, XY_MAX);
            v[2] = v[2].clamp(Z_MIN, Z_MAX);
        }
        Self {
            translation: t,
            rotation: r,
        }
    }

    /// True for the all-zero sample sent when the cap comes to rest.
    pub fn is_zero(&self) -> bool {
        self.translation == [0; 3] && self.rotation == [0; 3]
    }
}

/// lParam of `ButtonPressEvent` for button `n` (1-based, 0x180007460).
pub fn button_press_lparam(n: u32) -> u32 {
    1u32.wrapping_shl(n.wrapping_sub(1))
}

/// wParam of the three sync messages: hashCode in the high word, item in
/// the low word.
pub fn sync_wparam(hash_code: u32, item: u32) -> u32 {
    (hash_code << 16) | (item & 0xFFFF)
}

/// Split a sync wParam into (hashCode, item).
pub fn split_sync_wparam(wparam: u32) -> (u32, u32) {
    (wparam >> 16, wparam & 0xFFFF)
}

/// How the server delivers a SiSync packet to a Magellan app
/// (`UdTransSendSync`, 0x180004ab0).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServerSync {
    /// A posted message: (registered message name, wParam, lParam).
    Post(&'static str, u32, u64),
    /// `SendMessage(WM_COPYDATA)` with [`COPYDATA_TAG`] and the whole packet.
    CopyData,
    /// Not deliverable: get opcodes, or an item mwmtrans has no case for.
    Unsupported,
}

fn arg(p: &SyncPacket, i: usize) -> u32 {
    p.args
        .get(i * 4..i * 4 + 4)
        .map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

/// The server-to-app encoding of a SiSync packet.
pub fn server_sync(p: &SyncPacket) -> ServerSync {
    let w = sync_wparam(p.hash_code, p.item);
    let lo = |v: u32| v & 0xFFFF;
    match p.opcode {
        Opcode::Command => ServerSync::Post(message::SYNC_COMMAND, w, 0),
        Opcode::Set => match p.item {
            item::VERSION => ServerSync::Post(
                message::SYNC_SET,
                w,
                u64::from((arg(p, 0) << 16) | lo(arg(p, 1))),
            ),
            item::NUM_FUNCTIONS | item::AXES_STATE => {
                ServerSync::Post(message::SYNC_SET, w, u64::from(lo(arg(p, 0))))
            }
            item::BUTTON_ASSIGNMENT | item::FILTER => ServerSync::Post(
                message::SYNC_SET,
                w,
                u64::from((arg(p, 1) << 16) | lo(arg(p, 0))),
            ),
            // f32 bits of the scale; the stock server reads 8 bytes, so the
            // high half of a 64-bit lParam is whatever follows in the packet.
            item::SCALE_OVERALL..=item::SCALE_RZ => ServerSync::Post(
                message::SYNC_SET,
                w,
                u64::from(arg(p, 0)) | (u64::from(arg(p, 1)) << 32),
            ),
            item::FUNCTION | item::AXIS_LABEL | item::ORIENTATION => ServerSync::CopyData,
            _ => ServerSync::Unsupported,
        },
        Opcode::Get => ServerSync::Unsupported,
    }
}

/// The SiSync packet the server builds from an app's sync message (window
/// procedure 0x1800082f0). `message_name` is one of the three sync names.
pub fn app_sync(message_name: &str, wparam: u32, lparam: u32) -> Option<SyncPacket> {
    let (hash_code, it) = split_sync_wparam(wparam);
    let lo = lparam & 0xFFFF;
    let hi = lparam >> 16;
    let (opcode, args): (Opcode, Vec<u32>) = match message_name {
        message::SYNC_COMMAND => match it {
            item::INVOKE_ABSOLUTE_FUNCTION => (Opcode::Command, vec![lo]),
            0x17 => (Opcode::Command, vec![0, 0]),
            _ => (Opcode::Command, vec![]),
        },
        message::SYNC_GET => match it {
            item::FUNCTION | item::BUTTON_ASSIGNMENT | item::AXIS_LABEL | item::FILTER => {
                (Opcode::Get, vec![lo])
            }
            _ => (Opcode::Get, vec![]),
        },
        message::SYNC_SET => match it {
            item::BUTTON_ASSIGNMENT => (Opcode::Set, vec![lo, hi as u16 as i16 as i32 as u32]),
            item::BUTTON_ASSIGNMENT_ABSOLUTE | item::FILTER => (Opcode::Set, vec![lo, hi]),
            item::AXES_STATE => (Opcode::Set, vec![lo]),
            item::SCALE_OVERALL..=item::SCALE_RZ => (Opcode::Set, vec![lparam]),
            _ => (Opcode::Set, vec![]),
        },
        _ => return None,
    };
    Some(SyncPacket {
        hash_code,
        opcode,
        item: it,
        args: args.iter().flat_map(|a| a.to_le_bytes()).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_fields_round_trip() {
        // [trace] cube3d: wParam 0xca4007d3, lParam 0x01c007c5
        let m = Motion::decode(0xCA40_07D3, 0x01C0_07C5);
        assert_eq!(m.translation, [-45, 0, -215]);
        assert_eq!(m.rotation, [-59, 0, 7]);
        assert_eq!(m.encode(), (0xCA40_07D3, 0x01C0_07C5));
    }

    #[test]
    fn from_device_negates_z_and_keeps_direction() {
        let m = Motion::from_device([10, -20, 30, 1, 2, 3]);
        assert_eq!(m.translation, [10, -20, -30]);
        assert_eq!(m.rotation, [1, 2, -3]);
        // x = 2048 is twice the limit: all three halve (1023/2048 ≈ 0.4995).
        let m = Motion::from_device([2048, 400, 0, 0, 0, 0]);
        assert_eq!(m.translation, [1023, 199, 0]);
        let m = Motion::from_device([0, 0, -1024, 0, 0, 0]);
        assert_eq!(m.translation, [0, 0, 511]);
    }

    #[test]
    fn buttons_and_sync_words() {
        assert_eq!(button_press_lparam(1), 1);
        assert_eq!(button_press_lparam(31), 0x4000_0000);
        assert_eq!(sync_wparam(0x0E42, item::QUERY), 0x0E42_0002);
        let p = SyncPacket {
            hash_code: 0x0E42,
            opcode: Opcode::Set,
            item: item::FILTER,
            args: [1u32, 1].iter().flat_map(|a| a.to_le_bytes()).collect(),
        };
        assert_eq!(
            server_sync(&p),
            ServerSync::Post(message::SYNC_SET, 0x0E42_000B, 0x10001)
        );
        let back = app_sync(message::SYNC_SET, 0x0E42_000B, 0x10001).unwrap();
        assert_eq!(back, p);
    }
}
