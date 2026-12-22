//! The Windows side: `siappdll.dll` loaded at run time.

use std::ffi::{CStr, CString, OsString, c_char, c_void};
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::sync::OnceLock;

use rustmouse_capi::wide;
use windows_sys::Win32::Foundation::{HMODULE, HWND};
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    GetModuleFileNameW, GetModuleHandleExW, GetProcAddress, LoadLibraryW,
};

use crate::publish::{Images, Tree};
use crate::{Action, DeviceInfo, Event, Image, decode};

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

/// What the clients use of siappdll.
#[derive(Clone, Copy)]
#[allow(missing_docs)]
struct Api {
    initialize: unsafe extern "system" fn() -> i32,
    open_win_init: unsafe extern "system" fn(*mut c_void, HWND) -> i32,
    add_hint_bool: unsafe extern "system" fn(*mut c_void, u32, i32),
    open: unsafe extern "system" fn(
        *const u16,
        i32,
        *const c_void,
        i32,
        *const c_void,
    ) -> *mut c_void,
    close: unsafe extern "system" fn(*mut c_void) -> i32,
    event_init: unsafe extern "system" fn(*mut c_void, u32, usize, isize) -> i32,
    get_event: unsafe extern "system" fn(*mut c_void, i32, *const c_void, *mut c_void) -> i32,
    grab: unsafe extern "system" fn(*mut c_void, i32) -> i32,
    release: unsafe extern "system" fn(*mut c_void) -> i32,
    device_info: unsafe extern "system" fn(*mut c_void, *mut u8) -> i32,
    button_name: unsafe extern "system" fn(*mut c_void, u32, *mut u8) -> i32,
    // Older versions of siappdll do not have the rest.
    write_actions: Option<unsafe extern "system" fn(*mut c_void, *const c_void) -> i32>,
    activate_set: Option<unsafe extern "system" fn(*mut c_void, *const c_char) -> i32>,
    write_images: Option<unsafe extern "system" fn(*mut c_void, *const c_void, u32) -> i32>,
    get_value:
        Option<unsafe extern "system" fn(*mut c_void, *const c_char, *mut u8, *mut u32) -> i32>,
    set_value: Option<unsafe extern "system" fn(*mut c_void, *const c_char, *const c_char) -> i32>,
}

static API: OnceLock<Option<Api>> = OnceLock::new();

fn api() -> Option<&'static Api> {
    API.get_or_init(load).as_ref()
}

/// `siappdll.dll` next to the program or DLL this is in. Only without one, the
/// one Windows finds by its name: on a computer with 3DxWare that is
/// 3Dconnexion's, which starts their server.
fn open_dll() -> Option<HMODULE> {
    let beside = own_file().map(|f| f.with_file_name("siappdll.dll"));
    let name = match beside.filter(|f| f.is_file()) {
        Some(file) => wide(file.to_str()?),
        None => wide("siappdll"),
    };
    // SAFETY: a NUL-terminated name.
    let dll = unsafe { LoadLibraryW(name.as_ptr()) };
    (!dll.is_null()).then_some(dll)
}

/// The program or DLL that this code is in.
fn own_file() -> Option<PathBuf> {
    let mut module = std::ptr::null_mut();
    let mut path = vec![0u16; 0x8000];
    // SAFETY: an address in this module, and a buffer with its length.
    let n = unsafe {
        GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            own_file as *const () as *const u16,
            &mut module,
        );
        GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) as usize
    };
    let path = path.get(..n).filter(|p| !p.is_empty())?;
    Some(OsString::from_wide(path).into())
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
    let dll = open_dll()?;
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
        device_info: find(dll, c"SiGetDeviceInfo")?,
        button_name: find(dll, c"SiGetButtonName")?,
        write_actions: find(dll, c"SiAppCmdWriteActions"),
        activate_set: find(dll, c"SiAppCmdActivateActionSet"),
        write_images: find(dll, c"SiAppCmdWriteActionImages"),
        get_value: find(dll, c"SiAppCfgGetValue"),
        set_value: find(dll, c"SiAppCfgSetValue"),
    })
}

/// An open connection.
pub struct Connection {
    api: &'static Api,
    handle: *mut c_void,
}

// SAFETY: siappdll locks its state; handles are not bound to a thread.
unsafe impl Send for Connection {}

