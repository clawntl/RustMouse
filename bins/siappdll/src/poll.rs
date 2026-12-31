//! `SI_POLL` connections: a hidden window of the DLL receives the events
//! and `SiGetEvent` reports the current state.
//!
//! Provenance (siappdll x64 4.3.26171.3006): create `0x18004c820`, window
//! procedure `0x18004c6b0`, event `0x18004ca00`, destroy `0x18004c9b0`.
//! There is one such window per process, for one connection.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr::{null, null_mut};

use tidy3dmouse_spw_proto::event::kind;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::Media::timeGetTime;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, IsWindow, RegisterClassW, WNDCLASSW,
    WS_OVERLAPPEDWINDOW,
};

use crate::client::{err, lock};
use crate::events::{FROM_POLL_WINDOW, is_motion};
use crate::exports::SiGetEvent;
use crate::types::{Ptr, SiGetEventData, SiSpwEvent};
use crate::wide;

/// Room for the largest event, as in the stock DLL.
const EVENT_SIZE: usize = 0x1404;

/// The polling window and the state it collects.
pub struct Poll {
    pub hwnd: usize,
    /// The connection it belongs to.
    pub owner: usize,
    buttons: u32,
    reported: u32,
    motion: [i32; 6],
    period: i32,
    last: u32,
    factor: f32,
}

/// Creates the window for connection `owner` of the app window `app`.
/// The state must not be locked.
pub fn create(owner: usize, app: usize) -> Option<usize> {
    // SAFETY: IsWindow accepts any value.
    if unsafe { IsWindow(app as HWND) } == 0 || lock().poll.is_some() {
        return None;
    }
    let class = wide("SpwPollWindowClass");
    let title = wide("SpwPollingWindow");
    let wc = WNDCLASSW {
        style: 3,
        lpfnWndProc: Some(wndproc),
        lpszClassName: class.as_ptr(),
        ..Default::default()
    };
    // SAFETY: the class data and strings are valid; registering again
    // fails harmlessly. The window is never shown.
    let hwnd = unsafe {
        RegisterClassW(&wc);
        CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            0,
            0,
            1,
            1,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        )
    } as usize;
    if hwnd == 0 {
        return None;
    }
    lock().poll = Some(Poll {
        hwnd,
        owner,
        buttons: 0,
        reported: 0,
        motion: [0; 6],
        period: 50,
        last: 0,
        factor: 1.0,
    });
    Some(hwnd)
}

/// Destroys a window taken out of the state. The state must not be locked.
pub fn destroy(hwnd: usize) {
    if hwnd != 0 {
        // SAFETY: our own window; fails if it is gone already.
        unsafe { DestroyWindow(hwnd as HWND) };
    }
}

unsafe extern "system" fn wndproc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let handled = catch_unwind(AssertUnwindSafe(|| collect(msg, w, l))).unwrap_or(false);
    if handled {
        return 0;
    }
    // SAFETY: forwards the arguments Windows passed in.
    unsafe { DefWindowProcW(h, msg, w, l) }
}

/// Feeds a message to the owner's connection. `false` if it is not ours.
fn collect(msg: u32, wparam: usize, lparam: isize) -> bool {
    let owner = {
        let s = lock();
        // Every other window message goes straight to the default handler.
        s.poll
            .as_ref()
            .filter(|_| msg == s.message)
            .map(|p| p.owner)
    };
    let Some(owner) = owner else { return false };
    let mut data = SiGetEventData {
        msg,
        wparam,
        lparam,
    };
    let mut buffer = [0u32; EVENT_SIZE / 4];
    // SAFETY: both point to live locals of the size SiGetEvent needs.
    let (data, event) = unsafe {
        (
            Ptr::new(&mut data),
            Ptr::<SiSpwEvent>::new(buffer.as_mut_ptr().cast()),
        )
    };
    match SiGetEvent(owner, FROM_POLL_WINDOW as i32, data, event) {
        err::IS_EVENT => {}
        err::SKIP_EVENT | err::NOT_EVENT => return false,
        _ => return true,
    }
    if let (Some(ev), Some(p)) = (event.get(), &mut lock().poll) {
        match ev.kind {
            kind::BUTTON => p.buttons = ev.buttons[1],
            kind::ZERO => p.motion = [0; 6],
            k if is_motion(k) => {
                p.motion = ev.motion;
                p.period = ev.period;
            }
            _ => {}
        }
    }
    true
}

/// `SiGetEvent` on a polled connection: always a combo event.
pub fn event(out: Ptr<SiSpwEvent>) -> i32 {
    let mut s = lock();
    let Some(p) = &mut s.poll else {
        return err::FAILED;
    };
    // SAFETY: no preconditions.
    let now = unsafe { timeGetTime() };
    let dt = (now.wrapping_sub(p.last) as i32).wrapping_abs();
    if dt != 0 && p.period != 0 {
        p.factor = dt as f32 / p.period as f32;
    }
    let (prev, current) = (p.reported, p.buttons);
    out.set(SiSpwEvent {
        kind: kind::COMBO,
        buttons: [prev, current, !prev & current, prev & !current],
        motion: p.motion.map(|v| (v as f32 * p.factor) as i32),
        period: dt,
    });
    p.reported = current;
    p.last = now;
    err::IS_EVENT
}
