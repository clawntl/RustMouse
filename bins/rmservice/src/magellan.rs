//! The hidden window Magellan apps talk to (`docs/spec/magellan.md`).
//!
//! This is a Windows-API boundary module, so `unsafe` is allowed here; every
//! block states its invariant.
//!
//! Follows `UdTrans\mwmtrans.dll` 2.8.26171.3006 (SHA-256 `c3e6c7e3…4018`):
//! `UdTransInit` `0x180003a10`, window procedure `0x1800082f0`.

use std::cell::RefCell;
use std::io;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};

use tidy3dmouse_spw_proto::magellan::{
    COPYDATA_TAG, Motion, WINDOW_CLASS, WINDOW_TITLE, WM_COPYDATA, command, message,
};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::COLOR_WINDOW;
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CS_HREDRAW, CS_VREDRAW, ChangeWindowMessageFilterEx, CreateWindowExW, DefWindowProcW,
    DestroyWindow, GWLP_USERDATA, HWND_BROADCAST, MSGFLT_ALLOW, PostMessageW, RegisterClassW,
    RegisterWindowMessageW, SMTO_ABORTIFHUNG, SendMessageTimeoutW, SetWindowLongPtrW,
    UnregisterClassW, WNDCLASSW, WS_CLIPCHILDREN, WS_CLIPSIBLINGS, WS_OVERLAPPEDWINDOW,
};

use crate::rpc::Driver;
use crate::server::{FromApp, ToApp};
use crate::win::{Error, wide};

/// Value the stock server puts in the window's user data.
const USER_DATA: isize = 0x29BA2;
/// Largest `WM_COPYDATA` accepted. SiSync packets are far smaller.
const MAX_PACKET: u32 = 0x1_0000;
/// How long an app may take to handle a `WM_COPYDATA`.
const SEND_TIMEOUT: u32 = 2000;

thread_local! {
    /// Message ids of this thread's window, in `message::ALL` order.
    static IDS: RefCell<Vec<u32>> = const { RefCell::new(Vec::new()) };
    /// What apps sent to this thread's window since [`Window::received`].
    static RECEIVED: RefCell<Vec<FromApp>> = const { RefCell::new(Vec::new()) };
}

fn receive(m: FromApp) {
    RECEIVED.with_borrow_mut(|v| v.push(m));
}

/// # Safety
/// Called by Windows with a valid window and message.
unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if msg == WM_COPYDATA && lparam != 0 {
        // SAFETY: for WM_COPYDATA Windows passes a COPYDATASTRUCT whose
        // lpData holds cbData bytes, valid until this procedure returns.
        let packet = unsafe {
            let c = &*(lparam as *const COPYDATASTRUCT);
            let ok = c.dwData as u64 == COPYDATA_TAG
                && !c.lpData.is_null()
                && (1..=MAX_PACKET).contains(&c.cbData);
            ok.then(|| {
                std::slice::from_raw_parts(c.lpData.cast::<u8>(), c.cbData as usize).to_vec()
            })
        };
        if let Some(p) = packet {
            receive(FromApp::Packet(p));
            return 1;
        }
    }
    let name = IDS
        .with_borrow(|ids| ids.iter().position(|&id| id == msg))
        .map(|i| message::ALL[i]);
    match name {
        Some(message::COMMAND) => receive(FromApp::Command(wparam as u32, lparam as u64)),
        Some(n @ (message::SYNC_COMMAND | message::SYNC_GET | message::SYNC_SET)) => {
            receive(FromApp::Sync(n, wparam as u32, lparam as u32));
            return 0;
        }
        _ => {}
    }
    // SAFETY: forwards the arguments Windows passed in.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// A `WM_COPYDATA` to send: target, dwData, data.
type Copy = (usize, u64, Vec<u8>);

/// The window; created, used and dropped on one thread.
pub struct Window {
    class: Vec<u16>,
    hwnd: HWND,
    /// Registered message ids, in `message::ALL` order.
    ids: [u32; 8],
    /// What RPC callers are told.
    driver: Arc<Driver>,
    /// Sends `WM_COPYDATA`, which waits for the app, on its own thread.
    copies: Option<Sender<Copy>>,
}

