//! The icon next to the clock and its panel: says which device is connected,
//! has the status light, the motion and the speed, opens the settings and ends
//! the server. It also looks for updates, says so once for each version, and
//! leaves installing them to the settings window. The icon, the look and the
//! updates are the kit's (`tidy-tray`, `tidy-ui`, `tidy-update`).

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tidy_store::Store;
use tidy_tray::Panel;
use tidy_ui::egui::{Align, Layout, ThemePreference, Ui};
use tidy_ui::{Glyph, More, Pressed, Row, Status, Tile};
use tidy_update_ui::update::{App, Wanted, Watch};

use crate::settings::{Light, Look, SPEED, Settings, Updates};

/// Width of the panel.
pub const WIDTH: f32 = 340.0;

/// The choices for the status light, named as in the settings window.
const LIGHTS: [(Light, &str); 3] = [
    (Light::Applications, "Automatic"),
    (Light::On, "On"),
    (Light::Off, "Off"),
];

/// What the user can choose besides what is set in the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chosen {
    Settings,
    /// The settings window, which asks about the update.
    Update,
    Quit,
}

/// What other threads tell the panel.
#[derive(Debug, Clone, Default)]
pub struct Shown {
    /// The device that is connected.
    pub device: Option<String>,
    /// The version that the user can update to.
    pub update: Option<String>,
}

/// The icon. It goes when this is dropped.
pub struct Tray {
    icon: Arc<tidy_tray::Tray>,
    shown: Arc<Mutex<Shown>>,
    /// Looks for updates.
    watch: Option<(Watch, Wanted)>,
}

impl Tray {
    /// `chosen` is called on another thread than this one.
    pub fn start(
        settings: Option<PathBuf>,
        chosen: impl Fn(Chosen) + Send + 'static,
    ) -> io::Result<Self> {
        let shown = Arc::<Mutex<Shown>>::default();
        let mut content = Content::new(settings);
        let shared = shown.clone();
        let icon = tidy_tray::Tray::start(&tip(&Shown::default()), WIDTH, move |ui, panel| {
            let shown = shared.lock().unwrap_or_else(PoisonError::into_inner);
            let shown = shown.clone();
            if let Some(c) = content.show(ui, panel, &shown) {
                chosen(c);
            }
        })?;
        Ok(Self {
            icon: Arc::new(icon),
            shown,
            watch: None,
        })
    }

    /// Says which device is connected. Cheap if that is still the same.
    pub fn show_device(&mut self, name: Option<&str>) {
        let mut shown = self.shown.lock().unwrap_or_else(PoisonError::into_inner);
        if shown.device.as_deref() == name {
            return;
        }
        shown.device = name.map(Into::into);
        self.icon.tip(&tip(&shown));
    }

    /// Looks for updates from now on, as the user wants it. `told` is the file
    /// with the version that the user was told about last.
    pub fn watch_updates(&mut self, wanted: Updates, told: Option<PathBuf>) {
        let wanted = Wanted {
            automatic: wanted.automatic,
            preview: wanted.preview,
        };
        if let Some((watch, now)) = &mut self.watch {
            if *now != wanted {
                watch.want(wanted);
                *now = wanted;
            }
            return;
        }
        // The program that installs them.
        let version = env!("CARGO_PKG_VERSION");
        let app = App::new("clawntl/Tidy3DMouse", "tidy3dmouse-settings", version);
        // Not to keep the icon when the program ends during a look.
        let (icon, shared) = (Arc::downgrade(&self.icon), self.shown.clone());
        let watch = Watch::start(app, wanted, move |release| {
            let version = release.map(|r| r.name());
            tracing::info!(?version, "update");
            let Some(icon) = icon.upgrade() else {
                return;
            };
            {
                let mut shown = shared.lock().unwrap_or_else(PoisonError::into_inner);
                shown.update.clone_from(&version);
                icon.tip(&tip(&shown));
            }
            // Not each time that Windows starts.
            if let Some(version) = version
                && told.as_deref().is_none_or(|file| is_new(file, &version))
            {
                let title = format!("Tidy3DMouse {version} is available");
                icon.notify(&title, "Click here to update.");
            }
        });
        self.watch = Some((watch, wanted));
    }
}

