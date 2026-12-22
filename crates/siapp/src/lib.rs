//! A SpaceWare connection through `siappdll.dll`, the way the stock
//! TDxNavLib (0x180001520) and TDxInput (`0x180001520`, 1.3.26171.3006)
//! reach the device: the DLL is loaded at run time, so the client needs
//! no import that could fail.

use rustmouse_spw_proto::event::kind;

#[cfg(windows)]
mod publish;
#[cfg(windows)]
mod win;
#[cfg(windows)]
pub use publish::{Action, Image, ImageSource};
#[cfg(windows)]
pub use win::Connection;

/// What `SiGetDeviceInfo` says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeviceInfo {
    /// `SiDevInfo.type`: the USB product id.
    pub kind: i32,
    /// `SiDevInfo.numButtons`.
    pub buttons: i32,
}

/// What the device sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Cap motion: tx ty tz rx ry rz, and the period in ms.
    Motion([i32; 6], i32),
    /// The cap came to rest; the period in ms.
    Zero(i32),
    /// Classic buttons: the masks of those pressed and released.
    Buttons {
        /// Bits that went down.
        pressed: u32,
        /// Bits that went up.
        released: u32,
    },
    /// A `V3DCMD` button: function, pressed.
    Command(u32, bool),
    /// A button with an app command: its id, pressed.
    App(String, bool),
    /// The device was replaced: its type and buttons may differ.
    DeviceChange,
    /// The server is new: grabs are lost.
    Reconnected,
    /// The app's settings changed, here or in another program.
    Settings,
}

/// Decodes an `SiSpwEvent` as 32-bit words.
pub fn decode(e: &[u32]) -> Option<Event> {
    Some(match e[0] {
        kind::MOTION => Event::Motion(std::array::from_fn(|i| e[5 + i] as i32), e[11] as i32),
        kind::ZERO => Event::Zero(e[11] as i32),
        kind::BUTTON => Event::Buttons {
            pressed: e[3],
            released: e[4],
        },
        kind::CMD => Event::Command(e[2], e[1] != 0),
        kind::APP => {
            let id: Vec<u8> = e[2..]
                .iter()
                .flat_map(|w| w.to_ne_bytes())
                .take_while(|&b| b != 0)
                .collect();
            Event::App(String::from_utf8_lossy(&id).into_owned(), e[1] != 0)
        }
        kind::DEVICE_CHANGE => Event::DeviceChange,
        kind::RECONNECT => Event::Reconnected,
        kind::SETTING_CHANGED => Event::Settings,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events() {
        let mut e = [0u32; 0x40];
        e[0] = kind::MOTION;
        e[5] = 7;
        e[10] = -3i32 as u32;
        e[11] = 16;
        assert_eq!(decode(&e), Some(Event::Motion([7, 0, 0, 0, 0, -3], 16)));
        e[0] = kind::ZERO;
        assert_eq!(decode(&e), Some(Event::Zero(16)));
        e[0] = kind::BUTTON;
        (e[3], e[4]) = (4, 8);
        assert_eq!(
            decode(&e),
            Some(Event::Buttons {
                pressed: 4,
                released: 8
            })
        );
        e[0] = kind::CMD;
        (e[1], e[2]) = (1, 2);
        assert_eq!(decode(&e), Some(Event::Command(2, true)));
        e[0] = kind::APP;
        e[2] = u32::from_ne_bytes(*b"a.b\0");
        assert_eq!(decode(&e), Some(Event::App("a.b".into(), true)));
        e[0] = kind::SYNC;
        assert_eq!(decode(&e), None);
    }
}
