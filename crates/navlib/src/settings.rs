//! What the user can change about navigation in an app.
//!
//! The library publishes these under their names through `SiAppCfgSetValue`;
//! the settings program and the toggle buttons change them there.
//!
//! Provenance (TDxNavLib x64, SHA-256 `5f8361f7…5c40`): names and order from
//! its settings file, reading them back `0x18002e8c0`, the toggles
//! `0x18006f7f0`–`0x180070100`. What they do was measured with
//! `bins/tdxnavlib/examples/navprobe.rs`.

/// How the cap moves the view. (In orthographic views only
/// [`MotionModel::Examine`] differs from the rest.)
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MotionModel {
    /// The scene follows the cap and turns about the pivot.
    #[default]
    Examine,
    /// The camera follows the cap and turns about itself.
    FreeCamera,
    /// The same as [`MotionModel::FreeCamera`].
    Fly,
    /// A camera that stays level and flies horizontally.
    Helicopter,
    /// A helicopter that stays at eye level above the floor.
    Walk,
    /// The camera follows the cap and turns about the pivot.
    Orbit,
    /// The same as [`MotionModel::Orbit`].
    TargetCamera,
}

impl MotionModel {
    const ALL: [(&str, Self); 7] = [
        ("Examine", Self::Examine),
        ("FreeCamera", Self::FreeCamera),
        ("Fly", Self::Fly),
        ("Helicopter", Self::Helicopter),
        ("Walk", Self::Walk),
        ("Orbit", Self::Orbit),
        ("TargetCamera", Self::TargetCamera),
    ];

    /// The camera turns about itself, so there is no pivot. (Perspective
    /// views only.)
    pub(crate) fn at_the_eye(self) -> bool {
        matches!(self, Self::FreeCamera | Self::Fly) || self.level()
    }

    /// The camera is always level.
    pub(crate) fn level(self) -> bool {
        matches!(self, Self::Helicopter | Self::Walk)
    }
}

/// When the app shows the pivot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PivotVisibility {
    /// While the cap moves the view.
    #[default]
    Moving,
    /// Always.
    Shown,
    /// Never.
    Hidden,
}

impl PivotVisibility {
    const ALL: [(&str, Self); 3] = [
        ("ShowMovingPivot", Self::Moving),
        ("ShowPivot", Self::Shown),
        ("HidePivot", Self::Hidden),
    ];
}

/// The settings with their stock defaults.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Settings {
    /// `MotionModel`
    pub model: MotionModel,
    /// `AutoPivot`: the pivot is where the user looks, not always the
    /// model's centre.
    pub auto_pivot: bool,
    /// `PivotVisibility`
    pub pivot: PivotVisibility,
    /// `LockHorizon`: the cap does not roll the view.
    pub lock_horizon: bool,
    /// `SuspendInput`: the cap does nothing.
    pub suspended: bool,
    /// `LockTo3dviews`. No effect found.
    pub lock_to_3d: bool,
    /// `MoveObjects`: the cap moves the selection instead of the view.
    pub move_objects: bool,
    /// `AutokeyAnimation`. No effect found.
    pub autokey: bool,
    /// `SelectionFollower`: the selection's centre is the pivot.
    pub selection_pivot: bool,
    /// `FirstPersonEaseOut`, in ms. No effect found.
    pub ease_out: u32,
    /// `FloorQueryRate`. No effect found.
    pub floor_rate: u32,
    /// `LockSketchPlane`: the cap does not rotate a view that faces the
    /// construction plane.
    pub lock_plane: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            model: MotionModel::default(),
            auto_pivot: true,
            pivot: PivotVisibility::default(),
            lock_horizon: false,
            suspended: false,
            lock_to_3d: false,
            move_objects: false,
            autokey: false,
            selection_pivot: false,
            ease_out: 600,
            floor_rate: 1,
            lock_plane: true,
        }
    }
}

