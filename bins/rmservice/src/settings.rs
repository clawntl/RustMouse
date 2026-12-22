//! The user's settings: speeds, and what keys and menu items do.
//!
//! `%APPDATA%\RustMouse\settings.json` holds only what differs from the
//! built-in profiles. The settings window writes it; the server reads it
//! again when it changes.

use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::{Path, PathBuf};

use rustmouse_hid::VirtualKey;
use serde::{Deserialize, Serialize};

use crate::profile::{self, Action, Menu, Profile};
use crate::shortcut;

/// Speeds are kept in this range.
pub const SPEED: std::ops::RangeInclusive<f32> = 0.1..=5.0;

/// The settings file.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// For every application without its own.
    pub speed: Speed,
    /// By [`app_name`].
    pub apps: BTreeMap<String, App>,
    /// The light of the device.
    #[serde(skip_serializing_if = "is_default")]
    pub light: Light,
    /// Of the settings window. The server does not use it.
    #[serde(skip_serializing_if = "is_default")]
    pub look: Look,
    /// Also of the window.
    #[serde(skip_serializing_if = "is_default")]
    pub updates: Updates,
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

/// Whether the device's light is on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Light {
    /// On, unless an application turns it off (SiSetLEDs).
    #[default]
    Applications,
    On,
    Off,
}

/// How the window looks for new versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Updates {
    /// Offer pre-releases as well.
    pub preview: bool,
    /// Look when the window opens.
    pub automatic: bool,
}

impl Default for Updates {
    fn default() -> Self {
        Self {
            preview: false,
            automatic: true,
        }
    }
}

/// Dark or light.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Look {
    /// Like Windows.
    #[default]
    System,
    Light,
    Dark,
}

/// How motion is changed on its way to applications.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Speed {
    pub overall: f32,
    /// Move X, Y, Z, then turn X, Y, Z, in the frame applications see.
    pub axes: [f32; 6],
    pub reversed: [bool; 6],
    /// Directions that do nothing.
    pub off: [bool; 6],
    /// Only the strongest direction counts.
    pub dominant: bool,
}

impl Default for Speed {
    fn default() -> Self {
        Self {
            overall: 1.0,
            axes: [1.0; 6],
            reversed: [false; 6],
            off: [false; 6],
            dominant: false,
        }
    }
}

impl Speed {
    /// The axes an application gets.
    pub fn apply(&self, axes: [i32; 6]) -> [i32; 6] {
        let limit = |v: f32| {
            if v.is_finite() {
                v.clamp(*SPEED.start(), *SPEED.end())
            } else {
                1.0
            }
        };
        let mut out = axes;
        for (i, v) in out.iter_mut().enumerate() {
            let sign = if self.reversed[i] { -1.0 } else { 1.0 };
            let factor = if self.off[i] { 0.0 } else { sign };
            let factor = factor * limit(self.overall) * limit(self.axes[i]);
            *v = (*v as f32 * factor).round() as i32;
        }
        if self.dominant {
            let top = (0..6).rev().max_by_key(|&i| out[i].unsigned_abs());
            for (i, v) in out.iter_mut().enumerate() {
                if Some(i) != top {
                    *v = 0;
                }
            }
        }
        out
    }
}

/// The settings of one application.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct App {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<Speed>,
    /// By button bank, then by [`key_name`].
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub buttons: BTreeMap<String, BTreeMap<String, Does>>,
    /// Of an application the user added.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program: Option<Program>,
}

/// A program as the settings window shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Program {
    /// For people.
    pub name: String,
    /// Where it was, for its icon.
    pub path: PathBuf,
}

/// What a key or a menu item does, as text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Does {
    Nothing,
    /// One of the application's commands, by its ID.
    Command(String),
    /// The same as this device key.
    Button(String),
    /// Shortcuts ([`shortcut`]).
    Keys(String),
    Menu(MenuText),
    /// Opens the settings window.
    Settings,
}

/// A radial menu, as text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MenuText {
    pub title: String,
    pub items: Vec<ItemText>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemText {
    pub label: String,
    pub does: Does,
}

/// Items a menu can have.
pub const MENU_ITEMS: std::ops::RangeInclusive<usize> = 2..=12;

impl From<Action> for Does {
    fn from(action: Action) -> Self {
        match action {
            Action::Nothing => Does::Nothing,
            Action::Command(id) => Does::Command(id.into()),
            Action::Key(key) => Does::Button(key_name(key)),
            Action::Keys(keys) => Does::Keys(shortcut::text(keys)),
            Action::Settings => Does::Settings,
            Action::Menu(menu) => Does::Menu(MenuText {
                title: menu.title.into(),
                items: menu
                    .items
                    .iter()
                    .map(|&(label, action)| ItemText {
                        label: label.into(),
                        does: action.into(),
                    })
                    .collect(),
            }),
        }
    }
}

