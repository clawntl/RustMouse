//! The settings window: speeds, and what the device's keys and the radial
//! menus do in each application.
//!
//! It writes the settings file ([`rmservice::settings`]) after each change;
//! the server reads it again within a second. Nothing stays running when the
//! window is closed.
//!
//! Its look comes from the `tidy-ui` crate alone, so that updating that crate
//! restyles it.
//!
//! `--settings <file>` works on another file, `--device <model>` shows another
//! device than the connected one, and `--look <light|dark>` is for this once.
//! In debug builds, `--releases <address>` looks for updates at a server of
//! one's own instead of GitHub, and `--picture <file.bmp> <page> [bank|speed] [key] [item]
//! [x,y]...` draws a page into a picture and exits; `item` opens the key's
//! menu, and the points are clicked.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod device;
#[cfg(windows)]
mod editor;
#[cfg(windows)]
mod pictures;
#[cfg(windows)]
mod preview;
#[cfg(windows)]
mod windows;

#[cfg(windows)]
fn main() -> eframe::Result {
    const TITLE: &str = "RustMouse Settings";

    let mut args = std::env::args().skip(1);
    let mut path = rmservice::settings::path();
    let mut picture = None;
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
            "--picture" if cfg!(debug_assertions) => picture = Some(args.by_ref().collect()),
            _ => eprintln!("rustmouse-settings: unknown option {arg}"),
        }
    }
    if picture.is_none() && windows::show_open(TITLE) {
        return Ok(());
    }
    let viewport = eframe::egui::ViewportBuilder::default()
        .with_title(TITLE)
        .with_inner_size([1200.0, 860.0])
        .with_min_inner_size([1080.0, 700.0]);
    let viewport = if picture.is_some() {
        // Not over the user's work.
        viewport
            .with_position([-20000.0, -20000.0])
            .with_active(false)
            .with_taskbar(false)
    } else {
        viewport
    };
    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };
    let live = picture.is_none();
    let restart = app::Restart::default();
    let left = restart.clone();
    let result = eframe::run_native(
        "rustmouse-settings",
        options,
        Box::new(move |cc| {
            let window = app::Window::new(&cc.egui_ctx, path, picture);
            let window = match device {
                Some(d) => window.with_devices(vec![&d.name]),
                None => window.with_devices(windows::devices()),
            };
            let window = window.with_look(look);
            let window = window.with_releases_at(&cc.egui_ctx, releases);
            Ok(Box::new(match live {
                true => window.live(&cc.egui_ctx, left, device.is_none()),
                false => window,
            }))
        }),
    );
    // Only now, or the new one would find this window and stop.
    if let Some(updates) = restart.take()
        && let Err(e) = updates.restart()
    {
        eprintln!("rustmouse-settings: {e}");
    }
    result
}

#[cfg(not(windows))]
fn main() {
    eprintln!("rustmouse-settings runs on Windows only");
}

#[cfg(all(test, windows))]
mod tests {
    /// Colours, fonts and shapes belong into `tidy-ui`. Only pictures
    /// are painted here, with colours of its theme: devices (`device.rs`),
    /// motions (`pictures.rs`) and radial menus (`preview.rs`).
    #[test]
    fn the_look_is_left_to_the_kit() {
        for (file, code) in [
            ("device.rs", include_str!("device.rs")),
            ("pictures.rs", include_str!("pictures.rs")),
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
