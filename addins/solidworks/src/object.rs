//! SolidWorks' objects, used by the names of their members (`IDispatch`), as
//! its macros use them. So the add-in needs nothing of SolidWorks to be built,
//! and works with every version that has these members.

use windows::Win32::System::Com::{
    DISPATCH_FLAGS, DISPATCH_METHOD, DISPATCH_PROPERTYGET, DISPATCH_PROPERTYPUT, DISPPARAMS,
    IDispatch, SAFEARRAY,
};
use windows::Win32::System::Ole::{
    DISPID_PROPERTYPUT, SafeArrayCreateVector, SafeArrayGetDim, SafeArrayGetElement,
    SafeArrayGetLBound, SafeArrayGetUBound, SafeArrayGetVartype, SafeArrayPutElement,
};
use windows::Win32::System::Variant::{
    VARENUM, VARIANT, VT_ARRAY, VT_BSTR, VT_DISPATCH, VT_I2, VT_I4, VT_R8, VT_VARIANT,
};
use windows::core::{Error, GUID, HSTRING, Interface, PCWSTR, Result};

const LOCALE_USER_DEFAULT: u32 = 0x400;
/// No list from SolidWorks is longer than this.
const LONGEST: i32 = 1 << 20;

/// An object of SolidWorks.
#[derive(Debug, Clone)]
pub struct Object(pub IDispatch);

impl From<&Object> for VARIANT {
    fn from(o: &Object) -> Self {
        o.0.clone().into()
    }
}

impl Object {
    fn invoke(&self, name: &str, flags: DISPATCH_FLAGS, mut args: Vec<VARIANT>) -> Result<VARIANT> {
        args.reverse();
        let wide = HSTRING::from(name);
        let names = [PCWSTR(wide.as_ptr())];
        let mut value = DISPID_PROPERTYPUT;
        let put = flags == DISPATCH_PROPERTYPUT;
        let params = DISPPARAMS {
            rgvarg: args.as_mut_ptr(),
            rgdispidNamedArgs: if put {
                &mut value
            } else {
                std::ptr::null_mut()
            },
            cArgs: args.len() as u32,
            cNamedArgs: u32::from(put),
        };
        let (mut id, mut result) = (0, VARIANT::default());
        let none = GUID::zeroed();
        // SAFETY: every pointer is to something that outlives the calls; the
        // arguments stay ours.
        let r = unsafe {
            self.0
                .GetIDsOfNames(&none, names.as_ptr(), 1, LOCALE_USER_DEFAULT, &mut id)
                .and_then(|()| {
                    self.0.Invoke(
                        id,
                        &none,
                        LOCALE_USER_DEFAULT,
                        flags,
                        &params,
                        Some(&mut result),
                        None,
                        None,
                    )
                })
        };
        r.map(|()| result)
    }

    /// Calls a method, or reads a property.
    pub fn call(&self, name: &str, args: Vec<VARIANT>) -> Result<VARIANT> {
        self.invoke(name, DISPATCH_METHOD | DISPATCH_PROPERTYGET, args)
    }

    /// The same without arguments, for its value.
    pub fn get<T>(&self, name: &str) -> Option<T>
    where
        T: for<'a> TryFrom<&'a VARIANT, Error = Error>,
    {
        T::try_from(&self.call(name, Vec::new()).ok()?).ok()
    }

    /// The same for a text.
    pub fn text(&self, name: &str) -> Option<String> {
        let v = self.call(name, Vec::new()).ok()?;
        if v.vt() != VT_BSTR {
            return None;
        }
        // SAFETY: a text by its type.
        let text = unsafe { &*v.Anonymous.Anonymous.Anonymous.bstrVal };
        Some(String::from_utf16_lossy(text))
    }

    /// An object from a method or property.
    pub fn object(&self, name: &str, args: Vec<VARIANT>) -> Option<Object> {
        object(&self.call(name, args).ok()?)
    }

    /// Several.
    pub fn objects(&self, name: &str, args: Vec<VARIANT>) -> Vec<Object> {
        let list = self.call(name, args).unwrap_or_default();
        elements(&list).iter().filter_map(object).collect()
    }

    /// Numbers from a method or property.
    pub fn numbers(&self, name: &str, args: Vec<VARIANT>) -> Option<Vec<f64>> {
        let numbers = numbers(&self.call(name, args).ok()?);
        (!numbers.is_empty()).then_some(numbers)
    }

