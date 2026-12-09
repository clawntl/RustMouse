//! 3Dconnexion virtual keys (`V3DK_*`).
//!
//! Provenance: enum `e3dmouse_virtual_key` from the 3DxWare SDK header
//! `virtualkeys.hpp`. Values were transcribed from memory of that header and
//! cross-checked against the SpaceMouse Pro button layout used by open-source
//! drivers; verify against the SDK header (or `siappdll` 4.3.26171.3006) before
//! relying on them on the wire.

use crate::devices::{ButtonMap, Model};

/// A 3Dconnexion virtual key. The discriminant is the stock `V3DK_*` value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
#[allow(missing_docs)]
pub enum VirtualKey {
    Menu = 1,
    Fit = 2,
    Top = 3,
    Left = 4,
    Right = 5,
    Front = 6,
    Bottom = 7,
    Back = 8,
    RollCw = 9,
    RollCcw = 10,
    Iso1 = 11,
    Iso2 = 12,
    K1 = 13,
    K2 = 14,
    K3 = 15,
    K4 = 16,
    K5 = 17,
    K6 = 18,
    K7 = 19,
    K8 = 20,
    K9 = 21,
    K10 = 22,
    Esc = 23,
    Alt = 24,
    Shift = 25,
    Ctrl = 26,
    Rotate = 27,
    PanZoom = 28,
    Dominant = 29,
    Plus = 30,
    Minus = 31,
}

impl VirtualKey {
    /// All keys in value order.
    pub const ALL: [VirtualKey; 31] = {
        use VirtualKey::*;
        [
            Menu, Fit, Top, Left, Right, Front, Bottom, Back, RollCw, RollCcw, Iso1, Iso2, K1, K2,
            K3, K4, K5, K6, K7, K8, K9, K10, Esc, Alt, Shift, Ctrl, Rotate, PanZoom, Dominant,
            Plus, Minus,
        ]
    };

    /// Converts a stock `V3DK_*` value.
    pub fn from_u32(v: u32) -> Option<Self> {
        let i = usize::try_from(v.checked_sub(1)?).ok()?;
        Self::ALL.get(i).copied()
    }

    /// The stock `V3DK_*` value.
    pub fn value(self) -> u32 {
        self as u32
    }
}

/// Maps a HID button bit (0-based) of `model` to its virtual key.
///
/// On the SpaceMouse Pro only these bits are populated [inferred, to verify on
/// the device]: 0 Menu, 1 Fit, 2 T, 4 R, 5 F, 8 Roll, 12-15 keys 1-4,
/// 22 Esc, 23 Alt, 24 Shift, 25 Ctrl, 26 Rotate.
pub fn button_to_vkey(model: &Model, bit: u32) -> Option<VirtualKey> {
    match model.buttons {
        ButtonMap::VirtualKeyPlusOne => VirtualKey::from_u32(bit.checked_add(1)?),
        ButtonMap::Unknown => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::lookup;

    #[test]
    fn roundtrip() {
        for (i, k) in VirtualKey::ALL.iter().enumerate() {
            assert_eq!(k.value() as usize, i + 1);
            assert_eq!(VirtualKey::from_u32(k.value()), Some(*k));
        }
        assert_eq!(VirtualKey::from_u32(0), None);
        assert_eq!(VirtualKey::from_u32(32), None);
    }

    #[test]
    fn spacemouse_pro_layout() {
        let pro = lookup(0x046D, 0xC62B).unwrap();
        assert_eq!(button_to_vkey(pro, 0), Some(VirtualKey::Menu));
        assert_eq!(button_to_vkey(pro, 1), Some(VirtualKey::Fit));
        assert_eq!(button_to_vkey(pro, 2), Some(VirtualKey::Top));
        assert_eq!(button_to_vkey(pro, 4), Some(VirtualKey::Right));
        assert_eq!(button_to_vkey(pro, 5), Some(VirtualKey::Front));
        assert_eq!(button_to_vkey(pro, 8), Some(VirtualKey::RollCw));
        assert_eq!(button_to_vkey(pro, 12), Some(VirtualKey::K1));
        assert_eq!(button_to_vkey(pro, 15), Some(VirtualKey::K4));
        assert_eq!(button_to_vkey(pro, 22), Some(VirtualKey::Esc));
        assert_eq!(button_to_vkey(pro, 25), Some(VirtualKey::Ctrl));
        assert_eq!(button_to_vkey(pro, 26), Some(VirtualKey::Rotate));
        assert_eq!(button_to_vkey(pro, 40), None);
    }
}
