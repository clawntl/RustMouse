//! The window that is open already.

use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindow,
};

/// Brings an open window with this title to the front. `false` if there is
/// none.
pub fn show_open(title: &str) -> bool {
    let title: Vec<u16> = title.encode_utf16().chain([0]).collect();
    // SAFETY: `title` ends with a zero; the other calls take any window
    // handle, also of a window closed meanwhile.
    unsafe {
        let window = FindWindowW(std::ptr::null(), title.as_ptr());
        if window.is_null() {
            return false;
        }
        if IsIconic(window) != 0 {
            ShowWindow(window, SW_RESTORE);
        }
        SetForegroundWindow(window);
    }
    true
}
