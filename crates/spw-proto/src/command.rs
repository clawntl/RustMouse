//! Command ids and request/reply payloads (spec §4–§5).
//!
//! Source: every caller of the send helper in siappdll x64 4.3.26171.3006
//! (`0x18001ce80`, SHA-256 `f15edf12…d362`), cross-checked against the x86
//! build (`0x1001ac70`, `5028c91f…3c5b`) and the s80trans 3.10.26171.3006
//! dispatcher (`0x180008930`, `056e9d6e…3f72`).

use crate::codec::{DecodeError, HandleWidth, Reader, Writer, from_utf16z, utf16z};

macro_rules! commands {
    ($($(#[$m:meta])* $name:ident = $val:literal, $reply:literal, $handle:literal;)*) => {
        /// A command siappdll sends in the request header.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[repr(u32)]
        pub enum Command {
            $($(#[$m])* $name = $val,)*
        }

        impl Command {
            /// Every command siappdll can send.
            pub const ALL: &[Command] = &[$(Command::$name,)*];

            /// Looks up a command id.
            pub fn from_u32(v: u32) -> Option<Self> {
                match v {
                    $($val => Some(Self::$name),)*
                    _ => None,
                }
            }

            /// Whether siappdll sets the wants-reply flag for this command.
            pub fn wants_reply(self) -> bool {
                match self {
                    $(Self::$name => $reply,)*
                }
            }

            /// Whether the payload starts with the app handle "H".
            pub fn has_handle(self) -> bool {
                match self {
                    $(Self::$name => $handle,)*
                }
            }
        }
    };
}

commands! {
    /// Connect handshake. Reply: [`HandshakeReply`].
    Handshake = 0x02, true, false;
    /// `SiInitialize`: payload `u64 1`; reply u32 must be 0.
    Init = 0x03, true, false;
    /// Number of devices; reply u32.
    NumDevices = 0x65, true, false;
    /// `SiGetDevicePort`. Reply: [`DevicePortReply`].
    GetDevicePort = 0x67, true, true;
    /// `SiGetDriverInfo`. Reply: [`DriverInfoReply`].
    GetDriverInfo = 0x68, true, false;
    /// `SiClose`.
    Close = 0x72, false, true;
    /// `SiBeep`: `char pattern[15]`.
    Beep = 0x76, false, true;
    /// `SiRezero`.
    Rezero = 0x77, false, true;
    /// `SiGrabDevice`: `u32 exclusive`; reply `i32 status`.
    Grab = 0x78, true, true;
    /// `SiReleaseDevice`.
    Release = 0x79, false, true;
    /// `SiGetDeviceInfo`. Reply: [`DeviceInfoReply`].
    GetDeviceInfo = 0x7A, true, true;
    /// `SiSetUiMode`: `u32 mode`.
    SetUiMode = 0x7C, false, true;
    /// SiSync set or command: [`crate::sync::SyncPacket`].
    SyncSet = 0x7D, false, true;
    /// SiSync get: [`crate::sync::SyncPacket`]; reply `i32 status` + data.
    SyncGet = 0x7E, true, true;
    /// `SiGetDeviceName`; reply `i32 status, char[128]`.
    GetDeviceName = 0x7F, true, true;
    /// `SiGetButtonName`: `u32 button`; reply `i32 status, char[128]`.
    GetButtonName = 0x80, true, true;
    /// `SiGetDeviceImageFileName`: `u32 buf_len`; reply status + name.
    GetDeviceImageFileName = 0x81, true, true;
    /// `SiSetLEDs`: `u32 mask`.
    SetLeds = 0x83, false, true;
    /// `SiGetButtonV3DK`: `u32 button`; reply `i32 status, u32 v3dk`.
    GetButtonV3dk = 0x84, true, true;
    /// `SiGetButtonNameV3DK`: `u32 v3dk`; reply `i32 status, char[128]`.
    GetButtonNameV3dk = 0x85, true, true;
    /// `SiOpen`/`SiOpenEx`: [`OpenRequest`]; reply [`OpenReply`].
    Open = 0x86, true, false;
    /// `SiOpenPort`: OPEN-like request; 0x1AC-byte reply (partly unknown).
    OpenPort = 0x87, true, false;
    /// `SiGrabAttach_ProcessID`: `u32 pid`; reply status, H, mapNum, msg.
    GrabAttachProcessId = 0x88, true, true;
    /// `SiGrabSet_GrabType`: `u32 type` (≤ 7).
    GrabSetType = 0x89, false, true;
    /// `SiGrabRemove_GrabType`: `u32 type`.
    GrabRemoveType = 0x8A, false, true;
    /// `SiGrabFilterResponse`: 20-byte header, u32, u32 len, data (≤ 0x1404).
    GrabFilterResponse = 0x8B, false, true;
    /// `SiSetImage`: u32 count (≤ 1), 48-byte SiImage header, data.
    SetImage = 0x8C, false, true;
    /// `SiMoveImage`: u32, u32.
    MoveImage = 0x8D, false, true;
    /// `SiSlideImage`: u32, u32.
    SlideImage = 0x8E, false, true;
    /// Event-ring resync; reply `u16 seq`.
    Resync = 0xC9, true, true;
}

/// Ids the s80trans dispatcher accepts but siappdll never sends.
pub const SERVER_ONLY: &[u32] = &[
    0x04, 0x69, 0x6A, 0x6B, 0x6C, 0x6D, 0x6E, 0x6F, 0x70, 0x71, 0x73, 0x74, 0x7B, 0x82, 0xCA,
];

/// `SI_ANY_DEVICE`: the devID 3DxTest, 3DxViewer and the AppCmd sample
/// send in OPEN, echoed back in the reply (oracle traces, 2026-12-09).
pub const ANY_DEVICE: u32 = 0xFFFF_FFFF;

/// Size of the fixed-length name fields in replies.
pub const NAME_LEN: usize = 128;
/// Size of the port name in [`DevicePortReply`].
pub const PORT_NAME_LEN: usize = 260;

/// Reply to [`Command::Handshake`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HandshakeReply {
    /// Largest request payload (2,200,000).
    pub max_payload: u32,
    /// Event ring size (0x708).
    pub ring_size: u32,
}

impl HandshakeReply {
    /// The values the stock server announces.
    pub const STOCK: Self = Self {
        max_payload: crate::names::MAX_PAYLOAD,
        ring_size: crate::names::RING_SIZE,
    };

    /// Encodes the reply.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.u32(self.max_payload).u32(self.ring_size);
        w.into_bytes()
    }

    /// Decodes the reply.
    pub fn decode(b: &[u8]) -> Result<Self, DecodeError> {
        let mut r = Reader::new(b);
        Ok(Self {
            max_payload: r.u32()?,
            ring_size: r.u32()?,
        })
    }
}

/// `SiDevPort`: device/port description used by OPENPORT and 0x67
/// (spec §5.2; siappdll x64 `0x18001f0b0`). 400 bytes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DevPort {
    /// Device id.
    pub dev_id: u32,
    /// SDK device type.
    pub dev_type: u32,
    /// SDK device class.
    pub dev_class: u32,
    /// Device name.
    pub dev_name: String,
    /// Port name.
    pub port_name: String,
}

impl DevPort {
    /// Encoded size.
    pub const SIZE: usize = 400;

    /// Appends the struct.
    pub fn write(&self, w: &mut Writer) {
        w.u32(self.dev_id)
            .u32(self.dev_type)
            .u32(self.dev_class)
            .cstr(&self.dev_name, NAME_LEN)
            .cstr(&self.port_name, PORT_NAME_LEN);
    }

    /// Reads the struct.
    pub fn read(r: &mut Reader<'_>) -> Result<Self, DecodeError> {
        Ok(Self {
            dev_id: r.u32()?,
            dev_type: r.u32()?,
            dev_class: r.u32()?,
            dev_name: r.cstr(NAME_LEN)?,
            port_name: r.cstr(PORT_NAME_LEN)?,
        })
    }
}

/// What an OPEN request asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenTarget {
    /// [`Command::Open`]: a device id (0 = any).
    Device(u32),
    /// [`Command::OpenPort`]: a port description.
    Port(DevPort),
}