/// Whether the user has not been told about this version, and notes that this
/// is so now.
fn is_new(file: &Path, version: &str) -> bool {
    if std::fs::read_to_string(file).is_ok_and(|told| told == version) {
        return false;
    }
    if let Err(e) = tidy_store::write_bytes(file, version.as_bytes()) {
        tracing::warn!(%e, file = %file.display(), "not noted down");
    }
    true
}

fn tip(shown: &Shown) -> String {
    let device = shown.device.as_deref();
    let mut tip = match device {
        Some(name) => format!("Tidy3DMouse\n{name} is connected"),
        None => "Tidy3DMouse\nNo device is connected".into(),
    };
    if let Some(version) = &shown.update {
        tip += &format!("\nVersion {version} is available");
    }
    tip
}

/// What is in the panel.
pub struct Content {
    store: Store<Settings>,
    /// The choices for the light are open.
    lights: bool,
    /// What the light was before it was switched off.
    light: Light,
    /// Which rotations were off before all of them were.
    rotation: [bool; 3],
}

impl Content {
    /// `settings` is the file.
    pub fn new(settings: Option<PathBuf>) -> Self {
        Self {
            store: Store::open(settings),
            lights: false,
            light: Light::default(),
            rotation: [false; 3],
        }
    }

    pub fn show(&mut self, ui: &mut Ui, panel: &mut Panel, shown: &Shown) -> Option<Chosen> {
        if panel.opened() {
            // The settings window may have changed it.
            self.store.reload();
            self.lights = false;
        }
        ui.ctx().set_theme(match self.store.value.look {
            Look::System => ThemePreference::System,
            Look::Light => ThemePreference::Light,
            Look::Dark => ThemePreference::Dark,
        });
        let mut chosen = None;
        if self.lights {
            self.choose_light(ui);
        } else {
            if let Some(version) = &shown.update
                && tidy_update_ui::notice(ui, version)
            {
                chosen = Some(Chosen::Update);
                panel.close();
            }
            self.tiles(ui);
            tidy_ui::slider_line(ui, Glyph::Fast, None, None, |ui| {
                let speed = &mut self.store.value.speed.overall;
                tidy_ui::level(ui, "Speed in all applications", speed, None, SPEED);
            });
        }
        if let Some(problem) = self.store.error() {
            tidy_ui::error(ui, problem);
        }
        // Not for every step of the slider.
        if !ui.input(|i| i.pointer.any_down()) {
            self.store.save_changes();
        }
        tidy_tray::footer(ui, |ui| {
            match shown.device.as_deref() {
                Some(name) => tidy_ui::status(ui, Status::Good, name),
                None => tidy_ui::status(ui, Status::Idle, "No device"),
            };
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (name, icon, choice) in [
                    ("Quit Tidy3DMouse", Glyph::Power, Chosen::Quit),
                    ("Settings", Glyph::Gear, Chosen::Settings),
                ] {
                    if tidy_ui::tool(ui, icon, name).clicked() {
                        chosen = Some(choice);
                        panel.close();
                    }
                }
            });
        });
        // A device can come and go while it is open.
        ui.ctx().request_repaint_after(Duration::from_millis(500));
        chosen
    }

    fn tiles(&mut self, ui: &mut Ui) {
        let settings = &self.store.value;
        let tiles = [
            Tile {
                name: "Status light",
                icon: Some(Glyph::Lamp.into()),
                on: settings.light != Light::Off,
                more: More::Beside,
                ..Tile::default()
            },
            Tile {
                name: "One direction",
                label: "One direction at a time",
                icon: Some(Glyph::Single.into()),
                on: settings.speed.dominant,
                ..Tile::default()
            },
            Tile {
                name: "Rotation",
                icon: Some(Glyph::Turn.into()),
                on: turns(settings),
                ..Tile::default()
            },
        ];
        if let Some(pressed) = tidy_ui::tiles(ui, "tiles", &tiles) {
            self.press(pressed);
        }
    }

    fn press(&mut self, pressed: Pressed) {
        let turns = turns(&self.store.value);
        let Settings { light, speed, .. } = &mut self.store.value;
        match pressed {
            Pressed::More(_) => self.lights = true,
            Pressed::Tile(0) if *light == Light::Off => *light = self.light,
            Pressed::Tile(0) => self.light = std::mem::replace(light, Light::Off),
            Pressed::Tile(1) => speed.dominant = !speed.dominant,
            Pressed::Tile(_) if turns => {
                self.rotation.copy_from_slice(&speed.off[3..]);
                speed.off[3..].fill(true);
            }
            Pressed::Tile(_) => speed.off[3..].copy_from_slice(&self.rotation),
        }
    }

    fn choose_light(&mut self, ui: &mut Ui) {
        if tidy_ui::back(ui, "Status light") {
            self.lights = false;
        }
        ui.add_space(4.0);
        let light = &mut self.store.value.light;
        tidy_ui::groove(ui, |ui| {
            for (value, name) in LIGHTS {
                let row = Row {
                    name,
                    selected: *light == value,
                    ..Row::default()
                };
                if tidy_ui::list_row(ui, row).clicked() {
                    *light = value;
                }
            }
        });
    }
}

