//! NavLib property vocabulary, shared by the C API (`TDxNavLib.dll`:
//! `NlCreate`, `NlReadValue`, `NlWriteValue`, client accessors) and the
//! browser bridge (`self:read` / `self:update`, see [`crate::navlib`]).
//!
//! Provenance: the 3Dconnexion NavLib SDK headers `navlib.h` (property names
//! and the `propertyDescription` table) and `navlib_types.h`
//! (`propertyType_t`, `value_t`, `navlib_errc`), as bundled in KiCad's
//! `thirdparty/3dxware_sdk/inc/navlib` (© 2014-2021 3Dconnexion; fetched
//! 2026-12-09). Wire facts marked [trace] come from the KiCad capture
//! (`tests/traces/kicad.navlib`, stock TDxNavLib 0.9.26171.3006).

/// `propertyType_t`: the `type` field of `value_t`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(i32)]
pub enum ValueType {
    /// `auto_type`.
    Auto = -2,
    /// `unknown_type`.
    Unknown = -1,
    /// `void*`.
    VoidPtr = 0,
    /// `bool_t` (u32).
    Bool,
    /// `long` (i32 on Windows).
    Long,
    /// `float`.
    Float,
    /// `double`.
    Double,
    /// `point_t`: 3 doubles.
    Point,
    /// `vector_t`: 3 doubles.
    Vector,
    /// `matrix_t`: 16 doubles.
    Matrix,
    /// `string_t`: `{char* p; size_t length}`.
    String,
    /// `const SiActionNodeEx_t*`.
    ActionNodeExPtr,
    /// `plane_t`: 4 doubles.
    Plane,
    /// `box_t`: 6 doubles (min xyz, max xyz).
    Box,
    /// `frustum_t`: 6 doubles.
    Frustum,
    /// `cstr_t`: `{const char* p; size_t length}`.
    Cstr,
    /// `imagearray_t`: `{const SiImage_t* p; size_t count}`.
    ImageArray,
}

impl ValueType {
    /// From the wire code.
    pub fn from_code(code: i32) -> Option<Self> {
        use ValueType::*;
        Some(match code {
            -2 => Auto,
            -1 => Unknown,
            0 => VoidPtr,
            1 => Bool,
            2 => Long,
            3 => Float,
            4 => Double,
            5 => Point,
            6 => Vector,
            7 => Matrix,
            8 => String,
            9 => ActionNodeExPtr,
            10 => Plane,
            11 => Box,
            12 => Frustum,
            13 => Cstr,
            14 => ImageArray,
            _ => return None,
        })
    }

    /// Number of doubles in the union for the geometric types.
    pub fn doubles(self) -> Option<usize> {
        match self {
            Self::Point | Self::Vector => Some(3),
            Self::Plane => Some(4),
            Self::Box | Self::Frustum => Some(6),
            Self::Matrix => Some(16),
            _ => None,
        }
    }

    /// Whether a value of type `self` is accepted where the table says
    /// `declared`. Stock fills string properties with `cstr_t` and
    /// `hit.aperture` (declared float) with a double [trace].
    pub fn compatible_with(self, declared: ValueType) -> bool {
        self == declared
            || matches!(
                (declared, self),
                (Self::String, Self::Cstr) | (Self::Float, Self::Double)
            )
    }
}

/// `propertyAccess_t`, from the navigation library's point of view: `Read`
/// means navlib reads the property from the client (the client's accessor
/// `fnGet`), `Write` means navlib writes it (`fnSet`). `None` properties are
/// pushed by the client with `NlWriteValue`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Access {
    /// `eno_access`.
    None,
    /// `ewrite_access`.
    Write,
    /// `eread_access`.
    Read,
    /// `eread_write_access`.
    ReadWrite,
}

impl Access {
    /// navlib may call the client's getter.
    pub fn navlib_reads(self) -> bool {
        matches!(self, Self::Read | Self::ReadWrite)
    }
    /// navlib may call the client's setter.
    pub fn navlib_writes(self) -> bool {
        matches!(self, Self::Write | Self::ReadWrite)
    }
}

/// One row of `propertyDescription[]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Property {
    /// Name on the wire, e.g. `view.affine`.
    pub name: &'static str,
    /// Declared value type.
    pub ty: ValueType,
    /// Declared access.
    pub access: Access,
}

const fn p(name: &'static str, ty: ValueType, access: Access) -> Property {
    Property { name, ty, access }
}

