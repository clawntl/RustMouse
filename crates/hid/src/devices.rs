//! Known 3Dconnexion devices.
//!
//! Provenance: every VID/PID pair, USB interface and name below is taken from
//! `3DxWinCore\Drivers\3DxHID\Win64\3dxhid.inf` (DriverVer 04/28/2026,
//! 1.6.7.695; SHA-256 `75d78eb0e279048465959fd447dd3f652501941acfc7ca5c116ce70c3a2a0f75`),
//! shipped with 3DxWare 10.9.14 / 3DxWinCore 17.9.14.3006 (build 26171),
//! section `[3Dconnexion.Mfg.NTamd64.10.0...16299]` and its `[Strings]`.
//! Names are the inf's device descriptions without the "3Dconnexion " prefix;
//! the end-of-line comments are used where they are more specific (USB vs BT).
//! See docs/FINDINGS.md §9.
//!
//! The inf lists one hardware ID per HID collection the filter attaches to.
//! Several of them share a VID/PID (USB and Bluetooth variants, or the five
//! slots of a universal receiver); this table has one row per VID/PID.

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
    /// HID button bit `n` is virtual key `n + 1` (SpaceMouse Pro family).
    /// Observed on the SpaceMouse Pro, inferred for its wireless siblings.
    VirtualKeyPlusOne,
    /// Mapping not known yet: buttons are reported as plain HID bits only.
    Unknown,
}

/// What kind of product a VID/PID is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A 6-DoF 3D mouse (SpaceNavigator, SpaceMouse, SpacePilot, …).
    SpaceMouse,
    /// A wireless receiver dedicated to one 3D mouse; it forwards that
    /// device's reports.
    Receiver,
    /// A universal receiver with several device slots (one USB interface per
    /// slot, `MI_00`..`MI_04`); it may carry a 3D mouse.
    UniversalReceiver,
    /// A CadMouse (2D mouse). The stock filter attaches to it for button
    /// remapping; it has no multi-axis collection.
    CadMouse,
    /// Keyboard Pro with a built-in universal receiver on its other
    /// interfaces.
    Keyboard,
    /// Numpad Pro.
    Numpad,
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
    /// Product kind.
    pub kind: Kind,
    /// USB interface (`MI_xx`) the stock filter matches, when the device is
    /// composite and only one interface carries the 3Dconnexion collections.
    /// `None` when the inf matches the whole device or several interfaces.
    pub interface: Option<u8>,
    /// Whether the inf also matches this VID/PID over Bluetooth LE
    /// (`HID\{00001812-…}_Dev_VID&02256f_PID&xxxx`).
    pub bluetooth: bool,
    /// Button-bit to virtual-key mapping.
    pub buttons: ButtonMap,
}

impl Model {
    /// Whether this is a wireless receiver of any kind (including the
    /// Keyboard Pro's built-in one).
    pub fn is_receiver(&self) -> bool {
        matches!(
            self.kind,
            Kind::Receiver | Kind::UniversalReceiver | Kind::Keyboard
        )
    }

    /// Whether this device can deliver 6-DoF motion, either itself or through
    /// a paired device.
    pub fn may_carry_motion(&self) -> bool {
        matches!(self.kind, Kind::SpaceMouse) || self.is_receiver()
    }
}

use ButtonMap::{Unknown, VirtualKeyPlusOne};
use Kind::{CadMouse, Keyboard, Numpad, Receiver, SpaceMouse, UniversalReceiver};