/// Whether turning the cap does something.
fn turns(settings: &Settings) -> bool {
    settings.speed.off[3..].contains(&false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looking_changes_nothing() {
        let file =
            std::env::temp_dir().join(format!("tidy3dmouse-tray-{}.json", std::process::id()));
        let mut content = Content::new(Some(file.clone()));
        let mut picture = |shown: &Shown| {
            tidy_tray::picture(WIDTH, 1.0, true, |ui, panel| {
                assert_eq!(content.show(ui, panel, shown), None);
            })
        };
        let mut shown = Shown::default();
        // The size does not depend on the device.
        let size = picture(&shown).resolution();
        shown.device = Some("SpaceMouse Pro".into());
        assert_eq!(picture(&shown).resolution(), size);
        assert!(tip(&shown).ends_with("SpaceMouse Pro is connected"));
        // An update has a line of its own.
        shown.update = Some("9.8.7".into());
        assert!(picture(&shown).resolution()[1] > size[1]);
        assert!(tip(&shown).ends_with("Version 9.8.7 is available"));
        assert!(!file.exists());
    }

    #[test]
    fn each_version_is_news_once() {
        let folder = std::env::temp_dir().join(format!("tidy3dmouse-told-{}", std::process::id()));
        let file = folder.join("update-told.txt");
        assert!(is_new(&file, "1.0.0"));
        assert!(!is_new(&file, "1.0.0"));
        assert!(is_new(&file, "1.1.0"));
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn what_is_switched_off_comes_back_as_it_was() {
        let mut content = Content::new(None);
        let before = &mut content.store.value;
        before.light = Light::On;
        before.speed.off = [true, false, false, true, false, false];
        let before = before.clone();
        for tile in 0..3 {
            content.press(Pressed::Tile(tile));
            assert_ne!(content.store.value, before);
            if tile == 2 {
                let off = [true, false, false, true, true, true];
                assert_eq!(content.store.value.speed.off, off);
            }
            content.press(Pressed::Tile(tile));
            assert_eq!(content.store.value, before);
        }
        content.press(Pressed::More(0));
        tidy_tray::picture(WIDTH, 1.0, true, |ui, panel| {
            content.lights = true;
            assert_eq!(content.show(ui, panel, &Shown::default()), None);
        });
        assert_eq!(content.store.value, before);
    }
}
