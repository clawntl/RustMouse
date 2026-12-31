//! The user's settings: speeds, and what keys and menu items do.
//!
//! `%APPDATA%\Tidy3DMouse\settings.json` holds only what differs from the
//! built-in profiles. The settings window writes it; the server reads it
//! again when it changes.

use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use tidy3dmouse_hid::VirtualKey;
pub use tidy3dmouse_options::{SPEED, SolidWorks, Speed, path};

use crate::profile::{self, Action, Click, Menu, Motion, Profile};
use crate::shortcut;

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
    /// The server does not start with Windows (`startup`).
    #[serde(skip_serializing_if = "is_default")]
    pub manual_start: bool,
    /// Of the settings window. The server does not use it.
    #[serde(skip_serializing_if = "is_default")]
    pub look: Look,
    /// Also of the window.
    #[serde(skip_serializing_if = "is_default")]
    pub updates: Updates,
    /// Of our add-in in SolidWorks, which reads them itself.
    #[serde(skip_serializing_if = "is_default")]
    pub solidworks: SolidWorks,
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

/// How the window and the server look for new versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Updates {
    /// Offer pre-releases as well.
    pub preview: bool,
    /// Look when the window opens or the server starts, and every six hours.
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

/// The settings of one application.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct App {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub speed: Option<Speed>,
    /// By button bank, then by [`key_name`].
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub buttons: Buttons,
    /// The same for keys that are held for a moment.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub long: Buttons,
    /// And for keys pressed twice.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub double: Buttons,
    /// Of an application the user added.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub program: Option<Program>,
}

/// What keys do, by button bank and [`key_name`].
pub type Buttons = BTreeMap<String, BTreeMap<String, Does>>;

/// How a key is pressed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum Press {
    #[default]
    Short,
    Long,
    Double,
}

impl Press {
    pub const ALL: [Self; 3] = [Self::Short, Self::Long, Self::Double];
}

impl App {
    /// What the user set for a kind of press.
    pub fn of(&self, press: Press) -> &Buttons {
        match press {
            Press::Short => &self.buttons,
            Press::Long => &self.long,
            Press::Double => &self.double,
        }
    }

