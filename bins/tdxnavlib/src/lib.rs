//! Drop-in `TDxNavLib.dll`: the Navigation Library's C API over
//! `rustmouse-navlib`.
//!
//! Exported names, ordinals and calling conventions are the stock DLL's
//! (`exports.txt`; all `__cdecl`). Provenance for behaviour is TDxNavLib x64
//! 0.9.26171.3006 (SHA-256 `5f8361f7…5c40`), 3DxWare 10.9.14, observed with
//! `examples/navprobe.rs`. `docs/spec/navlib.md` describes the API.

#![cfg(windows)]
// The output file name must match the stock DLL, so the crate name is not
// snake case, and neither are the exports.
#![allow(non_snake_case)]

mod config;
mod ffi;
mod instance;
mod navigation;
mod siapp;
mod window;

pub use ffi::{CAccessor, CValue, CreateOptions};
pub use instance::Client;
pub use navigation::{Navigation, find_property};
pub use rustmouse_capi::Ptr;
use rustmouse_navlib::Value;
use rustmouse_nl_proto::property::{Property, ValueType, errc, result_code};

use ffi::Accessors;
use instance::{Instance, Setup};

/// `nlOptions_t::nonqueued_messages`.
const NONQUEUED: u32 = 1;
/// `nlOptions_t::row_major_order`.
const ROW_MAJOR: u32 = 2;

type Outcome = Result<(), u32>;

/// Runs an export's body: panics and errors become NavLib result codes.
fn run(body: impl FnOnce() -> Outcome) -> i32 {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(body)) {
        Ok(Ok(())) => 0,
        Ok(Err(e)) => result_code(e),
        Err(_) => result_code(errc::ERROR),
    }
}

/// Creates a navigation instance.
#[unsafe(no_mangle)]
pub extern "C" fn NlCreate(
    handle: Ptr<u64>,
    app_name: Ptr<u8>,
    accessors: Ptr<CAccessor>,
    count: usize,
    options: Ptr<CreateOptions>,
) -> i32 {
    run(|| {
        if handle.is_null() || (accessors.is_null() && count != 0) {
            return Err(errc::INVALID_ARGUMENT);
        }
        let name = ffi::text_arg(app_name).ok_or(errc::INVALID_ARGUMENT)?;
        // Null options mean the defaults.
        let (multithreaded, options) = match options.at::<u32>(0).get() {
            Some(size) if size as usize >= size_of::<CreateOptions>() => {
                let o = options.get().ok_or(errc::INVALID_ARGUMENT)?;
                (o.multithreaded != 0, o.options)
            }
            _ => (false, 0),
        };
        let row_major = options & ROW_MAJOR != 0;
        let setup = Setup {
            name,
            client: Box::new(Accessors::new(&accessors.get_n(count), row_major)),
            multithreaded,
            row_major,
            nonqueued: options & NONQUEUED != 0,
        };
        handle.set(Instance::create(setup).ok_or(errc::ERROR)?);
        Ok(())
    })
}

/// Ends a navigation instance.
#[unsafe(no_mangle)]
pub extern "C" fn NlClose(handle: u64) -> i32 {
    run(|| {
        let i = instance::get(handle).ok_or(errc::INVALID_ARGUMENT)?;
        i.close();
        Ok(())
    })
}