fn named<T: Copy + PartialEq>(all: &[(&'static str, T)], v: T) -> String {
    let name = all.iter().find(|(_, x)| *x == v).map_or("", |(n, _)| n);
    name.to_owned()
}

fn put<T: Copy>(place: &mut T, all: &[(&str, T)], name: &str) {
    if let Some((_, v)) = all.iter().find(|(n, _)| *n == name) {
        *place = *v;
    }
}

impl Settings {
    /// The names, in the order the stock library publishes them.
    pub const NAMES: [&str; 12] = [
        "MotionModel",
        "AutoPivot",
        "PivotVisibility",
        "LockHorizon",
        "SuspendInput",
        "LockTo3dviews",
        "MoveObjects",
        "AutokeyAnimation",
        "SelectionFollower",
        "FirstPersonEaseOut",
        "FloorQueryRate",
        "LockSketchPlane",
    ];

    fn switch(&mut self, name: &str) -> Option<&mut bool> {
        Some(match name {
            "AutoPivot" => &mut self.auto_pivot,
            "LockHorizon" => &mut self.lock_horizon,
            "SuspendInput" => &mut self.suspended,
            "LockTo3dviews" => &mut self.lock_to_3d,
            "MoveObjects" => &mut self.move_objects,
            "AutokeyAnimation" => &mut self.autokey,
            "SelectionFollower" => &mut self.selection_pivot,
            "LockSketchPlane" => &mut self.lock_plane,
            _ => return None,
        })
    }

    /// A setting as text; empty for unknown names.
    pub fn get(mut self, name: &str) -> String {
        match name {
            "MotionModel" => named(&MotionModel::ALL, self.model),
            "PivotVisibility" => named(&PivotVisibility::ALL, self.pivot),
            "FirstPersonEaseOut" => self.ease_out.to_string(),
            "FloorQueryRate" => self.floor_rate.to_string(),
            _ => self.switch(name).map(|b| b.to_string()).unwrap_or_default(),
        }
    }

    /// Changes a setting. Values that make no sense are ignored.
    pub fn set(&mut self, name: &str, value: &str) {
        let number = |place: &mut u32| *place = value.parse().unwrap_or(*place);
        match name {
            "MotionModel" => put(&mut self.model, &MotionModel::ALL, value),
            "PivotVisibility" => put(&mut self.pivot, &PivotVisibility::ALL, value),
            "FirstPersonEaseOut" => number(&mut self.ease_out),
            "FloorQueryRate" => number(&mut self.floor_rate),
            _ => {
                if let Some(b) = self.switch(name) {
                    *b = value == "true";
                }
            }
        }
    }

    /// The setting a `V3DCMD` changes, with its new value.
    pub fn toggled(self, function: u32) -> Option<(&'static str, String)> {
        let (name, value) = match function {
            0xA6 => ("MotionModel", "Examine"),
            0xA7 => ("MotionModel", "FreeCamera"),
            0xA8 => ("MotionModel", "TargetCamera"),
            0xA9 => ("MotionModel", "Helicopter"),
            0xAA => ("MotionModel", "Walk"),
            0xAC => ("LockHorizon", ""),
            0xAD => ("MoveObjects", ""),
            0xAE => ("SuspendInput", ""),
            _ => return None,
        };
        let value = match value {
            "" if self.get(name) == "true" => "false",
            "" => "true",
            v => v,
        };
        Some((name, value.to_owned()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text() {
        let mut s = Settings::default();
        let all: Vec<_> = Settings::NAMES.iter().map(|n| s.get(n)).collect();
        let stock = "Examine true ShowMovingPivot false false false false false false 600 1 true";
        assert_eq!(all.join(" "), stock);
        for (name, value) in [
            ("MotionModel", "Walk"),
            ("PivotVisibility", "HidePivot"),
            ("AutoPivot", "false"),
            ("FirstPersonEaseOut", "10"),
        ] {
            s.set(name, value);
            assert_eq!(s.get(name), value);
        }
        s.set("MotionModel", "Swim");
        s.set("FloorQueryRate", "often");
        s.set("Nonsense", "true");
        assert_eq!(s.model, MotionModel::Walk);
        assert_eq!(s.floor_rate, 1);
        assert_eq!(s.get("Nonsense"), "");
    }

    #[test]
    fn toggles() {
        let mut s = Settings::default();
        assert_eq!(s.toggled(0xAC), Some(("LockHorizon", "true".into())));
        s.lock_horizon = true;
        assert_eq!(s.toggled(0xAC), Some(("LockHorizon", "false".into())));
        assert_eq!(s.toggled(0xA7), Some(("MotionModel", "FreeCamera".into())));
        assert_eq!(s.toggled(0x02), None);
    }
}