/// Request of [`Command::Open`] and [`Command::OpenPort`] (spec §5.1–§5.2;
/// siappdll x64 `0x18001e890` and `0x18001f0b0`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenRequest {
    /// Application name.
    pub app_name: String,
    /// Device id or port.
    pub target: OpenTarget,
    /// Client-side connection pointer, opaque to the server.
    pub client_ptr: u64,
    /// Bit 0: hWnd from SiOpenData; bit 1: internal window. 1..=15.
    pub open_flags: u32,
    /// Window to notify.
    pub hwnd: u64,
    /// `SiOpenData.transCtl`.
    pub trans_ctl: u64,
    /// `SiOpenData.libFlag`.
    pub lib_flag: u32,
    /// The 16 bytes at `SiOpenData+0x220`; bytes 4..8 are `hints_len`.
    pub hints_header: [u8; 16],
    /// Hint blob from `SiOpenWinAddHint*`.
    pub hints: Vec<u8>,
}

/// Constants siappdll writes after the client pointer [inferred: version].
pub const OPEN_MAGIC: (u32, u32) = (3, 0x8001_0000);
/// Constant siappdll writes after transCtl.
pub const OPEN_MASK: u32 = 0x3F;

impl OpenRequest {
    /// Encodes the request.
    pub fn encode(&self, w: HandleWidth) -> Vec<u8> {
        let name = utf16z(&self.app_name);
        let mut hdr = self.hints_header;
        hdr[4..8].copy_from_slice(&(self.hints.len() as u32).to_le_bytes());
        let mut out = Writer::new();
        out.u32(name.len() as u32).bytes(&name);
        match &self.target {
            OpenTarget::Device(id) => {
                out.u32(*id);
            }
            OpenTarget::Port(p) => p.write(&mut out),
        }
        out.handle(w, self.client_ptr)
            .u32(OPEN_MAGIC.0)
            .u32(OPEN_MAGIC.1)
            .u32(self.open_flags)
            .handle(w, self.hwnd)
            .handle(w, self.trans_ctl)
            .u32(OPEN_MASK)
            .u32(self.lib_flag)
            .bytes(&hdr)
            .bytes(&self.hints);
        out.into_bytes()
    }