    /// Sets a property.
    pub fn set(&self, name: &str, value: impl Into<VARIANT>) -> Result<()> {
        self.invoke(name, DISPATCH_PROPERTYPUT, vec![value.into()])
            .map(drop)
    }

    /// Calls a method that only does something.
    pub fn run(&self, name: &str) {
        let _ = self.call(name, Vec::new());
    }
}

fn object(v: &VARIANT) -> Option<Object> {
    IDispatch::try_from(v).ok().map(Object)
}

fn array(v: &VARIANT) -> Option<*const SAFEARRAY> {
    let kind = v.vt();
    if kind.0 & VT_ARRAY.0 == 0 {
        return None;
    }
    // SAFETY: an array by its type.
    let a = unsafe { v.Anonymous.Anonymous.Anonymous.parray };
    (!a.is_null()).then_some(a.cast_const())
}

/// The elements of an array of numbers, objects or VARIANTs.
fn elements(v: &VARIANT) -> Vec<VARIANT> {
    fn read<T: Default>(a: *const SAFEARRAY, i: i32) -> Option<T> {
        let mut value = T::default();
        // SAFETY: the element type is the array's (`one` below), the index is
        // within its bounds; an object or VARIANT is copied.
        unsafe { SafeArrayGetElement(a, &i, (&raw mut value).cast()) }.ok()?;
        Some(value)
    }
    let Some(a) = array(v) else {
        return Vec::new();
    };
    // SAFETY: a live array.
    let (kind, first, last) = unsafe {
        if SafeArrayGetDim(a) != 1 {
            return Vec::new();
        }
        let (Ok(kind), Ok(first), Ok(last)) = (
            SafeArrayGetVartype(a),
            SafeArrayGetLBound(a, 1),
            SafeArrayGetUBound(a, 1),
        ) else {
            return Vec::new();
        };
        (kind, first, last)
    };
    let one = |i: i32| -> Option<VARIANT> {
        Some(match kind {
            VT_R8 => read::<f64>(a, i)?.into(),
            VT_I4 => read::<i32>(a, i)?.into(),
            VT_I2 => i32::from(read::<i16>(a, i)?).into(),
            VT_VARIANT => read(a, i)?,
            VT_DISPATCH => read::<Option<IDispatch>>(a, i)??.into(),
            _ => return None,
        })
    };
    let last = last.min(first.saturating_add(LONGEST));
    (first..=last).filter_map(one).collect()
}

/// The numbers in an array; none if one is something else.
pub fn numbers(v: &VARIANT) -> Vec<f64> {
    let all = elements(v);
    let numbers: Option<Vec<f64>> = all.iter().map(|v| f64::try_from(v).ok()).collect();
    numbers.unwrap_or_default()
}

fn vector(kind: VARENUM, count: usize, fill: impl Fn(*const SAFEARRAY) -> Result<()>) -> VARIANT {
    let mut v = VARIANT::default();
    // SAFETY: a fresh array, owned by the VARIANT from here on.
    unsafe {
        let a = SafeArrayCreateVector(kind, 0, count as u32);
        if a.is_null() || fill(a).is_err() {
            return v;
        }
        let inner = &mut *v.Anonymous.Anonymous;
        inner.vt = VARENUM(VT_ARRAY.0 | kind.0);
        inner.Anonymous.parray = a;
    }
    v
}

/// An array of numbers.
pub fn from_numbers(numbers: &[f64]) -> VARIANT {
    vector(VT_R8, numbers.len(), |a| {
        for (i, n) in numbers.iter().enumerate() {
            // SAFETY: an index of this array and a number, as its type says.
            unsafe { SafeArrayPutElement(a, &(i as i32), (&raw const *n).cast()) }?;
        }
        Ok(())
    })
}

/// An array of objects.
pub fn from_objects(objects: &[Object]) -> VARIANT {
    vector(VT_DISPATCH, objects.len(), |a| {
        for (i, o) in objects.iter().enumerate() {
            // SAFETY: an index of this array and an object, which it copies.
            unsafe { SafeArrayPutElement(a, &(i as i32), o.0.as_raw()) }?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arrays() {
        let v = from_numbers(&[1.5, -2.0]);
        let back: Vec<f64> = elements(&v).iter().flat_map(f64::try_from).collect();
        assert_eq!(back, [1.5, -2.0]);
        assert!(elements(&VARIANT::from(3)).is_empty());
        assert!(elements(&from_objects(&[])).is_empty());
    }
}
