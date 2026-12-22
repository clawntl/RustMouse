//! Pictures of the devices, seen from above, whose keys can be clicked.
//!
//! `devices.json` has their shapes, measured on pictures of each device (its
//! `source`) in the pixels of that picture. That a key looks raised is drawn
//! by rule, except on the SpaceMouse Pro, whose key tops were measured.
//!
//! All colours are mixed from those of the kit's theme.

use std::sync::LazyLock;

use eframe::egui::epaint::TextShape;
use eframe::egui::{
    self, Align2, Color32, ColorImage, Pos2, Rect, Sense, TextureHandle, Ui, pos2, vec2,
};
use resvg::tiny_skia;
use rustmouse_hid::VirtualKey;
use serde::Deserialize;
use tidy_ui::Theme;
use tidy_ui::theme::regular;

type Point = [f32; 2];

/// A corner, with its own radius if it has one.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(from = "Vec<f32>")]
struct Corner {
    at: Point,
    radius: Option<f32>,
}

impl From<Vec<f32>> for Corner {
    fn from(v: Vec<f32>) -> Self {
        Self {
            at: [v[0], v[1]],
            radius: v.get(2).copied(),
        }
    }
}

#[derive(Debug, Deserialize)]
struct Body {
    points: Vec<Corner>,
    /// A curve through the points, blurred by this much.
    soft: Option<f32>,
    /// Rounded corners.
    radius: Option<f32>,
}

#[derive(Debug, Deserialize)]
struct Screen {
    /// A name plate, not a display.
    plate: bool,
    points: Vec<Corner>,
    radius: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Part {
    Ring,
    Cone,
    Cap,
}

#[derive(Debug, Deserialize)]
struct Disc {
    kind: Part,
    at: Point,
    radii: Point,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Shape {
    #[default]
    Raised,
    /// Raised, with only a thin line to its neighbours.
    Thin,
    /// The plate that [`Shape::Part`]s are regions of.
    Cross,
    Part,
    /// Seen edge-on.
    Flat,
}

#[derive(Debug, Deserialize)]
struct Key {
    label: String,
    points: Vec<Corner>,
    radius: f32,
    /// The label's angle in degrees.
    #[serde(default)]
    turn: f32,
    /// The label's middle, if not the key's.
    at: Option<Point>,
    /// The points are a curve.
    #[serde(default)]
    smooth: bool,
    /// The measured outline of the key's top.
    top: Option<Vec<Corner>>,
    #[serde(default)]
    shape: Shape,
}

#[derive(Debug, Deserialize)]
struct Raw {
    name: String,
    body: Vec<Body>,
    lines: Vec<Vec<Point>>,
    screens: Vec<Screen>,
    discs: Vec<Disc>,
    keys: Vec<Key>,
}

/// A key's outlines.
#[derive(Debug)]
struct Outline {
    label: String,
    shape: Shape,
    turn: f32,
    base: Vec<Point>,
    top: Vec<Point>,
    label_at: Point,
    /// Width and height of the top.
    room: Point,
}

/// The picture of a model.
#[derive(Debug)]
pub struct Device {
    pub name: String,
    body: Vec<Vec<Point>>,
    lines: Vec<Vec<Point>>,
    screens: Vec<(bool, Vec<Point>)>,
    discs: Vec<(Part, Vec<Point>)>,
    keys: Vec<Outline>,
    bounds: Rect,
    /// Below this, there are neither keys nor the cap.
    used: f32,
}

static DEVICES: LazyLock<Vec<Device>> = LazyLock::new(|| {
    let raw: Vec<Raw> = serde_json::from_str(include_str!("devices.json")).expect("a valid file");
    raw.into_iter().map(Device::new).collect()
});

/// Every model with a picture.
pub fn all() -> &'static [Device] {
    &DEVICES
}

/// The picture for a model of [`rustmouse_hid::devices`]. There is none of
/// those that are known by a code name only, and of receivers for several.
pub fn of_model(name: &str) -> Option<&'static Device> {
    let name = name.trim_end_matches(" Receiver");
    let name = name.trim_end_matches(" Bluetooth Edition");
    let name = match name {
        "SpaceMouse Pro Wireless" => "SpaceMouse Pro",
        // The same shapes, as far as their pictures show.
        "CadMouse Pro Wireless" => "CadMouse Pro",
        "CadMouse Wireless" => "CadMouse",
        name => name,
    };
    all().iter().find(|d| d.name == name)
}

