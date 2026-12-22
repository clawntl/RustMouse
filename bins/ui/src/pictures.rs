//! Small pictures: applications, commands, and how the cap is moved.
//!
//! Icons come from the applications themselves ([`rmservice::icons`]).

use std::collections::HashMap;
use std::f32::consts::{PI, TAU};
use std::path::Path;

use eframe::egui::{
    self, Color32, ColorImage, Context, Pos2, Rect, Shape, Stroke, TextureHandle, Ui, pos2, vec2,
};
use rmservice::commands::Command;
use rmservice::icons;
use rmservice::profile::{Action, Profile};
use rmservice::settings::Does;
use tidy_ui::{Glyph, Icon, Theme};

/// Icons that were read, and where there are none.
#[derive(Default)]
pub struct Pictures {
    apps: HashMap<String, Option<TextureHandle>>,
    /// Of commands and views, by application and action.
    actions: HashMap<(&'static str, String), Entry>,
    /// The icons were made for a dark background.
    dark: bool,
}

enum Entry {
    None,
    File(Vec<u8>),
    Ready(TextureHandle),
}

fn pixels(ctx: &Context) -> u32 {
    (16.0 * ctx.pixels_per_point()).round() as u32
}

impl Pictures {
    /// Of an application in the list, whose program may be known.
    pub fn app(&mut self, ctx: &Context, name: &str, path: Option<&Path>) -> Icon {
        let dark = Theme::of(ctx).dark;
        let id = match name {
            "" => return Glyph::Window.into(),
            // It runs in the browser: no program to read an icon from. The
            // drawing has another grey on a dark background.
            "Onshape" => format!("{name} {dark}"),
            _ => name.into(),
        };
        let found = self.apps.entry(id).or_insert_with(|| {
            let size = pixels(ctx);
            let square = [size as usize; 2];
            let image = if name == "Onshape" {
                let file = include_bytes!("onshape.svg");
                let mut bgra = rustmouse_radial::draw_icon(file, size, dark)?;
                for p in bgra.as_chunks_mut::<4>().0 {
                    p.swap(0, 2);
                }
                ColorImage::from_rgba_premultiplied(square, &bgra)
            } else {
                let of_file = |p| icons::of_file(p, 0, size);
                let rgba = path
                    .and_then(of_file)
                    .or_else(|| icons::application(name, size))?;
                ColorImage::from_rgba_unmultiplied(square, &rgba)
            };
            Some(ctx.load_texture(name, image, egui::TextureOptions::LINEAR))
        });
        let image = found.as_ref().map(|t| Icon::Image(t.id()));
        image.unwrap_or(Glyph::Window.into())
    }

    /// Reads the icons of commands, all at once: they are in few files.
    pub fn read(&mut self, profile: &'static Profile, commands: &[&Command]) {
        let new: Vec<_> = commands
            .iter()
            .filter(|c| {
                let key = (profile.title, c.id.clone());
                !self.actions.contains_key(&key)
            })
            .collect();
        if new.is_empty() {
            return;
        }
        let items: Vec<_> = new
            .iter()
            .map(|c| {
                // Once for each command, as they are remembered here.
                let id: &'static str = c.id.clone().leak();
                (c.label.clone(), Some(Action::Command(id)))
            })
            .collect();
        for (c, file) in new.iter().zip(icons::preview(Some(profile), &items)) {
            let entry = file.map_or(Entry::None, Entry::File);
            self.actions.insert((profile.title, c.id.clone()), entry);
        }
    }

    /// Of a command whose icon was [`read`](Self::read).
    pub fn command(&mut self, ctx: &Context, profile: &Profile, id: &str) -> Option<Icon> {
        self.ready(ctx, (profile.title, id.into()))
    }

    /// Of a view.
    pub fn view(&mut self, ctx: &Context, key: &str) -> Option<Icon> {
        let id = ("", key.to_owned());
        if !self.actions.contains_key(&id) {
            let items = [(String::new(), Does::Button(key.into()).action())];
            let file = icons::preview(None, &items).remove(0);
            let entry = file.map_or(Entry::None, Entry::File);
            self.actions.insert(id.clone(), entry);
        }
        self.ready(ctx, id)
    }

