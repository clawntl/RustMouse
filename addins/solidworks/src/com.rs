//! The class SolidWorks makes, and what is registered for it.

#![allow(non_snake_case)]

use std::ffi::c_void;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use windows::Win32::Foundation::{
    CLASS_E_CLASSNOTAVAILABLE, CLASS_E_NOAGGREGATION, E_POINTER, E_UNEXPECTED, S_FALSE,
    VARIANT_BOOL,
};
use windows::Win32::System::Com::{IClassFactory, IClassFactory_Impl, IDispatch};
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    GetModuleFileNameW, GetModuleHandleExW,
};
use windows::Win32::System::Ole::SELFREG_E_CLASS;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, REG_DWORD, REG_SZ, RegCloseKey,
    RegCreateKeyW, RegDeleteKeyW, RegDeleteTreeW, RegOpenKeyExW, RegQueryInfoKeyW, RegSetValueExW,
};
use windows::core::{
    BOOL, GUID, HRESULT, HSTRING, IUnknown, Interface, PCWSTR, Ref, Result, implement, interface,
};

use crate::object::Object;

/// Our own class: never the stock add-in's, which may still be installed.
pub const CLSID: GUID = GUID::from_u128(0x1B514D2C_5C78_4873_A30B_3D05EB48E1E3);

/// `ISwAddin` of SolidWorks' `swpublished.tlb` (version 23.0). Although
/// `ConnectToSW` is given an `IDispatch`, the interface itself is not one: its
/// first method comes right after those of `IUnknown` (`oVft` 24 of 40 bytes).
/// SolidWorks calls it there, so anything else in that place is called instead.
#[interface("DA306A0D-EAC5-4406-8610-B1DA805D9270")]
pub unsafe trait ISwAddin: IUnknown {
    /// SolidWorks has started, or the user has switched the add-in on.
    pub fn ConnectToSW(&self, sw: Ref<IDispatch>, cookie: i32, ok: *mut VARIANT_BOOL) -> HRESULT;
    /// It ends, or the user has switched it off.
    pub fn DisconnectFromSW(&self, ok: *mut VARIANT_BOOL) -> HRESULT;
}

fn guard(f: impl FnOnce() -> HRESULT) -> HRESULT {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or_else(|panic| {
        let text = panic
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| panic.downcast_ref::<&str>().copied());
        tracing::error!(text, "panic");
        E_UNEXPECTED
    })
}

fn answer(out: *mut VARIANT_BOOL, value: bool) -> HRESULT {
    if out.is_null() {
        return E_POINTER;
    }
    // SAFETY: the caller's pointer, checked.
    unsafe { *out = value.into() };
    HRESULT(0)
}

#[implement(ISwAddin, Agile = false)]
struct Class;

impl ISwAddin_Impl for Class_Impl {
    unsafe fn ConnectToSW(&self, sw: Ref<IDispatch>, _: i32, ok: *mut VARIANT_BOOL) -> HRESULT {
        guard(|| {
            crate::log::start();
            let started = match sw.as_ref() {
                Some(sw) => {
                    tracing::info!("SolidWorks starts the add-in");
                    let app = Object(sw.clone());
                    let version = app.text("RevisionNumber");
                    tracing::info!(?version, "SolidWorks answers");
                    crate::addin::start(app)
                }
                None => {
                    tracing::error!("SolidWorks passed no object");
                    false
                }
            };
            tracing::info!(started, "start ends");
            answer(ok, started)
        })
    }

    unsafe fn DisconnectFromSW(&self, ok: *mut VARIANT_BOOL) -> HRESULT {
        guard(|| {
            crate::addin::stop();
            tracing::info!("SolidWorks stops the add-in");
            answer(ok, true)
        })
    }
}

#[implement(IClassFactory, Agile = false)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        iid: *const GUID,
        out: *mut *mut c_void,
    ) -> Result<()> {
        if out.is_null() || iid.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: the caller's pointers, checked.
        unsafe { *out = std::ptr::null_mut() };
        if outer.is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let class: ISwAddin = Class.into();
        // SAFETY: as above.
        unsafe { class.query(iid, out).ok() }
    }

    fn LockServer(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
}

#[unsafe(no_mangle)]
/// The class factory.
///
/// # Safety
/// The pointers must be null or valid, as COM has it.
pub unsafe extern "system" fn DllGetClassObject(
    clsid: *const GUID,
    iid: *const GUID,
    out: *mut *mut c_void,
) -> HRESULT {
    guard(|| {
        if clsid.is_null() || iid.is_null() || out.is_null() {
            return E_POINTER;
        }
        // SAFETY: the caller's pointers, checked.
        unsafe {
            *out = std::ptr::null_mut();
            if *clsid != CLSID {
                return CLASS_E_CLASSNOTAVAILABLE;
            }
            IClassFactory::from(Factory).query(iid, out)
        }
    })
}

#[unsafe(no_mangle)]
/// Never: the window's class keeps the module.
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    S_FALSE
}

fn module_path() -> String {
    let mut module = Default::default();
    let mut buffer = vec![0u16; 32768];
    // SAFETY: an address in this module, and a buffer with its length.
    let n = unsafe {
        let _ = GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(module_path as *const () as *const u16),
            &mut module,
        );
        GetModuleFileNameW(Some(module), &mut buffer) as usize
    };
    String::from_utf16_lossy(&buffer[..n])
}

