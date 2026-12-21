//! The device side: a SpaceWare connection through `siappdll.dll`.
//!
//! The library loads siappdll at run time, like the stock one
//! (0x180001520), so it needs no import that could fail.

use std::ffi::{CStr, c_void};
use std::sync::OnceLock;

use rustmouse_capi::wide;
use rustmouse_spw_proto::event::kind;
use windows_sys::Win32::Foundation::{HMODULE, HWND};
use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

/// `SiGetEvent` found an event.
const IS_EVENT: i32 = 5;
/// `SI_EVENT` open mode.
const MODE_EVENT: i32 = 1;
/// `SI_ANY_DEVICE`.
const ANY_DEVICE: i32 = -1;

/// `SiOpenData`, with room for whatever siappdll puts there.
type OpenData = [u64; 0x80];
/// `SiGetEventData`: message, wParam, lParam, packed to 4.
type EventData = [u32; 8];
/// `SiSpwEvent`, likewise.
type EventBuffer = [u32; 0x800];

/// What the library uses of siappdll.
#[derive(Clone, Copy)]
#[allow(missing_docs)]
pub struct Api {
    pub initialize: unsafe extern "system" fn() -> i32,
    pub open_win_init: unsafe extern "system" fn(*mut c_void, HWND) -> i32,
    pub add_hint_bool: unsafe extern "system" fn(*mut c_void, u32, i32),
    pub open: unsafe extern "system" fn(
        *const u16,
        i32,
        *const c_void,
        i32,
        *const c_void,
    ) -> *mut c_void,
    pub close: unsafe extern "system" fn(*mut c_void) -> i32,
    pub event_init: unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> i32,
    pub get_event: unsafe extern "system" fn(*mut c_void, i32, *const c_void, *mut c_void) -> i32,
    pub grab: unsafe extern "system" fn(*mut c_void, i32) -> i32,
    pub release: unsafe extern "system" fn(*mut c_void) -> i32,
}

static API: OnceLock<Option<Api>> = OnceLock::new();

fn api() -> Option<&'static Api> {
    API.get_or_init(load).as_ref()
}

fn load() -> Option<Api> {
    fn find<F: Copy>(dll: HMODULE, name: &CStr) -> Option<F> {
        const { assert!(size_of::<F>() == size_of::<usize>()) };
        // SAFETY: a loaded module and a NUL-terminated name; F is the
        // export's own type, which the field it is stored in gives.
        unsafe {
            let f = GetProcAddress(dll, name.as_ptr().cast())?;
            Some(std::mem::transmute_copy(&f))
        }
    }
    // SAFETY: a NUL-terminated name.
    let dll = unsafe { LoadLibraryW(wide("siappdll").as_ptr()) };
    if dll.is_null() {
        return None;
    }
    Some(Api {
        initialize: find(dll, c"SiInitialize")?,
        open_win_init: find(dll, c"SiOpenWinInitEx")?,
        add_hint_bool: find(dll, c"SiOpenWinAddHintBoolEnum")?,
        open: find(dll, c"SiOpenEx")?,
        close: find(dll, c"SiClose")?,
        event_init: find(dll, c"SiGetEventWinInit")?,
        get_event: find(dll, c"SiGetEvent")?,
        grab: find(dll, c"SiGrabDevice")?,
        release: find(dll, c"SiReleaseDevice")?,
    })
}

/// What the device sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// Cap motion: tx ty tz rx ry rz.
    Motion([i32; 6]),
    /// A `V3DCMD` button: function, pressed.
    Command(u32, bool),
    /// A button with an app command: its id, pressed.
    App(String, bool),
    /// The server is new: grabs are lost.
    Reconnected,
}

/// An open connection.
pub struct Connection {
    api: &'static Api,
    handle: *mut c_void,
}

// SAFETY: siappdll locks its state; handles are not bound to a thread.
unsafe impl Send for Connection {}

impl Connection {
    /// Opens a connection whose events come as messages to `window`.
    pub fn open(name: &str, window: HWND) -> Option<Self> {
        let api = api()?;
        let mut data: OpenData = [0; 0x80];
        let data = (&raw mut data).cast();
        // SAFETY: valid arguments throughout; `data` is larger than
        // `SiOpenData`.
        let handle = unsafe {
            if (api.initialize)() != 0 {
                return None;
            }
            (api.open_win_init)(data, window);
            // The hints the stock library sends [kicad.trace]. 3 asks for
            // V3DCMD events; the others' meaning is unknown.
            for id in [3, 9, 0xA] {
                (api.add_hint_bool)(data, id, 1);
            }
            let name = wide(name);
            (api.open)(
                name.as_ptr(),
                ANY_DEVICE,
                std::ptr::null(),
                MODE_EVENT,
                data,
            )
        };
        (!handle.is_null()).then_some(Self { api, handle })
    }

    /// Takes the device for this connection, or gives it back.
    pub fn grab(&self, on: bool) {
        // SAFETY: an open handle.
        unsafe {
            if on {
                (self.api.grab)(self.handle, 1);
            } else {
                (self.api.release)(self.handle);
            }
        }
    }

    /// Translates a message of the connection's window.
    pub fn event(&self, message: u32, wparam: usize, lparam: isize) -> Option<Event> {
        let mut data: EventData = [0; 8];
        let mut event: EventBuffer = [0; 0x800];
        // SAFETY: both buffers are larger than the structs.
        let code = unsafe {
            let data = (&raw mut data).cast();
            (self.api.event_init)(data, message, wparam, lparam);
            (self.api.get_event)(self.handle, 0, data, (&raw mut event).cast())
        };
        (code == IS_EVENT).then(|| decode(&event))?
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        // SAFETY: an open handle, closed once.
        unsafe { (self.api.close)(self.handle) };
    }
}

fn decode(e: &[u32]) -> Option<Event> {
    Some(match e[0] {
        kind::MOTION => Event::Motion(std::array::from_fn(|i| e[5 + i] as i32)),
        kind::ZERO => Event::Motion([0; 6]),
        kind::CMD => Event::Command(e[2], e[1] != 0),
        kind::APP => {
            let id: Vec<u8> = e[2..]
                .iter()
                .flat_map(|w| w.to_ne_bytes())
                .take_while(|&b| b != 0)
                .collect();
            Event::App(String::from_utf8_lossy(&id).into_owned(), e[1] != 0)
        }
        kind::RECONNECT => Event::Reconnected,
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
        assert_eq!(decode(&e), Some(Event::Motion([7, 0, 0, 0, 0, -3])));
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
