//! Draws the menu without help from the system: for Linux.
//!
//! The text is IBM Plex Sans (`fonts`, OFL-1.1), like that of the settings
//! window, with the system's fonts for characters that it does not have.

use std::cell::{Ref, RefCell};
use std::collections::HashMap;
use std::f32::consts::TAU;
use std::rc::Rc;
use std::sync::OnceLock;

use resvg::tiny_skia::{
    Color, FillRule, GradientStop, LineJoin, Paint, Path, PathBuilder, Pixmap, PixmapPaint, Point,
    RadialGradient, Shader, SpreadMode, Stroke, Transform,
};
use ttf_parser::{Face, GlyphId, OutlineBuilder, Tag};

use crate::look::{CORNER, GAP, Glow, ICON, Rgb, SPACE, Theme, item_width, mix, polar};
use crate::{INNER, MARGIN, Menu, OUTER, icon};

const PLEX: &[u8] = include_bytes!("../fonts/IBMPlexSans-Variable.ttf");
/// Semi-bold.
const WEIGHT: f32 = 600.0;
const MIDDLE: f32 = OUTER + MARGIN;

/// A menu being drawn.
pub struct Canvas {
    /// Width and height in pixels.
    pub size: i32,
    pixmap: RefCell<Pixmap>,
    fonts: RefCell<Fonts>,
    theme: Theme,
    menu: Menu,
    icons: Vec<Option<Pixmap>>,
    scale: f32,
}

/// Text on lines, ready to be drawn.
struct Text {
    /// The shape of each line around x = 0, on its baseline.
    lines: Vec<Path>,
    /// From one line to the next.
    line: f32,
    size: f32,
}

impl Text {
    fn height(&self) -> f32 {
        self.line * self.lines.len() as f32
    }
}

impl Canvas {
    /// `scale` is pixels per unit at 96 dpi.
    pub fn new(menu: Menu, theme: Theme, scale: f32) -> Result<Self, String> {
        let size = (2.0 * MIDDLE * scale).ceil() as u32;
        let pixmap = Pixmap::new(size, size).ok_or("there is no room for the menu")?;
        let icon_size = (ICON * scale).round().max(1.0) as u32;
        let draw = |file: &[u8]| {
            let mut pixels = icon::draw(file, icon_size, theme.is_dark())?;
            swap(&mut pixels);
            let mut out = Pixmap::new(icon_size, icon_size)?;
            out.data_mut().copy_from_slice(&pixels);
            Some(out)
        };
        let icons = menu.items.iter().map(|i| draw(i.icon.as_deref()?));
        Ok(Self {
            size: size as i32,
            icons: icons.collect(),
            pixmap: RefCell::new(pixmap),
            fonts: RefCell::new(Fonts::new()?),
            theme,
            menu,
            scale,
        })
    }

