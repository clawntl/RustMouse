//! The icon next to the clock: says which device is connected, opens the
//! settings and ends the server. It has a thread of its own, because the server
//! must not wait while its menu is open.
//!
//! This is a Windows-API boundary module, so `unsafe` is allowed here; every
//! block states its invariant.

use std::cell::RefCell;
use std::io;
use std::ptr::{null, null_mut};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
};
use windows_sys::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NIM_SETVERSION,
    NIN_SELECT, NOTIFYICON_VERSION_4, NOTIFYICONDATAW, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow,
    DispatchMessageW, GetCursorPos, GetMessageW, GetSystemMetrics, HICON, IDI_APPLICATION,
    IMAGE_ICON, KillTimer, LR_SHARED, LoadIconW, LoadImageW, MF_GRAYED, MF_SEPARATOR, MF_STRING,
    MSG, PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SM_CXSMICON,
    SM_CYSMICON, SetForegroundWindow, SetMenuDefaultItem, SetTimer, TPM_NONOTIFY, TPM_RETURNCMD,
    TPM_RIGHTBUTTON, TrackPopupMenu, WM_APP, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY, WM_NULL,
    WM_TIMER, WNDCLASSW, WS_POPUP,
};

use crate::device::Input;
use crate::win::{InputSender, open_settings_window};

/// From Windows, about the icon.
const ICON: u32 = WM_APP + 1;
/// From [`Tray::show_device`].
const DEVICE: u32 = WM_APP + 2;

const SETTINGS: usize = 1;
const QUIT: usize = 2;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The name of the connected device.
type Device = Arc<Mutex<Option<String>>>;

/// The icon. It goes when this is dropped.
pub struct Tray {
    /// The window's handle, as a number: this thread only posts to it.
    window: usize,
    device: Device,
    shown: Option<String>,
    thread: Option<JoinHandle<()>>,
}

impl Tray {
    pub fn start(sender: InputSender) -> io::Result<Self> {
        let device = Device::default();
        let (tell, hear) = channel();
        let state = State {
            sender,
            device: device.clone(),
            created: 0,
        };
        let thread = std::thread::Builder::new()
            .name("tray".into())
            .spawn(move || run(state, |window| drop(tell.send(window))))?;
        let window = hear
            .recv()
            .unwrap_or_else(|_| Err(io::Error::other("its thread ended")))?;
        Ok(Self {
            window,
            device,
            shown: None,
            thread: Some(thread),
        })
    }

    /// Says which device is connected. Cheap if that is still the same.
    pub fn show_device(&mut self, name: Option<&str>) {
        if self.shown.as_deref() == name {
            return;
        }
        self.shown = name.map(Into::into);
        *self.device.lock().unwrap_or_else(PoisonError::into_inner) = self.shown.clone();
        self.post(DEVICE);
    }

