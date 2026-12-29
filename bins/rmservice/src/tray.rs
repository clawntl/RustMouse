//! The icon next to the clock and its panel: says which device is connected,
//! has the status light, the motion and the speed, opens the settings and ends
//! the server. The icon and the look
//! are the kit's (`tidy-tray`, `tidy-ui`).

use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tidy_store::Store;
use tidy_tray::Panel;
use tidy_ui::egui::{Align, Layout, ThemePreference, Ui};
use tidy_ui::{Glyph, More, Pressed, Row, Status, Tile};

use crate::settings::{Light, Look, SPEED, Settings};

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
    Quit,
}

type Device = Arc<Mutex<Option<String>>>;

/// The icon. It goes when this is dropped.
pub struct Tray {
    icon: tidy_tray::Tray,
    device: Device,
    shown: Option<String>,
}

impl Tray {
    /// `chosen` is called on another thread than this one.
    pub fn start(
        settings: Option<PathBuf>,
        chosen: impl Fn(Chosen) + Send + 'static,
    ) -> io::Result<Self> {
        let device = Device::default();
        let mut content = Content::new(settings);
        let shared = device.clone();
        let icon = tidy_tray::Tray::start(&tip(None), WIDTH, move |ui, panel| {
            let device = shared.lock().unwrap_or_else(PoisonError::into_inner);
            let device = device.clone();
            if let Some(c) = content.show(ui, panel, device.as_deref()) {
                chosen(c);
            }
        })?;
        Ok(Self {
            icon,
            device,
            shown: None,
        })
    }

    /// Says which device is connected. Cheap if that is still the same.
    pub fn show_device(&mut self, name: Option<&str>) {
        if self.shown.as_deref() == name {
            return;
        }
        self.shown = name.map(Into::into);
        *self.device.lock().unwrap_or_else(PoisonError::into_inner) = self.shown.clone();
        self.icon.tip(&tip(name));
    }
}

fn tip(device: Option<&str>) -> String {
    match device {
        Some(name) => format!("RustMouse\n{name} is connected"),
        None => "RustMouse\nNo device is connected".into(),
    }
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

    pub fn show(&mut self, ui: &mut Ui, panel: &mut Panel, device: Option<&str>) -> Option<Chosen> {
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
        if self.lights {
            self.choose_light(ui);
        } else {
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
        let mut chosen = None;
        tidy_tray::footer(ui, |ui| {
            match device {
                Some(name) => tidy_ui::status(ui, Status::Good, name),
                None => tidy_ui::status(ui, Status::Idle, "No device"),
            };
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (name, icon, choice) in [
                    ("Quit RustMouse", Glyph::Power, Chosen::Quit),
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
        let file = std::env::temp_dir().join(format!("rustmouse-tray-{}.json", std::process::id()));
        let mut content = Content::new(Some(file.clone()));
        let mut picture = |device| {
            tidy_tray::picture(WIDTH, 1.0, true, |ui, panel| {
                assert_eq!(content.show(ui, panel, device), None);
            })
        };
        // The size does not depend on the device.
        let size = picture(None).resolution();
        assert_eq!(picture(Some("SpaceMouse Pro")).resolution(), size);
        assert!(!file.exists());
        assert!(tip(Some("SpaceMouse Pro")).ends_with("SpaceMouse Pro is connected"));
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
            assert_eq!(content.show(ui, panel, None), None);
        });
        assert_eq!(content.store.value, before);
    }
}