/// The picture for the connected device.
pub fn connected() -> Option<&'static Device> {
    let devices = rustmouse_hid::win::enumerate().ok()?;
    devices.iter().find_map(|d| of_model(d.model?.name))
}

impl Device {
    fn new(raw: Raw) -> Self {
        let body: Vec<_> = raw.body.iter().map(Body::outline).collect();
        let bounds = bounds(body.iter().flatten());
        let around = |d: &Disc| {
            let turn = |i: u8| f32::from(i) * std::f32::consts::TAU / 120.0;
            let at = |a: f32| {
                [
                    d.at[0] + d.radii[0] * a.cos(),
                    d.at[1] + d.radii[1] * a.sin(),
                ]
            };
            (0..120).map(|i| at(turn(i))).collect::<Vec<_>>()
        };
        let discs: Vec<_> = raw.discs.iter().map(|d| (d.kind, around(d))).collect();
        let few = raw.keys.len() < 10;
        let mouse = raw.name.starts_with("CadMouse");
        let keys: Vec<_> = raw
            .keys
            .into_iter()
            .map(|k| k.outline(bounds.height(), few, mouse))
            .collect();
        let points = keys.iter().flat_map(|k| &k.base);
        let points = points.chain(discs.iter().flat_map(|d| &d.1));
        Self {
            used: self::bounds(points).bottom() - bounds.top(),
            name: raw.name,
            lines: raw
                .lines
                .iter()
                .map(|l| match l.len() {
                    2 => l.clone(),
                    _ => curve(l, 24, false),
                })
                .collect(),
            screens: raw
                .screens
                .iter()
                .map(|s| (s.plate, rounded(&s.points, s.radius, 6)))
                .collect(),
            body,
            discs,
            keys,
            bounds,
        }
    }

    /// Whether RustMouse knows which signal belongs to which key.
    pub fn keys_known(&self) -> bool {
        self.name == "SpaceMouse Pro"
    }

    /// What a key sends, if that is known.
    fn sends(&self, key: &Outline) -> Option<VirtualKey> {
        use VirtualKey::*;

        if !self.keys_known() {
            return None;
        }
        Some(match &*key.label {
            "1" => K1,
            "2" => K2,
            "3" => K3,
            "4" => K4,
            "Esc" => Esc,
            "Shift" => Shift,
            "Ctrl" => Ctrl,
            "Alt" => Alt,
            "Menu" => Menu,
            "Fit" => Fit,
            "T" => Top,
            "F" => Front,
            "R" => Right,
            "Rot" => RollCw,
            "Lock" => Rotate,
            _ => return None,
        })
    }
}

impl Body {
    fn outline(&self) -> Vec<Point> {
        let points: Vec<_> = self.points.iter().map(|p| p.at).collect();
        match (self.soft, self.radius) {
            (Some(k), _) => soft(&curve(&points, 8, true), k),
            (None, Some(r)) => rounded(&self.points, r, 10),
            (None, None) => points,
        }
    }
}

impl Key {
    /// `height` is the device's.
    fn outline(self, height: f32, few: bool, mouse: bool) -> Outline {
        let points: Vec<_> = self.points.iter().map(|p| p.at).collect();
        let base = match self.smooth {
            true => curve(&points, 8, true),
            false => rounded(&self.points, self.radius, 6),
        };
        let size = bounds(&base).size();
        let narrow = match self.shape {
            Shape::Part | Shape::Cross => 13.0,
            _ => size.min_elem(),
        };
        let by_size = |of_key: f32, of_device: f32| (narrow * of_key).min(height * of_device);
        // How far the top is inside the base, at the sides and towards the
        // user, and the gap around the base.
        let (gap, side, front) = match self.shape {
            Shape::Thin => (0.25, 0.45, 1.5),
            shape => (
                if shape == Shape::Part {
                    0.0
                } else {
                    by_size(0.03, 0.003)
                },
                if few {
                    by_size(0.09, 0.008)
                } else {
                    by_size(0.06, 0.0055)
                },
                if few {
                    by_size(0.24, 0.022)
                } else {
                    by_size(0.17, 0.013)
                },
            ),
        };
        let (base, top) = if let Some(top) = &self.top {
            let base = rounded(&shrunk(&self.points, 0.9), 2.0, 6);
            (base, rounded(top, 2.0, 6))
        } else if self.shape == Shape::Flat {
            (base.clone(), base)
        } else if self.shape == Shape::Part {
            // The corner in the middle of the cross.
            let middle = self.points.iter().find(|p| p.radius == Some(0.0));
            let top = raised(&self.points, side, front, middle.map(|p| p.at), 0.0);
            let top = rounded(&top, self.radius, 6);
            (top.clone(), top)
        } else if self.smooth {
            let corner = |at: &Point| Corner {
                at: *at,
                radius: None,
            };
            let base: Vec<_> = inset(&base, gap).iter().map(corner).collect();
            let top = raised(&base, side, front, None, 0.0);
            let plain = |p: Vec<Corner>| p.into_iter().map(|p| p.at).collect();
            (plain(base), plain(top))
        } else {
            let (side, short) = match mouse {
                true => (side * 0.7, if narrow > 30.0 { narrow * 0.3 } else { 0.0 }),
                false => (side, 0.0),
            };
            let top = raised(&self.points, gap + side, gap + front, None, short);
            let base = rounded(&shrunk(&self.points, gap), self.radius, 6);
            (base, rounded(&top, self.radius, 6))
        };
        let room = bounds(&top).size();
        Outline {
            label_at: self.at.unwrap_or_else(|| middle(&top)),
            room: [room.x, room.y],
            label: self.label,
            shape: self.shape,
            turn: self.turn,
            base,
            top,
        }
    }
}

