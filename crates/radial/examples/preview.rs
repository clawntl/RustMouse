//! Writes a picture of a menu without showing it on the screen:
//! `preview <file.bmp> <dark|light> <scale> <highlighted item or -> <title> <item>...`

#[cfg(windows)]
fn main() {
    use rustmouse_radial::{Menu, Theme, render};

    let args: Vec<String> = std::env::args().skip(1).collect();
    let theme = if args[1] == "light" {
        Theme::LIGHT
    } else {
        Theme::DARK
    };
    let menu = Menu {
        title: args[4].clone(),
        items: args[5..].to_vec(),
    };
    let scale = args[2].parse().expect("scale");
    let (pixels, size) = render(&menu, theme, scale, args[3].parse().ok()).expect("render");
    // On a plain background, as an uncompressed 24-bit bitmap.
    let row = (size * 3).next_multiple_of(4);
    let mut out = b"BM".to_vec();
    let mut put = |v: u32| out.extend(v.to_le_bytes());
    for v in [
        (54 + row * size) as u32,
        0,
        54,
        40,
        size as u32,
        size as u32,
    ] {
        put(v);
    }
    for v in [1 | 24 << 16, 0, 0, 2835, 2835, 0, 0] {
        put(v);
    }
    for y in (0..size).rev() {
        let start = out.len();
        for p in pixels[y * size * 4..][..size * 4].chunks(4) {
            let under = 255 - u32::from(p[3]);
            out.extend([0, 1, 2].map(|i| (u32::from(p[i]) + 0xC4 * under / 255) as u8));
        }
        out.resize(start + row, 0);
    }
    std::fs::write(&args[0], out).expect("write");
}

#[cfg(not(windows))]
fn main() {}
