//! The navigation engine behind NavLib: it turns cap motion and view
//! commands into writes of the app's view properties.
//!
//! `TDxNavLib.dll` (the C API) and the browser bridge both drive it; they
//! differ only in how an app's properties are reached ([`App`]).
//!
//! The laws are the stock library's, TDxNavLib x64 0.9.26171.3006 (SHA-256
//! `5f8361f7…5c40`). They were read from the
//! binary (addresses in comments refer to it) and measured with
//! `bins/tdxnavlib/examples/navprobe.rs`. `docs/spec/navlib.md` §5 has them
//! in one place.

#![forbid(unsafe_code)]

mod engine;
mod math;
mod settings;

pub use engine::{Engine, v3dcmd};
pub use math::{Aabb, Pose, Rot, Vec3};
pub use settings::{MotionModel, PivotVisibility, Settings};

/// A property value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    /// `bool_t`.
    Bool(bool),
    /// `long`.
    Long(i32),
    /// `double` (and `float`).
    Double(f64),
    /// `point_t`.
    Point(Vec3),
    /// `vector_t`.
    Vector(Vec3),
    /// `matrix_t`, one axis after the other, the translation last.
    Matrix([f64; 16]),
    /// `plane_t`: normal and distance.
    Plane([f64; 4]),
    /// `box_t`: minimum and maximum corner.
    Box([f64; 6]),
    /// `frustum_t`: left, right, bottom, top, near, far.
    Frustum([f64; 6]),
    /// `cstr_t` / `string_t`.
    Str(String),
}

/// The app being navigated.
///
/// Both calls run the app's own code, which may call back into the library;
/// whoever implements this must not hold a lock the library's entry points
/// take.
pub trait App {
    /// Asks the app for a property. `None` if it has none to give.
    fn get(&mut self, name: &'static str) -> Option<Value>;
    /// Sets a property of the app. Apps may refuse; the engine carries on.
    fn set(&mut self, name: &'static str, value: Value);
    /// Whether the app takes values for a property at all.
    fn settable(&self, name: &'static str) -> bool;
}
