//! The device side: a SpaceWare connection through `siappdll.dll`
//! (`tidy3dmouse-siapp`), or elsewhere a [`crate::device::Device`], with what
//! NavLib adds.

use tidy3dmouse_navlib::Settings;
pub use tidy3dmouse_siapp::Event;

#[cfg(windows)]
pub use tidy3dmouse_siapp::Connection;

/// Where events go: the window that gets them as messages.
#[cfg(windows)]
pub type Target = windows_sys::Win32::Foundation::HWND;

#[cfg(not(windows))]
pub type Connection = Box<dyn crate::device::Device>;

/// Where events go: the instance's thread.
#[cfg(not(windows))]
pub type Target = std::sync::mpsc::Sender<Option<Event>>;

/// The open hints the stock library sends [kicad.trace]. 3 asks for
/// V3DCMD events; the others' meaning is unknown.
#[cfg(windows)]
const HINTS: &[u32] = &[3, 9, 0xA];

/// Opens a connection whose events come as messages to `window`.
#[cfg(windows)]
pub fn open(name: &str, window: Target) -> Option<Connection> {
    Connection::open(name, window as usize, HINTS)
}

/// Opens a connection whose events go to `thread`.
#[cfg(not(windows))]
pub fn open(name: &str, thread: Target) -> Option<Connection> {
    let events = move |event| drop(thread.send(Some(event)));
    crate::device::open(name, std::sync::Arc::new(events))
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