impl Does {
    /// `None` if it makes no sense. The result lives as long as the program:
    /// a few kilobytes each time the user changes a button, in a program
    /// that exits when it is idle.
    pub fn action(&self) -> Option<Action> {
        Some(match self {
            Does::Nothing => Action::Nothing,
            Does::Command(id) if id.is_empty() => return None,
            Does::Command(id) => Action::Command(id.clone().leak()),
            // The keyboard keys are shortcuts, not device keys.
            Does::Button(name) => {
                Action::Key(key_by_name(name).filter(|&k| profile::keyboard_key(k).is_none())?)
            }
            Does::Keys(text) => Action::Keys(shortcut::parse(text)?.leak()),
            Does::Settings => Action::Settings,
            Does::Menu(menu) => Action::Menu(menu.menu()?),
        })
    }
}

impl MenuText {
    /// The menu, without the items that make no sense. Menus do not nest.
    pub fn menu(&self) -> Option<&'static Menu> {
        let item = |i: &ItemText| match i.does {
            Does::Menu(_) => None,
            ref does => Some((&*i.label.clone().leak(), does.action()?)),
        };
        let items: Vec<_> = self
            .items
            .iter()
            .filter_map(item)
            .take(*MENU_ITEMS.end())
            .collect();
        (!items.is_empty()).then(|| {
            &*Box::leak(Box::new(Menu {
                title: self.title.clone().leak(),
                items: items.leak(),
            }))
        })
    }
}

/// The name of a key in the file.
pub fn key_name(key: VirtualKey) -> String {
    format!("{key:?}")
}

fn key_by_name(name: &str) -> Option<VirtualKey> {
    VirtualKey::ALL.into_iter().find(|&k| key_name(k) == name)
}

/// The name an application has in the settings: that of its profile, or its
/// executable.
pub fn app_name(exe: &str, app: &str) -> String {
    match profile::find(exe, app) {
        Some(p) => p.title.into(),
        None => exe.to_ascii_lowercase(),
    }
}

/// `%APPDATA%\RustMouse\settings.json`.
pub fn path() -> Option<PathBuf> {
    let base = PathBuf::from(std::env::var_os("APPDATA")?);
    Some(base.join("RustMouse").join("settings.json"))
}

impl Settings {
    /// Reads the file. There is none before the first change.
    pub fn load(path: &Path) -> io::Result<Self> {
        match std::fs::read(path) {
            Ok(text) => Ok(serde_json::from_slice(&text)?),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(e),
        }
    }

    /// Writes the file. The server never sees half of it.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let new = path.with_extension("json.new");
        std::fs::write(&new, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(&new, path)
    }
}

/// The settings as the server uses them.
#[derive(Debug, Default)]
pub struct Active {
    settings: Settings,
    /// By application, bank and key.
    actions: HashMap<(String, String, VirtualKey), Action>,
}

impl Active {
    /// Takes over changed settings.
    pub fn update(&mut self, settings: Settings) {
        let buttons = |s: &Settings| -> Vec<_> {
            let app = |(name, a): (&String, &App)| (name.clone(), a.buttons.clone());
            s.apps.iter().map(app).collect()
        };
        // Moving a speed slider makes many changes; the actions stay.
        if buttons(&settings) != buttons(&self.settings) {
            self.actions.clear();
            for (app, a) in &settings.apps {
                for (bank, keys) in &a.buttons {
                    for (name, does) in keys {
                        let Some((key, action)) = key_by_name(name).zip(does.action()) else {
                            tracing::warn!(app, bank, name, ?does, "setting ignored");
                            continue;
                        };
                        let place = (app.clone(), bank.clone(), key);
                        self.actions.insert(place, action);
                    }
                }
            }
        }
        self.settings = settings;
    }

    /// How motion is changed for an application.
    pub fn speed(&self, app: &str) -> &Speed {
        let own = self.settings.apps.get(app).and_then(|a| a.speed.as_ref());
        own.unwrap_or(&self.settings.speed)
    }

    fn own(&self, app: &str, bank: &str, key: VirtualKey) -> Option<Action> {
        let place = (app.to_owned(), bank.to_owned(), key);
        self.actions.get(&place).copied()
    }

    /// What the user or the profile makes `key` do in an application while
    /// `bank` is active. `None` if it goes to the application as it is.
    pub fn action(
        &self,
        app: &str,
        profile: Option<&Profile>,
        bank: &str,
        key: VirtualKey,
    ) -> Option<Action> {
        [bank, ""].into_iter().find_map(|bank| {
            self.own(app, bank, key)
                .or_else(|| profile?.in_bank(bank, key))
        })
    }