impl Connection {
    /// Opens a connection named `name` whose events come as messages to
    /// `window` (a window handle's value: siappdll only stores it), with
    /// these boolean open hints set.
    pub fn open(name: &str, window: usize, hints: &[u32]) -> Option<Self> {
        let api = api()?;
        let mut data: OpenData = [0; 0x80];
        let data = (&raw mut data).cast();
        // SAFETY: valid arguments throughout; `data` is larger than
        // `SiOpenData`.
        let handle = unsafe {
            if (api.initialize)() != 0 {
                return None;
            }
            (api.open_win_init)(data, window as HWND);
            for &id in hints {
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

    /// The siappdll handle, as clients see it.
    pub fn handle(&self) -> usize {
        self.handle as usize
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

    /// `SiGetDeviceInfo`.
    pub fn device_info(&self) -> Option<DeviceInfo> {
        // SiDevInfo: char firmware[128], int type, int numButtons, ...
        let mut info = [0u8; 0x100];
        // SAFETY: an open handle and a buffer larger than SiDevInfo.
        let r = unsafe { (self.api.device_info)(self.handle, info.as_mut_ptr()) };
        let at = |i: usize| i32::from_ne_bytes(info[i..i + 4].try_into().expect("4 bytes"));
        (r == 0).then(|| DeviceInfo {
            kind: at(0x80),
            buttons: at(0x84),
        })
    }

    /// `SiGetButtonName` of button `n`.
    pub fn button_name(&self, n: u32) -> Option<String> {
        let mut name = [0u8; 0x100];
        // SAFETY: an open handle and a buffer larger than SiButtonName.
        let r = unsafe { (self.api.button_name)(self.handle, n, name.as_mut_ptr()) };
        let s = CStr::from_bytes_until_nul(&name).ok()?;
        (r == 0).then(|| s.to_string_lossy().into_owned())
    }

    /// Publishes the app's commands.
    ///
    /// # Safety
    /// `tree` must be an `SiActionNodeEx` tree.
    pub unsafe fn write_actions(&self, tree: *const c_void) -> bool {
        let Some(f) = self.api.write_actions else {
            return false;
        };
        // SAFETY: an open handle; the tree is the caller's promise.
        unsafe { f(self.handle, tree) == 0 }
    }

    /// Publishes the icons of the app's commands.
    ///
    /// # Safety
    /// `images` must point to `count` `SiImage` structs.
    pub unsafe fn write_images(&self, images: *const c_void, count: u32) -> bool {
        let Some(f) = self.api.write_images else {
            return false;
        };
        // SAFETY: an open handle; the images are the caller's promise.
        unsafe { f(self.handle, images, count) == 0 }
    }

    /// Publishes the app's commands: a list of sets.
    pub fn publish_actions(&self, sets: &[Action]) -> bool {
        let tree = Tree::new(sets);
        // SAFETY: a well-formed tree that lives until the call returns.
        unsafe { self.write_actions(tree.root().cast()) }
    }

    /// Publishes the icons of the app's commands.
    pub fn publish_images(&self, images: &[Image]) -> bool {
        let images = Images::new(images);
        let entries = images.entries();
        // SAFETY: the entries and what they point to live until the call
        // returns.
        unsafe { self.write_images(entries.as_ptr().cast(), entries.len() as u32) }
    }

    /// Makes a set of the app's commands the current one.
    pub fn activate_set(&self, set: &str) -> bool {
        let (Some(f), Ok(set)) = (self.api.activate_set, CString::new(set)) else {
            return false;
        };
        // SAFETY: an open handle and a NUL-terminated string.
        unsafe { f(self.handle, set.as_ptr()) == 0 }
    }

    /// `SiAppCfgSetValue`.
    pub fn set_value(&self, name: &str, value: &str) {
        let Some(f) = self.api.set_value else { return };
        if let (Ok(name), Ok(value)) = (CString::new(name), CString::new(value)) {
            // SAFETY: an open handle and NUL-terminated strings.
            unsafe { f(self.handle, name.as_ptr(), value.as_ptr()) };
        }
    }

    /// `SiAppCfgGetValue`, up to 255 bytes.
    pub fn value(&self, name: &str) -> Option<String> {
        let f = self.api.get_value?;
        let mut buffer = [0u8; 256];
        let mut size = buffer.len() as u32;
        let key = CString::new(name).ok()?;
        // SAFETY: an open handle, a NUL-terminated string and a buffer
        // with its size.
        let r = unsafe { f(self.handle, key.as_ptr(), buffer.as_mut_ptr(), &mut size) };
        let value = CStr::from_bytes_until_nul(&buffer).ok()?.to_str().ok()?;
        (r == 0).then(|| value.to_owned())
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
