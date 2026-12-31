//! The hidden window through which events and frames reach an instance.
//!
//! It belongs to the thread that called `NlCreate`, whose message loop then
//! runs the callbacks. For apps that allow callbacks from other threads
//! (`bMultiThreaded`) it belongs to a thread of the library's own.
//! Both as in the stock library (seen with navprobe, `NAVPROBE_WHERE=1`).

use std::cell::Cell;
use std::ptr::{null, null_mut};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use tidy3dmouse_capi::wide;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Media::{timeBeginPeriod, timeEndPeriod};
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetMessageW,
    GetWindowLongPtrW, MSG, PostMessageW, PostQuitMessage, RegisterClassW, SendNotifyMessageW,
    SetWindowLongPtrW, TranslateMessage, WM_APP, WM_CLOSE, WM_DESTROY, WNDCLASSW,
};

use crate::instance::{self, Instance};

/// A frame is due.
const TICK: u32 = WM_APP + 1;
/// Time between the frames the library times itself. The stock library's
/// are 5 to 6 ms apart (navprobe, `frame.timingSource 0`).
const FRAME: Duration = Duration::from_millis(5);

const CLASS: &str = "Tidy3DMouse NavLib";

thread_local! {
    /// Whether this is a thread the library made for a window.
    static OWN: Cell<bool> = const { Cell::new(false) };
}

/// An instance's window and timer.
pub struct Window {
    /// The `HWND`, as a number so that every thread can use it.
    hwnd: isize,
    /// Wakes the timer thread. The thread ends when this is gone.
    ticker: Option<Sender<()>>,
}

impl Window {
    /// Creates the window, in a thread of its own if asked to.
    pub fn new(instance: &Arc<Instance>, own_thread: bool) -> Option<Self> {
        let id = instance.id;
        let hwnd = if own_thread {
            let (tx, rx) = channel();
            std::thread::Builder::new()
                .name("NavLib".into())
                .spawn(move || {
                    OWN.set(true);
                    let hwnd = create(id);
                    // Whoever created the thread waits for this.
                    let _ = tx.send(hwnd);
                    if hwnd.is_some() {
                        run();
                    }
                })
                .ok()?;
            rx.recv().ok()??
        } else {
            create(id)?
        };
        Some(Self {
            hwnd,
            ticker: ticker(instance, hwnd),
        })
    }

    /// For siappdll to post to.
    pub fn target(&self) -> HWND {
        self.hwnd as HWND
    }

    /// Starts the timer thread's work.
    pub fn wake(&self) {
        if let Some(t) = &self.ticker {
            let _ = t.send(());
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: our window. DestroyWindow works only in its own thread;
        // elsewhere the window destroys itself on WM_CLOSE.
        unsafe {
            if DestroyWindow(self.target()) == 0 {
                PostMessageW(self.target(), WM_CLOSE, 0, 0);
            }
        }
    }
}

/// Posts a [`TICK`] per frame while the instance has something to animate.
/// The next one is sent only after the app handled the last, and some time
/// later, so that a slow app still gets to its input and painting.
fn ticker(instance: &Arc<Instance>, hwnd: isize) -> Option<Sender<()>> {
    let (tx, rx) = channel::<()>();
    let instance = Arc::downgrade(instance);
    let work = move || {
        let mut fine = false;
        while let Some(i) = instance.upgrade() {
            let running = i.ticking.load(Ordering::Acquire);
            if running && !i.tick_pending.swap(true, Ordering::AcqRel) {
                // SAFETY: plain messages; the window may be gone.
                let sent = unsafe {
                    if i.nonqueued {
                        SendNotifyMessageW(hwnd as HWND, TICK, 0, 0)
                    } else {
                        PostMessageW(hwnd as HWND, TICK, 0, 0)
                    }
                };
                if sent == 0 {
                    i.tick_pending.store(false, Ordering::Release);
                }
            }
            drop(i);
            if running != fine {
                fine = running;
                fine_timer(fine);
            }
            let woken = if running {
                rx.recv_timeout(FRAME)
            } else {
                rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            if woken == Err(RecvTimeoutError::Disconnected) {
                break;
            }
        }
        if fine {
            fine_timer(false);
        }
    };
    std::thread::Builder::new()
        .name("NavLib timer".into())
        .spawn(work)
        .ok()?;
    Some(tx)
}

/// Millisecond timer resolution, only while something moves.
fn fine_timer(on: bool) {
    // SAFETY: the ticker pairs the calls.
    unsafe {
        if on {
            timeBeginPeriod(1);
        } else {
            timeEndPeriod(1);
        }
    }
}

/// Registers the class once and keeps the DLL loaded from then on: its
/// threads and windows may still be finishing after the last `NlClose`.
fn class() -> &'static [u16] {
    static NAME: OnceLock<Vec<u16>> = OnceLock::new();
    NAME.get_or_init(|| {
        let name = wide(CLASS);
        let mut module = null_mut();
        // SAFETY: an address in this module, and a complete class. If the
        // class exists already, creating windows works anyway.
        unsafe {
            GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
                procedure as *const () as *const u16,
                &mut module,
            );
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: module,
                lpszClassName: name.as_ptr(),
                ..WNDCLASSW::default()
            });
        }
        name
    })
}

/// Never shown, but top-level, so that the server's broadcast reaches it.
fn create(id: u32) -> Option<isize> {
    // SAFETY: a registered class; everything else may be null. The window
    // data is a number.
    unsafe {
        let hwnd = CreateWindowExW(
            0,
            class().as_ptr(),
            null(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        );
        if hwnd.is_null() {
            return None;
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, id as _);
        Some(hwnd as isize)
    }
}

fn run() {
    let mut msg = MSG::default();
    // SAFETY: `msg` is valid.
    unsafe {
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // No panic may leave a window procedure; there is nobody to tell.
    let _ = std::panic::catch_unwind(|| {
        // SAFETY: our window.
        let id = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as u32;
        if let Some(i) = instance::get(id.into()) {
            if message == TICK {
                i.tick();
            } else {
                i.message(message, wparam, lparam);
            }
        }
    });
    if message == WM_DESTROY && OWN.get() {
        // SAFETY: ends `run` in this thread.
        unsafe { PostQuitMessage(0) };
    }
    // SAFETY: the arguments of this call.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}
