//! The icon next to the clock and its panel: says which device is connected,
//! has the speed, opens the settings and ends the server. The icon and the look
//! are the kit's (`tidy-tray`, `tidy-ui`).

use std::io;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tidy_store::Store;
use tidy_tray::Panel;
use tidy_ui::egui::{Align, Layout, ThemePreference, Ui};
use tidy_ui::{Glyph, Row, Status};

use crate::settings::{Look, SPEED, Settings};

/// Width of the panel.
pub const WIDTH: f32 = 300.0;

/// What the user can choose besides the speed.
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
}

impl Content {
    /// `settings` is the file.
    pub fn new(settings: Option<PathBuf>) -> Self {
        Self {
            store: Store::open(settings),
        }
    }

    pub fn show(&mut self, ui: &mut Ui, panel: &mut Panel, device: Option<&str>) -> Option<Chosen> {
        if panel.opened() {
            // The settings window may have changed it.
            self.store.reload();
        }
        ui.ctx().set_theme(match self.store.value.look {
            Look::System => ThemePreference::System,
            Look::Light => ThemePreference::Light,
            Look::Dark => ThemePreference::Dark,
        });
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            tidy_ui::title(ui, device.unwrap_or("RustMouse"));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(4.0);
                match device {
                    Some(_) => tidy_ui::status(ui, Status::Good, "Connected"),
                    None => tidy_ui::status(ui, Status::Idle, "No device"),
                }
            });
        });
        ui.add_space(4.0);
        tidy_ui::card(ui, None, |ui| {
            ui.add_space(4.0);
            tidy_ui::caption(ui, "Speed in all applications");
            let speed = &mut self.store.value.speed.overall;
            tidy_ui::level(ui, "Speed in all applications", speed, None, SPEED);
        });
        if let Some(problem) = self.store.error() {
            tidy_ui::error(ui, problem);
        }
        // Not for every step of the slider.
        if !ui.input(|i| i.pointer.any_down()) {
            self.store.save_changes();
        }
        let mut chosen = None;
        for (name, icon, choice) in [
            ("Settings", Glyph::Gear, Chosen::Settings),
            ("Quit RustMouse", Glyph::Power, Chosen::Quit),
        ] {
            let row = Row {
                name,
                icon: Some(icon.into()),
                ..Row::default()
            };
            if tidy_ui::list_row(ui, row).clicked() {
                chosen = Some(choice);
                panel.close();
            }
        }
        // A device can come and go while it is open.
        ui.ctx().request_repaint_after(Duration::from_millis(500));
        chosen
    }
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
}