    pub fn of_mut(&mut self, press: Press) -> &mut Buttons {
        match press {
            Press::Short => &mut self.buttons,
            Press::Long => &mut self.long,
            Press::Double => &mut self.double,
        }
    }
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
    /// One of the application's commands, or a shortcut with a name
    /// ([`crate::tables`]), by its ID.
    Command(String),
    /// The same as this device key.
    Button(String),
    /// Shortcuts ([`shortcut`]).
    Keys(String),
    /// Text to type.
    Text(String),
    /// A program, a file, a folder or the address of a web page.
    Open(String),
    Click(Click),
    Motion(Motion),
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
    /// The name of its icon, if not the action's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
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
            Action::Text(text) => Does::Text(text.into()),
            Action::Launch(target) => Does::Open(target.into()),
            Action::Click(click) => Does::Click(click),
            Action::Motion(motion) => Does::Motion(motion),
            Action::Settings => Does::Settings,
            Action::Menu(menu) => Does::Menu(MenuText {
                title: menu.title.into(),
                items: menu
                    .items
                    .iter()
                    .enumerate()
                    .map(|(i, &(label, action))| ItemText {
                        label: label.into(),
                        does: action.into(),
                        icon: menu.icons.get(i).copied().flatten().map(Into::into),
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
            Does::Text(text) if text.is_empty() => return None,
            Does::Text(text) => Action::Text(text.clone().leak()),
            Does::Open(target) if target.trim().is_empty() => return None,
            Does::Open(target) => Action::Launch(target.trim().to_owned().leak()),
            Does::Click(click) => Action::Click(*click),
            Does::Motion(motion) => Action::Motion(*motion),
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
            ref does => {
                let icon = i.icon.clone().map(|name| &*name.leak());
                Some(((&*i.label.clone().leak(), does.action()?), icon))
            }
        };
        let (items, icons): (Vec<_>, Vec<_>) = self
            .items
            .iter()
            .filter_map(item)
            .take(*MENU_ITEMS.end())
            .unzip();
        let chosen = icons.iter().any(Option::is_some);
        (!items.is_empty()).then(|| {
            &*Box::leak(Box::new(Menu {
                title: self.title.clone().leak(),
                items: items.leak(),
                icons: if chosen { icons.leak() } else { &[] },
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

impl Settings {
    /// Reads the file. There is none before the first change.
    pub fn load(path: &Path) -> io::Result<Self> {
        tidy_store::read(path)
    }

    /// Writes the file. The server never sees half of it.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        tidy_store::write(path, self)
    }
}

/// Watches the settings file.
#[derive(Debug)]
pub struct SettingsFile {
    path: Option<PathBuf>,
    /// When it was last changed, and its size.
    seen: Option<(SystemTime, u64)>,
}

impl SettingsFile {
    /// Looks at this file; at nothing without one.
    pub fn new(path: Option<PathBuf>) -> Self {
        Self { path, seen: None }
    }

    /// The settings, if the file is another one than last time. A file that
    /// cannot be read changes nothing.
    pub fn changed(&mut self) -> Option<Settings> {
        let path = self.path.as_ref()?;
        let info = std::fs::metadata(path).ok();
        let now = info.and_then(|m| Some((m.modified().ok()?, m.len())));
        if now == std::mem::replace(&mut self.seen, now) {
            return None;
        }
        match Settings::load(path) {
            Ok(s) => {
                tracing::info!(path = %path.display(), "settings read");
                Some(s)
            }
            Err(e) => {
                tracing::error!(%e, path = %path.display(), "settings not read");
                None
            }
        }
    }

    /// Whether there was a file the last time.
    pub fn is_there(&self) -> bool {
        self.seen.is_some()
    }
}

/// The settings as the server uses them.
#[derive(Debug, Default)]
pub struct Active {
    settings: Settings,
    /// By application, bank, key and press.
    actions: HashMap<(String, String, VirtualKey, Press), Action>,
}

impl Active {
    /// Takes over changed settings.
    pub fn update(&mut self, settings: Settings) {
        let buttons = |s: &Settings| -> Vec<_> {
            let of = |a: &App| Press::ALL.map(|press| a.of(press).clone());
            let app = |(name, a): (&String, &App)| (name.clone(), of(a));
            s.apps.iter().map(app).collect()
        };
        // Moving a speed slider makes many changes; the actions stay.
        if buttons(&settings) != buttons(&self.settings) {
            self.actions.clear();
            for (app, a) in &settings.apps {
                let all = Press::ALL.into_iter();
                let all = all.flat_map(|p| a.of(p).iter().map(move |b| (p, b)));
                for (press, (bank, keys)) in all {
                    for (name, does) in keys {
                        let Some((key, action)) = key_by_name(name).zip(does.action()) else {
                            tracing::warn!(app, bank, name, ?does, "setting ignored");
                            continue;
                        };
                        let place = (app.clone(), bank.clone(), key, press);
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

    fn set(&self, app: &str, bank: &str, key: VirtualKey, press: Press) -> Option<Action> {
        let place = (app.to_owned(), bank.to_owned(), key, press);
        self.actions.get(&place).map(|a| a.typed())
    }

    fn own(&self, app: &str, bank: &str, key: VirtualKey) -> Option<Action> {
        self.set(app, bank, key, Press::Short)
    }

    /// What the user makes a long or double press of `key` do in an
    /// application while `bank` is active.
    pub fn extra(&self, app: &str, bank: &str, key: VirtualKey, press: Press) -> Option<Action> {
        let set = |bank| self.set(app, bank, key, press);
        set(bank).or_else(|| set(""))
    }

    /// The same for an application that is not connected.
    pub fn extra_unconnected(
        &self,
        exe: &str,
        bank: &str,
        key: VirtualKey,
        press: Press,
    ) -> Option<Action> {
        let own = self.extra(&app_name(exe, ""), bank, key, press);
        match profile::find(exe, "") {
            Some(_) => own,
            None => own.or_else(|| self.extra("", "", key, press)),
        }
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
                .map(Action::typed)
        })
    }

    /// The same for an application that is not connected.
    pub fn unconnected(&self, exe: &str, bank: &str, key: VirtualKey) -> Option<Action> {
        let app = app_name(exe, "");
        match profile::find(exe, "") {
            Some(p) => self.action(&app, Some(p), bank, key),
            None => self
                .own(&app, "", key)
                .or_else(|| self.own("", "", key))
                .or_else(|| profile::general(key))
                .map(Action::typed),
        }
    }

    /// Whether something else than the application itself may act on a key of
    /// the device in an application that is not connected.
    pub fn takes(&self, exe: &str, device: u16, key: VirtualKey) -> bool {
        let profile = profile::find(exe, "");
        if profile.is_some_and(|p| p.handles(device, key)) {
            return false;
        }
        let app = app_name(exe, "");
        let mut set = self.actions.keys();
        let banks = profile.map_or(&[][..], |p| p.banks);
        profile::keyboard_key(key).is_some()
            || self.unconnected(exe, "", key).is_some()
            || banks
                .iter()
                .any(|(_, keys)| keys.iter().any(|k| k.0 == key))
            || set.any(|(a, _, k, _)| *k == key && (*a == app || profile.is_none() && a.is_empty()))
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

    #[test]
    fn a_changed_settings_file_is_read_once() {
        let name = format!("tidy3dmouse-watch-{}.json", std::process::id());
        let path = std::env::temp_dir().join(name);
        let mut file = SettingsFile::new(Some(path.clone()));
        assert!(file.changed().is_none(), "there is none yet");
        let mut s = Settings::default();
        s.speed.overall = 2.0;
        s.save(&path).unwrap();
        assert_eq!(file.changed(), Some(s));
        assert!(file.changed().is_none());
        std::fs::write(&path, "{").unwrap();
        assert!(file.changed().is_none(), "the old ones stay");
        std::fs::remove_file(&path).unwrap();
        assert_eq!(file.changed(), Some(Settings::default()));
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
    fn every_action_there_and_back() {
        let text = r#"{"menu": {"title": "Mine", "items": [
            {"label": "a", "does": {"text": "Hello"}, "icon": "own:star"},
            {"label": "b", "does": {"open": " C:\\x.txt "}},
            {"label": "c", "does": {"click": "right"}},
            {"label": "d", "does": {"motion": "slower"}},
            {"label": "e", "does": {"command": "windows.copy"}},
            {"label": "f", "does": {"text": ""}}
        ]}}"#;
        let does: Does = serde_json::from_str(text).unwrap();
        let Some(Action::Menu(menu)) = does.action() else {
            panic!("no menu");
        };
        let actions: Vec<_> = menu.items.iter().map(|i| i.1).collect();
        assert_eq!(
            actions,
            [
                Action::Text("Hello"),
                Action::Launch(r"C:\x.txt"),
                Action::Click(Click::Right),
                Action::Motion(Motion::Slower),
                Action::Command("windows.copy"),
            ]
        );
        assert_eq!(menu.icons, [Some("own:star"), None, None, None, None]);
        assert!(matches!(actions[4].typed(), Action::Keys(_)));
        let back = Does::from(Action::Menu(menu));
        assert_eq!(back.action(), Some(Action::Menu(menu)));
    }

    #[test]
    // It has applications for Windows.
    #[cfg(windows)]
    fn user_before_profile() {
        use VirtualKey::{Esc, Fit, K1, K2, Menu as MenuKey};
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
            a.unconnected("Notepad.exe", "", K1),
            Some(Action::Keys(_))
        ));
        assert_eq!(a.unconnected("notepad.exe", "", K2), Some(Action::Settings));
        assert!(matches!(
            a.unconnected("x.exe", "", MenuKey),
            Some(Action::Menu(_))
        ));
        assert!(a.unconnected("orca-slicer.exe", "", Fit).is_some());
        assert!(a.replaced("", "", Esc) && !a.replaced("SolidWorks", "", Esc));
        a.update(Settings::default());
        let menu = a.action("SolidWorks", p, "swDocPART", K2);
        assert!(matches!(menu, Some(Action::Menu(_))));
    }

    #[test]
    fn file() {
        let folder = std::env::temp_dir().join(format!("tidy3dmouse-{}", std::process::id()));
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