    /// Premultiplied RGBA pixels, top row first.
    pub fn pixels(&self) -> Ref<'_, [u8]> {
        Ref::map(self.pixmap.borrow(), |p| p.data())
    }

    /// Premultiplied BGRA pixels, top row first, and the width and height.
    pub fn picture(&self) -> (Vec<u8>, usize) {
        let mut pixels = self.pixels().to_vec();
        swap(&mut pixels);
        (pixels, self.size as usize)
    }

    /// Draws the menu with item `hover` highlighted.
    pub fn draw(&self, hover: Option<usize>) -> Result<(), String> {
        let full = Glow::of(self.menu.items.len(), hover);
        self.draw_part(hover, &full, 1.0)
    }

    /// Draws the menu with `hover` named in the middle, highlights that are
    /// on their way, and the ring at `size` of its own.
    pub fn draw_part(&self, hover: Option<usize>, glow: &Glow, size: f32) -> Result<(), String> {
        let mut out = self.pixmap.borrow_mut();
        out.fill(Color::TRANSPARENT);
        // Around the middle of the menu.
        let middle = MIDDLE * self.scale;
        let zoom = self.scale * size;
        let place = Transform::from_scale(zoom, zoom).post_translate(middle, middle);
        shadow(&mut out, place);
        let count = self.menu.items.len();
        for (i, item) in self.menu.items.iter().enumerate() {
            let Some(shape) = sector(i, count) else {
                continue;
            };
            let lit = glow.at(i);
            // A thick outline with round joins makes round corners.
            let round = |width| Stroke {
                width,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            if lit > 0.0 {
                // A rim: the same shape, a little larger.
                let rim = paint(self.theme.accent, lit);
                out.stroke_path(&shape, &rim, &round(2.0 * CORNER + 3.0), place, None);
            }
            let fill = paint(mix(self.theme.item, self.theme.hover(), lit), 1.0);
            out.fill_path(&shape, &fill, FillRule::Winding, place, None);
            out.stroke_path(&shape, &fill, &round(2.0 * CORNER), place, None);
            let at = polar(
                (INNER + OUTER) / 2.0 + 5.0,
                TAU * i as f32 / count.max(1) as f32,
            );
            self.content(&mut out, i, &item.label, at, place);
        }
        if let Some(hub) = PathBuilder::from_circle(0.0, 0.0, INNER - 6.0) {
            let fill = paint(self.theme.hub, 1.0);
            out.fill_path(&hub, &fill, FillRule::Winding, place, None);
        }
        let (words, ink) = match hover.and_then(|i| self.menu.items.get(i)) {
            Some(item) => (&item.label, self.theme.text),
            None => (&self.menu.title, self.theme.faint),
        };
        let text = self
            .fonts
            .borrow_mut()
            .text(words, 2.0 * INNER - 34.0, 13.5);
        write(&mut out, &text, (0.0, 0.0), ink, place);
        Ok(())
    }

    /// The icon and the label of an item, one above the other.
    fn content(
        &self,
        out: &mut Pixmap,
        item: usize,
        label: &str,
        at: (f32, f32),
        place: Transform,
    ) {
        let width = item_width(self.menu.items.len());
        let mut fonts = self.fonts.borrow_mut();
        let ink = self.theme.text;
        let Some(icon) = &self.icons[item] else {
            return write(out, &fonts.text(label, width, 13.0), at, ink, place);
        };
        let text = fonts.text(label, width, 12.0);
        let top = at.1 - (ICON + SPACE + text.height()) / 2.0;
        let middle = (at.0, top + ICON + SPACE + text.height() / 2.0);
        write(out, &text, middle, ink, place);
        let mut corner = Point::from_xy(at.0 - ICON / 2.0, top);
        place.map_point(&mut corner);
        // On whole pixels, so that it stays sharp.
        let part = place.sx / self.scale;
        let place = Transform::from_scale(part, part);
        let place = place.post_translate(corner.x.round(), corner.y.round());
        out.draw_pixmap(0, 0, icon.as_ref(), &PixmapPaint::default(), place, None);
    }
}

/// RGBA to BGRA, and back.
fn swap(pixels: &mut [u8]) {
    for p in pixels.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
}

fn color(c: Rgb, a: f32) -> Color {
    let [_, r, g, b] = c.to_be_bytes();
    Color::from_rgba8(r, g, b, (a * 255.0).round() as u8)
}

fn paint(c: Rgb, a: f32) -> Paint<'static> {
    Paint {
        shader: Shader::SolidColor(color(c, a)),
        anti_alias: true,
        ..Paint::default()
    }
}

/// A soft shadow around the ring.
fn shadow(out: &mut Pixmap, place: Transform) {
    let radius = OUTER + MARGIN;
    let stop = |position, a| GradientStop::new(position, color(0, a));
    let edge = OUTER / radius;
    let stops = vec![
        stop(0.0, 0.0),
        stop(0.3, 0.0),
        stop(0.34, 0.28),
        stop(edge - 0.02, 0.34),
        stop(edge + (1.0 - edge) * 0.45, 0.10),
        stop(1.0, 0.0),
    ];
    let middle = Point::from_xy(0.0, 3.0);
    let none = Transform::identity();
    let shader = RadialGradient::new(
        middle,
        0.0,
        middle,
        radius - 3.0,
        stops,
        SpreadMode::Pad,
        none,
    );
    let Some((shader, disc)) = shader.zip(PathBuilder::from_circle(0.0, 3.0, radius - 3.0)) else {
        return;
    };
    let fill = Paint {
        shader,
        ..Paint::default()
    };
    out.fill_path(&disc, &fill, FillRule::Winding, place, None);
}

/// Item `i` of `count`, smaller by the corner rounding. The gaps have the
/// same width all along.
fn sector(i: usize, count: usize) -> Option<Path> {
    let (inner, outer) = (INNER + CORNER, OUTER - CORNER);
    let half = TAU / count as f32 / 2.0;
    let turn = TAU * i as f32 / count as f32;
    let inset = |radius: f32| half - ((GAP + CORNER) / radius).asin();
    let (a, b) = (inset(outer), inset(inner));
    let mut path = PathBuilder::new();
    let (x, y) = polar(outer, turn - a);
    path.move_to(x, y);
    arc(&mut path, outer, turn - a, turn + a);
    let (x, y) = polar(inner, turn + b);
    path.line_to(x, y);
    arc(&mut path, inner, turn + b, turn - b);
    path.close();
    path.finish()
}

