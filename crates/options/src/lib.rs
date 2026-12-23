//! What the user's settings file says for others than the server: for
//! RustMouse's own add-ins, and for the driver for Linux ([`driver`]).
//!
//! The settings window writes `settings.json` (`rmservice::settings`, of which
//! this is a part); an add-in, which runs inside another program, reads only
//! its own part with [`File`].

#![forbid(unsafe_code)]

pub mod driver;
mod speed;

use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
pub use speed::{SPEED, Speed};

/// The options of the SolidWorks add-in. The defaults are the stock add-in's
/// (docs/spec/solidworks.md §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SolidWorks {
    /// Choose the centre of rotation automatically; else it is the middle of
    /// the model.
    pub auto_centre: bool,
    /// Show the centre of rotation during a movement.
    pub show_centre: bool,
    /// Scroll a tree while the cursor is over it.
    pub scroll_trees: bool,
    /// In drawings, zoom with up/down and move with forward/back.
    pub swap_drawing: bool,
    /// In assemblies, move the selected component instead of the view.
    pub move_parts: bool,
    /// Let it move along the view's depth too.
    pub parts_depth: bool,
    /// Stop it at other parts.
    pub collisions: bool,
    /// A sound when it touches one.
    pub collision_sound: bool,
    /// Mate it with what it is brought to.
    pub smart_mates: bool,
}

impl Default for SolidWorks {
    fn default() -> Self {
        Self {
            auto_centre: true,
            show_centre: true,
            scroll_trees: true,
            swap_drawing: false,
            move_parts: false,
            parts_depth: false,
            collisions: false,
            collision_sound: true,
            smart_mates: false,
        }
    }
}

/// The parts of the settings file that are here.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct Options {
    /// The SolidWorks add-in's.
    pub solidworks: SolidWorks,
}

/// Where the user's settings are.
pub fn path() -> Option<PathBuf> {
    let folder = tidy_store::Folders::new("RustMouse").settings()?;
    Some(folder.join("settings.json"))
}

/// The settings file, read again when it has changed.
#[derive(Debug)]
pub struct File {
    path: Option<PathBuf>,
    written: Option<SystemTime>,
    options: Options,
}

impl File {
    /// The file at `path`, which need not exist.
    pub fn new(path: Option<PathBuf>) -> Self {
        Self {
            path,
            written: None,
            options: Options::default(),
        }
    }

    /// The options as they are now. A file that cannot be read changes
    /// nothing; one that is not there means the defaults.
    pub fn get(&mut self) -> Options {
        let time = |p: &Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        let written = self.path.as_deref().and_then(time);
        if written != self.written {
            self.written = written;
            match (&self.path, written) {
                (Some(path), Some(_)) => {
                    if let Ok(options) = tidy_store::read(path) {
                        self.options = options;
                    }
                }
                _ => self.options = Options::default(),
            }
        }
        self.options
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_its_own_part() {
        let text = r#"{"speed": {"overall": 2}, "solidworks": {"move_parts": true}}"#;
        let o: Options = serde_json::from_str(text).unwrap();
        let expect = SolidWorks {
            move_parts: true,
            ..Default::default()
        };
        assert_eq!(o.solidworks, expect);
    }

    #[test]
    fn read_again_when_changed() {
        let path = std::env::temp_dir().join(format!("rustmouse-options-{}", std::process::id()));
        let mut file = File::new(Some(path.clone()));
        assert_eq!(file.get(), Options::default());
        std::fs::write(&path, r#"{"solidworks": {"collisions": true}}"#).unwrap();
        assert!(file.get().solidworks.collisions);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(file.get(), Options::default());
    }
}