enum Data {
    Text(String),
    Number(u32),
}

/// What is registered: key, name (none for the key's own value) and value.
type Entry = (HKEY, String, Option<&'static str>, Data);

/// The keys that are ours alone, and are deleted whole.
fn keys() -> [(HKEY, String); 3] {
    let id = format!("{{{CLSID:?}}}");
    [
        (HKEY_LOCAL_MACHINE, format!(r"SOFTWARE\Classes\CLSID\{id}")),
        (
            HKEY_LOCAL_MACHINE,
            format!(r"SOFTWARE\SolidWorks\AddIns\{id}"),
        ),
        // Whether it starts with SolidWorks, which the user can change there.
        (
            HKEY_CURRENT_USER,
            format!(r"SOFTWARE\SolidWorks\AddInsStartup\{id}"),
        ),
    ]
}

/// As 3Dconnexion's add-in is registered (docs/spec/solidworks.md §1).
fn entries(path: &str) -> Vec<Entry> {
    use Data::{Number, Text};
    let [(machine, class), (_, addin), (user, startup)] = keys();
    let server = format!(r"{class}\InprocServer32");
    let title = "Tidy3DMouse";
    let description = "Uses 3Dconnexion's 3D mice in SolidWorks";
    vec![
        (
            machine,
            class,
            None,
            Text("Tidy3DMouse for SolidWorks".into()),
        ),
        (machine, server.clone(), None, Text(path.into())),
        (
            machine,
            server,
            Some("ThreadingModel"),
            Text("Apartment".into()),
        ),
        (machine, addin.clone(), None, Number(1)),
        (machine, addin.clone(), Some("Title"), Text(title.into())),
        (
            machine,
            addin.clone(),
            Some("Description"),
            Text(description.into()),
        ),
        (machine, addin.clone(), Some("DesktopAddinType"), Number(2)),
        (machine, addin, Some("3DExperienceAddinType"), Number(2)),
        (user, startup, None, Number(1)),
    ]
}

fn write((root, key, name, data): Entry) -> Result<()> {
    let (kind, bytes) = match data {
        Data::Text(text) => {
            let wide = text.encode_utf16().chain([0]);
            (REG_SZ, wide.flat_map(u16::to_le_bytes).collect())
        }
        Data::Number(n) => (REG_DWORD, n.to_le_bytes().to_vec()),
    };
    let name = name.map(HSTRING::from);
    let name = name.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr()));
    let mut handle = HKEY::default();
    // SAFETY: valid strings, and a key opened and closed here.
    unsafe {
        RegCreateKeyW(root, &HSTRING::from(key), &mut handle).ok()?;
        let r = RegSetValueExW(handle, name, None, kind, Some(&bytes));
        let _ = RegCloseKey(handle);
        r.ok()
    }
}

#[unsafe(no_mangle)]
/// Adds the add-in to SolidWorks, for all users, and switches it on for this
/// one.
pub extern "system" fn DllRegisterServer() -> HRESULT {
    guard(
        || match entries(&module_path()).into_iter().try_for_each(write) {
            Ok(()) => HRESULT(0),
            Err(_) => SELFREG_E_CLASS,
        },
    )
}

/// Deletes a key that has neither values nor keys in it.
fn delete_empty(root: HKEY, key: &HSTRING) {
    let (mut handle, mut keys, mut values) = (HKEY::default(), 0, 0);
    // SAFETY: valid strings, and a key opened and closed here.
    unsafe {
        if RegOpenKeyExW(root, key, None, KEY_READ, &mut handle).is_err() {
            return;
        }
        let known = RegQueryInfoKeyW(
            handle,
            None,
            None,
            None,
            Some(&mut keys),
            None,
            None,
            Some(&mut values),
            None,
            None,
            None,
            None,
        );
        let _ = RegCloseKey(handle);
        if known.is_ok() && keys == 0 && values == 0 {
            let _ = RegDeleteKeyW(root, key);
        }
    }
}

#[unsafe(no_mangle)]
/// Takes out what [`DllRegisterServer`] wrote.
pub extern "system" fn DllUnregisterServer() -> HRESULT {
    guard(|| {
        for (root, key) in keys() {
            // SAFETY: a valid name; a missing key is fine.
            let _ = unsafe { RegDeleteTreeW(root, &HSTRING::from(key.as_str())) };
            // On a computer without SolidWorks, the keys above it were made
            // for it.
            if key.contains(r"\SolidWorks\") {
                for parent in Path::new(&key).ancestors().skip(1).take(2) {
                    delete_empty(root, &HSTRING::from(parent));
                }
            }
        }
        HRESULT(0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nothing is written outside of the keys that are deleted again.
    #[test]
    fn everything_is_taken_out_again() {
        let id = "{1B514D2C-5C78-4873-A30B-3D05EB48E1E3}";
        let keys = keys();
        assert!(keys.iter().all(|(_, k)| k.ends_with(id)));
        let entries = entries(r"C:\x\Tidy3DMouseSW.dll");
        for (root, key, ..) in &entries {
            assert!(
                keys.iter()
                    .any(|(r, k)| r == root && key.starts_with(k.as_str()))
            );
        }
        assert_eq!(entries.len(), 9);
    }
}
