//! Types on the keyboard and clicks for the user.
//!
//! On X11 with its extension XTEST. Wayland has nothing for that which every
//! desktop knows, so there a virtual keyboard and mouse of the kernel do it
//! (`/dev/uinput`), which the packages' udev rule lets the user open.

use std::collections::HashMap;
use std::io;
use std::time::Duration;

use evdev::uinput::VirtualDevice;
use evdev::{AttributeSet, EventType, InputEvent, KeyCode, RelativeAxisCode};
use rmservice::profile::{Click, KeyStroke};
use x11rb::connection::Connection;
use x11rb::protocol::xkb::{ConnectionExt as _, ID};
use x11rb::protocol::xproto::{ConnectionExt as _, KEY_PRESS_EVENT, KEY_RELEASE_EVENT};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use xkeysym::Keysym;

/// An X11 key code is the kernel's plus this.
const OFFSET: u16 = 8;
/// Between the keys of the virtual keyboard.
const PAUSE: Duration = Duration::from_millis(1);
const SHIFT: u16 = 42;
/// The right Alt key.
const ALT_GR: u16 = 100;
const ENTER: u16 = 28;
const TAB: u16 = 15;

/// Letters, by the place they have on a US keyboard: the kernel's codes of A to
/// Z.
const LETTERS: [u16; 26] = [
    30, 48, 46, 32, 18, 33, 34, 35, 23, 36, 37, 38, 50, 49, 24, 25, 16, 19, 31, 20, 22, 47, 17, 45,
    21, 44,
];

/// The kernel's code of a key by Windows' code, by its place on a US keyboard.
fn place(key: u16) -> Option<u16> {
    Some(match key {
        0x41..=0x5A => LETTERS[usize::from(key - 0x41)],
        0x30 => 11,
        0x31..=0x39 => key - 0x31 + 2,
        0x60 => 82,
        0x61..=0x63 => key - 0x61 + 79,
        0x64..=0x66 => key - 0x64 + 75,
        0x67..=0x69 => key - 0x67 + 71,
        0x70..=0x79 => key - 0x70 + 59,
        0x7A | 0x7B => key - 0x7A + 87,
        0x7C..=0x87 => key - 0x7C + 183,
        0x10 | 0xA0 => SHIFT,
        0xA1 => 54,
        0x11 | 0xA2 => 29,
        0xA3 => 97,
        0x12 | 0xA4 => 56,
        0xA5 => ALT_GR,
        0x5B => 125,
        0x1B => 1,
        0x0D => ENTER,
        0x09 => TAB,
        0x20 => 57,
        0x08 => 14,
        0x2E => 111,
        0x2D => 110,
        0x24 => 102,
        0x23 => 107,
        0x21 => 104,
        0x22 => 109,
        0x25 => 105,
        0x26 => 103,
        0x27 => 106,
        0x28 => 108,
        0x13 => 119,
        0x2C => 99,
        0x6B => 78,
        0x6D => 74,
        0x6A => 55,
        0x6F => 98,
        0xBB => 13,
        0xBC => 51,
        0xBD => 12,
        0xBE => 52,
        0xBF => 53,
        0xBA => 39,
        0xC0 => 41,
        0xDB => 26,
        0xDC => 43,
        0xDD => 27,
        0xA6 => 158,
        0xA7 => 159,
        0xAD => 113,
        0xAE => 114,
        0xAF => 115,
        0xB0 => 163,
        0xB1 => 165,
        0xB2 => 166,
        0xB3 => 164,
        _ => return None,
    })
}

/// Where a character is on the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Place {
    code: u16,
    shift: bool,
    alt_gr: bool,
}

/// The characters that the user's keyboard has.
#[derive(Debug, Default)]
struct Layout(HashMap<char, Place>);

