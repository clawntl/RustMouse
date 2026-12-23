//! The settings window: speeds, and what the device's keys and the radial
//! menus do in each application.
//!
//! It writes the settings file ([`rmservice::settings`]) after each change;
//! the server reads it again within a second. On Linux the window tells the
//! driver instead, which may not read the user's files, and has no pages for
//! keys and menus yet. Nothing stays running when the window is closed.
//!
//! Its look comes from the `tidy-ui` crate alone, so that updating that crate
//! restyles it.
//!
//! `--settings <file>` works on another file, `--device <model>` shows another
//! device than the connected one, and `--look <light|dark>` is for this once.
//! In debug builds, `--releases <address>` looks for updates at a server of
//! one's own instead of GitHub.
//!
//! `--screenshot <file.png>` draws the window into a picture and exits
//! ([`tidy_app::Shot`]), after any `--click <x>,<y>`. `--page <page>
//! [bank|speed|options] [key] [item]`, as the last option, opens that page; `item`
//! opens the key's menu. `--page test sample` shows the test page in use.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod device;
mod editor;
mod graphics;
mod model;
mod news;
mod pictures;
#[cfg_attr(not(windows), path = "no_preview.rs")]
mod preview;
/// What the window needs from the system.
#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(not(windows), path = "linux.rs")]
mod system;
mod trial;

fn main() -> eframe::Result {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let shot = tidy_app::Shot::from_args(&mut args);
    let mut args = args.into_iter();
    let mut path = rmservice::settings::path();
    let mut page = Vec::new();
    let mut device = None;
    let mut look = None;
    let mut releases = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--settings" => path = args.next().map(Into::into),
            "--device" => device = args.next().and_then(|name| device::of_model(&name)),
            "--look" => {
                look = match args.next().as_deref() {
                    Some("light") => Some(rmservice::settings::Look::Light),
                    Some("dark") => Some(rmservice::settings::Look::Dark),
                    _ => None,
                }
            }
            "--releases" if cfg!(debug_assertions) => releases = args.next(),
            "--page" => page = args.by_ref().collect(),
            _ => eprintln!("rustmouse-settings: unknown option {arg}"),
        }
    }
    let live = shot.is_none();
    let restart = app::Restart::default();
    let left = restart.clone();
    let result = tidy_app::Start::new("RustMouse Settings", "rustmouse-settings")
        .size([1200.0, 860.0], [1080.0, 700.0])
        .icon(include_bytes!("../../../packaging/rustmouse.png"))
        .running("RustMouse.Running")
        .one_window()
        .shot(shot)
        .run(move |cc| {
            let window = app::Window::new(&cc.egui_ctx, path, page);
            let window = match device {
                Some(d) => window.with_devices(vec![&d.name]),
                None => window.with_devices(system::devices()),
            };
            let window = window.with_look(look);
            let window = window.with_releases_at(&cc.egui_ctx, releases);
            Box::new(match live {
                true => window.live(&cc.egui_ctx, left, device.is_none()),
                false => window,
            })
        });
    // Only now, or the new one would find this window and stop.
    if let Some(updates) = restart.take()
        && let Err(e) = updates.restart()
    {
        eprintln!("rustmouse-settings: {e}");
    }
    result
}

#[cfg(test)]
mod tests {
    /// Colours, fonts and shapes belong into `tidy-ui`. Only pictures
    /// are painted here, with colours of its theme: devices (`device.rs`),
    /// the part of the test page (`model.rs`), motions (`pictures.rs`) and radial menus (`preview.rs`).
    #[test]
    fn the_look_is_left_to_the_kit() {
        for (file, code) in [
            ("device.rs", include_str!("device.rs")),
            ("pictures.rs", include_str!("pictures.rs")),
            ("model.rs", include_str!("model.rs")),
            ("graphics.rs", include_str!("graphics.rs")),
        ] {
            for own in [
                "from_rgb(",
                "Color32::from_",
                "FontId",
                "Visuals",
                "RichText",
            ] {
                assert!(!code.contains(own), "{file} uses {own}");
            }
        }
        for (file, code) in [
            ("app.rs", include_str!("app.rs")),
            ("editor.rs", include_str!("editor.rs")),
            ("trial.rs", include_str!("trial.rs")),
        ] {
            for own in [
                "Color32",
                "RichText",
                "FontId",
                "Stroke",
                "Visuals",
                "painter()",
            ] {
                assert!(!code.contains(own), "{file} uses {own}");
            }
        }
    }
}