    fn post(&self, message: u32) {
        // SAFETY: posting to any window handle is allowed; it fails if the
        // window is gone.
        unsafe { PostMessageW(self.window as HWND, message, 0, 0) };
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        self.post(WM_CLOSE);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

struct State {
    sender: InputSender,
    device: Device,
    /// The message with which the taskbar says that it is new.
    created: u32,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn run(mut state: State, tell: impl FnOnce(io::Result<usize>)) {
    let class = wide("RustMouseTray");
    // SAFETY: the texts end with a zero and outlive the calls; `wndproc` is a
    // static function; the window belongs to this thread.
    let window = unsafe {
        // A sharp icon and menu on every screen.
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        state.created = RegisterWindowMessageW(wide("TaskbarCreated").as_ptr());
        let instance = GetModuleHandleW(null());
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        // Fails if there was one before, which is as good.
        RegisterClassW(&wc);
        STATE.with_borrow_mut(|s| *s = Some(state));
        // Not message-only: those do not hear about a new taskbar.
        CreateWindowExW(
            0,
            class.as_ptr(),
            wide("RustMouse").as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            instance,
            null(),
        )
    };
    if window.is_null() {
        return tell(Err(io::Error::last_os_error()));
    }
    add(window);
    tell(Ok(window as usize));
    let mut message = MSG::default();
    // SAFETY: `message` is a valid out pointer; the messages are this thread's.
    unsafe {
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&message);
        }
    }
}

fn load_icon() -> HICON {
    // SAFETY: the program's first icon by its number, at the size of the tray;
    // shared, so nobody has to free it.
    unsafe {
        let (w, h) = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
        let icon = LoadImageW(
            GetModuleHandleW(null()),
            std::ptr::without_provenance(1),
            IMAGE_ICON,
            w,
            h,
            LR_SHARED,
        );
        match icon.is_null() {
            // A program without resources, such as a test.
            true => LoadIconW(null_mut(), IDI_APPLICATION),
            false => icon,
        }
    }
}

fn data(window: HWND) -> NOTIFYICONDATAW {
    let mut data = NOTIFYICONDATAW {
        cbSize: size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: window,
        uID: 1,
        uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP | NIF_SHOWTIP,
        uCallbackMessage: ICON,
        hIcon: load_icon(),
        ..Default::default()
    };
    let tip = format!("RustMouse\n{}", status());
    // A copy, as the structure is packed for 32 bits. One less than there is
    // room for: it has to end with a zero.
    let mut text = data.szTip;
    let room = text.len() - 1;
    for (to, from) in text[..room].iter_mut().zip(tip.encode_utf16()) {
        *to = from;
    }
    data.szTip = text;
    data
}

fn status() -> String {
    let device = STATE.with_borrow(|s| {
        let device = &s.as_ref()?.device;
        device
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    });
    match device {
        Some(name) => format!("{name} is connected"),
        None => "No device is connected".into(),
    }
}

fn add(window: HWND) {
    let mut data = data(window);
    data.Anonymous.uVersion = NOTIFYICON_VERSION_4;
    // SAFETY: `data` says how large it is, and its window is this thread's.
    // The timer belongs to the same window.
    unsafe {
        if Shell_NotifyIconW(NIM_ADD, &data) == 0 {
            // Right after signing in the taskbar may not be there yet.
            SetTimer(window, 1, 2000, None);
            return;
        }
        KillTimer(window, 1);
        Shell_NotifyIconW(NIM_SETVERSION, &data);
    }
}

fn show_menu(window: HWND) {
    let mut at = POINT::default();
    // SAFETY: the menu is made, shown and destroyed here; the texts outlive the
    // calls that copy them; `at` is a valid out pointer.
    let chosen = unsafe {
        let menu = CreatePopupMenu();
        let item = |flags, id, text: &str| AppendMenuW(menu, flags, id, wide(text).as_ptr());
        item(MF_STRING | MF_GRAYED, 0, &status());
        item(MF_SEPARATOR, 0, "");
        item(MF_STRING, SETTINGS, "Settings");
        SetMenuDefaultItem(menu, SETTINGS as u32, 0);
        item(MF_SEPARATOR, 0, "");
        item(MF_STRING, QUIT, "Quit");
        GetCursorPos(&mut at);
        // Without this the menu stays open when the user clicks elsewhere.
        SetForegroundWindow(window);
        let flags = TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON;
        let chosen = TrackPopupMenu(menu, flags, at.x, at.y, 0, window, null());
        PostMessageW(window, WM_NULL, 0, 0);
        DestroyMenu(menu);
        chosen as usize
    };
    match chosen {
        SETTINGS => open_settings_window(),
        QUIT => STATE.with_borrow(|s| {
            if let Some(s) = s {
                s.sender.send(Input::Quit);
            }
        }),
        _ => {}
    }
}

unsafe extern "system" fn wndproc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let created = STATE.with_borrow(|s| s.as_ref().map_or(0, |s| s.created));
    match message {
        ICON => match lparam as u32 & 0xFFFF {
            WM_CONTEXTMENU => show_menu(window),
            NIN_SELECT => open_settings_window(),
            _ => {}
        },
        // SAFETY: `data` says how large it is, and its window is this one.
        DEVICE => unsafe {
            Shell_NotifyIconW(NIM_MODIFY, &data(window));
        },
        WM_TIMER => add(window),
        // SAFETY: this thread's own window.
        WM_CLOSE => unsafe {
            DestroyWindow(window);
        },
        // SAFETY: as for `DEVICE`; the rest takes no pointers.
        WM_DESTROY => unsafe {
            Shell_NotifyIconW(NIM_DELETE, &data(window));
            PostQuitMessage(0);
        },
        // Explorer has started again.
        m if m == created && created != 0 => add(window),
        // SAFETY: forwards the arguments Windows passed in.
        _ => return unsafe { DefWindowProcW(window, message, wparam, lparam) },
    }
    0
}
