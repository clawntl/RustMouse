//! Draws the panel of the tray icon into pictures, without showing it:
//! `tray <folder>`. With `tray --show <settings.json>` the icon is next to the
//! clock until Quit, without a server.

#[cfg(windows)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use rmservice::tray::{Chosen, Content, Shown, Tray, WIDTH};

    let folder = std::env::args().nth(1).ok_or("tray <folder>")?;
    if folder == "--show" {
        let (tell, hear) = std::sync::mpsc::channel();
        let settings = std::env::args().nth(2).map(Into::into);
        let mut tray = Tray::start(settings, move |c| {
            let _ = tell.send(c);
        })?;
        tray.show_device(Some("SpaceMouse Pro"));
        for chosen in hear {
            println!("{chosen:?}");
            if chosen == Chosen::Quit {
                break;
            }
        }
        return Ok(());
    }
    let folder = std::path::Path::new(&folder);
    let pro = Some("SpaceMouse Pro");
    for (name, dark, device, update) in [
        ("tray-dark", true, pro, None),
        ("tray-light", false, pro, None),
        ("tray-none", true, None, None),
        ("tray-update-dark", true, pro, Some("0.3.0")),
        ("tray-update-light", false, pro, Some("0.3.0")),
    ] {
        let shown = Shown {
            device: device.map(Into::into),
            update: update.map(Into::into),
        };
        // Not the user's settings.
        let mut content = Content::new(Some(folder.join("no settings.json")));
        let picture = tidy_tray::picture(WIDTH, 2.0, dark, |ui, panel| {
            content.show(ui, panel, &shown);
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