impl Layout {
    /// From what X11 has for each key: for the first layout plain and with
    /// Shift, the same for the second one, then the first one with AltGr.
    fn new(first_code: u8, per_key: usize, symbols: &[u32], group: usize) -> Self {
        let mut all: HashMap<char, Place> = HashMap::new();
        let columns: &[(usize, bool, bool)] = match group {
            0 => &[
                (0, false, false),
                (1, true, false),
                (4, false, true),
                (5, true, true),
            ],
            _ => &[(2, false, false), (3, true, false)],
        };
        for &(column, shift, alt_gr) in columns {
            for (i, key) in symbols.chunks(per_key.max(1)).enumerate() {
                let symbol = key.get(column).map(|&s| Keysym::from(s));
                let code = (usize::from(first_code) + i) as u16;
                // The keys of the number pad have their characters only with
                // Num Lock.
                let pad = symbol.is_some_and(|s| s.is_keypad_key());
                if let (Some(c), Some(code), false) = (
                    symbol.and_then(Keysym::key_char),
                    code.checked_sub(OFFSET),
                    pad,
                ) {
                    let place = Place {
                        code,
                        shift,
                        alt_gr,
                    };
                    all.entry(c).or_insert(place);
                }
            }
        }
        Self(all)
    }

    /// The US layout, if there is no better answer.
    fn us() -> Self {
        let mut all = HashMap::new();
        let mut put = |c, key, shift| {
            if let Some(code) = place(key) {
                all.insert(
                    c,
                    Place {
                        code,
                        shift,
                        alt_gr: false,
                    },
                );
            }
        };
        for (i, c) in ('a'..='z').enumerate() {
            put(c, 0x41 + i as u16, false);
            put(c.to_ascii_uppercase(), 0x41 + i as u16, true);
        }
        for (plain, shifted, key) in [
            ('1', '!', 0x31),
            ('2', '@', 0x32),
            ('3', '#', 0x33),
            ('4', '$', 0x34),
            ('5', '%', 0x35),
            ('6', '^', 0x36),
            ('7', '&', 0x37),
            ('8', '*', 0x38),
            ('9', '(', 0x39),
            ('0', ')', 0x30),
            ('-', '_', 0xBD),
            ('=', '+', 0xBB),
            ('[', '{', 0xDB),
            (']', '}', 0xDD),
            ('\\', '|', 0xDC),
            (';', ':', 0xBA),
            (',', '<', 0xBC),
            ('.', '>', 0xBE),
            ('/', '?', 0xBF),
            ('`', '~', 0xC0),
        ] {
            put(plain, key, false);
            put(shifted, key, true);
        }
        all.insert(
            ' ',
            Place {
                code: 57,
                shift: false,
                alt_gr: false,
            },
        );
        for (c, shift) in [('\'', false), ('"', true)] {
            all.insert(
                c,
                Place {
                    code: 40,
                    shift,
                    alt_gr: false,
                },
            );
        }
        Self(all)
    }

    /// The key for a shortcut: a letter is where the user's layout has it, as
    /// applications go by letters; every other key by its place.
    fn key(&self, key: u16) -> Option<u16> {
        let letter = u8::try_from(key).ok().filter(u8::is_ascii_uppercase);
        let own = letter.and_then(|l| self.0.get(&char::from(l.to_ascii_lowercase())));
        own.filter(|p| !p.shift && !p.alt_gr)
            .map(|p| p.code)
            .or_else(|| place(key))
    }

    /// The key strokes for a text, and how many characters it has none for.
    fn text(&self, text: &str) -> (Vec<(u16, bool)>, usize) {
        let mut out = Vec::new();
        let mut missing = 0;
        for c in text.chars().filter(|c| *c != '\r') {
            let place = match c {
                '\n' => Some(Place {
                    code: ENTER,
                    shift: false,
                    alt_gr: false,
                }),
                '\t' => Some(Place {
                    code: TAB,
                    shift: false,
                    alt_gr: false,
                }),
                c => self.0.get(&c).copied(),
            };
            let Some(p) = place else {
                missing += 1;
                continue;
            };
            let held = [(p.shift, SHIFT), (p.alt_gr, ALT_GR)];
            let held = held.into_iter().filter(|h| h.0).map(|h| h.1);
            out.extend(held.clone().map(|k| (k, true)));
            out.extend([(p.code, true), (p.code, false)]);
            out.extend(held.rev().map(|k| (k, false)));
        }
        (out, missing)
    }
}

/// How keys get to the applications.
enum Way {
    X11,
    Kernel {
        keyboard: VirtualDevice,
        mouse: VirtualDevice,
    },
    /// Not at all, and why was told.
    None,
}

/// Types and clicks.
pub struct Typist {
    x: Option<RustConnection>,
    way: Way,
}

/// Whether the session is one of Wayland.
pub fn is_wayland() -> bool {
    std::env::var_os("WAYLAND_DISPLAY").is_some()
}

