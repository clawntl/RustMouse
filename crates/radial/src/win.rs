//! The menu's window and input.
//!
//! This is a Windows-API boundary module, so `unsafe` is allowed here; every
//! block states its invariant.
//!
//! The window never becomes active, so the application keeps the keyboard.
//! While it is open, low-level hooks on this thread see clicks and Esc
//! before the application does.

use std::cell::Cell;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Once;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, SIZE, WPARAM};
use windows::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BLENDFUNCTION, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST,
    MONITORINFO, MonitorFromPoint,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Result, w};

use crate::draw::{Canvas, Theme};
use crate::{CLOSE, Control, MARGIN, Menu, OUTER, PRESSED, RELEASED, item_at};

/// Holding the device key at least this long means "choose on release".
const HOLD: Duration = Duration::from_millis(250);
/// Fading in.
const FADE: Duration = Duration::from_millis(90);
/// How often the pointer is looked at.
const FRAME: u32 = 10;

/// Shows the menu that `menu` makes at the mouse pointer. `done` gets the chosen item, or `None`,
/// on the menu's thread once the menu is gone. `menu` runs on that thread
/// too, so it may read files.
pub fn open(
    menu: impl FnOnce() -> Menu + Send + 'static,
    done: impl FnOnce(Option<usize>) + Send + 'static,
) -> Control {
    let control = Control::default();
    let theirs = control.clone();
    std::thread::spawn(move || {
        // `done` has to run whatever happens, or the key stays with a menu
        // that is gone.
        let choice = match catch_unwind(AssertUnwindSafe(|| run(menu(), &theirs))) {
            Ok(Ok(choice)) => choice,
            Ok(Err(e)) => {
                tracing::error!(%e, "radial menu failed");
                None
            }
            Err(_) => {
                tracing::error!("radial menu panicked");
                None
            }
        };
        done(choice);
    });
    control
}

/// What the hooks saw.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Seen {
    Nothing,
    /// The left button went up after going down on the menu.
    Clicked,
    /// Esc, or a click elsewhere.
    Dismissed,
}

thread_local! {
    static SEEN: Cell<Seen> = const { Cell::new(Seen::Nothing) };
    /// The pointer is somewhere on the menu, or pointing at an item.
    static OVER: Cell<bool> = const { Cell::new(false) };
    /// The left button went down on the menu and is still down.
    static DOWN: Cell<bool> = const { Cell::new(false) };
}

/// # Safety
/// Called by Windows as a `WH_MOUSE_LL` hook.
unsafe extern "system" fn on_mouse(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code >= 0 {
        match message.0 as u32 {
            // The application must not see a click on the menu.
            WM_LBUTTONDOWN if OVER.get() => {
                DOWN.set(true);
                return LRESULT(1);
            }
            WM_LBUTTONUP if DOWN.replace(false) => {
                SEEN.set(Seen::Clicked);
                return LRESULT(1);
            }
            WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => SEEN.set(Seen::Dismissed),
            _ => {}
        }
    }
    // SAFETY: passes on what Windows passed in.
    unsafe { CallNextHookEx(None, code, message, data) }
}

/// # Safety
/// Called by Windows as a `WH_KEYBOARD_LL` hook, with a `KBDLLHOOKSTRUCT`.
unsafe extern "system" fn on_key(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    if code >= 0 && message.0 as u32 == WM_KEYDOWN {
        // SAFETY: for non-negative codes `data` points to this structure.
        let key = unsafe { (*(data.0 as *const KBDLLHOOKSTRUCT)).vkCode };
        if key == u32::from(VK_ESCAPE.0) {
            SEEN.set(Seen::Dismissed);
            return LRESULT(1);
        }
    }
    // SAFETY: passes on what Windows passed in.
    unsafe { CallNextHookEx(None, code, message, data) }
}

/// Removes a hook when dropped.
struct Hook(HHOOK);

impl Drop for Hook {
    fn drop(&mut self) {
        // SAFETY: a hook this thread installed.
        let _ = unsafe { UnhookWindowsHookEx(self.0) };
    }
}

/// Destroys the window when dropped.
struct Window(HWND);

