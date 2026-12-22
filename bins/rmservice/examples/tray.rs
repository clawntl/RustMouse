//! Draws the panel of the tray icon into pictures, without showing it:
//! `tray <folder>`.

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use rmservice::tray::{Content, WIDTH};

    let folder = std::env::args().nth(1).ok_or("tray <folder>")?;
    let folder = std::path::Path::new(&folder);
    for (name, dark, device) in [
        ("tray-dark", true, Some("SpaceMouse Pro")),
        ("tray-light", false, Some("SpaceMouse Pro")),
        ("tray-none", true, None),
    ] {
        // Not the user's settings.
        let mut content = Content::new(Some(folder.join("no settings.json")));
        let picture = tidy_tray::picture(WIDTH, 2.0, dark, |ui, panel| {
            content.show(ui, panel, device);
        });
        let [w, h] = picture.resolution().map(|s| s as u32);
        let mut png = png::Encoder::new(
            std::fs::File::create(folder.join(format!("{name}.png")))?,
            w,
            h,
        );
        png.set_color(png::ColorType::Rgba);
        let straight = picture.pixels().iter();
        let straight: Vec<u8> = straight.flat_map(|p| p.to_srgba_unmultiplied()).collect();
        png.write_header()?.write_image_data(&straight)?;
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {}
