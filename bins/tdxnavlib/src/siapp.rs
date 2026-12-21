//! The device side: a SpaceWare connection through `siappdll.dll`
//! (`rustmouse-siapp`), with what NavLib adds.

use rustmouse_navlib::Settings;
pub use rustmouse_siapp::{Connection, Event};
use windows_sys::Win32::Foundation::HWND;

/// The open hints the stock library sends [kicad.trace]. 3 asks for
/// V3DCMD events; the others' meaning is unknown.
const HINTS: &[u32] = &[3, 9, 0xA];

/// Opens a connection whose events come as messages to `window`.
pub fn open(name: &str, window: HWND) -> Option<Connection> {
    Connection::open(name, window as usize, HINTS)
}

/// Publishes all settings.
pub fn publish(c: &Connection, settings: Settings) {
    for name in Settings::NAMES {
        c.set_value(name, &settings.get(name));
    }
}

/// The settings as they are now; `settings` where there are none.
pub fn settings(c: &Connection, mut settings: Settings) -> Settings {
    for name in Settings::NAMES {
        if let Some(value) = c.value(name) {
            settings.set(name, &value);
        }
    }
    settings
}