    fn ready(&mut self, ctx: &Context, id: (&'static str, String)) -> Option<Icon> {
        let dark = Theme::of(ctx).dark;
        if std::mem::replace(&mut self.dark, dark) != dark {
            // The files are not kept: read again, for the other colours.
            self.actions.clear();
            return None;
        }
        let entry = self.actions.get_mut(&id)?;
        if let Entry::File(file) = entry {
            let size = pixels(ctx);
            *entry = match rustmouse_radial::draw_icon(file, size, dark) {
                Some(mut bgra) => {
                    for p in bgra.as_chunks_mut::<4>().0 {
                        p.swap(0, 2);
                    }
                    let image = ColorImage::from_rgba_premultiplied([size as usize; 2], &bgra);
                    let options = egui::TextureOptions::LINEAR;
                    Entry::Ready(ctx.load_texture(&id.1, image, options))
                }
                None => Entry::None,
            };
        }
        match entry {
            Entry::Ready(t) => Some(Icon::Image(t.id())),
            _ => None,
        }
    }
}

/// How the cap is moved for one of the six directions of the speeds.
pub fn motion(ui: &Ui, rect: Rect, axis: usize, reversed: bool, on: bool) {
    let t = Theme::of(ui.ctx());
    let unit = rect.width() / 56.0;
    let at = |x: f32, y: f32| rect.min + vec2(x, y) * unit;
    let fade = |c: Color32| match on && ui.is_enabled() {
        true => c,
        false => c.gamma_multiply(0.4),
    };
    let painter = ui.painter();
    let (cap, side) = match t.dark {
        true => (t.hover, t.control),
        false => (t.plate, t.control),
    };
    let edge = Stroke::new(1.0, fade(t.dim));

    // Part of an ellipse, from one angle to another.
    let arc = |x: f32, y: f32, rx: f32, ry: f32, from: f32, to: f32| -> Vec<Pos2> {
        let steps = 28;
        (0..=steps)
            .map(|i| from + (to - from) * i as f32 / steps as f32)
            .map(|a| at(x + rx * a.cos(), y + ry * a.sin()))
            .collect()
    };
    let arrow = |mut points: Vec<Pos2>| {
        if reversed {
            points.reverse();
        }
        let ink = fade(t.accent);
        let end = points[points.len() - 1];
        // The line stops inside the head.
        let head = 7.0 * unit;
        let before = points.iter().rposition(|p| p.distance(end) >= head);
        let before = before.unwrap_or(0);
        let way = (end - points[before]).normalized();
        points.truncate(before + 1);
        points.push(end - way * head * 0.7);
        painter.line(points, Stroke::new(2.2 * unit, ink));
        let across = way.rot90() * 4.4 * unit;
        let back = end - way * head;
        let tip = vec![end, back + across, back - across];
        painter.add(Shape::convex_polygon(tip, ink, Stroke::NONE));
    };
    let draw_cap = || {
        let (x, top, bottom) = (28.0, 23.0, 33.0);
        let mut outline = arc(x, top, 14.0, 5.5, PI, TAU);
        outline.extend(arc(x, bottom, 12.5, 5.5, 0.0, PI));
        painter.add(Shape::convex_polygon(outline, fade(side), edge));
        // Without the first point again at the end: egui wants different ones.
        let face = arc(x, top, 14.0, 5.5, 0.0, TAU * 27.0 / 28.0);
        painter.add(Shape::convex_polygon(face, fade(cap), edge));
    };

    match axis {
        // Behind the cap, then in front of it.
        0 => {
            draw_cap();
            arrow(vec![at(8.0, 48.0), at(48.0, 48.0)]);
        }
        1 => {
            draw_cap();
            arrow(vec![at(50.0, 44.0), at(50.0, 10.0)]);
        }
        2 => {
            draw_cap();
            arrow(vec![at(40.0, 50.0), at(53.0, 14.0)]);
        }
        3 => {
            draw_cap();
            arrow(arc(43.0, 27.0, 10.0, 17.0, 1.35, -1.35));
        }
        4 => {
            draw_cap();
            arrow(arc(28.0, 30.0, 24.0, 13.0, PI - 0.15, 0.15));
        }
        _ => {
            arrow(arc(28.0, 34.0, 24.0, 25.0, PI + 0.35, TAU - 0.35));
            draw_cap();
        }
    }
}

/// All directions together: the cap with an arrow to each side.
pub fn overall(ui: &Ui, rect: Rect) {
    let t = Theme::of(ui.ctx());
    let unit = rect.width() / 56.0;
    let at = |x: f32, y: f32| rect.min + vec2(x, y) * unit;
    let ink = t.accent;
    let middle = at(28.0, 28.0);
    ui.painter()
        .circle(middle, 9.0 * unit, t.hover, Stroke::new(1.0, t.dim));
    for way in [
        vec2(1.0, 0.0),
        vec2(0.0, 1.0),
        vec2(-1.0, 0.0),
        vec2(0.0, -1.0),
    ] {
        let (tip, back) = (middle + way * 24.0 * unit, middle + way * 17.0 * unit);
        let across = way.rot90() * 4.4 * unit;
        let head = vec![tip, back + across, back - across];
        ui.painter()
            .add(Shape::convex_polygon(head, ink, Stroke::NONE));
    }
}

/// The whole of a texture.
pub fn whole() -> Rect {
    Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0))
}
