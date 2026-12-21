//! Where the server is installed (stock: `UdInitGetHomeDirW` in spwini;
//! read directly so that this DLL needs no other).

use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr::null_mut;

use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY, RegGetValueW,
};

use crate::wide;

/// `Home Directory` under `software\3Dconnexion\3DxWare`, HKLM then HKCU.
pub fn home_dir() -> Option<PathBuf> {
    [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER]
        .into_iter()
        .find_map(value)
}

fn value(root: HKEY) -> Option<PathBuf> {
    let key = wide("software\\3Dconnexion\\3DxWare");
    let name = wide("Home Directory");
    // The server is a 64-bit program, so a 32-bit app must look at the
    // 64-bit registry too; its own view comes first, as in the stock DLL.
    [0, RRF_SUBKEY_WOW6464KEY].into_iter().find_map(|view| {
        let mut buf = [0u16; 0x208];
        let mut bytes = size_of_val(&buf) as u32;
        // SAFETY: NUL-terminated strings; `buf` has `bytes` bytes, and
        // RegGetValueW terminates the string it writes.
        let status = unsafe {
            RegGetValueW(
                root,
                key.as_ptr(),
                name.as_ptr(),
                RRF_RT_REG_SZ | view,
                null_mut(),
                buf.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        let s = &buf[..buf.iter().position(|&c| c == 0)?];
        (status == 0 && !s.is_empty()).then(|| PathBuf::from(OsString::from_wide(s)))
    })
}