    /// Command this request is sent with.
    pub fn command(&self) -> Command {
        match self.target {
            OpenTarget::Device(_) => Command::Open,
            OpenTarget::Port(_) => Command::OpenPort,
        }
    }

    /// Decodes the request of `cmd` ([`Command::Open`] or [`Command::OpenPort`]).
    pub fn decode(cmd: Command, b: &[u8], w: HandleWidth) -> Result<Self, DecodeError> {
        let mut r = Reader::new(b);
        let name_len = r.u32()? as usize;
        let app_name = from_utf16z(r.bytes(name_len)?);
        let target = match cmd {
            Command::Open => OpenTarget::Device(r.u32()?),
            Command::OpenPort => OpenTarget::Port(DevPort::read(&mut r)?),
            _ => return Err(DecodeError::Invalid("open command")),
        };
        let client_ptr = r.handle(w)?;
        let _magic = (r.u32()?, r.u32()?);
        let open_flags = r.u32()?;
        if !(1..=15).contains(&open_flags) {
            return Err(DecodeError::Invalid("open flags"));
        }
        let hwnd = r.handle(w)?;
        let trans_ctl = r.handle(w)?;
        let _mask = r.u32()?;
        let lib_flag = r.u32()?;
        let mut hints_header = [0u8; 16];
        hints_header.copy_from_slice(r.bytes(16)?);
        let hints_len = u32::from_le_bytes([
            hints_header[4],
            hints_header[5],
            hints_header[6],
            hints_header[7],
        ]) as usize;
        let hints = r.bytes(hints_len)?.to_vec();
        Ok(Self {
            app_name,
            target,
            client_ptr,
            open_flags,
            hwnd,
            trans_ctl,
            lib_flag,
            hints_header,
            hints,
        })
    }
}

