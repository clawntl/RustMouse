//! What the settings window tells the driver for Linux.
//!
//! That driver runs as a user of its own and cannot read anybody's files, so
//! the window sends it its part of the settings over its socket
//! (`docs/spec/spnav.md` §4). Applications have the names that they have in
//! the settings.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::Speed;

/// The part of a user's settings that the driver needs.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Driver {
    /// For every application without its own.
    pub speed: Speed,
    /// By [`app_name`].
    pub apps: BTreeMap<String, Speed>,
    /// The device's light stays off.
    pub dark: bool,
}

impl Driver {
    /// How motion is changed for an application.
    pub fn speed(&self, app: &str) -> &Speed {
        self.apps.get(app).unwrap_or(&self.speed)
    }
}

/// The keys of the device that Tidy3DMouse's program in the user's session acts
/// on, so that the driver does not give them to the applications as well: by
/// their numbers (`tidy3dmouse_hid::VirtualKey`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Keys {
    /// By [`app_name`].
    pub apps: BTreeMap<String, Vec<u32>>,
    /// For the other applications.
    pub others: Vec<u32>,
}

impl Keys {
    /// Whether an application does not get a key.
    pub fn has(&self, app: &str, key: u32) -> bool {
        self.apps.get(app).unwrap_or(&self.others).contains(&key)
    }
}

/// Applications for Linux that use the driver, and the programs they consist
/// of, the main one first. From their packages in Debian and Arch, 2026-12-23;
/// not tried.
pub const APPS: [(&str, &[&str]); 4] = [
    ("Blender", &["blender"]),
    (
        "FreeCAD",
        &["freecad", "freecad-python3", "freecad-daily", "freecad-git"],
    ),
    (
        "KiCad",
        &["kicad", "pcbnew", "eeschema", "gerbview", "cvpcb"],
    ),
    ("SolidCraft", &["solidcraft"]),
];

/// The name an application has in the settings, by its program's.
pub fn app_name(program: &str) -> String {
    let program = program.to_lowercase();
    let app = APPS.iter().find(|a| a.1.contains(&&*program));
    app.map_or(program, |a| a.0.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn applications() {
        assert_eq!(app_name("FreeCAD"), "FreeCAD");
        assert_eq!(app_name("pcbnew"), "KiCad");
        assert_eq!(app_name("Other-App"), "other-app");
        let own = Speed {
            overall: 2.0,
            ..Speed::default()
        };
        let driver = Driver {
            apps: [("KiCad".into(), own)].into(),
            ..Driver::default()
        };
        assert_eq!(driver.speed("KiCad").overall, 2.0);
        assert_eq!(driver.speed("Blender").overall, 1.0);
    }
}