fn devices() -> io::Result<(VirtualDevice, VirtualDevice)> {
    // Every key of an ordinary keyboard.
    let keys: AttributeSet<KeyCode> = (1..=248).map(KeyCode::new).collect();
    let keyboard = VirtualDevice::builder()?
        .name("Tidy3DMouse keyboard")
        .with_keys(&keys)?
        .build()?;
    let buttons = [KeyCode::BTN_LEFT, KeyCode::BTN_RIGHT, KeyCode::BTN_MIDDLE];
    let buttons: AttributeSet<KeyCode> = buttons.into_iter().collect();
    // Without these it would be no mouse.
    let axes = [RelativeAxisCode::REL_X, RelativeAxisCode::REL_Y];
    let axes: AttributeSet<RelativeAxisCode> = axes.into_iter().collect();
    let mouse = VirtualDevice::builder()?
        .name("Tidy3DMouse mouse")
        .with_keys(&buttons)?
        .with_relative_axes(&axes)?
        .build()?;
    Ok((keyboard, mouse))
}

impl Typist {
    /// Made at the start: a desktop needs a moment to notice a new keyboard.
    pub fn new(wayland: bool) -> Self {
        let x = x11rb::connect(None).ok().map(|c| c.0);
        if let Some(x) = &x {
            // For the layout; without it, it is the first.
            let _ = x.xkb_use_extension(1, 0).map(|c| c.reply());
        }
        let way = match (&x, wayland) {
            (Some(_), false) => Way::X11,
            _ => match devices() {
                Ok((keyboard, mouse)) => Way::Kernel { keyboard, mouse },
                Err(e) => {
                    tracing::error!(%e, "cannot type: no access to /dev/uinput");
                    Way::None
                }
            },
        };
        Self { x, way }
    }

    /// The user's layout as it is now. XWayland has that of the desktop.
    fn layout(&self) -> Layout {
        let ask = || {
            let x = self.x.as_ref()?;
            let (low, high) = (x.setup().min_keycode, x.setup().max_keycode);
            let map = x.get_keyboard_mapping(low, high - low + 1).ok()?;
            let map = map.reply().ok()?;
            let state = x.xkb_get_state(ID::USE_CORE_KBD.into()).ok();
            let state = state.and_then(|s| s.reply().ok());
            let group = state.map_or(0, |s| u8::from(s.group));
            let per_key = usize::from(map.keysyms_per_keycode);
            let layout = Layout::new(low, per_key, &map.keysyms, group.into());
            // Not one without letters.
            layout.0.contains_key(&'a').then_some(layout)
        };
        ask().unwrap_or_else(Layout::us)
    }

    fn send(&mut self, keys: &[(u16, bool)]) {
        let done = match &mut self.way {
            Way::X11 => self.x.as_ref().map_or(Ok(()), |x| {
                for &(code, down) in keys {
                    let kind = if down {
                        KEY_PRESS_EVENT
                    } else {
                        KEY_RELEASE_EVENT
                    };
                    let code = (code + OFFSET) as u8;
                    x.xtest_fake_input(kind, code, 0, x11rb::NONE, 0, 0, 0)
                        .map_err(io::Error::other)?;
                }
                x.flush().map_err(io::Error::other)
            }),
            // One at a time: each is followed by the mark that it is complete.
            // Whoever reads them has only room for some, and loses the rest.
            Way::Kernel { keyboard, .. } => keys.iter().try_for_each(|&(code, down)| {
                std::thread::sleep(PAUSE);
                keyboard.emit(&[InputEvent::new(EventType::KEY.0, code, down.into())])
            }),
            Way::None => Ok(()),
        };
        if let Err(e) = done {
            tracing::error!(%e, "cannot type");
        }
    }

    /// Presses and releases keys.
    pub fn keys(&mut self, keys: &[KeyStroke]) {
        let layout = self.layout();
        let codes: Vec<_> = keys
            .iter()
            .filter_map(|&(key, down)| Some((layout.key(key)?, down)))
            .collect();
        self.send(&codes);
    }

    /// Types a text.
    pub fn text(&mut self, text: &str) {
        let (codes, missing) = self.layout().text(text);
        if missing > 0 {
            tracing::warn!(missing, "the keyboard has no keys for some characters");
        }
        self.send(&codes);
    }

