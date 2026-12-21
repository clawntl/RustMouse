//! The simple classes: Vector3D, AngleAxis, ActionNode, ActionImage and
//! TDxInfo. Behaviour from the stock DLL (docs/spec/tdxinput.md §4).

#![allow(non_snake_case)]

use std::sync::Mutex;

use std::mem::ManuallyDrop;
use windows::Win32::Foundation::{E_INVALIDARG, E_POINTER};
use windows::Win32::System::Com::{ISupportErrorInfo, SAFEARRAY};
use windows::Win32::System::Ole::{
    IProvideClassInfo, SafeArrayAccessData, SafeArrayCreateVector, SafeArrayGetDim,
    SafeArrayGetLBound, SafeArrayGetUBound, SafeArrayUnaccessData,
};

use windows::Win32::System::Variant::{VARIANT, VT_ARRAY, VT_BYREF, VT_UI1};
use windows::core::{BSTR, HRESULT, implement};

use crate::com::{
    IActionImage, IActionImage_Impl, IActionNode, IActionNode_Impl, IAngleAxis, IAngleAxis_Impl,
    ITDxInfo, ITDxInfo_Impl, IVector3D, IVector3D_Impl, class_info, dispatch, lock, out, string,
};

/// What `TDxInfo.RevisionNumber` says: the stock DLL's file version
/// without its last field (1.3.26171.3006).
pub const REVISION: &str = "1.3.26171";

macro_rules! double {
    ($get:ident, $put:ident, $field:ident) => {
        unsafe fn $get(&self, value: *mut f64) -> HRESULT {
            out(value, lock(&self.0)[$field])
        }
        unsafe fn $put(&self, value: f64) -> HRESULT {
            lock(&self.0)[$field] = value;
            HRESULT(0)
        }
    };
}

const X: usize = 0;
const Y: usize = 1;
const Z: usize = 2;
const ANGLE: usize = 3;

/// A vector: X, Y, Z.
#[implement(IVector3D, IProvideClassInfo, ISupportErrorInfo, Agile = false)]
#[derive(Default)]
pub struct Vector3D(Mutex<[f64; 3]>);

impl Vector3D {
    pub fn create(v: [f64; 3]) -> IVector3D {
        Self(Mutex::new(v)).into()
    }
}

dispatch!(Vector3D_Impl, IVector3D);
class_info!(Vector3D_Impl, "Vector3D", IVector3D);

impl IVector3D_Impl for Vector3D_Impl {
    double!(get_X, put_X, X);
    double!(get_Y, put_Y, Y);
    double!(get_Z, put_Z, Z);

    unsafe fn get_Length(&self, value: *mut f64) -> HRESULT {
        out(value, length(&lock(&self.0)))
    }

    /// Scales the vector to the length; a zero vector stays zero
    /// (`0x18000b750`).
    unsafe fn put_Length(&self, value: f64) -> HRESULT {
        let mut v = lock(&self.0);
        let l = length(&v);
        if l > 0.0 {
            let f = value / l;
            v.iter_mut().for_each(|c| *c *= f);
        }
        HRESULT(0)
    }
}

