//! Icons: SVG or PNG files, drawn at the size of the menu.

use std::panic::{AssertUnwindSafe, catch_unwind};

use resvg::tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};
use resvg::usvg::{Options, Tree};

/// Draws an icon file into a square of `size` pixels: premultiplied BGRA.
/// `dark` adapts an icon made for a light background to a dark one. `None`
/// if the file makes no sense.
pub fn draw(file: &[u8], size: u32, dark: bool) -> Option<Vec<u8>> {
    // The files come from other programs: a bad one costs its icon, not the
    // menu.
    let pixmap = catch_unwind(AssertUnwindSafe(|| raster(file, size))).ok()??;
    let mut pixels = pixmap.take();
    for p in pixels.chunks_exact_mut(4) {
        if dark {
            invert_grey(p);
        }
        p.swap(0, 2);
    }
    Some(pixels)
}

fn raster(file: &[u8], size: u32) -> Option<Pixmap> {
    let mut out = Pixmap::new(size, size)?;
    // Fits the icon into the square, in its middle.
    let fit = |w: f32, h: f32| {
        let size = size as f32;
        let scale = size / w.max(h);
        Transform::from_scale(scale, scale)
            .post_translate((size - w * scale) / 2.0, (size - h * scale) / 2.0)
    };
    if file.starts_with(b"\x89PNG") {
        let image = Pixmap::decode_png(file).ok()?;
        let paint = PixmapPaint {
            quality: FilterQuality::Bicubic,
            ..Default::default()
        };
        let place = fit(image.width() as f32, image.height() as f32);
        out.draw_pixmap(0, 0, image.as_ref(), &paint, place, None);
    } else {
        let tree = Tree::from_data(file, &Options::default()).ok()?;
        let place = fit(tree.size().width(), tree.size().height());
        resvg::render(&tree, place, &mut out.as_mut());
    }
    Some(out)
}

/// Turns dark greys light and the other way round, and leaves colours as
/// they are. `p` is a premultiplied pixel with alpha last.
fn invert_grey(p: &mut [u8]) {
    let alpha = f32::from(p[3]) / 255.0;
    if alpha == 0.0 {
        return;
    }
    let c = [0, 1, 2].map(|i| f32::from(p[i]) / 255.0 / alpha);
    let max = c[0].max(c[1]).max(c[2]);
    let min = c[0].min(c[1]).min(c[2]);
    let light = (max + min) / 2.0;
    // 1 for grey, 0 for a clear colour.
    let grey = 1.0 - ((max - min - 0.1) / 0.2).clamp(0.0, 1.0);
    let shift = grey * (0.95 - 0.75 * light - light);
    for i in 0..3 {
        p[i] = ((c[i] + shift).clamp(0.0, 1.0) * alpha * 255.0).round() as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SQUARE: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10">
        <rect width="10" height="10" fill="#333"/><rect x="10" width="10" height="10" fill="#f00"/></svg>"##;

    fn at(pixels: &[u8], size: usize, x: usize, y: usize) -> &[u8] {
        &pixels[(y * size + x) * 4..][..4]
    }

    #[test]
    fn svg_fits_and_adapts() {
        let light = draw(SQUARE, 40, false).unwrap();
        // Twice as wide as high, so above and below stay empty.
        assert_eq!(at(&light, 40, 5, 5), [0, 0, 0, 0]);
        assert_eq!(at(&light, 40, 5, 20), [0x33, 0x33, 0x33, 255]);
        assert_eq!(at(&light, 40, 35, 20), [0, 0, 255, 255]);
        let dark = draw(SQUARE, 40, true).unwrap();
        assert!(at(&dark, 40, 5, 20)[0] > 180);
        assert_eq!(at(&dark, 40, 35, 20), [0, 0, 255, 255]);
    }

    #[test]
    fn png() {
        let mut image = Pixmap::new(8, 8).unwrap();
        image.fill(resvg::tiny_skia::Color::from_rgba8(0, 0, 255, 255));
        let file = image.encode_png().unwrap();
        assert_eq!(
            at(&draw(&file, 16, true).unwrap(), 16, 8, 8),
            [255, 0, 0, 255]
        );
    }

    #[test]
    fn nonsense() {
        assert_eq!(draw(b"", 16, false), None);
        assert_eq!(draw(b"<svg", 16, false), None);
        assert_eq!(draw(b"\x89PNG\r\n", 16, false), None);
    }
}
