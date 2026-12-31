//! Drop-in TDxInput.dll: the COM in-process 3D mouse API (x64 and x86).
//!
//! The same classes, interfaces, dispids and type library as the stock
//! `3DxWinCore\Win64\TDxInput.dll` 1.3.26171.3006 (docs/spec/tdxinput.md).
//! The device comes through siappdll, loaded at run time
//! (`tidy3dmouse-siapp`).
// The output file name must match the stock DLL, so the crate name is not snake case.
#![allow(non_snake_case)]

#[cfg(windows)]
mod com;
#[cfg(windows)]
mod device;
#[cfg(windows)]
mod factory;
#[cfg(windows)]
mod objects;
#[cfg(windows)]
#[doc(hidden)]
pub mod tlbdump;
#[cfg(windows)]
pub mod typelib;

#[cfg(windows)]
mod exports {
    use std::ffi::c_void;
    use std::panic::catch_unwind;

    use windows::Win32::Foundation::{CLASS_E_CLASSNOTAVAILABLE, E_POINTER, E_UNEXPECTED, S_FALSE};
    use windows::Win32::System::Ole::{RegisterTypeLib, SELFREG_E_CLASS, UnRegisterTypeLib};
    use windows::Win32::System::Registry::{
        HKEY, HKEY_CLASSES_ROOT, REG_SZ, RegCreateKeyW, RegDeleteTreeW, RegSetValueExW,
    };
    use windows::core::{GUID, HRESULT, HSTRING, Interface, PCWSTR};

    use crate::com::{library, module_path};
    use crate::factory::{Factory, entries, keys};
    use crate::typelib::{LIBID, syskind};

    fn guard(f: impl FnOnce() -> HRESULT) -> HRESULT {
        catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or(E_UNEXPECTED)
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn DllGetClassObject(
        clsid: *const GUID,
        iid: *const GUID,
        out: *mut *mut c_void,
    ) -> HRESULT {
        guard(|| {
            if clsid.is_null() || iid.is_null() || out.is_null() {
                return E_POINTER;
            }
            // SAFETY: checked pointers from the caller.
            unsafe {
                *out = std::ptr::null_mut();
                match Factory::of(&*clsid) {
                    Some(f) => f.query(iid, out),
                    None => CLASS_E_CLASSNOTAVAILABLE,
                }
            }
        })
    }

    /// Never: the module is pinned once a Device has made its window, and
    /// objects are not counted.
    #[unsafe(no_mangle)]
    pub extern "system" fn DllCanUnloadNow() -> HRESULT {
        S_FALSE
    }

    fn set(key: &str, name: Option<&str>, value: &str) -> windows::core::Result<()> {
        let mut h = HKEY::default();
        let data: Vec<u8> = value
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        let name = name.map(HSTRING::from);
        // SAFETY: valid strings and a key we open and close.
        unsafe {
            RegCreateKeyW(HKEY_CLASSES_ROOT, &HSTRING::from(key), &mut h).ok()?;
            let r = RegSetValueExW(
                h,
                name.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr())),
                None,
                REG_SZ,
                Some(&data),
            );
            let _ = windows::Win32::System::Registry::RegCloseKey(h);
            r.ok()
        }
    }

    /// The stock registration, with this DLL as the server, and the type
    /// library (which also registers the interfaces for marshaling).
    #[unsafe(no_mangle)]
    pub extern "system" fn DllRegisterServer() -> HRESULT {
        guard(|| {
            let path = module_path();
            for (key, name, value) in entries(&path) {
                if set(&key, name, &value).is_err() {
                    return SELFREG_E_CLASS;
                }
            }
            let dir = std::path::Path::new(&path)
                .parent()
                .map(|d| format!("{}\\", d.display()))
                .unwrap_or_default();
            // SAFETY: a live library and valid paths.
            let r = library().and_then(|lib| unsafe {
                RegisterTypeLib(&lib, &HSTRING::from(path.as_str()), &HSTRING::from(dir))
            });
            match r {
                Ok(()) => HRESULT(0),
                Err(e) => e.code(),
            }
        })
    }

    #[unsafe(no_mangle)]
    pub extern "system" fn DllUnregisterServer() -> HRESULT {
        guard(|| {
            for key in keys() {
                // SAFETY: a valid key name; a missing key is fine.
                let _ = unsafe { RegDeleteTreeW(HKEY_CLASSES_ROOT, &HSTRING::from(key)) };
            }
            let syskind = syskind(std::env::consts::ARCH);
            // SAFETY: plain call; a library not registered is fine.
            let _ = unsafe { UnRegisterTypeLib(&LIBID, 1, 0, 0, syskind) };
            HRESULT(0)
        })
    }
}