fn bounds<'a>(points: impl IntoIterator<Item = &'a Point>) -> Rect {
    points
        .into_iter()
        .fold(Rect::NOTHING, |r, p| r.union(Rect::from_pos(pos(*p))))
}

fn pos(p: Point) -> Pos2 {
    pos2(p[0], p[1])
}

fn distance(a: Point, b: Point) -> f32 {
    (a[0] - b[0]).hypot(a[1] - b[1])
}

/// Twice the area; its sign tells which way the points go round.
fn area(p: impl Fn(usize) -> Point, count: usize) -> f32 {
    (0..count)
        .map(|i| (p(i), p((i + 1) % count)))
        .map(|(a, b)| a[0] * b[1] - b[0] * a[1])
        .sum()
}

/// The centre of the area.
fn middle(p: &[Point]) -> Point {
    let (mut sum, mut x, mut y) = (0.0, 0.0, 0.0);
    for i in 0..p.len() {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        let c = a[0] * b[1] - b[0] * a[1];
        sum += c;
        x += (a[0] + b[0]) * c;
        y += (a[1] + b[1]) * c;
    }
    [x / (3.0 * sum), y / (3.0 * sum)]
}

/// A Catmull-Rom curve through the points, in `steps` for each.
fn curve(p: &[Point], steps: u8, closed: bool) -> Vec<Point> {
    let count = p.len() as isize;
    let at = |i: isize| match closed {
        true => p[i.rem_euclid(count) as usize],
        false => p[i.clamp(0, count - 1) as usize],
    };
    let mut out = Vec::new();
    for i in 0..if closed { count } else { count - 1 } {
        let (a, b, c, d) = (at(i - 1), at(i), at(i + 1), at(i + 2));
        for step in 0..steps {
            let t = f32::from(step) / f32::from(steps);
            out.push([0, 1].map(|k| {
                0.5 * (2.0 * b[k]
                    + (c[k] - a[k]) * t
                    + (2.0 * a[k] - 5.0 * b[k] + 4.0 * c[k] - d[k]) * t * t
                    + (3.0 * b[k] - a[k] - 3.0 * c[k] + d[k]) * t * t * t)
            }));
        }
    }
    if !closed {
        out.extend(p.last());
    }
    out
}

/// Even steps along a closed outline, then a small blur: takes the bumps out
/// that come from measuring.
fn soft(p: &[Point], blur: f32) -> Vec<Point> {
    const COUNT: usize = 720;
    let mut length = vec![0.0];
    for i in 0..p.len() {
        length.push(length[i] + distance(p[i], p[(i + 1) % p.len()]));
    }
    let total = length[p.len()];
    let mut j = 0;
    let even: Vec<Point> = (0..COUNT)
        .map(|i| {
            let t = total * i as f32 / COUNT as f32;
            while j + 1 < p.len() && length[j + 1] < t {
                j += 1;
            }
            let part = (t - length[j]) / (length[j + 1] - length[j]).max(f32::MIN_POSITIVE);
            let (a, b) = (p[j], p[(j + 1) % p.len()]);
            [0, 1].map(|k| a[k] + (b[k] - a[k]) * part)
        })
        .collect();
    let reach = (3.0 * blur) as usize;
    let weights: Vec<f32> = (0..=2 * reach)
        .map(|m| (-((m as f32 - reach as f32) / blur).powi(2) / 2.0).exp())
        .collect();
    let sum: f32 = weights.iter().sum();
    (0..COUNT)
        .map(|i| {
            let near = |m: usize| even[(i + m + COUNT - reach) % COUNT];
            [0, 1].map(|k| {
                let all = weights.iter().enumerate();
                all.map(|(m, w)| w * near(m)[k]).sum::<f32>() / sum
            })
        })
        .collect()
}