/// `propertyDescription[]` from `navlib.h`, in SDK order.
pub const PROPERTIES: &[Property] = {
    use Access::*;
    use ValueType::*;
    &[
        p("active", Bool, None),
        p("focus", Bool, None),
        p("motion", Bool, Write),
        p("coordinateSystem", Matrix, Read),
        p("device.present", Bool, None),
        p("events.keyPress", Long, Write),
        p("events.keyRelease", Long, Write),
        p("transaction", Long, Write),
        p("frame.time", Double, Read),
        p("frame.timingSource", Long, Read),
        p("view.affine", Matrix, ReadWrite),
        p("view.constructionPlane", Plane, Read),
        p("view.extents", Box, ReadWrite),
        p("view.fov", Float, ReadWrite),
        p("view.frustum", Frustum, Read),
        p("view.perspective", Bool, Read),
        p("view.rotatable", Bool, Read),
        p("view.target", Point, Read),
        p("views.front", Matrix, Read),
        p("pivot.position", Point, ReadWrite),
        p("pivot.user", Bool, None),
        p("pivot.visible", Bool, Write),
        p("hit.lookfrom", Point, Write),
        p("hit.direction", Vector, Write),
        p("hit.aperture", Float, Write),
        p("hit.lookat", Point, Read),
        p("hit.selectionOnly", Bool, Write),
        p("selection.affine", Matrix, ReadWrite),
        p("selection.empty", Bool, Read),
        p("selection.extents", Box, Read),
        p("model.extents", Box, Read),
        p("pointer.position", Point, Read),
        p("commands.tree", ActionNodeExPtr, None),
        p("commands.activeSet", String, None),
        p("commands.activeCommand", String, Write),
        p("images", ImageArray, None),
        p("settings", String, None),
        p("settings.changed", Long, Write),
    ]
};

/// Look up a property by name.
pub fn property(name: &str) -> Option<&'static Property> {
    PROPERTIES.iter().find(|p| p.name == name)
}

/// `make_result_code`: `0x80000000 | FACILITY_NAVLIB << 16 | errc`.
pub const FACILITY_NAVLIB: u32 = 4;

/// `navlib_errc_t` values (MSVC errno numbers where the SDK uses them).
pub mod errc {
    /// `error` = EIO.
    pub const ERROR: u32 = 5;
    /// `already_connected` = EISCONN.
    pub const ALREADY_CONNECTED: u32 = 113;
    /// `function_not_supported` = ENOSYS.
    pub const FUNCTION_NOT_SUPPORTED: u32 = 40;
    /// `invalid_argument` = EINVAL.
    pub const INVALID_ARGUMENT: u32 = 22;
    /// `no_data_available` = ENODATA.
    pub const NO_DATA_AVAILABLE: u32 = 120;
    /// `not_enough_memory` = ENOMEM.
    pub const NOT_ENOUGH_MEMORY: u32 = 12;
    /// `insufficient_buffer` = ENOBUFS.
    pub const INSUFFICIENT_BUFFER: u32 = 119;
    /// `invalid_operation` = EPERM.
    pub const INVALID_OPERATION: u32 = 1;
    /// `permission_denied` = EACCES.
    pub const PERMISSION_DENIED: u32 = 13;
    /// `property_not_found`.
    pub const PROPERTY_NOT_FOUND: u32 = 0x201;
    /// `invalid_function`.
    pub const INVALID_FUNCTION: u32 = 0x202;
}

/// `make_result_code(errc)` as the `long` the API returns.
pub const fn result_code(errc: u32) -> i32 {
    (0x8000_0000 | (FACILITY_NAVLIB << 16) | (errc & 0xFFFF)) as i32
}

/// The errc inside a navlib result code, if it is one.
pub fn errc_of(code: i32) -> Option<u32> {
    let c = code as u32;
    (c & 0xFFFF_0000 == 0x8000_0000 | (FACILITY_NAVLIB << 16)).then_some(c & 0xFFFF)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_consistent() {
        for (i, p) in PROPERTIES.iter().enumerate() {
            assert!(
                PROPERTIES[..i].iter().all(|q| q.name != p.name),
                "{}",
                p.name
            );
            assert_eq!(ValueType::from_code(p.ty as i32), Some(p.ty));
        }
        assert_eq!(result_code(errc::NO_DATA_AVAILABLE), 0x8004_0078_u32 as i32);
        assert_eq!(errc_of(-2147221503), Some(errc::INVALID_OPERATION));
    }
}