struct Row(u16, u16, &'static str, Kind, Option<u8>, bool, ButtonMap);

const fn m(r: Row) -> Model {
    let Row(vid, pid, name, kind, interface, bluetooth, buttons) = r;
    Model {
        vid,
        pid,
        name,
        kind,
        interface,
        bluetooth,
        buttons,
    }
}

const L: u16 = VID_LOGITECH;
const C: u16 = VID_3DCONNEXION;

/// Every model in `3dxhid.inf`, in inf order.
#[rustfmt::skip]
pub static MODELS: &[Model] = &[
    // 3D mice and their receivers.
    m(Row(L, 0xC626, "SpaceNavigator", SpaceMouse, None, false, Unknown)),
    m(Row(L, 0xC628, "SpaceNavigator for Notebooks", SpaceMouse, None, false, Unknown)),
    m(Row(L, 0xC629, "SpacePilot Pro", SpaceMouse, Some(1), false, Unknown)),
    m(Row(L, 0xC62B, "SpaceMouse Pro", SpaceMouse, None, false, VirtualKeyPlusOne)),
    // "Lipari" and "Giotto" are internal code names; the inf gives no product name.
    m(Row(C, 0xC62C, "Lipari", SpaceMouse, None, false, Unknown)),
    m(Row(C, 0xC62E, "SpaceMouse Wireless", SpaceMouse, None, false, Unknown)),
    m(Row(C, 0xC62F, "SpaceMouse Wireless Receiver", Receiver, None, false, Unknown)),
    m(Row(C, 0xC631, "SpaceMouse Pro Wireless", SpaceMouse, None, false, VirtualKeyPlusOne)),
    m(Row(C, 0xC632, "SpaceMouse Pro Wireless Receiver", Receiver, None, false, VirtualKeyPlusOne)),
    m(Row(C, 0xC633, "SpaceMouse Enterprise", SpaceMouse, Some(1), false, Unknown)),
    // Matched as MI_01&Col01.
    m(Row(C, 0xC63C, "Giotto", SpaceMouse, Some(1), false, Unknown)),
    m(Row(C, 0xC635, "SpaceMouse Compact", SpaceMouse, None, false, Unknown)),
    m(Row(C, 0xC636, "SpaceMouse Module", SpaceMouse, None, false, Unknown)),
    m(Row(C, 0xC638, "SpaceMouse Pro Wireless Bluetooth Edition", SpaceMouse, None, true, VirtualKeyPlusOne)),
    m(Row(C, 0xC63A, "SpaceMouse Wireless Bluetooth Edition", SpaceMouse, None, true, Unknown)),
    // CadMouse family. Older firmware is matched on Col02, newer on MI_01
    // (C650 FW 1.06+, C651 FW 1.11+); the BLE variants on Col02.
    m(Row(C, 0xC650, "CadMouse", CadMouse, None, false, Unknown)),
    m(Row(C, 0xC651, "CadMouse Wireless", CadMouse, None, true, Unknown)),
    m(Row(C, 0xC652, "Universal Receiver", UniversalReceiver, None, false, Unknown)),
    m(Row(C, 0xC654, "CadMouse Pro Wireless", CadMouse, Some(1), true, Unknown)),
    m(Row(C, 0xC655, "CadMouse Compact", CadMouse, Some(1), false, Unknown)),
    m(Row(C, 0xC656, "CadMouse Pro", CadMouse, Some(1), false, Unknown)),
    m(Row(C, 0xC657, "CadMouse Pro Wireless Left", CadMouse, Some(1), true, Unknown)),
    // Keyboard Pro, first revision: MI_05 is the keyboard, MI_00..MI_04 are
    // receiver slots ("Wireless device on 3Dconnexion Keyboard Pro").
    m(Row(C, 0xC664, "Keyboard Pro", Keyboard, None, false, Unknown)),
    m(Row(C, 0xC665, "Numpad Pro", Numpad, None, true, Unknown)),
    m(Row(C, 0xC658, "CadMouse Compact Wireless", CadMouse, Some(1), true, Unknown)),
    // Keyboard Pro, second revision: MI_00 is the keyboard, MI_01..MI_05 are
    // receiver slots.
    m(Row(C, 0xC668, "Keyboard Pro", Keyboard, None, false, Unknown)),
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
    fn inf_row_count() {
        // 26 distinct VID/PIDs among the 49 hardware IDs in 3dxhid.inf 1.6.7.695.
        assert_eq!(MODELS.len(), 26);
    }

    #[test]
    fn spacemouse_pro_is_known() {
        let d = lookup(0x046D, 0xC62B).unwrap();
        assert_eq!(d.name, "SpaceMouse Pro");
        assert_eq!(d.kind, Kind::SpaceMouse);
        assert_eq!(d.buttons, ButtonMap::VirtualKeyPlusOne);
        assert!(lookup(0x046D, 0xC52B).is_none());
    }

    #[test]
    fn kinds() {
        assert!(lookup(0x256F, 0xC652).unwrap().is_receiver());
        assert!(lookup(0x256F, 0xC668).unwrap().may_carry_motion());
        assert!(!lookup(0x256F, 0xC650).unwrap().may_carry_motion());
        assert!(!lookup(0x256F, 0xC665).unwrap().may_carry_motion());
    }
}
