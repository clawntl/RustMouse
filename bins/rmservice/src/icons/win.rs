//! Icons in programs and libraries, and where programs are.
//!
//! This is a Windows-API boundary module, so `unsafe` is allowed here; every
//! block states its invariant.

use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
use windows_sys::Win32::Graphics::Gdi::{
    BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, ReleaseDC,
};
use windows_sys::Win32::System::LibraryLoader::{
    FindResourceW, LOAD_LIBRARY_AS_DATAFILE, LOAD_LIBRARY_AS_IMAGE_RESOURCE, LoadLibraryExW,
    LoadResource, LockResource, SizeofResource,
};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GetIconInfo, ICONINFO, PrivateExtractIconsW,
};

/// An icon of a program, a library or an icon file, by its index or its
/// negative resource ID: `size` squared pixels, RGBA, not premultiplied.
pub fn of_file(path: &Path, index: i32, size: u32) -> Option<Vec<u8>> {
    let path = wide(path.to_str()?);
    // The function reads exactly this many characters.
    let mut file = [0; 260];
    file.get_mut(..path.len())?.copy_from_slice(&path);
    let side = i32::try_from(size).ok()?;
    let mut icon = std::ptr::null_mut();
    // SAFETY: `file` ends with a zero, and one icon is asked for and written.
    let count = unsafe {
        let id = std::ptr::null_mut();
        PrivateExtractIconsW(file.as_ptr(), index, side, side, &mut icon, id, 1, 0)
    };
    if count != 1 || icon.is_null() {
        return None;
    }
    let mut pixels = vec![0u8; size as usize * size as usize * 4];
    // SAFETY: all-zero is valid for both, plain data with null handles.
    let (mut parts, mut info): (ICONINFO, BITMAPINFO) = unsafe { std::mem::zeroed() };
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: side,
        // From the top down.
        biHeight: -side,
        biPlanes: 1,
        biBitCount: 32,
        ..info.bmiHeader
    };
    // SAFETY: `icon` is valid until it is destroyed; its bitmaps are ours to
    // delete, once each; `pixels` has room for `size` lines of the format in
    // `info`, which has no colour table.
    let lines = unsafe {
        let mut lines = 0;
        if GetIconInfo(icon, &mut parts) != 0 {
            let dc = GetDC(std::ptr::null_mut());
            let to = pixels.as_mut_ptr().cast();
            if !parts.hbmColor.is_null() {
                lines = GetDIBits(dc, parts.hbmColor, 0, size, to, &mut info, DIB_RGB_COLORS);
                DeleteObject(parts.hbmColor);
            }
            DeleteObject(parts.hbmMask);
            ReleaseDC(std::ptr::null_mut(), dc);
        }
        DestroyIcon(icon);
        lines
    };
    for p in pixels.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
    }
    // Without transparency it is an old one, whose mask is not worth it.
    (lines == side && pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 0)).then_some(pixels)
}

/// Where a program is, if its installer has told Windows.
pub fn registered(name: &str) -> Option<PathBuf> {
    if !name.ends_with(".exe") {
        return None;
    }
    let key = wide(&format!(
        r"Software\Microsoft\Windows\CurrentVersion\App Paths\{name}"
    ));
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .find_map(|root| {
            let mut text = [0u16; 260];
            let mut size = size_of_val(&text) as u32;
            // SAFETY: `key` ends with a zero, and `size` is the size of
            // `text` in bytes.
            let error = unsafe {
                let (value, kind) = (std::ptr::null(), std::ptr::null_mut());
                let to = text.as_mut_ptr().cast();
                RegGetValueW(
                    root,
                    key.as_ptr(),
                    value,
                    RRF_RT_REG_SZ,
                    kind,
                    to,
                    &mut size,
                )
            };
            let length = text.iter().position(|&c| c == 0)?;
            let path = String::from_utf16(&text[..length]).ok()?;
            let path = PathBuf::from(path.trim_matches('"'));
            (error == 0 && path.exists()).then_some(path)
        })
}

/// A DLL opened for its resources only; none of its code runs.
pub struct Library(HMODULE);

impl Library {
    pub fn open(path: &Path) -> Option<Self> {
        let flags = LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE;
        // SAFETY: a NUL-terminated path.
        let h = unsafe {
            LoadLibraryExW(
                wide(&path.to_string_lossy()).as_ptr(),
                std::ptr::null_mut(),
                flags,
            )
        };
        (!h.is_null()).then_some(Self(h))
    }

    /// The 64-pixel version of a `PNG` resource.
    pub fn png(&self, name: &str) -> Option<Vec<u8>> {
        let (name, kind) = (wide(&format!("PNG_{name}_64")), wide("PNG"));
        // SAFETY: the module is open and the names are NUL-terminated. The
        // resource stays mapped while it is, and is copied here.
        unsafe {
            let found = FindResourceW(self.0, name.as_ptr(), kind.as_ptr());
            if found.is_null() {
                return None;
            }
            let data = LockResource(LoadResource(self.0, found));
            if data.is_null() {
                return None;
            }
            let len = SizeofResource(self.0, found) as usize;
            Some(std::slice::from_raw_parts(data.cast::<u8>(), len).to_vec())
        }
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: opened in `open`, closed once.
        unsafe { FreeLibrary(self.0) };
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}