/// The library's values: `(property, value)`, for properties nobody has
/// given a value yet (as the stock library returns them).
fn default_value(p: &Property) -> Option<Value> {
    const ZERO: [f64; 3] = [0.0; 3];
    Some(match p.name {
        "events.keyPress"
        | "events.keyRelease"
        | "transaction"
        | "commands.activeCommand"
        | "settings" => return None,
        "view.frustum" => {
            let (w, h) = (0.161_803_398_874_9, 0.1);
            Value::Frustum([-w, w, -h, h, 0.1, 1000.0])
        }
        "view.fov" => Value::Double(std::f64::consts::FRAC_PI_2),
        "model.unitsToMeters" => Value::Double(1.0),
        "model.floorPlane" => Value::Plane([0.0, 1.0, 0.0, 0.0]),
        "view.rotatable" | "selection.empty" => Value::Bool(true),
        "hit.lookat" => Value::Point([f64::NAN; 3]),
        "hit.direction" => Value::Vector([0.0, 0.0, -1.0]),
        _ => match p.ty {
            ValueType::Bool => Value::Bool(false),
            ValueType::Long => Value::Long(0),
            ValueType::Float | ValueType::Double => Value::Double(0.0),
            ValueType::Point => Value::Point(ZERO),
            ValueType::Vector => Value::Vector(ZERO),
            ValueType::Plane => Value::Plane([0.0; 4]),
            ValueType::Box => Value::Box([0.0; 6]),
            ValueType::Matrix => {
                Value::Matrix(std::array::from_fn(|i| f64::from(u8::from(i % 5 == 0))))
            }
            ValueType::String => Value::Str(String::new()),
            _ => return None,
        },
    })
}

/// Reads a property as the library knows it.
#[unsafe(no_mangle)]
pub extern "C" fn NlReadValue(handle: u64, name: Ptr<u8>, value: Ptr<CValue>) -> i32 {
    run(|| {
        let i = instance::get(handle).ok_or(errc::INVALID_ARGUMENT)?;
        let kind = value.at::<i32>(0).get().ok_or(errc::INVALID_ARGUMENT)?;
        let p = ffi::name_arg(name).ok_or(errc::PROPERTY_NOT_FOUND)?;
        let v = match p.name {
            "events.keyPress" | "events.keyRelease" | "transaction" | "settings" => None,
            _ => i.value(p).or_else(|| default_value(p)),
        }
        .ok_or(errc::PROPERTY_NOT_FOUND)?;
        // A caller that expects another shape would misread the answer.
        let wanted = ValueType::from_code(kind).unwrap_or(ValueType::Unknown);
        if wanted.doubles().is_some() && wanted.doubles() != p.ty.doubles() {
            return Err(errc::ERROR);
        }
        match ffi::store(value, &v, i.row_major()) {
            0 => Ok(()),
            code => Err(code as u32 & 0xFFFF),
        }
    })
}

/// Properties that only the library sets.
fn library_only(name: &str) -> bool {
    matches!(
        name,
        "events.keyPress"
            | "events.keyRelease"
            | "transaction"
            | "pivot.visible"
            | "device.present"
            | "settings"
    )
}

/// Tells the library a property's value, or that it changed.
#[unsafe(no_mangle)]
pub extern "C" fn NlWriteValue(handle: u64, name: Ptr<u8>, value: Ptr<CValue>) -> i32 {
    run(|| {
        let i = instance::get(handle).ok_or(errc::INVALID_ARGUMENT)?;
        let p = ffi::name_arg(name).ok_or(errc::PROPERTY_NOT_FOUND)?;
        match p.name {
            name if library_only(name) => return Err(errc::PROPERTY_NOT_FOUND),
            // The settings program shows the app's commands and icons.
            "commands.tree" => {
                let tree = ffi::pointer(value, p.ty).ok_or(errc::INVALID_ARGUMENT)?;
                // SAFETY: the app's `siActionNodeEx_t*`.
                unsafe { i.publish_actions(tree) };
                return Ok(());
            }
            "images" => {
                let list = ffi::pointer(value, p.ty).ok_or(errc::INVALID_ARGUMENT)?;
                let count = ffi::length(value);
                // SAFETY: the app's `imagearray_t`.
                unsafe { i.publish_images(list, count) };
                return Ok(());
            }
            _ => {}
        }
        let v = ffi::read(value, p.ty, i.row_major()).ok_or(errc::INVALID_ARGUMENT)?;
        i.written(p, v);
        Ok(())
    })
}

/// The type of a property, −1 (`unknown_type`) for unknown names.
#[unsafe(no_mangle)]
pub extern "C" fn NlGetType(name: Ptr<u8>) -> i32 {
    std::panic::catch_unwind(|| ffi::name_arg(name).map(|p| p.ty as i32))
        .ok()
        .flatten()
        .unwrap_or(ValueType::Unknown as i32)
}