/// A polygon with rounded corners.
fn rounded(p: &[Corner], radius: f32, steps: u8) -> Vec<Point> {
    let mut out = Vec::new();
    for i in 0..p.len() {
        let corner = p[i];
        let b = corner.at;
        let radius = corner.radius.unwrap_or(radius);
        let towards = |q: Point| {
            let l = distance(q, b).max(f32::MIN_POSITIVE);
            let part = radius.min(l * 0.48) / l;
            [0, 1].map(|k| b[k] + (q[k] - b[k]) * part)
        };
        let s = towards(p[(i + p.len() - 1) % p.len()].at);
        let e = towards(p[(i + 1) % p.len()].at);
        for step in 0..=steps {
            let t = f32::from(step) / f32::from(steps);
            let u = 1.0 - t;
            out.push([0, 1].map(|k| u * u * s[k] + 2.0 * t * u * b[k] + t * t * e[k]));
        }
    }
    out
}

/// The normal of each edge, pointing inwards, and the edge's length. The edge
/// `i` goes from corner `i` to the next one.
fn normals(p: &[Corner]) -> Vec<(Point, f32)> {
    let sign = area(|i| p[i].at, p.len()).signum();
    (0..p.len())
        .map(|i| {
            let (a, b) = (p[i].at, p[(i + 1) % p.len()].at);
            let l = distance(a, b).max(f32::MIN_POSITIVE);
            ([-(b[1] - a[1]) / l * sign, (b[0] - a[0]) / l * sign], l)
        })
        .collect()
}

/// Every edge moved inwards.
fn shrunk(p: &[Corner], by: f32) -> Vec<Corner> {
    let n = normals(p);
    (0..p.len())
        .map(|i| {
            let (a, b) = (n[(i + p.len() - 1) % p.len()].0, n[i].0);
            let k = by / (1.0 + a[0] * b[0] + a[1] * b[1]).max(0.35);
            Corner {
                at: [0, 1].map(|c| p[i].at[c] + (a[c] + b[c]) * k),
                ..p[i]
            }
        })
        .collect()
}

/// Every point of a curve moved inwards.
fn inset(p: &[Point], by: f32) -> Vec<Point> {
    let by = by * area(|i| p[i], p.len()).signum();
    let count = p.len();
    (0..count)
        .map(|i| {
            let (a, b) = (p[(i + count - 1) % count], p[(i + 1) % count]);
            let l = distance(a, b).max(f32::MIN_POSITIVE);
            [
                p[i][0] - (b[1] - a[1]) / l * by,
                p[i][1] + (b[0] - a[0]) / l * by,
            ]
        })
        .collect()
}

/// The top of a key: every edge moved inwards, those that face the user
/// further, so that the front of the key shows. Edges at `flat` stay, and
/// those under `short` never move far.
fn raised(p: &[Corner], side: f32, front: f32, flat: Option<Point>, short: f32) -> Vec<Corner> {
    let edges: Vec<(Point, f32)> = normals(p)
        .into_iter()
        .enumerate()
        .map(|(i, (n, length))| {
            let ends = [p[i].at, p[(i + 1) % p.len()].at];
            let mut d = side + (front - side) * (-n[1]).max(0.0).powf(1.5);
            if length < short {
                d = d.min(side * 0.6);
            }
            if flat.is_some_and(|f| ends.contains(&f)) {
                d = 0.0;
            }
            (n, d)
        })
        .collect();
    (0..p.len())
        .map(|i| {
            let ((n, d), (m, e)) = (edges[(i + p.len() - 1) % p.len()], edges[i]);
            let det = n[0] * m[1] - n[1] * m[0];
            // Where the two moved edges meet, unless they are nearly one.
            let mut v = if det.abs() < 0.25 {
                let k = (d + e) / 2.0;
                [(n[0] + m[0]) / 2.0 * k, (n[1] + m[1]) / 2.0 * k]
            } else {
                [(d * m[1] - e * n[1]) / det, (n[0] * e - m[0] * d) / det]
            };
            let far = v[0].hypot(v[1]);
            let limit = 2.2 * d.max(e);
            if far > limit && far > 0.0 {
                v = v.map(|c| c * limit / far);
            }
            Corner {
                at: [p[i].at[0] + v[0], p[i].at[1] + v[1]],
                ..p[i]
            }
        })
        .collect()
}