/// Goes on along a circle around the middle.
fn arc(path: &mut PathBuilder, radius: f32, from: f32, to: f32) {
    let parts = ((to - from).abs() / 0.5).ceil().max(1.0);
    let step = (to - from) / parts;
    // How far the control points of a Bézier curve are for this angle.
    let k = 4.0 / 3.0 * (step / 4.0).tan() * radius;
    for i in 0..parts as u32 {
        let start = from + step * i as f32;
        let end = start + step;
        let along = |at: f32| {
            let (x, y) = polar(1.0, at);
            // A quarter turn clockwise.
            (-y, x)
        };
        let ((ax, ay), (bx, by)) = (polar(radius, start), polar(radius, end));
        let ((s, t), (u, v)) = (along(start), along(end));
        path.cubic_to(ax + k * s, ay + k * t, bx - k * u, by - k * v, bx, by);
    }
}

/// Draws text with its middle at a point.
fn write(out: &mut Pixmap, text: &Text, at: (f32, f32), ink: Rgb, place: Transform) {
    let mut top = at.1 - text.height() / 2.0;
    for line in &text.lines {
        // Capital letters and digits are 0.7 of the size high.
        let base = top + (text.line + 0.7 * text.size) / 2.0;
        let here = place.pre_translate(at.0, base);
        out.fill_path(line, &paint(ink, 1.0), FillRule::Winding, here, None);
        top += text.line;
    }
}

/// A font, and characters that were looked for in others.
struct Fonts {
    plex: Face<'static>,
    others: HashMap<char, Option<Rc<Glyph>>>,
}

/// The shape of a character at size 1, on the baseline, and its width.
struct Glyph {
    shape: Option<Path>,
    width: f32,
}

impl Fonts {
    fn new() -> Result<Self, String> {
        let mut plex = Face::parse(PLEX, 0).map_err(|e| e.to_string())?;
        // There is none only if the font has no weights.
        let _ = plex.set_variation(Tag::from_bytes(b"wght"), WEIGHT);
        Ok(Self {
            plex,
            others: HashMap::new(),
        })
    }

    fn glyph(&mut self, c: char) -> Rc<Glyph> {
        if let Some(known) = self.others.get(&c) {
            let empty = || {
                Rc::new(Glyph {
                    shape: None,
                    width: 0.0,
                })
            };
            return known.clone().unwrap_or_else(empty);
        }
        let own = self.plex.glyph_index(c).map(|id| glyph(&self.plex, id));
        let found = own.or_else(|| {
            let (file, index) = system_font(c)?;
            let face = Face::parse(file, index).ok()?;
            Some(glyph(&face, face.glyph_index(c)?))
        });
        self.others.insert(c, found.map(Rc::new));
        self.glyph(c)
    }

    fn width(&mut self, text: &str) -> f32 {
        text.chars().map(|c| self.glyph(c).width).sum()
    }

    /// Wraps text to `width`, smaller if a word would not fit.
    fn text(&mut self, text: &str, width: f32, size: f32) -> Text {
        let words: Vec<&str> = text.split_whitespace().collect();
        let widest = words.iter().map(|w| self.width(w)).fold(0.0, f32::max);
        let mut size = size;
        while size > 9.0 && widest * size > width {
            size -= 0.5;
        }
        let mut lines: Vec<String> = Vec::new();
        for word in words {
            if let Some(last) = lines.last_mut() {
                let longer = format!("{last} {word}");
                if self.width(&longer) * size <= width {
                    *last = longer;
                    continue;
                }
            }
            lines.push(word.to_owned());
        }
        Text {
            lines: lines.iter().filter_map(|l| self.line(l, size)).collect(),
            line: size * 1.3,
            size,
        }
    }

    /// One line, with its middle at x = 0.
    fn line(&mut self, text: &str, size: f32) -> Option<Path> {
        let mut x = -self.width(text) * size / 2.0;
        let mut path = PathBuilder::new();
        for c in text.chars() {
            let glyph = self.glyph(c);
            let place = Transform::from_scale(size, size).post_translate(x, 0.0);
            if let Some(shape) = glyph.shape.clone().and_then(|s| s.transform(place)) {
                path.push_path(&shape);
            }
            x += glyph.width * size;
        }
        path.finish()
    }
}

