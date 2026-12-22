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
//! `--settings <file>` works on another file. In debug builds, `--picture
//! <file.bmp> <page> [bank] [key]` draws a page into a picture and exits.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
mod app;
#[cfg(windows)]
mod editor;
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
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--settings" => path = args.next().map(Into::into),
            "--picture" if cfg!(debug_assertions) => picture = Some(args.by_ref().collect()),
            _ => eprintln!("rustmouse-settings: unknown option {arg}"),
        }
    }
    if picture.is_none() && windows::show_open(TITLE) {
        return Ok(());
    }
    let viewport = eframe::egui::ViewportBuilder::default()
        .with_title(TITLE)
        .with_inner_size([1060.0, 760.0])
        .with_min_inner_size([860.0, 560.0]);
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
    eframe::run_native(
        "rustmouse-settings",
        options,
        Box::new(|cc| Ok(Box::new(app::Window::new(&cc.egui_ctx, path, picture)))),
    )
}

#[cfg(not(windows))]
fn main() {
    eprintln!("rustmouse-settings runs on Windows only");
}

#[cfg(all(test, windows))]
mod tests {
    /// Colours, fonts and shapes belong into `tidy-ui`. Only the picture of a
    /// radial menu (`preview.rs`) is painted here.
    #[test]
    fn the_look_is_left_to_the_kit() {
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