/// Whether a point is inside a polygon.
fn inside(p: &[Point], at: Point) -> bool {
    let mut inside = false;
    for i in 0..p.len() {
        let (a, b) = (p[i], p[(i + 1) % p.len()]);
        if (a[1] > at[1]) != (b[1] > at[1])
            && at[0] < (b[0] - a[0]) * (at[1] - a[1]) / (b[1] - a[1]) + a[0]
        {
            inside = !inside;
        }
    }
    inside
}

/// The colours of a picture.
struct Inks {
    body: [Color32; 2],
    body_line: Color32,
    line: Color32,
    /// Base, its line, top, its line.
    key: [Color32; 4],
    lit: [Color32; 4],
    ring: Color32,
    cone: Color32,
    cap: Color32,
    cap_line: Color32,
    screen: Color32,
}

impl Inks {
    fn of(t: &Theme) -> Self {
        let mix = |a: Color32, b: Color32, part| a.lerp_to_gamma(b, part);
        let edge = match t.dark {
            true => mix(t.groove, Color32::BLACK, 0.45),
            false => mix(t.dim, t.background, 0.3),
        };
        let top = match t.dark {
            true => mix(t.control, t.background, 0.3),
            false => t.plate,
        };
        Self {
            body: [
                mix(t.background, t.groove, if t.dark { 0.35 } else { 0.5 }),
                mix(t.background, t.groove, if t.dark { 0.8 } else { 1.0 }),
            ],
            body_line: mix(t.dim, t.background, 0.3),
            line: mix(t.dim, t.background, 0.6),
            key: [
                mix(t.control, t.groove, if t.dark { 0.65 } else { 0.0 }),
                edge,
                top,
                mix(t.dim, top, if t.dark { 0.25 } else { 0.55 }),
            ],
            lit: [
                mix(t.primary, Color32::BLACK, 0.4),
                edge,
                t.primary,
                mix(t.primary, Color32::WHITE, 0.45),
            ],
            ring: t.accent,
            cone: mix(t.control, t.background, if t.dark { 0.75 } else { 0.4 }),
            cap: mix(t.groove, t.control, if t.dark { 0.0 } else { 0.35 }),
            cap_line: mix(t.dim, t.background, if t.dark { 0.1 } else { 0.4 }),
            screen: match t.dark {
                true => mix(t.groove, Color32::BLACK, 0.4),
                false => mix(t.dim, t.text, 0.4),
            },
        }
    }
}

/// Draws outlines with smooth edges.
struct Canvas {
    pixels: tiny_skia::Pixmap,
    /// Pixels for a unit of the outlines, and for a line of width 1.
    scale: f32,
    line: f32,
    /// What is at the top left corner.
    origin: Pos2,
}

impl Canvas {
    fn path(points: &[Point], close: bool) -> Option<tiny_skia::Path> {
        let mut path = tiny_skia::PathBuilder::new();
        for (i, p) in points.iter().enumerate() {
            match i {
                0 => path.move_to(p[0], p[1]),
                _ => path.line_to(p[0], p[1]),
            }
        }
        if close {
            path.close();
        }
        path.finish()
    }

    fn draw(&mut self, points: &[Point], fill: Option<Color32>, line: Color32, width: f32) {
        let Some(path) = Self::path(points, fill.is_some()) else {
            return;
        };
        let to = tiny_skia::Transform::from_translate(-self.origin.x, -self.origin.y)
            .post_scale(self.scale, self.scale);
        let ink = |c: Color32| {
            let [r, g, b, a] = c.to_srgba_unmultiplied();
            let mut paint = tiny_skia::Paint::default();
            paint.set_color_rgba8(r, g, b, a);
            paint
        };
        if let Some(fill) = fill {
            let rule = tiny_skia::FillRule::Winding;
            self.pixels.fill_path(&path, &ink(fill), rule, to, None);
        }
        let stroke = tiny_skia::Stroke {
            width: width * self.line / self.scale,
            line_join: tiny_skia::LineJoin::Round,
            line_cap: tiny_skia::LineCap::Round,
            ..Default::default()
        };
        self.pixels
            .stroke_path(&path, &ink(line), &stroke, to, None);
    }
}