/// Reply to [`Command::Open`] and [`Command::GrabAttachProcessId`]
/// (24 bytes with 8-byte H; siappdll receives into a 0x20-byte buffer).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OpenReply {
    /// 0 on success.
    pub status: i32,
    /// Server-side app handle, sent back as H in later requests.
    pub handle: u64,
    /// Opened device.
    pub dev_id: u32,
    /// Per-connection map number (0–99).
    pub map_num: u32,
    /// Registered window message the server posts.
    pub message: u32,
}

impl OpenReply {
    /// Encodes the reply.
    pub fn encode(&self, w: HandleWidth) -> Vec<u8> {
        let mut out = Writer::new();
        out.i32(self.status)
            .handle(w, self.handle)
            .u32(self.dev_id)
            .u32(self.map_num)
            .u32(self.message);
        out.into_bytes()
    }

    /// Decodes the reply.
    pub fn decode(b: &[u8], w: HandleWidth) -> Result<Self, DecodeError> {
        let mut r = Reader::new(b);
        Ok(Self {
            status: r.i32()?,
            handle: r.handle(w)?,
            dev_id: r.u32()?,
            map_num: r.u32()?,
            message: r.u32()?,
        })
    }
}

/// Reply to [`Command::GetDeviceInfo`] (0x9C bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceInfoReply {
    /// 0 on success.
    pub status: i32,
    /// SDK device type.
    pub dev_type: u32,
    /// Number of buttons.
    pub num_buttons: u32,
    /// Number of degrees of freedom.
    pub num_degrees: u32,
    /// Non-zero if the device can beep.
    pub can_beep: u32,
    /// Firmware major version.
    pub major: u32,
    /// Firmware minor version.
    pub minor: u32,
    /// Firmware string.
    pub firmware: String,
}

impl DeviceInfoReply {
    /// Encoded size.
    pub const SIZE: usize = 0x9C;

    /// Encodes the reply.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.i32(self.status)
            .u32(self.dev_type)
            .u32(self.num_buttons)
            .u32(self.num_degrees)
            .u32(self.can_beep)
            .u32(self.major)
            .u32(self.minor)
            .cstr(&self.firmware, NAME_LEN);
        w.into_bytes()
    }

    /// Decodes the reply.
    pub fn decode(b: &[u8]) -> Result<Self, DecodeError> {
        let mut r = Reader::new(b);
        Ok(Self {
            status: r.i32()?,
            dev_type: r.u32()?,
            num_buttons: r.u32()?,
            num_degrees: r.u32()?,
            can_beep: r.u32()?,
            major: r.u32()?,
            minor: r.u32()?,
            firmware: r.cstr(NAME_LEN)?,
        })
    }
}

/// Reply to [`Command::GetDriverInfo`] (0x110 bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DriverInfoReply {
    /// 0 on success.
    pub status: i32,
    /// Major version.
    pub major: u32,
    /// Minor version.
    pub minor: u32,
    /// Build number.
    pub build: u32,
    /// Version string.
    pub version: String,
    /// Date string.
    pub date: String,
}

impl DriverInfoReply {
    /// Encoded size.
    pub const SIZE: usize = 0x110;

    /// Encodes the reply.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.i32(self.status)
            .u32(self.major)
            .u32(self.minor)
            .u32(self.build)
            .cstr(&self.version, NAME_LEN)
            .cstr(&self.date, NAME_LEN);
        w.into_bytes()
    }

    /// Decodes the reply.
    pub fn decode(b: &[u8]) -> Result<Self, DecodeError> {
        let mut r = Reader::new(b);
        Ok(Self {
            status: r.i32()?,
            major: r.u32()?,
            minor: r.u32()?,
            build: r.u32()?,
            version: r.cstr(NAME_LEN)?,
            date: r.cstr(NAME_LEN)?,
        })
    }
}

