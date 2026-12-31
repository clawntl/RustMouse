//! The protocol of spacenavd's Unix socket, versions 0 and 1.
//!
//! Provenance: `src/proto.h`, `src/proto.c` and `src/proto_unix.c` of
//! spacenavd 476a17b (https://github.com/FreeSpacenav/spacenavd, GPL-3.0), and
//! `src/spnav.c` of libspnav 3cba90f. Described in `docs/spec/spnav.md`.
//!
//! Everything is made of `i32` in the byte order of the computer.

/// An event, or a request or its answer: the type and seven values.
pub type Message = [i32; 8];

/// Size of a [`Message`] on the socket.
pub const SIZE: usize = 32;

/// In the type of every request.
pub const TAG: i32 = 0x7FAA_0000;
/// With the version in the lowest byte: a client asks for a version with it.
/// As a float it is not a number, which version 0 ignores.
pub const CHANGE_PROTO: i32 = TAG | 0x5500;
/// The newest version there is.
pub const VERSION: i32 = 1;

/// Types of events.
#[allow(missing_docs)]
pub mod event {
    /// Six axes and the milliseconds since the last one.
    pub const MOTION: i32 = 0;
    pub const PRESS: i32 = 1;
    pub const RELEASE: i32 = 2;
    /// A device came (0) or went (1), its number, type, vendor and product.
    pub const DEVICE: i32 = 3;
    /// A setting changed: the request that asks for it, and its value.
    pub const CONFIG: i32 = 4;
    pub const RAW_AXIS: i32 = 5;
    pub const RAW_BUTTON: i32 = 6;
}

/// What a client wants to get.
#[allow(missing_docs)]
pub mod mask {
    pub const MOTION: i32 = 0x01;
    pub const BUTTON: i32 = 0x02;
    pub const DEVICE: i32 = 0x04;
    pub const CONFIG: i32 = 0x08;
    pub const RAW_AXIS: i32 = 0x10;
    pub const RAW_BUTTON: i32 = 0x20;
}

/// Requests of version 1, without [`TAG`].
#[allow(missing_docs)]
pub mod request {
    pub const SET_NAME: i32 = 0x1000;
    pub const SET_SENS: i32 = 0x1001;
    pub const GET_SENS: i32 = 0x1002;
    pub const SET_MASK: i32 = 0x1003;
    pub const GET_MASK: i32 = 0x1004;

    pub const DEVICE_NAME: i32 = 0x2000;
    pub const DEVICE_PATH: i32 = 0x2001;
    pub const DEVICE_AXES: i32 = 0x2002;
    pub const DEVICE_BUTTONS: i32 = 0x2003;
    pub const DEVICE_USB_ID: i32 = 0x2004;
    pub const DEVICE_TYPE: i32 = 0x2005;

    // The settings: to set one, and one more to ask for it.
    pub const SENS: i32 = 0x3000;
    pub const SENS_AXIS: i32 = 0x3002;
    pub const DEAD_ZONE: i32 = 0x3004;
    pub const INVERT: i32 = 0x3006;
    pub const AXIS_MAP: i32 = 0x3008;
    pub const BUTTON_MAP: i32 = 0x300A;
    pub const BUTTON_ACTION: i32 = 0x300C;
    pub const KEY_MAP: i32 = 0x300E;
    pub const SWAP_YZ: i32 = 0x3010;
    pub const LED: i32 = 0x3012;
    pub const GRAB: i32 = 0x3014;
    pub const SERIAL: i32 = 0x3016;
    pub const REPEAT: i32 = 0x3018;
    pub const SOCKET: i32 = 0x301A;
    pub const SAVE: i32 = 0x3FFE;
    pub const RESTORE: i32 = 0x3FFF;
    pub const RESET: i32 = 0x4000;