fn glyph(face: &Face<'_>, id: GlyphId) -> Glyph {
    struct Outline(PathBuilder);

    impl OutlineBuilder for Outline {
        fn move_to(&mut self, x: f32, y: f32) {
            self.0.move_to(x, -y);
        }
        fn line_to(&mut self, x: f32, y: f32) {
            self.0.line_to(x, -y);
        }
        fn quad_to(&mut self, a: f32, b: f32, x: f32, y: f32) {
            self.0.quad_to(a, -b, x, -y);
        }
        fn curve_to(&mut self, a: f32, b: f32, c: f32, d: f32, x: f32, y: f32) {
            self.0.cubic_to(a, -b, c, -d, x, -y);
        }
        fn close(&mut self) {
            self.0.close();
        }
    }

    let mut outline = Outline(PathBuilder::new());
    face.outline_glyph(id, &mut outline);
    let em = 1.0 / f32::from(face.units_per_em());
    let shape = outline.0.finish();
    Glyph {
        shape: shape.and_then(|s| s.transform(Transform::from_scale(em, em))),
        width: f32::from(face.glyph_hor_advance(id).unwrap_or(0)) * em,
    }
}

/// A font of the system with this character, and its place in the file. The
/// file stays loaded: there are few.
fn system_font(c: char) -> Option<(&'static [u8], u32)> {
    type Files = std::sync::Mutex<HashMap<String, Option<&'static [u8]>>>;
    static FILES: OnceLock<Files> = OnceLock::new();

    if cfg!(windows) || c.is_control() {
        return None;
    }
    let wanted = format!("sans:semibold:charset={:x}", u32::from(c));
    let found = std::process::Command::new("fc-match")
        .args(["-f", "%{index} %{file}", &wanted])
        .output()
        .ok()?;
    let found = String::from_utf8(found.stdout).ok()?;
    let (index, file) = found.split_once(' ')?;
    let mut files = FILES.get_or_init(Files::default).lock().ok()?;
    let read = || std::fs::read(file).ok().map(|f| &*f.leak());
    let data = (*files.entry(file.to_owned()).or_insert_with(read))?;
    // The upper half numbers the styles of a variable font.
    Some((data, index.parse::<u32>().ok()? & 0xFFFF))
}

/// The menu as premultiplied BGRA pixels, and its width and height. For
/// tests and previews.
pub fn render(
    menu: &Menu,
    theme: Theme,
    scale: f32,
    hover: Option<usize>,
) -> Result<(Vec<u8>, usize), String> {
    let canvas = Canvas::new(menu.clone(), theme, scale)?;
    canvas.draw(hover)?;
    Ok(canvas.picture())
}

/// Makes all pixels weaker by the same part, for fading.
pub fn fade(pixels: &mut [u8], alpha: f32) {
    let alpha = (alpha.clamp(0.0, 1.0) * 256.0) as u16;
    if alpha < 256 {
        for v in pixels {
            *v = ((u16::from(*v) * alpha) >> 8) as u8;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Item;

    fn menu(count: usize) -> Menu {
        let item = |i| Item {
            label: format!("Item {i}"),
            icon: None,
        };
        Menu {
            title: "Title".into(),
            items: (0..count).map(item).collect(),
        }
    }

    #[test]
    fn items_and_highlights() {
        let theme = Theme::DARK;
        for count in 1..=12 {
            let (pixels, size) = render(&menu(count), theme, 1.0, Some(0)).unwrap();
            let at = |x: f32, y: f32| {
                let place = |v: f32| (v + MIDDLE) as usize;
                &pixels[(place(y) * size + place(x)) * 4..][..4]
            };
            let is = |p: &[u8], c: Rgb| p[..3] == c.to_le_bytes()[..3];
            // The first item is above the middle, near its inner edge there is
            // no text.
            assert!(is(at(0.0, -INNER - 8.0), theme.hover()), "{count}");
            if count > 2 {
                assert!(
                    is(at(0.0, INNER + 8.0), theme.item) || count % 2 == 1,
                    "{count}"
                );
            }
            assert!(is(at(-INNER + 12.0, 0.0), theme.hub));
            assert_eq!(at(-MIDDLE, -MIDDLE), [0; 4]);
        }
    }

    #[test]
    fn long_words_become_smaller() {
        let mut fonts = Fonts::new().unwrap();
        let text = fonts.text("Two words", 200.0, 12.0);
        assert_eq!((text.lines.len(), text.size), (1, 12.0));
        assert_eq!(fonts.text("Two words", 40.0, 12.0).lines.len(), 2);
        assert!(fonts.text("Perpendicularity", 80.0, 12.0).size < 12.0);
        assert_eq!(fonts.text("", 80.0, 12.0).lines.len(), 0);
    }

    #[test]
    fn fading() {
        let mut pixels = [200, 100, 0, 255];
        fade(&mut pixels, 0.5);
        assert_eq!(pixels, [100, 50, 0, 127]);
        fade(&mut pixels, 1.0);
        assert_eq!(pixels, [100, 50, 0, 127]);
    }
}
