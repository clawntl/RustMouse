//! Known 3Dconnexion devices.
//!
//! Provenance: VID/PID pairs and names from `3dxhid.inf`, 3DxWare 10.9.14 /
//! 3DxWinCore 17.9.14.3006 (build 26171), see docs/FINDINGS.md §9. The inf has
//! more entries than are listed here; the rest are added once the full list is
//! extracted (phase 0 follow-up).

/// Logitech vendor ID, used by the older 3Dconnexion devices.
pub const VID_LOGITECH: u16 = 0x046D;
/// 3Dconnexion vendor ID, used by the newer devices.
pub const VID_3DCONNEXION: u16 = 0x256F;

/// HID usage page and usage of the top-level collection a 3D mouse exposes:
/// Generic Desktop / Multi-axis Controller.
pub const USAGE_PAGE_GENERIC_DESKTOP: u16 = 0x01;
/// See [`USAGE_PAGE_GENERIC_DESKTOP`].
pub const USAGE_MULTI_AXIS_CONTROLLER: u16 = 0x08;

/// How a device maps its HID button bits to 3Dconnexion virtual keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonMap {
    /// HID button bit `n` is virtual key `n + 1` (SpaceMouse Pro family) [inferred].
    VirtualKeyPlusOne,
    /// Mapping not known yet: buttons are reported as plain HID bits only.
    Unknown,
}

/// A known device model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Model {
    /// USB vendor ID.
    pub vid: u16,
    /// USB product ID.
    pub pid: u16,
    /// Human-readable name.
    pub name: &'static str,
    /// Whether this PID is a wireless receiver rather than the device itself.
    pub receiver: bool,
    /// Button-bit to virtual-key mapping.
    pub buttons: ButtonMap,
}

const fn m(vid: u16, pid: u16, name: &'static str, receiver: bool, buttons: ButtonMap) -> Model {
    Model {
        vid,
        pid,
        name,
        receiver,
        buttons,
    }
}

use ButtonMap::{Unknown, VirtualKeyPlusOne};

/// Every model RustMouse currently recognises.
pub static MODELS: &[Model] = &[
    m(VID_LOGITECH, 0xC626, "SpaceNavigator", false, Unknown),
    m(
        VID_LOGITECH,
        0xC628,
        "SpaceNavigator for Notebooks",
        false,
        Unknown,
    ),
    m(VID_LOGITECH, 0xC629, "SpacePilot Pro", false, Unknown),
    m(
        VID_LOGITECH,
        0xC62B,
        "SpaceMouse Pro",
        false,
        VirtualKeyPlusOne,
    ),
    m(VID_3DCONNEXION, 0xC62C, "Lipari", false, Unknown),
    m(
        VID_3DCONNEXION,
        0xC62E,
        "SpaceMouse Wireless",
        false,
        Unknown,
    ),
    m(
        VID_3DCONNEXION,
        0xC62F,
        "SpaceMouse Wireless Receiver",
        true,
        Unknown,
    ),
    m(
        VID_3DCONNEXION,
        0xC631,
        "SpaceMouse Pro Wireless",
        false,
        VirtualKeyPlusOne,
    ),
    m(
        VID_3DCONNEXION,
        0xC632,
        "SpaceMouse Pro Wireless Receiver",
        true,
        VirtualKeyPlusOne,
    ),
    m(
        VID_3DCONNEXION,
        0xC633,
        "SpaceMouse Enterprise",
        false,
        Unknown,
    ),
    m(
        VID_3DCONNEXION,
        0xC635,
        "SpaceMouse Compact",
        false,
        Unknown,
    ),
    m(VID_3DCONNEXION, 0xC636, "SpaceMouse Module", false, Unknown),
    m(
        VID_3DCONNEXION,
        0xC638,
        "SpaceMouse Pro Wireless Bluetooth Edition",
        false,
        VirtualKeyPlusOne,
    ),
    m(
        VID_3DCONNEXION,
        0xC63A,
        "SpaceMouse Wireless Bluetooth Edition",
        false,
        Unknown,
    ),
];

/// Looks up a model by VID/PID.
pub fn lookup(vid: u16, pid: u16) -> Option<&'static Model> {
    MODELS.iter().find(|d| d.vid == vid && d.pid == pid)
}

/// Whether the vendor ID belongs to a vendor that has shipped 3D mice.
pub fn is_3d_mouse_vendor(vid: u16) -> bool {
    vid == VID_LOGITECH || vid == VID_3DCONNEXION
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_duplicate_ids() {
        for (i, a) in MODELS.iter().enumerate() {
            for b in &MODELS[i + 1..] {
                assert!((a.vid, a.pid) != (b.vid, b.pid), "duplicate {a:?}");
            }
        }
    }

    #[test]
    fn spacemouse_pro_is_known() {
        let d = lookup(0x046D, 0xC62B).unwrap();
        assert_eq!(d.name, "SpaceMouse Pro");
        assert_eq!(d.buttons, ButtonMap::VirtualKeyPlusOne);
        assert!(lookup(0x046D, 0xC52B).is_none());
    }
}