impl Drop for Window {
    fn drop(&mut self) {
        // SAFETY: a window this thread created.
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

/// # Safety
/// Called by Windows with a valid window and message.
unsafe extern "system" fn wndproc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == WM_MOUSEACTIVATE {
        return LRESULT(MA_NOACTIVATE as isize);
    }
    // SAFETY: forwards the arguments Windows passed in.
    unsafe { DefWindowProcW(h, m, w, l) }
}

fn run(menu: Menu, control: &Control) -> Result<Option<usize>> {
    static CLASS: Once = Once::new();
    let class = w!("RustMouse Radial Menu");
    let count = menu.items.len();
    // SAFETY: plain calls with valid pointers to local structures; the
    // window and hooks belong to this thread, which pumps their messages.
    unsafe {
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let instance = GetModuleHandleW(None)?.into();
        CLASS.call_once(|| {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: instance,
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: class,
                ..Default::default()
            });
        });
        let mut pointer = POINT::default();
        GetCursorPos(&mut pointer)?;
        let monitor = MonitorFromPoint(pointer, MONITOR_DEFAULTTONEAREST);
        let (mut dpi, mut dpi_y) = (96, 96);
        // 96 if it fails.
        let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut dpi_y);
        let scale = dpi as f32 / 96.0;
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let _ = GetMonitorInfoW(monitor, &mut info);

        let canvas = Canvas::new(menu, Theme::system(), scale)?;
        canvas.draw(None)?;
        // The whole ring stays on the monitor.
        let ring = (OUTER * scale) as i32;
        let fit = |v: i32, low: i32, high: i32| v.min(high - ring).max(low + ring);
        let middle = POINT {
            x: fit(pointer.x, info.rcWork.left, info.rcWork.right),
            y: fit(pointer.y, info.rcWork.top, info.rcWork.bottom),
        };
        let front = GetForegroundWindow();
        let window = Window(CreateWindowExW(
            WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            class,
            w!("RustMouse"),
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(instance),
            None,
        )?);
        let half = ((OUTER + MARGIN) * scale) as i32;
        let place = POINT {
            x: middle.x - half,
            y: middle.y - half,
        };
        let show = |alpha: u8| {
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                SourceConstantAlpha: alpha,
                AlphaFormat: AC_SRC_ALPHA as u8,
                ..Default::default()
            };
            let size = SIZE {
                cx: canvas.size,
                cy: canvas.size,
            };
            UpdateLayeredWindow(
                window.0,
                None,
                Some(&place),
                Some(&size),
                Some(canvas.dc()),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
        };
        show(0)?;
        let _ = ShowWindow(window.0, SW_SHOWNOACTIVATE);

        SEEN.set(Seen::Nothing);
        OVER.set(true);
        DOWN.set(false);
        let _mouse = Hook(SetWindowsHookExW(
            WH_MOUSE_LL,
            Some(on_mouse),
            Some(instance),
            0,
        )?);
        let _keys = Hook(SetWindowsHookExW(
            WH_KEYBOARD_LL,
            Some(on_key),
            Some(instance),
            0,
        )?);

        let start = Instant::now();
        let (mut hover, mut alpha) = (None, 0);
        loop {
            MsgWaitForMultipleObjects(None, false, FRAME, QS_ALLINPUT);
            let mut message = MSG::default();
            while PeekMessageW(&mut message, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&message);
            }
            let mut p = POINT::default();
            // Fails while the desktop is locked; the menu then closes below.
            let _ = GetCursorPos(&mut p);
            let x = (p.x - middle.x) as f32 / scale;
            let y = (p.y - middle.y) as f32 / scale;
            let now = item_at(count, x, y);
            OVER.set(now.is_some() || x.hypot(y) <= OUTER);
            let target = (255.0 * start.elapsed().div_duration_f32(FADE).min(1.0)) as u8;
            if now != hover {
                canvas.draw(now)?;
            }
            if now != hover || target != alpha {
                (hover, alpha) = (now, target);
                show(alpha)?;
            }
            match SEEN.replace(Seen::Nothing) {
                Seen::Clicked => return Ok(hover),
                Seen::Dismissed => return Ok(None),
                Seen::Nothing => {}
            }
            match control.take() {
                PRESSED => return Ok(hover),
                RELEASED if start.elapsed() >= HOLD && hover.is_some() => return Ok(hover),
                CLOSE => return Ok(None),
                _ => {}
            }
            if GetForegroundWindow() != front {
                return Ok(None);
            }
        }
    }
}
