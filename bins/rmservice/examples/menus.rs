//! Draws the radial menus of an application, with their icons, into pictures
//! instead of on the screen:
//! `menus <folder> <dark|light> <application name> <path of its exe> <pid> [soft]`.
//! The last draws them as on Linux.

#[cfg(windows)]
fn main() {
    use tidy3dmouse_radial::{Theme, render, soft};

    let args: Vec<String> = std::env::args().skip(1).collect();
    let theme = match args[1].as_str() {
        "light" => Theme::LIGHT,
        _ => Theme::DARK,
    };
    let pid = args[4].parse().expect("pid");
    let menus = rmservice::profile::menus().filter(|m| m.0.eq_ignore_ascii_case(&args[2]));
    for (i, (_, menu)) in menus.enumerate() {
        let start = std::time::Instant::now();
        let shown = rmservice::icons::menu(menu, args[3].as_ref(), pid);
        let read = start.elapsed();
        let (pixels, size) = match args.get(5) {
            Some(_) => soft::render(&shown, theme, 1.0, Some(1)).expect("render"),
            None => render(&shown, theme, 1.0, Some(1)).expect("render"),
        };
        let without = shown.items.iter().filter(|i| i.icon.is_none());
        println!(
            "{}: read {read:?}, all {:?}, without icon: {:?}",
            menu.title,
            start.elapsed(),
            without.map(|i| &i.label).collect::<Vec<_>>()
        );
        let path = format!("{}/{}-{i}.bmp", args[0], args[2]);
        std::fs::write(path, bitmap(&pixels, size)).expect("write");
    }
}

/// A 24-bit bitmap file, on a grey background.
#[cfg(windows)]
fn bitmap(pixels: &[u8], size: usize) -> Vec<u8> {
    let row = (size * 3).next_multiple_of(4);
    let mut out = b"BM".to_vec();
    let side = size as u32;
    let header = [(54 + row * size) as u32, 0, 54, 40, side, side];
    for v in header
        .into_iter()
        .chain([1 | 24 << 16, 0, 0, 2835, 2835, 0, 0])
    {
        out.extend(v.to_le_bytes());
    }
    for y in (0..size).rev() {
        let start = out.len();
        for p in pixels[y * size * 4..][..size * 4].chunks(4) {
            let under = 255 - u32::from(p[3]);
            out.extend([0, 1, 2].map(|i| (u32::from(p[i]) + 0xC4 * under / 255) as u8));
        }
        out.resize(start + row, 0);
    }
    out
}

#[cfg(not(windows))]
fn main() {}
