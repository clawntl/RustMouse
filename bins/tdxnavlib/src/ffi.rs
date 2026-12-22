//! The C types of the NavLib API (SDK `navlib.h`, `navlib_types.h`,
//! `navlib_defines.h`) and their conversion to [`Value`].

use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_void};

use rustmouse_capi::Ptr;
use rustmouse_navlib::Value;
use rustmouse_nl_proto::property::{Access, Property, ValueType, errc, property, result_code};

use crate::instance::Client;

/// `value_t`: the type and a union as large as a matrix. The union holds
/// doubles, so it is at offset 8 on x86 too.
#[repr(C, align(8))]
#[derive(Clone, Copy)]
pub struct CValue {
    pub kind: i32,
    pub data: [u64; 16],
}

/// Where the union starts.
const DATA: usize = std::mem::offset_of!(CValue, data);

/// `string_t` and `cstr_t`: `{pointer, size_t}`.
const LENGTH: usize = DATA + size_of::<usize>();

/// `fnGetProperty_t`.
pub type GetFn = unsafe extern "C" fn(u64, *const c_char, *mut CValue) -> i32;
/// `fnSetProperty_t`.
pub type SetFn = unsafe extern "C" fn(u64, *const c_char, *const CValue) -> i32;

/// `accessor_t`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CAccessor {
    pub name: *const c_char,
    pub get: Option<GetFn>,
    pub set: Option<SetFn>,
    pub param: u64,
}

/// `nlCreateOptions_t`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct CreateOptions {
    pub size: u32,
    /// `bool`; read as a byte so that any value is valid.
    pub multithreaded: u8,
    pub options: u32,
}

/// Properties the library knows beyond the SDK table (`navlib.h` of later
/// SDKs; accepted by 0.9.26171.3006).
const MORE: &[Property] = &[
    Property {
        name: "model.floorPlane",
        ty: ValueType::Plane,
        access: Access::Read,
    },
    Property {
        name: "model.unitsToMeters",
        ty: ValueType::Double,
        access: Access::Read,
    },
];

/// Looks up a property by its C name.
pub fn find(name: &[u8]) -> Option<&'static Property> {
    let name = std::str::from_utf8(name).ok()?;
    property(name).or_else(|| MORE.iter().find(|p| p.name == name))
}

/// One property the app gave access to.
pub struct Accessor {
    pub property: &'static Property,
    name: CString,
    get: Option<GetFn>,
    set: Option<SetFn>,
    param: u64,
}

// SAFETY: the function pointers and the parameter are the app's; it
// registered them to be called by the library, and says in the create
// options whether on its own thread only (see `window`).
unsafe impl Send for Accessor {}
// SAFETY: as above.
unsafe impl Sync for Accessor {}

impl Accessor {
    /// Takes over an entry of the array given to `NlCreate`. `None` for
    /// properties this library does not know.
    pub fn new(a: &CAccessor) -> Option<Self> {
        // SAFETY: the app's NUL-terminated string.
        let name = unsafe { Ptr::new(a.name.cast_mut().cast::<u8>()) }.string()?;
        Some(Self {
            property: find(&name)?,
            name: CString::new(name).ok()?,
            get: a.get,
            set: a.set,
            param: a.param,
        })
    }

    /// Whether the app can be asked for the property.
    pub fn readable(&self) -> bool {
        self.get.is_some()
    }

    /// Calls the app's getter.
    pub fn read(&self, row_major: bool) -> Option<Value> {
        let get = self.get?;
        let mut v = CValue {
            kind: self.property.ty as i32,
            data: [0; 16],
        };
        // SAFETY: the app's function, given its own parameter, a
        // NUL-terminated name and a whole `value_t`.
        let r = unsafe { get(self.param, self.name.as_ptr(), &mut v) };
        if r != 0 {
            return None;
        }
        // SAFETY: a live local that the app has just filled.
        let p = unsafe { Ptr::new(&raw mut v) };
        read(p, self.property.ty, row_major)
    }