impl Window {
    /// Creates the window. `prefix` goes before the class and message names.
    pub fn create(prefix: &str) -> Result<Self, Error> {
        let mut ids = [0; 8];
        for (id, name) in ids.iter_mut().zip(message::ALL) {
            // SAFETY: NUL-terminated name.
            *id = unsafe { RegisterWindowMessageW(wide(&format!("{prefix}{name}")).as_ptr()) };
            if *id == 0 {
                return Err(Error::Os("register message", io::Error::last_os_error()));
            }
        }
        IDS.set(ids.to_vec());
        RECEIVED.take();
        let class = wide(&format!("{prefix}{WINDOW_CLASS}"));
        // SAFETY: null asks for this process's module.
        let instance = unsafe { GetModuleHandleW(null()) };
        let wc = WNDCLASSW {
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            hbrBackground: (COLOR_WINDOW + 1) as usize as _,
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        // SAFETY: `wc` and the class name it points to are valid.
        if unsafe { RegisterClassW(&wc) } == 0 {
            return Err(Error::Os("register class", io::Error::last_os_error()));
        }
        // SAFETY: class and title are NUL-terminated; the rest may be null.
        // Never shown.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                wide(WINDOW_TITLE).as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                1,
                1,
                10,
                10,
                null_mut(),
                null_mut(),
                instance,
                null(),
            )
        };
        if hwnd.is_null() {
            let e = io::Error::last_os_error();
            // SAFETY: registered above, and no window uses it.
            unsafe { UnregisterClassW(class.as_ptr(), instance) };
            return Err(Error::Os("create window", e));
        }
        let id = |name| ids[message::ALL.iter().position(|&n| n == name).unwrap_or(0)];
        // SAFETY: `hwnd` is this thread's window. Without the filter, apps
        // at a lower integrity level could not reach an elevated server.
        unsafe {
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, USER_DATA as _);
            for m in [
                id(message::COMMAND),
                id(message::SYNC_COMMAND),
                id(message::SYNC_GET),
                id(message::SYNC_SET),
                WM_COPYDATA,
            ] {
                ChangeWindowMessageFilterEx(hwnd, m, MSGFLT_ALLOW, null_mut());
            }
        }
        let events = [
            id(message::MOTION),
            id(message::BUTTON_PRESS),
            id(message::BUTTON_RELEASE),
            id(message::COMMAND),
        ];
        Ok(Self {
            class,
            hwnd,
            ids,
            driver: Arc::new(Driver::new(hwnd as usize as u32, events)),
            copies: None,
        })
    }

    /// The window handle.
    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    /// The state RPC callers read.
    pub fn driver(&self) -> &Arc<Driver> {
        &self.driver
    }

    /// Tells running apps to register (mwmtrans `0x180008d30`).
    pub fn announce(&self) {
        let w = command::SERVER_STARTED as usize;
        // SAFETY: a registered message without pointers.
        unsafe { PostMessageW(HWND_BROADCAST, self.id(message::COMMAND), w, 0) };
    }

    /// Takes what apps sent since the last call.
    pub fn received(&self) -> Vec<FromApp> {
        RECEIVED.take()
    }

    fn id(&self, name: &str) -> u32 {
        let i = message::ALL.iter().position(|&n| n == name);
        i.map_or(0, |i| self.ids[i])
    }

    /// Sends a message to an app's window.
    pub fn send(&mut self, to: u64, m: ToApp) {
        match m {
            ToApp::Post(name, w, l) => self.post(to, name, w, l),
            ToApp::Motion(sample) => {
                self.driver.set_motion(sample);
                let (w, l) = Motion::from_device(sample).encode();
                self.post(to, message::MOTION, w, l.into());
            }
            ToApp::CopyData(tag, data) => {
                let from = self.hwnd as usize;
                let copies = self.copies.get_or_insert_with(|| {
                    let (tx, rx) = channel::<Copy>();
                    std::thread::spawn(move || {
                        for (to, tag, data) in rx {
                            send_copy(from, to, tag, &data);
                        }
                    });
                    tx
                });
                let _ = copies.send((to as usize, tag, data));
            }
        }
    }

    fn post(&self, to: u64, name: &str, w: u32, l: u64) {
        // SAFETY: a registered message without pointers. Any HWND value is
        // allowed; the call fails if the window is gone.
        let ok = unsafe {
            PostMessageW(
                to as usize as HWND,
                self.id(name),
                w as usize,
                l as usize as LPARAM,
            )
        };
        if ok == 0 {
            tracing::debug!(to, name, e = %io::Error::last_os_error(), "post failed");
        }
    }
}

fn send_copy(from: usize, to: usize, tag: u64, data: &[u8]) {
    let c = COPYDATASTRUCT {
        dwData: tag as usize,
        cbData: data.len() as u32,
        lpData: data.as_ptr().cast_mut().cast(),
    };
    let mut result = 0;
    // SAFETY: `c` and the data it points to outlive the call; Windows copies
    // them for the receiver, which cannot write back.
    let ok = unsafe {
        SendMessageTimeoutW(
            to as HWND,
            WM_COPYDATA,
            from,
            &raw const c as LPARAM,
            SMTO_ABORTIFHUNG,
            SEND_TIMEOUT,
            &mut result,
        )
    };
    if ok == 0 {
        tracing::debug!(to, tag, e = %io::Error::last_os_error(), "WM_COPYDATA failed");
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: created by this thread.
        unsafe {
            DestroyWindow(self.hwnd);
            UnregisterClassW(self.class.as_ptr(), GetModuleHandleW(null()));
        }
    }
}
