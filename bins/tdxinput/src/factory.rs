//! The class factory and what `DllRegisterServer` writes.

#![allow(non_snake_case)]

use std::ffi::c_void;

use windows::Win32::Foundation::{CLASS_E_NOAGGREGATION, E_POINTER};
use windows::Win32::System::Com::{IClassFactory, IClassFactory_Impl};
use windows::core::{BOOL, GUID, IUnknown, Interface, Ref, Result, implement};

use crate::device::{Device, Keyboard, Sensor};
use crate::objects::{ActionImage, ActionNode, AngleAxis, TDxInfo, Vector3D};
use crate::typelib::{LIBID, TYPES, TypeDef};

/// The registered classes: CLSID, class name, ProgID base, display name.
/// ActionNode's and ActionImage's ProgIDs are irregular in the stock
/// registration (docs/spec/tdxinput.md §2).
pub fn classes() -> Vec<(GUID, &'static str, &'static str, &'static str)> {
    TYPES
        .iter()
        .filter_map(|t| match t {
            TypeDef::Class { name, clsid, .. } => Some((*clsid, *name)),
            _ => None,
        })
        .map(|(clsid, name)| {
            let progid = match name {
                "ActionNode" => "IActionNode",
                "ActionImage" => "IActionImage",
                n => n,
            };
            let display = match name {
                "Device" => "3Dconnexion 3D Mouse",
                "TDxInfo" => "TDxInfo Object",
                "Vector3D" => "Vector3D Object",
                "AngleAxis" => "AngleAxis Object",
                "ActionNode" => "ActionNode Object",
                "ActionImage" => "ActionImage Object",
                "Sensor" => "Sensor Object",
                _ => "Keyboard Object",
            };
            (clsid, name, progid, display)
        })
        .collect()
}

/// A new object of the class `name`.
fn create(name: &str) -> Option<IUnknown> {
    Some(match name {
        "Device" => Device::create().cast().ok()?,
        "Sensor" => Sensor::standalone().cast().ok()?,
        "Keyboard" => Keyboard::standalone().cast().ok()?,
        "TDxInfo" => IUnknown::from(TDxInfo),
        "Vector3D" => IUnknown::from(Vector3D::default()),
        "AngleAxis" => IUnknown::from(AngleAxis::default()),
        "ActionNode" => IUnknown::from(ActionNode::default()),
        "ActionImage" => IUnknown::from(ActionImage::default()),
        _ => return None,
    })
}

/// The factory of one class.
#[implement(IClassFactory, Agile = false)]
pub struct Factory(&'static str);

impl Factory {
    pub fn of(clsid: &GUID) -> Option<IClassFactory> {
        let (_, name, _, _) = classes().into_iter().find(|c| c.0 == *clsid)?;
        Some(Self(name).into())
    }
}

impl IClassFactory_Impl for Factory_Impl {
    /// Aggregation is refused: the stock classes allow it, but no client
    /// of TDxInput is known to aggregate them.
    fn CreateInstance(
        &self,
        outer: Ref<IUnknown>,
        iid: *const GUID,
        object: *mut *mut c_void,
    ) -> Result<()> {
        if object.is_null() || iid.is_null() {
            return Err(E_POINTER.into());
        }
        // SAFETY: checked.
        unsafe { *object = std::ptr::null_mut() };
        if outer.is_some() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let instance = create(self.0).ok_or(windows::core::Error::from(E_POINTER))?;
        // SAFETY: the caller's IID and out pointer, checked.
        unsafe { instance.query(iid, object).ok() }
    }

    fn LockServer(&self, _lock: BOOL) -> Result<()> {
        Ok(())
    }
}

/// One registry value under HKEY_CLASSES_ROOT: key, value name (None for
/// the default), data.
pub type Entry = (String, Option<&'static str>, String);

/// What `DllRegisterServer` writes, apart from the type library: the
/// stock registration with `path` as the server (docs/spec/tdxinput.md §2).
pub fn entries(path: &str) -> Vec<Entry> {
    let lib = braces(&LIBID);
    let mut e: Vec<Entry> = vec![(format!("AppID\\{lib}"), None, "TDxInput".into())];
    for (clsid, _, progid, display) in classes() {
        let key = format!("CLSID\\{}", braces(&clsid));
        let versioned = format!("TDxInput.{progid}.1");
        let independent = format!("TDxInput.{progid}");
        e.extend([
            (key.clone(), None, display.to_owned()),
            (key.clone(), Some("AppID"), lib.clone()),
            (format!("{key}\\InprocServer32"), None, path.to_owned()),
            (
                format!("{key}\\InprocServer32"),
                Some("ThreadingModel"),
                "Apartment".into(),
            ),
            (format!("{key}\\ProgID"), None, versioned.clone()),
            (format!("{key}\\Programmable"), None, String::new()),
            (format!("{key}\\TypeLib"), None, lib.clone()),
            (
                format!("{key}\\VersionIndependentProgID"),
                None,
                independent.clone(),
            ),
            (versioned.clone(), None, display.to_owned()),
            (format!("{versioned}\\CLSID"), None, braces(&clsid)),
            (independent.clone(), None, display.to_owned()),
            (format!("{independent}\\CLSID"), None, braces(&clsid)),
            (format!("{independent}\\CurVer"), None, versioned),
        ]);
    }
    e
}

/// The keys `DllUnregisterServer` deletes, with everything under them.
pub fn keys() -> Vec<String> {
    let mut k = vec![format!("AppID\\{}", braces(&LIBID))];
    for (clsid, _, progid, _) in classes() {
        k.push(format!("CLSID\\{}", braces(&clsid)));
        k.push(format!("TDxInput.{progid}.1"));
        k.push(format!("TDxInput.{progid}"));
    }
    k
}

/// `{XXXXXXXX-XXXX-…}`, upper case, as the registry has it.
pub fn braces(g: &GUID) -> String {
    format!("{{{:?}}}", g).to_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration() {
        let e = entries("C:\\x\\TDxInput.dll");
        let find = |key: &str, name: Option<&str>| {
            e.iter()
                .find(|(k, n, _)| k == key && *n == name)
                .map(|(_, _, v)| v.as_str())
        };
        let device = "CLSID\\{82C5AB54-C92C-4D52-AAC5-27E25E22604C}";
        assert_eq!(find(device, None), Some("3Dconnexion 3D Mouse"));
        assert_eq!(
            find(&format!("{device}\\ProgID"), None),
            Some("TDxInput.Device.1")
        );
        assert_eq!(
            find(&format!("{device}\\InprocServer32"), Some("ThreadingModel")),
            Some("Apartment")
        );
        let image = "CLSID\\{80215DFA-2B8E-4E4E-AAD5-AC2BE751B61B}";
        assert_eq!(
            find(&format!("{image}\\ProgID"), None),
            Some("TDxInput.IActionImage.1")
        );
        assert_eq!(
            find("TDxInput.TDxInfo\\CurVer", None),
            Some("TDxInput.TDxInfo.1")
        );
        assert_eq!(
            find("AppID\\{7858B9E0-5793-4BE4-9B53-661D922790D2}", None),
            Some("TDxInput")
        );
        assert_eq!(classes().len(), 8);
        assert_eq!(keys().len(), 25);
    }
}