    /// Clicks where the pointer is.
    pub fn click(&mut self, click: Click) {
        let (button, number, times) = match click {
            Click::Left => (KeyCode::BTN_LEFT, 1, 1),
            Click::Double => (KeyCode::BTN_LEFT, 1, 2),
            Click::Middle => (KeyCode::BTN_MIDDLE, 2, 1),
            Click::Right => (KeyCode::BTN_RIGHT, 3, 1),
        };
        for down in [true, false].repeat(times) {
            let done = match &mut self.way {
                Way::X11 => self.x.as_ref().map_or(Ok(()), |x| {
                    use x11rb::protocol::xproto::{BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT};
                    let kind = if down {
                        BUTTON_PRESS_EVENT
                    } else {
                        BUTTON_RELEASE_EVENT
                    };
                    x.xtest_fake_input(kind, number, 0, x11rb::NONE, 0, 0, 0)
                        .map_err(io::Error::other)?;
                    x.flush().map_err(io::Error::other)
                }),
                Way::Kernel { mouse, .. } => {
                    mouse.emit(&[InputEvent::new(EventType::KEY.0, button.0, down.into())])
                }
                Way::None => Ok(()),
            };
            if let Err(e) = done {
                tracing::error!(%e, "cannot click");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rmservice::shortcut::parse;

    #[test]
    fn every_key_has_a_place() {
        for key in (0x30..=0x39)
            .chain(0x41..=0x5A)
            .chain(0x60..=0x69)
            .chain(0x70..=0x87)
        {
            assert!(place(key).is_some(), "{key:#x}");
        }
        for text in [
            "Ctrl+Alt+Shift+Win+Esc",
            "Enter",
            "Tab",
            "Space",
            "Backspace",
            "Delete",
            "Insert",
            "Home",
            "End",
            "PageUp",
            "PageDown",
            "Left",
            "Up",
            "Right",
            "Down",
            "Pause",
            "PrintScreen",
            "Num+",
            "Num-",
            "Num*",
            "Num/",
            "=",
            "Comma",
            "-",
            ".",
            "/",
            ";",
            "`",
            "[",
            "\\",
            "]",
            "BrowserBack",
            "BrowserForward",
            "VolumeMute",
            "VolumeDown",
            "VolumeUp",
            "MediaNext",
            "MediaPrevious",
            "MediaStop",
            "MediaPlay",
        ] {
            for (key, _) in parse(text).unwrap() {
                assert!(place(key).is_some(), "{text}");
            }
        }
        // The kernel's names for some of them.
        for (key, code) in [
            (0x51, KeyCode::KEY_Q),
            (0x5A, KeyCode::KEY_Z),
            (0x30, KeyCode::KEY_0),
            (0x65, KeyCode::KEY_KP5),
            (0x7B, KeyCode::KEY_F12),
            (0x7C, KeyCode::KEY_F13),
            (0xBA, KeyCode::KEY_SEMICOLON),
            (0xB3, KeyCode::KEY_PLAYPAUSE),
        ] {
            assert_eq!(place(key), Some(code.0));
        }
    }

    #[test]
    fn layouts() {
        // A German keyboard has Z where the US one has Y, and @ on AltGr+Q.
        let row = |a: char, b: char, c: char| {
            let s = |c| Keysym::from_char(c).raw();
            [s(a), s(b), s('ы'), s('Ы'), s(c), 0]
        };
        let symbols: Vec<u32> = [row('q', 'Q', '@'), row('z', 'Z', '€')].concat();
        let german = Layout::new((16 + OFFSET) as u8, 6, &symbols, 0);
        assert_eq!(german.key(0x5A), Some(17));
        // No letter there: by its place.
        assert_eq!(german.key(0x41), Some(30));
        let (keys, missing) = german.text("z@ß\n");
        assert_eq!(missing, 1);
        let at = [(ALT_GR, true), (16, true), (16, false), (ALT_GR, false)];
        assert_eq!(keys[..2], [(17, true), (17, false)]);
        assert_eq!(keys[2..6], at);
        assert_eq!(keys[6..], [(ENTER, true), (ENTER, false)]);
        let second = Layout::new((16 + OFFSET) as u8, 6, &symbols, 1);
        assert_eq!(second.text("Ы").0.len(), 4);
        assert_eq!(Layout::us().text("Hello, \"World\"!").1, 0);
    }
}