    /// The same for an application that is not connected.
    pub fn unconnected(&self, exe: &str, key: VirtualKey) -> Option<Action> {
        let app = app_name(exe, "");
        match profile::find(exe, "") {
            Some(p) => self.action(&app, Some(p), "", key),
            None => self
                .own(&app, "", key)
                .or_else(|| self.own("", "", key))
                .or_else(|| profile::general(key)),
        }
    }

    /// Whether the user gave a keyboard key of the device another meaning.
    pub fn replaced(&self, app: &str, bank: &str, key: VirtualKey) -> bool {
        self.own(app, bank, key)
            .or_else(|| self.own(app, "", key))
            .is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use VirtualKey::{Esc, Fit, K1, K2, Menu as MenuKey};

    #[test]
    fn speeds() {
        let axes = [100, -200, 0, 7, 1, -350];
        assert_eq!(Speed::default().apply(axes), axes);
        let mut s = Speed {
            overall: 2.0,
            ..Speed::default()
        };
        s.axes[1] = 0.5;
        s.reversed[0] = true;
        s.off[3] = true;
        assert_eq!(s.apply(axes), [-200, -200, 0, 0, 2, -700]);
        s.dominant = true;
        assert_eq!(s.apply(axes), [0, 0, 0, 0, 0, -700]);
        s.overall = f32::NAN;
        assert_eq!(s.apply(axes)[5], -350);
    }

    /// Everything built in survives the way through the file.
    #[test]
    fn built_in_actions_there_and_back() {
        for (app, menu) in profile::menus() {
            let does = Does::from(Action::Menu(menu));
            let text = serde_json::to_string(&does).unwrap();
            let back: Does = serde_json::from_str(&text).unwrap();
            assert_eq!(back.action(), Some(Action::Menu(menu)), "{app}");
        }
    }

    #[test]
    fn user_before_profile() {
        let text = r#"{
            "speed": {"overall": 2},
            "apps": {
                "SolidWorks": {
                    "speed": {"dominant": true},
                    "buttons": {
                        "swDocPART": {"K2": "nothing", "Nonsense": "nothing", "K1": {"keys": "Foo"}},
                        "": {"Fit": {"keys": "F"}}
                    }
                },
                "notepad.exe": {"buttons": {"": {"K1": {"keys": "Ctrl+S"}}}},
                "": {"buttons": {"": {"K2": "settings", "Esc": "nothing"}}}
            }
        }"#;
        let mut a = Active::default();
        a.update(serde_json::from_str(text).unwrap());
        assert_eq!(a.speed("Onshape").overall, 2.0);
        assert_eq!(a.speed("SolidWorks").overall, 1.0);
        let p = profile::find("SLDWORKS.exe", "");
        let sw = |bank, key| a.action("SolidWorks", p, bank, key);
        assert_eq!(sw("swDocPART", K2), Some(Action::Nothing));
        // What makes no sense leaves the profile alone.
        assert_eq!(sw("swDocPART", K1), Some(Action::Command("APP_45")));
        assert!(matches!(sw("swDocPART", Fit), Some(Action::Keys(_))));
        assert!(matches!(sw("swDocDRAWING", K2), Some(Action::Menu(_))));
        assert!(matches!(
            a.unconnected("Notepad.exe", K1),
            Some(Action::Keys(_))
        ));
        assert_eq!(a.unconnected("notepad.exe", K2), Some(Action::Settings));
        assert!(matches!(
            a.unconnected("x.exe", MenuKey),
            Some(Action::Menu(_))
        ));
        assert!(a.unconnected("orca-slicer.exe", Fit).is_some());
        assert!(a.replaced("", "", Esc) && !a.replaced("SolidWorks", "", Esc));
        a.update(Settings::default());
        assert!(matches!(sw_menu(&a), Some(Action::Menu(_))));
    }

    fn sw_menu(a: &Active) -> Option<Action> {
        a.action(
            "SolidWorks",
            profile::find("SLDWORKS.exe", ""),
            "swDocPART",
            K2,
        )
    }

    #[test]
    fn file() {
        let folder = std::env::temp_dir().join(format!("rustmouse-{}", std::process::id()));
        let path = folder.join("settings.json");
        assert_eq!(Settings::load(&path).unwrap(), Settings::default());
        let mut s = Settings::default();
        s.speed.overall = 1.5;
        s.save(&path).unwrap();
        s.save(&path).unwrap();
        assert_eq!(Settings::load(&path).unwrap(), s);
        std::fs::write(&path, "{").unwrap();
        assert!(Settings::load(&path).is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
