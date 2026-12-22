//! Lets the installer end the bridge, which has no window: a running bridge has
//! an event that `nlserver --quit` sets.

use std::io;
use std::ptr::null;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{
    CreateEventW, EVENT_MODIFY_STATE, OpenEventW, SetEvent, WaitForSingleObject,
};

const NAME: &str = r"Local\RustMouseBridgeQuit";

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The event of a running bridge.
pub struct Quit(HANDLE);

// SAFETY: a kernel handle can be used from any thread.
unsafe impl Send for Quit {}
// SAFETY: as above; nothing changes it.
unsafe impl Sync for Quit {}

impl Quit {
    pub fn new() -> io::Result<Self> {
        Self::named(NAME)
    }

    fn named(name: &str) -> io::Result<Self> {
        // SAFETY: default security, a NUL-terminated name. It stays set once
        // it is.
        let handle = unsafe { CreateEventW(null(), 1, 0, wide(name).as_ptr()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(handle))
    }

    /// Resolves when the bridge has to end.
    pub async fn asked(&self) {
        // SAFETY: the handle is open as long as `self`.
        while unsafe { WaitForSingleObject(self.0, 0) } != WAIT_OBJECT_0 {
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
    }
}

impl Drop for Quit {
    fn drop(&mut self) {
        // SAFETY: opened in `named`, closed only here.
        unsafe { CloseHandle(self.0) };
    }
}

/// Ends the running bridge, if there is one, and waits for that.
pub fn quit(most: Duration) -> bool {
    quit_named(NAME, most)
}

fn quit_named(name: &str, most: Duration) -> bool {
    let name = wide(name);
    let start = Instant::now();
    loop {
        // SAFETY: a NUL-terminated name; the handle is closed at once, so that
        // the event goes with the bridge.
        let there = unsafe {
            let handle = OpenEventW(EVENT_MODIFY_STATE, 0, name.as_ptr());
            if !handle.is_null() {
                SetEvent(handle);
                CloseHandle(handle);
            }
            !handle.is_null()
        };
        if !there {
            return true;
        }
        if start.elapsed() >= most {
            return false;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bridge_is_told() {
        let name = format!(r"Local\RustMouseQuitTest{}", std::process::id());
        assert!(quit_named(&name, Duration::ZERO), "none is running");
        let quit = Quit::named(&name).unwrap();
        assert!(!quit_named(&name, Duration::ZERO), "it has not ended yet");
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        runtime.block_on(quit.asked());
        drop(quit);
        assert!(quit_named(&name, Duration::ZERO));
    }
}
