//! Small pictures: applications, commands, and how the cap is moved.
//!
//! Icons come from the applications themselves ([`rmservice::icons`]).

use std::collections::HashMap;
use std::f32::consts::{PI, TAU};
use std::path::Path;
use std::rc::Rc;

use eframe::egui::{
    self, Color32, ColorImage, Context, Pos2, Rect, Shape, Stroke, TextureHandle, Ui, pos2, vec2,
};
use rmservice::commands::Command;
use rmservice::icons::{self, Icons};
use rmservice::profile::Profile;
use rmservice::settings::Does;
use tidy_ui::{Glyph, Icon, Theme};

/// Icons that were read, and where there are none.
#[derive(Default)]
pub struct Pictures {
    apps: HashMap<String, Option<TextureHandle>>,
    /// By application and name.
    icons: HashMap<(&'static str, String), Option<TextureHandle>>,
    /// The icons were made for a dark background.
    dark: bool,
    /// Where those of the application on the page come from.
    source: Option<(&'static str, Icons)>,
    /// The names of commands' icons, by application and ID.
    commands: HashMap<(&'static str, String), Option<String>>,
    /// The name of the last action's icon.
    action: Option<(&'static str, String, Does, Option<String>)>,
    offered: Option<(&'static str, Rc<[String]>)>,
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

    /// The icons of an application.
    pub fn source(&mut self, app: Option<&'static Profile>) -> &Icons {
        let title = app.map_or("", |p| p.title);
        if self.source.as_ref().is_none_or(|s| s.0 != title) {
            self.source = Some((title, Icons::of(app)));
        }
        &self.source.as_ref().expect("made above").1
    }

    /// An icon by its name.
    pub fn icon(
        &mut self,
        ctx: &Context,
        app: Option<&'static Profile>,
        name: &str,
    ) -> Option<Icon> {
        let dark = Theme::of(ctx).dark;
        if std::mem::replace(&mut self.dark, dark) != dark {
            self.icons.clear();
        }
        // Ours are the same everywhere.
        let app = app.filter(|_| !name.starts_with("own:"));
        let id = (app.map_or("", |p| p.title), name.to_owned());
        if !self.icons.contains_key(&id) {
            let file = match app {
                Some(_) => self.source(app).named(name),
                None => icons::own(name),
            };
            let size = pixels(ctx);
            let drawn = file.and_then(|f| rustmouse_radial::draw_icon(&f, size, dark));
            let texture = drawn.map(|mut bgra| {
                for p in bgra.as_chunks_mut::<4>().0 {
                    p.swap(0, 2);
                }
                let image = ColorImage::from_rgba_premultiplied([size as usize; 2], &bgra);
                ctx.load_texture(name, image, egui::TextureOptions::LINEAR)
            });
            self.icons.insert(id.clone(), texture);
        }
        let texture = self.icons[&id].as_ref()?;
        Some(Icon::Image(texture.id()))
    }

    /// Of a command.
    pub fn command(
        &mut self,
        ctx: &Context,
        app: Option<&'static Profile>,
        command: &Command,
    ) -> Option<Icon> {
        let id = (app.map_or("", |p| p.title), command.id.clone());
        let name = match self.commands.get(&id) {
            Some(name) => name.clone(),
            None => {
                let name = self
                    .source(app)
                    .name_for(&command.label, &Does::Command(command.id.clone()));
                self.commands.insert(id, name.clone());
                name
            }
        };
        self.icon(ctx, app, &name?)
    }

    /// The name of an action's own icon.
    pub fn name_for(
        &mut self,
        app: Option<&'static Profile>,
        label: &str,
        does: &Does,
    ) -> Option<String> {
        let title = app.map_or("", |p| p.title);
        match &self.action {
            Some((a, l, d, name)) if (*a, &**l, d) == (title, label, does) => name.clone(),
            _ => {
                let name = self.source(app).name_for(label, does);
                self.action = Some((title, label.into(), does.clone(), name.clone()));
                name
            }
        }
    }

    /// The names of the application's icons.
    pub fn offered(&mut self, app: Option<&'static Profile>) -> Rc<[String]> {
        let title = app.map_or("", |p| p.title);
        match &self.offered {
            Some((a, names)) if *a == title => names.clone(),
            _ => {
                let names: Rc<[String]> = self.source(app).offered().into();
                self.offered = Some((title, names.clone()));
                names
            }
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

/// How far the cap is moved one way: from the middle, -1 to 1.
pub fn deflection(ui: &mut Ui, name: &str, value: f32) {
    let t = Theme::of(ui.ctx());
    let size = vec2(ui.available_width(), 24.0);
    let (rect, response) = ui.allocate_exact_size(size, egui::Sense::hover());
    let value = value.clamp(-1.0, 1.0);
    response.widget_info(|| {
        let mut info = egui::WidgetInfo::labeled(egui::Role::ProgressIndicator, true, name);
        info.value = Some(f64::from(value));
        info
    });
    let groove = Rect::from_center_size(rect.center(), vec2(rect.width(), 6.0));
    ui.painter().rect_filled(groove, 3.0, t.control);
    let middle = groove.center();
    let end = pos2(middle.x + value * groove.width() / 2.0, middle.y);
    let bar = Rect::from_two_pos(middle, end).expand2(vec2(0.0, 3.0));
    ui.painter().rect_filled(bar, 3.0, t.accent);
    let mark = Rect::from_center_size(middle, vec2(2.0, 12.0));
    ui.painter().rect_filled(mark, 1.0, t.dim);
}

/// A picture that fills `rect`, with its name for screen readers.
pub fn image(ui: &mut Ui, rect: Rect, texture: egui::TextureId, name: &str) {
    let response = ui.allocate_rect(rect, egui::Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, name));
    ui.painter().image(texture, rect, whole(), Color32::WHITE);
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