    /// Calls the app's setter.
    pub fn write(&self, value: &Value, row_major: bool) {
        let Some(set) = self.set else { return };
        // Strings point here during the call.
        let mut text = match value {
            Value::Str(s) => s.bytes().filter(|&b| b != 0).chain([0]).collect(),
            _ => Vec::new(),
        };
        let mut v = CValue {
            kind: 0,
            data: [0; 16],
        };
        // SAFETY: a live local.
        let p = unsafe { Ptr::new(&raw mut v) };
        if let Value::Str(_) = value {
            p.at::<i32>(0).set(ValueType::Cstr as i32);
            p.at::<*mut u8>(DATA).set(text.as_mut_ptr());
            p.at::<usize>(LENGTH).set(text.len());
        } else {
            store(p, value, row_major);
        }
        // SAFETY: as in `read`; `text` lives until the end of the function.
        unsafe { set(self.param, self.name.as_ptr(), &v) };
    }
}

/// The accessors an app gave to `NlCreate`.
pub struct Accessors {
    list: HashMap<&'static str, Accessor>,
    row_major: bool,
}

impl Accessors {
    pub fn new(list: &[CAccessor], row_major: bool) -> Self {
        let list = list.iter().filter_map(Accessor::new);
        Self {
            list: list.map(|a| (a.property.name, a)).collect(),
            row_major,
        }
    }
}

impl Client for Accessors {
    fn readable(&self, name: &str) -> bool {
        self.list.get(name).is_some_and(Accessor::readable)
    }

    fn writable(&self, name: &str) -> bool {
        self.list.get(name).is_some_and(|a| a.set.is_some())
    }

    fn read(&self, name: &str) -> Option<Value> {
        self.list.get(name)?.read(self.row_major)
    }

    fn write(&self, name: &str, value: &Value) {
        if let Some(a) = self.list.get(name) {
            a.write(value, self.row_major);
        }
    }
}

fn transpose(m: [f64; 16]) -> [f64; 16] {
    std::array::from_fn(|i| m[i % 4 * 4 + i / 4])
}

fn doubles<const N: usize>(p: Ptr<CValue>) -> Option<[f64; N]> {
    p.at::<f64>(DATA).get_n(N).try_into().ok()
}

/// Reads a `value_t` meant for a property declared as `declared`. `None` if
/// its type does not fit.
///
/// Apps mix up related types (KiCad and the SDK's own samples send `cstr_t`
/// for strings and doubles for floats), so those convert.
pub fn read(p: Ptr<CValue>, declared: ValueType, row_major: bool) -> Option<Value> {
    use ValueType::*;
    let kind = ValueType::from_code(p.at::<i32>(0).get()?)?;
    let long = || p.at::<i32>(DATA).get();
    Some(match (declared, kind) {
        (Bool, Bool | Long) => Value::Bool(long()? != 0),
        (Long, Bool | Long) => Value::Long(long()?),
        (Float | Double, Float) => Value::Double(p.at::<f32>(DATA).get()?.into()),
        (Float | Double, Double) => Value::Double(p.at::<f64>(DATA).get()?),
        (Point, Point) => Value::Point(doubles(p)?),
        (Vector, Vector) => Value::Vector(doubles(p)?),
        (Matrix, Matrix) => {
            let m = doubles(p)?;
            Value::Matrix(if row_major { transpose(m) } else { m })
        }
        (Plane, Plane) => Value::Plane(doubles(p)?),
        (Box, Box) => Value::Box(doubles(p)?),
        (Frustum, Frustum) => Value::Frustum(doubles(p)?),
        (String | Cstr, String | Cstr) => {
            let text = p.at::<*mut u8>(DATA).get()?;
            // SAFETY: a `string_t` holds a NUL-terminated string or null.
            let text = unsafe { Ptr::new(text) }.string().unwrap_or_default();
            Value::Str(std::string::String::from_utf8_lossy(&text).into_owned())
        }
        _ => return None,
    })
}

/// The pointer in a `value_t` of type `ty`. `None` for null and for other
/// types.
pub fn pointer(p: Ptr<CValue>, ty: ValueType) -> Option<*const c_void> {
    (p.at::<i32>(0).get()? == ty as i32).then_some(())?;
    let data = p.at::<*const c_void>(DATA).get()?;
    (!data.is_null()).then_some(data)
}