/// What a picture was drawn with.
#[derive(Clone, PartialEq)]
struct Drawn {
    device: &'static str,
    size: [u32; 2],
    theme: Theme,
    lit: Option<usize>,
    pointed: Option<usize>,
}

/// A device on the screen.
#[derive(Default)]
pub struct Picture {
    drawn: Option<(Drawn, TextureHandle)>,
}

/// Around a device, in points: for its lines.
const EDGE: f32 = 4.0;

impl Picture {
    /// Shows a device in the area of `ui`, with all its keys in `free`.
    /// `about` gives what a key does and whether the user changed that.
    /// Returns the key that was clicked.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        free: Rect,
        device: &'static Device,
        selected: Option<VirtualKey>,
        about: impl Fn(VirtualKey) -> (String, bool),
    ) -> Option<VirtualKey> {
        let t = Theme::of(ui.ctx());
        let area = ui.max_rect().shrink(EDGE);
        let free = free.shrink(EDGE);
        let size = device.bounds.size();
        // As large as fits. If a key can be chosen, the part without keys may
        // be behind the card, so that the keys are larger.
        let clear = if selected.is_some() {
            device.used
        } else {
            size.y
        };
        let scale = (area.height() / size.y)
            .min(free.height() / clear)
            .min(area.width() / size.x)
            // The small ones would be out of proportion.
            .min(
                if device.used < size.y * 0.8 {
                    620.0
                } else {
                    420.0
                } / size.y,
            );
        let top = if size.y * scale <= free.height() {
            free.center().y - size.y * scale / 2.0
        } else {
            free.center().y - clear * scale / 2.0
        };
        let top = top
            .min(area.bottom() - size.y * scale)
            .max(area.top())
            .round();
        let left = (area.center().x - size.x * scale / 2.0).round();
        let rect = Rect::from_min_size(pos2(left, top), size * scale);
        let place = |p: Point| rect.min + (pos(p) - device.bounds.min) * scale;

        let whole = ui.interact(rect, ui.scope_id().with("device"), Sense::hover());
        // Not if an open list is over it, nor on the card.
        let pointer = ui.input(|i| i.pointer.hover_pos());
        let pointer = pointer.filter(|p| whole.contains_pointer() && free.contains(*p));
        let pointer = pointer.map(|p| {
            let p = device.bounds.min + (p - rect.min) / scale;
            [p.x, p.y]
        });
        let pointed = pointer.and_then(|p| {
            // The last one is on top.
            let found = device.keys.iter().rposition(|k| inside(&k.base, p));
            found.filter(|&i| device.sends(&device.keys[i]).is_some())
        });

        let mut clicked = None;
        let mut focus = None;
        let (mut hovered, mut tip) = (None, String::new());
        let mut marks = Vec::new();
        for (i, key) in device.keys.iter().enumerate() {
            let Some(sends) = device.sends(key) else {
                continue;
            };
            let around = bounds(&key.base);
            let hit = Rect::from_min_max(
                place([around.left(), around.top()]),
                place([around.right(), around.bottom()]),
            );
            // For the keyboard and screen readers. The pointer goes by the
            // shape, as these overlap.
            let id = whole.id.with(i);
            let response = ui.interact(hit, id, Sense::click());
            let (does, changed) = about(sends);
            let name = crate::app::key_title(sends);
            response.widget_info(|| {
                egui::WidgetInfo::selected(egui::Role::Button, true, selected == Some(sends), name)
            });
            if response.has_focus() {
                focus = Some(i);
            }
            if response.clicked() {
                let by_pointer = response.interact_pointer_pos().is_some();
                let at = if by_pointer { pointed } else { Some(i) };
                clicked = at.and_then(|i| device.sends(&device.keys[i]));
            }
            if pointed == Some(i) {
                tip = format!("{}: {does}", crate::app::button_title(sends));
            }
            if changed {
                marks.push(i);
            }
            if response.hovered() {
                hovered = Some(response);
            }
        }
        if let Some(hovered) = hovered.filter(|_| pointed.is_some()) {
            hovered.on_hover_text_at_pointer(tip);
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }

        let ppp = ui.ctx().pixels_per_point();
        let outer = rect.expand(EDGE);
        let lit = device
            .keys
            .iter()
            .position(|k| selected.is_some() && device.sends(k) == selected);
        let wanted = Drawn {
            device: &device.name,
            size: [outer.width(), outer.height()].map(|v| (v * ppp).round() as u32),
            theme: t,
            lit,
            pointed: pointed.or(focus),
        };
        if self.drawn.as_ref().is_none_or(|(d, _)| *d != wanted)
            && let Some(image) = device.draw(&wanted, scale * ppp, ppp)
        {
            let texture = ui
                .ctx()
                .load_texture("device", image, egui::TextureOptions::LINEAR);
            self.drawn = Some((wanted, texture));
        }
        if let Some((_, texture)) = &self.drawn {
            let all = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
            ui.painter().image(texture.id(), outer, all, Color32::WHITE);
        }
        for (i, key) in device.keys.iter().enumerate() {
            let ink = if lit == Some(i) { t.on_primary } else { t.text };
            label(ui, key, place(key.label_at), scale, ink);
        }
        for i in marks {
            let key = &device.keys[i];
            let around = bounds(&key.top);
            // In the corner that is nearest to the top right.
            let far = |p: &&Point| (p[0] - around.right()).hypot(p[1] - around.top());
            let corner = key.top.iter().min_by(|a, b| far(a).total_cmp(&far(b)));
            let Some(&corner) = corner else { continue };
            let at = place(corner).lerp(place(key.label_at), 0.28);
            let ink = if lit == Some(i) {
                t.on_primary
            } else {
                t.accent
            };
            ui.painter().circle_filled(at, 2.6, ink);
        }
        clicked
    }
}