/// Reply to [`Command::GetDevicePort`] (0x194 bytes).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DevicePortReply {
    /// 0 on success.
    pub status: i32,
    /// Device and port.
    pub port: DevPort,
}

impl DevicePortReply {
    /// Encoded size.
    pub const SIZE: usize = 4 + DevPort::SIZE;

    /// Encodes the reply.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.i32(self.status);
        self.port.write(&mut w);
        w.into_bytes()
    }

    /// Decodes the reply.
    pub fn decode(b: &[u8]) -> Result<Self, DecodeError> {
        let mut r = Reader::new(b);
        Ok(Self {
            status: r.i32()?,
            port: DevPort::read(&mut r)?,
        })
    }
}

/// Reply to [`Command::OpenPort`] (spec §5.2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenPortReply {
    /// 0 on success.
    pub status: i32,
    /// Server-side app handle.
    pub handle: u64,
    /// The opened port as the server sees it.
    pub port: DevPort,
    /// Per-connection map number (0–99).
    pub map_num: u32,
    /// Registered window message the server posts.
    pub message: u32,
}

impl OpenPortReply {
    /// Size of the buffer siappdll receives into.
    pub const RECV_SIZE: usize = 0x1AC;

    /// Encodes the reply.
    pub fn encode(&self, w: HandleWidth) -> Vec<u8> {
        let mut out = Writer::new();
        out.i32(self.status).handle(w, self.handle);
        self.port.write(&mut out);
        out.u32(self.map_num).u32(self.message);
        out.into_bytes()
    }

    /// Decodes the reply.
    pub fn decode(b: &[u8], w: HandleWidth) -> Result<Self, DecodeError> {
        let mut r = Reader::new(b);
        Ok(Self {
            status: r.i32()?,
            handle: r.handle(w)?,
            port: DevPort::read(&mut r)?,
            map_num: r.u32()?,
            message: r.u32()?,
        })
    }
}

/// Builds a request payload that is just H followed by u32 arguments
/// (Close, Rezero, Grab, SetLEDs, GetButtonName, …).
pub fn handle_args(w: HandleWidth, handle: u64, args: &[u32]) -> Vec<u8> {
    let mut out = Writer::new();
    out.handle(w, handle);
    for &a in args {
        out.u32(a);
    }
    out.into_bytes()
}