/// The number of elements of an `imagearray_t`.
pub fn length(p: Ptr<CValue>) -> u32 {
    let n = p.at::<usize>(LENGTH).get().unwrap_or(0);
    u32::try_from(n).unwrap_or(0)
}

/// Fills an app's `value_t`. Strings go to the buffer it brought: `length`
/// is its size on entry and the size used on return, both with the NUL.
/// Returns a NavLib result code.
pub fn store(p: Ptr<CValue>, value: &Value, row_major: bool) -> i32 {
    let kind = |t: ValueType| p.at::<i32>(0).set(t as i32);
    let doubles = |t: ValueType, d: &[f64]| {
        kind(t);
        p.at::<f64>(DATA).set_all(d);
    };
    match value {
        Value::Bool(b) => {
            kind(ValueType::Bool);
            p.at::<i32>(DATA).set((*b).into());
        }
        Value::Long(l) => {
            kind(ValueType::Long);
            p.at::<i32>(DATA).set(*l);
        }
        Value::Double(d) => doubles(ValueType::Double, &[*d]),
        Value::Point(d) => doubles(ValueType::Point, d),
        Value::Vector(d) => doubles(ValueType::Vector, d),
        Value::Matrix(m) => {
            let m = if row_major { transpose(*m) } else { *m };
            doubles(ValueType::Matrix, &m);
        }
        Value::Plane(d) => doubles(ValueType::Plane, d),
        Value::Box(d) => doubles(ValueType::Box, d),
        Value::Frustum(d) => doubles(ValueType::Frustum, d),
        Value::Str(s) => {
            let buffer = p.at::<*mut u8>(DATA).get().unwrap_or(std::ptr::null_mut());
            let room = p.at::<usize>(LENGTH).get().unwrap_or(0);
            let text: Vec<u8> = s.bytes().chain([0]).collect();
            p.at::<usize>(LENGTH).set(text.len());
            if buffer.is_null() || room < text.len() {
                return result_code(errc::INSUFFICIENT_BUFFER);
            }
            // SAFETY: the app's buffer has `room` bytes.
            unsafe { Ptr::new(buffer) }.set_all(&text);
        }
    }
    0
}

/// A property name argument.
pub fn name_arg(name: Ptr<u8>) -> Option<&'static Property> {
    find(&name.string()?)
}

/// An app name argument.
pub fn text_arg(text: Ptr<u8>) -> Option<String> {
    let mut bytes = text.string()?;
    bytes.push(0);
    Some(
        CStr::from_bytes_with_nul(&bytes)
            .ok()?
            .to_string_lossy()
            .into_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty() -> CValue {
        CValue {
            kind: 0,
            data: [0; 16],
        }
    }

    #[test]
    fn layouts() {
        assert_eq!(size_of::<CValue>(), 136);
        assert_eq!(DATA, 8);
        assert_eq!(size_of::<CreateOptions>(), 12);
        let p = size_of::<usize>();
        assert_eq!(size_of::<CAccessor>(), if p == 8 { 32 } else { 24 });
    }

    #[test]
    fn matrices_and_strings() {
        let mut v = empty();
        // SAFETY: a live local.
        let p = unsafe { Ptr::new(&raw mut v) };
        let m = Value::Matrix(std::array::from_fn(|i| i as f64));
        assert_eq!(store(p, &m, true), 0);
        assert_eq!(p.at::<f64>(DATA + 8).get(), Some(4.0));
        assert_eq!(read(p, ValueType::Matrix, true), Some(m));
        assert_eq!(read(p, ValueType::Box, false), None);

        let mut buffer = [0u8; 4];
        p.at::<*mut u8>(DATA).set(buffer.as_mut_ptr());
        p.at::<usize>(LENGTH).set(3);
        let s = Value::Str("abc".into());
        assert_ne!(store(p, &s, false), 0);
        assert_eq!(p.at::<usize>(LENGTH).get(), Some(4));
        assert_eq!(store(p, &s, false), 0);
        p.at::<i32>(0).set(ValueType::Cstr as i32);
        assert_eq!(read(p, ValueType::String, false), Some(s));
    }
}