/// Writes a key's label, as large as fits.
fn label(ui: &Ui, key: &Outline, at: Pos2, scale: f32, ink: Color32) {
    if key.label.is_empty() || key.shape == Shape::Flat {
        return;
    }
    let mut room = vec2(key.room[0], key.room[1]) * scale;
    if key.turn.abs() > 45.0 {
        room = room.yx();
    }
    if symbol(ui, &key.label, at, room.min_elem().min(24.0) * 0.5, ink) {
        return;
    }
    let layout = |size: f32| {
        // The programmable keys have a square with their number.
        let text = key.label.trim_start_matches('\u{25A1}').to_owned();
        ui.painter().layout_no_wrap(text, regular(size), ink)
    };
    let size = (room.y * 0.5).min(13.0);
    let width = layout(13.0).size().x * size / 13.0;
    let size = size * (room.x * 0.7 / width).min(1.0);
    if size < 4.0 {
        return;
    }
    // Half points: enough, and few sizes of letters.
    let text = layout((size * 2.0).floor() / 2.0);
    let corner = at - text.size() / 2.0;
    let shape = TextShape::new(corner, text, ink)
        .with_angle_and_anchor(key.turn.to_radians(), Align2::CENTER_CENTER);
    ui.painter().add(shape);
}

/// Draws the labels that are no text, `size` high. The font has none of them.
fn symbol(ui: &Ui, label: &str, at: Pos2, size: f32, ink: Color32) -> bool {
    let line = egui::Stroke::new((size * 0.14).clamp(1.0, 1.5), ink);
    let half = size / 2.0;
    let lines = |points: &[(f32, f32)]| {
        let points = points.iter().map(|p| at + vec2(p.0, p.1) * half);
        ui.painter().line(points.collect(), line);
    };
    let square = |x: f32, y: f32, to: f32| {
        lines(&[(x, y), (to + x, y), (to + x, to + y), (x, to + y), (x, y)]);
    };
    let triangle = |turn: f32| {
        let turn = egui::emath::Rot2::from_angle(turn.to_radians());
        let points = [vec2(0.0, -0.8), vec2(0.9, 0.7), vec2(-0.9, 0.7)];
        let points = points.map(|p| at + turn * p * half).to_vec();
        let shape = egui::Shape::convex_polygon(points, ink, egui::Stroke::NONE);
        ui.painter().add(shape);
    };
    match label {
        "\u{25B2}" => triangle(0.0),
        "\u{25B6}" => triangle(90.0),
        "\u{25BC}" => triangle(180.0),
        "\u{25C0}" => triangle(270.0),
        "\u{25A1}" => square(-0.8, -0.8, 1.6),
        // Two windows.
        "\u{29C9}" => {
            square(-0.9, -0.4, 1.3);
            lines(&[
                (-0.4, -0.4),
                (-0.4, -0.9),
                (0.9, -0.9),
                (0.9, 0.4),
                (0.4, 0.4),
            ]);
        }
        "\u{21B5}" => {
            lines(&[(0.9, -0.8), (0.9, 0.3), (-0.9, 0.3)]);
            lines(&[(-0.4, -0.2), (-0.9, 0.3), (-0.4, 0.8)]);
        }
        // A cogwheel.
        "\u{2699}" => {
            ui.painter().circle_stroke(at, half * 0.55, line);
            for i in 0..8 {
                let way = egui::Vec2::angled(i as f32 * std::f32::consts::FRAC_PI_4) * half;
                ui.painter().line_segment([at + way * 0.6, at + way], line);
            }
        }
        _ => return false,
    }
    true
}