/// Splits the H prefix off a request payload.
pub fn split_handle(b: &[u8], w: HandleWidth) -> Result<(u64, &[u8]), DecodeError> {
    let mut r = Reader::new(b);
    let h = r.handle(w)?;
    Ok((h, r.remaining()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_consistent() {
        assert_eq!(Command::ALL.len(), 30);
        for &c in Command::ALL {
            assert_eq!(Command::from_u32(c as u32), Some(c));
            assert!(!SERVER_ONLY.contains(&(c as u32)));
        }
        assert!(Command::Open.wants_reply());
        assert!(!Command::Close.wants_reply());
        assert!(!Command::Open.has_handle());
        assert!(Command::Beep.has_handle());
    }

    #[test]
    fn handshake() {
        let b = HandshakeReply::STOCK.encode();
        assert_eq!(b, [0xC0, 0x91, 0x21, 0, 0x08, 0x07, 0, 0]);
        assert_eq!(HandshakeReply::decode(&b).unwrap(), HandshakeReply::STOCK);
    }

    #[test]
    fn open_round_trip() {
        let req = OpenRequest {
            app_name: "Tidy3DMouse test".into(),
            target: OpenTarget::Device(0),
            client_ptr: 0x1_2345_6780,
            open_flags: 1,
            hwnd: 0x40_0A12,
            trans_ctl: 0,
            lib_flag: 0,
            hints_header: [0; 16],
            hints: vec![1, 2, 3],
        };
        let b = req.encode(HandleWidth::Eight);
        // name (4 + 34) + devID 4 + H 8 + magic 8 + flags 4 + 2×H 16 + 8 + 16 + 3
        assert_eq!(b.len(), 38 + 4 + 8 + 8 + 4 + 16 + 8 + 16 + 3);
        let back = OpenRequest::decode(Command::Open, &b, HandleWidth::Eight).unwrap();
        assert_eq!(back.hints, req.hints);
        assert_eq!(back.app_name, req.app_name);
        assert_eq!(back.hwnd, req.hwnd);
    }

    #[test]
    fn open_rejects_bad_flags() {
        let req = OpenRequest {
            app_name: "x".into(),
            target: OpenTarget::Device(0),
            client_ptr: 0,
            open_flags: 0,
            hwnd: 0,
            trans_ctl: 0,
            lib_flag: 0,
            hints_header: [0; 16],
            hints: vec![],
        };
        let b = req.encode(HandleWidth::Eight);
        assert_eq!(
            OpenRequest::decode(Command::Open, &b, HandleWidth::Eight),
            Err(DecodeError::Invalid("open flags"))
        );
    }

    #[test]
    fn open_reply_layout() {
        let r = OpenReply {
            status: 0,
            handle: 7,
            dev_id: 1,
            map_num: 0,
            message: 0xC123,
        };
        let b = r.encode(HandleWidth::Eight);
        assert_eq!(b.len(), 24);
        assert_eq!(OpenReply::decode(&b, HandleWidth::Eight).unwrap(), r);
    }

    #[test]
    fn reply_sizes() {
        let d = DeviceInfoReply {
            status: 0,
            dev_type: 0,
            num_buttons: 15,
            num_degrees: 6,
            can_beep: 0,
            major: 4,
            minor: 37,
            firmware: "4.37".into(),
        };
        assert_eq!(d.encode().len(), DeviceInfoReply::SIZE);
        assert_eq!(DeviceInfoReply::decode(&d.encode()).unwrap(), d);
        let v = DriverInfoReply {
            status: 0,
            major: 17,
            minor: 9,
            build: 26171,
            version: "Tidy3DMouse".into(),
            date: "2026-12-09".into(),
        };
        assert_eq!(v.encode().len(), DriverInfoReply::SIZE);
        let p = DevicePortReply {
            status: 0,
            port: DevPort {
                dev_id: 1,
                dev_name: "SpaceMouse Pro".into(),
                ..DevPort::default()
            },
        };
        assert_eq!(p.encode().len(), 0x194);
        assert_eq!(DevicePortReply::decode(&p.encode()).unwrap(), p);
    }

    #[test]
    fn handle_prefix() {
        let b = handle_args(HandleWidth::Eight, 5, &[1]);
        let (h, rest) = split_handle(&b, HandleWidth::Eight).unwrap();
        assert_eq!((h, rest), (5, &[1, 0, 0, 0][..]));
    }

    #[test]
    fn open_port_round_trip() {
        let port = DevPort {
            dev_id: 2,
            dev_type: 0,
            dev_class: 0,
            dev_name: "SpaceMouse Pro".into(),
            port_name: r"\\?\HID#VID_046D&PID_C62B".into(),
        };
        let req = OpenRequest {
            app_name: "port test".into(),
            target: OpenTarget::Port(port.clone()),
            client_ptr: 1,
            open_flags: 2,
            hwnd: 3,
            trans_ctl: 4,
            lib_flag: 5,
            hints_header: [0; 16],
            hints: vec![],
        };
        assert_eq!(req.command(), Command::OpenPort);
        let b = req.encode(HandleWidth::Eight);
        let back = OpenRequest::decode(Command::OpenPort, &b, HandleWidth::Eight).unwrap();
        assert_eq!(back, req);
        let reply = OpenPortReply {
            status: 0,
            handle: 9,
            port,
            map_num: 1,
            message: 0xC000,
        };
        let rb = reply.encode(HandleWidth::Eight);
        assert_eq!(rb.len(), 420);
        assert!(rb.len() <= OpenPortReply::RECV_SIZE);
        assert_eq!(
            OpenPortReply::decode(&rb, HandleWidth::Eight).unwrap(),
            reply
        );
    }
}