pub fn length(v: &[f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

/// A rotation: a unit axis X, Y, Z and an angle. Nothing is normalized.
#[implement(IAngleAxis, IProvideClassInfo, ISupportErrorInfo, Agile = false)]
#[derive(Default)]
pub struct AngleAxis(Mutex<[f64; 4]>);

impl AngleAxis {
    pub fn create(v: [f64; 4]) -> IAngleAxis {
        Self(Mutex::new(v)).into()
    }
}

dispatch!(AngleAxis_Impl, IAngleAxis);
class_info!(AngleAxis_Impl, "AngleAxis", IAngleAxis);

impl IAngleAxis_Impl for AngleAxis_Impl {
    double!(get_X, put_X, X);
    double!(get_Y, put_Y, Y);
    double!(get_Z, put_Z, Z);
    double!(get_Angle, put_Angle, ANGLE);
}

macro_rules! text {
    ($get:ident, $put:ident, $field:ident) => {
        unsafe fn $get(&self, value: *mut BSTR) -> HRESULT {
            out(value, BSTR::from(lock(&self.0).$field.as_str()))
        }
        unsafe fn $put(&self, value: *const u16) -> HRESULT {
            lock(&self.0).$field = string(value);
            HRESULT(0)
        }
    };
}

/// An app command for `Device.WriteActions`.
#[derive(Default, Clone)]
pub struct Action {
    pub id: String,
    pub label: String,
    pub description: String,
}

#[implement(IActionNode, IProvideClassInfo, ISupportErrorInfo, Agile = false)]
#[derive(Default)]
pub struct ActionNode(pub Mutex<Action>);

dispatch!(ActionNode_Impl, IActionNode);
class_info!(ActionNode_Impl, "ActionNode", IActionNode);

impl IActionNode_Impl for ActionNode_Impl {
    text!(get_Id, put_Id, id);
    text!(get_Label, put_Label, label);
    text!(get_Description, put_Description, description);
}

/// Where an action image is: `Type` 1, 2 or 3.
#[derive(Default)]
pub enum Source {
    #[default]
    None,
    File(String),
    Resource {
        file: String,
        id: String,
        kind: String,
    },
    Data(Vec<u8>),
}

#[derive(Default)]
pub struct Image {
    pub id: String,
    pub source: Source,
    pub index: i32,
}

#[implement(IActionImage, IProvideClassInfo, ISupportErrorInfo, Agile = false)]
#[derive(Default)]
pub struct ActionImage(pub Mutex<Image>);

dispatch!(ActionImage_Impl, IActionImage);
class_info!(ActionImage_Impl, "ActionImage", IActionImage);

impl IActionImage_Impl for ActionImage_Impl {
    text!(get_Id, put_Id, id);

    unsafe fn get_Type(&self, value: *mut i32) -> HRESULT {
        let kind = match lock(&self.0).source {
            Source::None => 0,
            Source::File(_) => 1,
            Source::Resource { .. } => 2,
            Source::Data(_) => 3,
        };
        out(value, kind)
    }

    unsafe fn get_FilePath(&self, value: *mut BSTR) -> HRESULT {
        let path = match &lock(&self.0).source {
            Source::File(f) | Source::Resource { file: f, .. } => f.clone(),
            _ => String::new(),
        };
        out(value, BSTR::from(path))
    }

    unsafe fn get_Index(&self, value: *mut i32) -> HRESULT {
        out(value, lock(&self.0).index)
    }

    unsafe fn get_ResourceId(&self, value: *mut BSTR) -> HRESULT {
        let id = match &lock(&self.0).source {
            Source::Resource { id, .. } => id.clone(),
            _ => String::new(),
        };
        out(value, BSTR::from(id))
    }

    unsafe fn get_ResourceType(&self, value: *mut BSTR) -> HRESULT {
        let kind = match &lock(&self.0).source {
            Source::Resource { kind, .. } => kind.clone(),
            _ => String::new(),
        };
        out(value, BSTR::from(kind))
    }

    unsafe fn get_ImageArray(&self, value: *mut VARIANT) -> HRESULT {
        if value.is_null() {
            return E_POINTER;
        }
        let v = match &lock(&self.0).source {
            Source::Data(bytes) => byte_array(bytes),
            _ => VARIANT::default(),
        };
        // SAFETY: checked; the caller owns what it gets.
        unsafe { value.write(v) };
        HRESULT(0)
    }

    unsafe fn SetImageFile(&self, file: *const u16, index: i32) -> HRESULT {
        let mut image = lock(&self.0);
        image.source = Source::File(string(file));
        image.index = index;
        HRESULT(0)
    }

    unsafe fn SetImageResource(
        &self,
        file: *const u16,
        id: *const u16,
        kind: *const u16,
        index: i32,
    ) -> HRESULT {
        let mut image = lock(&self.0);
        image.source = Source::Resource {
            file: string(file),
            id: string(id),
            kind: string(kind),
        };
        image.index = index;
        HRESULT(0)
    }

    /// Takes a copy of a byte array (`VT_ARRAY | VT_UI1`, also by
    /// reference).
    /// `data` is the caller's, so it is not dropped here.
    unsafe fn SetImageData(&self, data: ManuallyDrop<VARIANT>, index: i32) -> HRESULT {
        let Some(bytes) = bytes_of(&data) else {
            return E_INVALIDARG;
        };
        let mut image = lock(&self.0);
        image.source = Source::Data(bytes);
        image.index = index;
        HRESULT(0)
    }
}

/// The library's version.
#[implement(ITDxInfo, IProvideClassInfo, Agile = false)]
#[derive(Default)]
pub struct TDxInfo;

dispatch!(TDxInfo_Impl, ITDxInfo);
class_info!(TDxInfo_Impl, "TDxInfo");

impl ITDxInfo_Impl for TDxInfo_Impl {
    unsafe fn RevisionNumber(&self, value: *mut BSTR) -> HRESULT {
        out(value, BSTR::from(REVISION))
    }
}

/// The bytes of a one-dimensional `VT_ARRAY | VT_UI1` (also by reference).
pub fn bytes_of(v: &VARIANT) -> Option<Vec<u8>> {
    // SAFETY: the caller's VARIANT, read by its tag; the array is only
    // read, between AccessData and UnaccessData.
    unsafe {
        let v = &v.Anonymous.Anonymous;
        let array: *mut SAFEARRAY = if v.vt == VT_ARRAY | VT_UI1 {
            v.Anonymous.parray
        } else if v.vt == VT_ARRAY | VT_UI1 | VT_BYREF && !v.Anonymous.pparray.is_null() {
            *v.Anonymous.pparray
        } else {
            return None;
        };
        if array.is_null() || SafeArrayGetDim(array) != 1 {
            return None;
        }
        let low = SafeArrayGetLBound(array, 1).ok()?;
        let high = SafeArrayGetUBound(array, 1).ok()?;
        let n = (high - low + 1).max(0) as usize;
        let mut data = std::ptr::null_mut();
        SafeArrayAccessData(array, &mut data).ok()?;
        let bytes = if n == 0 || data.is_null() {
            Vec::new()
        } else {
            std::slice::from_raw_parts(data.cast::<u8>(), n).to_vec()
        };
        let _ = SafeArrayUnaccessData(array);
        Some(bytes)
    }
}

/// A new `VT_ARRAY | VT_UI1` holding `bytes`.
pub fn byte_array(bytes: &[u8]) -> VARIANT {
    let mut v = VARIANT::default();
    // SAFETY: a fresh vector of the right size is filled and handed to a
    // fresh VARIANT.
    unsafe {
        let array = SafeArrayCreateVector(VT_UI1, 0, bytes.len() as u32);
        if array.is_null() {
            return v;
        }
        let mut data = std::ptr::null_mut();
        if SafeArrayAccessData(array, &mut data).is_ok() {
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), data.cast(), bytes.len());
            let _ = SafeArrayUnaccessData(array);
        }
        let inner = &mut v.Anonymous.Anonymous;
        inner.vt = VT_ARRAY | VT_UI1;
        inner.Anonymous.parray = array;
    }
    v
}