impl Device {
    /// Whether it has a cap to push, or is a mouse or a keyboard.
    pub fn has_cap(&self) -> bool {
        !self.discs.is_empty()
    }

    /// `scale` is in pixels for a unit, `line` in pixels for a point.
    fn draw(&self, wanted: &Drawn, scale: f32, line: f32) -> Option<ColorImage> {
        let inks = Inks::of(&wanted.theme);
        let [width, height] = wanted.size;
        let mut c = Canvas {
            pixels: tiny_skia::Pixmap::new(width, height)?,
            scale,
            line,
            origin: self.bounds.min - vec2(EDGE, EDGE) * line / scale,
        };
        for (i, body) in self.body.iter().enumerate() {
            c.draw(body, Some(inks.body[i % 2]), inks.body_line, 1.3);
        }
        for l in &self.lines {
            c.draw(l, None, inks.line, 1.0);
        }
        for (plate, screen) in &self.screens {
            let fill = if *plate { inks.cap } else { inks.screen };
            c.draw(screen, Some(fill), inks.line, 1.0);
        }
        for (kind, disc) in &self.discs {
            let (fill, ink, width) = match kind {
                Part::Ring => (inks.body[1], inks.ring, 2.4),
                Part::Cone => (inks.cone, inks.line, 1.0),
                Part::Cap => (inks.cap, inks.cap_line, 1.6),
            };
            c.draw(disc, Some(fill), ink, width);
        }
        for (i, key) in self.keys.iter().enumerate() {
            let lit = wanted.lit == Some(i);
            let [base, edge, mut top, line] = if lit { inks.lit } else { inks.key };
            if wanted.pointed == Some(i) && !lit {
                top = top.lerp_to_gamma(wanted.theme.primary, 0.3);
            }
            // The parts of a cross only show when they are lit.
            if key.shape == Shape::Part && !lit && wanted.pointed != Some(i) {
                continue;
            }
            c.draw(&key.base, Some(base), edge, 1.4);
            c.draw(&key.top, Some(top), line, 0.9);
        }
        let size = [width as usize, height as usize];
        Some(ColorImage::from_rgba_premultiplied(size, c.pixels.data()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_model_has_its_picture() {
        // Code names, a bare cap, and a receiver for anything.
        let without = [
            "Lipari",
            "Giotto",
            "SpaceMouse Module",
            "Universal Receiver",
        ];
        for m in rustmouse_hid::devices::MODELS {
            let found = of_model(m.name).is_some();
            assert_eq!(found, !without.contains(&m.name), "{}", m.name);
        }
    }

    #[test]
    fn pictures_have_all_keys() {
        let count = |name: &str| {
            let keys = &of_model(name).unwrap().keys;
            keys.iter().filter(|k| k.shape != Shape::Cross).count()
        };
        assert_eq!(count("SpaceMouse Pro"), 15);
        assert_eq!(count("SpaceMouse Enterprise"), 31);
        assert_eq!(count("SpacePilot Pro"), 29);
        assert_eq!(count("Numpad Pro"), 25);
        for d in all() {
            for k in &d.keys {
                // The top is on its base, and the label on the top.
                let around = bounds(&k.base).expand(0.5);
                assert!(
                    around.contains_rect(bounds(&k.top)),
                    "{} {}",
                    d.name,
                    k.label
                );
                if k.shape != Shape::Flat {
                    assert!(inside(&k.base, k.label_at), "{} {}", d.name, k.label);
                }
            }
        }
        let pro = of_model("SpaceMouse Pro").unwrap();
        let mut sent: Vec<_> = pro.keys.iter().filter_map(|k| pro.sends(k)).collect();
        sent.sort_by_key(|k| k.value());
        sent.dedup();
        assert_eq!(sent.len(), 15);
    }
}