    // Tidy3DMouse's own, which spacenavd refuses.
    /// The settings of the user whose program asks (`tidy3dmouse_options`'
    /// `Driver`), as a text in JSON. Unlike other texts it is answered once it
    /// is complete.
    pub const USER_SETTINGS: i32 = 0x5200;
    /// The names of that user's programs that are connected, one in a line.
    pub const PROGRAMS: i32 = 0x5201;
    /// The keys that the program that asks acts on itself, for as long as it
    /// runs (`tidy3dmouse_options`' `Keys`), as a text in JSON.
    pub const KEYS: i32 = 0x5202;
    /// One of these keys, by its number, goes down (1) or up (0) after all, for
    /// that user's programs.
    pub const PRESS: i32 = 0x5203;
    /// The name of the program that the one that asks speaks for, as a text.
    pub const PROGRAM: i32 = 0x5204;
}

/// The most bytes a text can have.
pub const LONGEST: usize = 0xFFFF;
/// Bytes of a text in one message.
const CHUNK: usize = 24;
/// Marks the messages after the first one of a text.
const CONTINUED: i32 = 0x1_0000;

/// A message as it goes over the socket.
pub fn bytes(message: &Message) -> Vec<u8> {
    message.iter().flat_map(|v| v.to_ne_bytes()).collect()
}

/// The other way round.
pub fn message(bytes: &[u8; SIZE]) -> Message {
    let mut out = [0; 8];
    for (v, b) in out.iter_mut().zip(bytes.chunks_exact(4)) {
        *v = i32::from_ne_bytes([b[0], b[1], b[2], b[3]]);
    }
    out
}

/// The messages of a text, as answer to (or in) the request `kind`.
pub fn text(kind: i32, text: &str) -> Vec<Message> {
    let text = &text.as_bytes()[..text.len().min(LONGEST)];
    let mut chunks: Vec<_> = text.chunks(CHUNK).collect();
    if chunks.is_empty() {
        chunks.push(&[]);
    }
    let one = |(i, chunk): (usize, &&[u8])| {
        let mut b = [0; SIZE];
        b[4..4 + chunk.len()].copy_from_slice(chunk);
        let mut m = message(&b);
        m[0] = kind;
        m[7] = (text.len() - i * CHUNK) as i32 | if i > 0 { CONTINUED } else { 0 };
        m
    };
    chunks.iter().enumerate().map(one).collect()
}

/// Puts the messages of a text together.
#[derive(Debug, Clone, Default)]
pub struct Text {
    got: Vec<u8>,
    left: usize,
}

impl Text {
    /// Takes the next message, and gives the text when it is complete. One
    /// that does not fit to those before is ignored.
    pub fn add(&mut self, m: &Message) -> Option<String> {
        if m[7] < 0 {
            return None;
        }
        let left = (m[7] & 0xFFFF) as usize;
        if m[7] & CONTINUED == 0 {
            *self = Self {
                got: Vec::new(),
                left,
            };
        } else if left != self.left || left == 0 {
            return None;
        }
        let n = left.min(CHUNK);
        self.got.extend(&bytes(m)[4..4 + n]);
        self.left -= n;
        (self.left == 0).then(|| {
            let got = std::mem::take(&mut self.got);
            // Some clients count the end of the text as well.
            String::from_utf8_lossy(&got)
                .trim_end_matches('\0')
                .to_owned()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts() {
        for len in [0, 1, 23, 24, 25, 48, 100] {
            let long: String = ('a'..='z').cycle().take(len).collect();
            let messages = text(TAG, &long);
            assert_eq!(messages.len(), len.div_ceil(24).max(1));
            assert_eq!(messages[0][7], len as i32);
            let mut back = Text::default();
            let got: Vec<_> = messages.iter().filter_map(|m| back.add(m)).collect();
            assert_eq!(got, [long]);
        }
    }

    #[test]
    fn broken_texts() {
        let messages = text(TAG, &"x".repeat(60));
        let mut t = Text::default();
        // One is missing.
        assert_eq!(t.add(&messages[0]), None);
        assert_eq!(t.add(&messages[2]), None);
        // A continuation of nothing, and an error.
        let mut t = Text::default();
        assert_eq!(t.add(&messages[1]), None);
        assert_eq!(t.add(&[TAG, 0, 0, 0, 0, 0, 0, -1]), None);
        assert_eq!(t.add(&[TAG, 0, 0, 0, 0, 0, 0, CONTINUED]), None);
    }
}
