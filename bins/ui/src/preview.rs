//! Pictures of radial menus, drawn like the real ones.

use crate::pictures::Pictures;
use eframe::egui::{self, ColorImage, Rect, Sense, TextureHandle, Ui, Vec2};
use rmservice::profile::Profile;
use rmservice::settings::{ItemText, MenuText};
use tidy3dmouse_radial::{Canvas, Glow, INNER, Item, MARGIN, Menu, OUTER, Theme, item_at};

#[derive(Default)]
pub struct Preview {
    /// The menu with its icons, and what it was made of.
    menu: Option<(MenuText, Menu)>,
    picture: Option<Picture>,
    /// The item that is being moved.
    dragged: Option<usize>,
}

/// Seconds that a highlight takes.
const LIGHT: f32 = 0.1;

struct Picture {
    canvas: Canvas,
    scale: f32,
    /// The highlighted item, and how far the highlights are.
    light: Option<usize>,
    glow: Glow,
    texture: TextureHandle,
}

impl Picture {
    fn new(ui: &Ui, menu: &Menu, scale: f32, light: Option<usize>) -> Result<Self, String> {
        let canvas = Canvas::new(menu.clone(), Theme::system(), scale);
        let canvas = canvas.map_err(|e| e.to_string())?;
        let texture = ui.ctx().load_texture(
            "menu",
            ColorImage::filled([1, 1], egui::Color32::TRANSPARENT),
            egui::TextureOptions::LINEAR,
        );
        let glow = Glow::of(menu.items.len(), light);
        let mut picture = Self {
            canvas,
            scale,
            light,
            glow,
            texture,
        };
        picture.draw()?;
        Ok(picture)
    }

    fn draw(&mut self) -> Result<(), String> {
        let drawn = self.canvas.draw_part(self.light, &self.glow, 1.0);
        drawn.map_err(|e| e.to_string())?;
        let (mut pixels, size) = self.canvas.picture();
        for p in pixels.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
        let image = ColorImage::from_rgba_premultiplied([size, size], &pixels);
        self.texture.set(image, egui::TextureOptions::LINEAR);
        Ok(())
    }

    /// Goes on to another highlight.
    fn light(&mut self, ui: &Ui, light: Option<usize>) -> Result<(), String> {
        let part = match ui.style().animation_time > 0.0 {
            true => ui.input(|i| i.stable_dt.min(0.05)) / LIGHT,
            false => 1.0,
        };
        let moved = self.glow.step(light, part);
        if moved {
            ui.ctx().request_repaint();
        }
        if moved || std::mem::replace(&mut self.light, light) != light {
            self.light = light;
            self.draw()?;
        }
        Ok(())
    }
}

impl Preview {
    /// Shows a menu in the middle of `area`. A click on an item selects it,
    /// and items can be dragged to other places.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        profile: Option<&'static Profile>,
        menu: &mut MenuText,
        selected: &mut Option<usize>,
        pictures: &mut Pictures,
    ) {
        // As large as the real one, if there is room.
        let real = 2.0 * (OUTER + MARGIN);
        let side = real.min(area.width()).min(area.height()).max(100.0);
        let rect = Rect::from_center_size(area.center(), Vec2::splat(side));
        let response = ui.interact(rect, ui.scope_id().with("menu"), Sense::click_and_drag());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Radial menu"));
        let count = menu.items.len();
        let item = |p: egui::Pos2| {
            let p = (p - rect.center()) * real / side;
            let inside = (INNER..=OUTER).contains(&p.length());
            item_at(count, p.x, p.y).filter(|_| inside)
        };
        let pointed = response.hover_pos().and_then(item);
        if response.clicked() && pointed.is_some() {
            *selected = pointed;
        }
        if response.drag_started() {
            let origin = ui.input(|i| i.pointer.press_origin());
            self.dragged = origin.and_then(item);
            *selected = self.dragged.or(*selected);
        }
        if let Some(from) = self.dragged.filter(|&i| i < count) {
            let to = response.interact_pointer_pos().and_then(item);
            if let Some(to) = to.filter(|&to| to != from) {
                let moved = menu.items.remove(from);
                menu.items.insert(to, moved);
                self.dragged = Some(to);
                *selected = self.dragged;
            }
            ui.set_cursor_icon(egui::CursorIcon::Grabbing);
        } else if pointed.is_some() {
            ui.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if !response.dragged() {
            self.dragged = None;
        }
        if self.menu.as_ref().is_none_or(|m| m.0 != *menu) {
            let source = pictures.source(profile);
            let item = |i: &ItemText| {
                let chosen = i.icon.as_ref().and_then(|name| source.named(name));
                let own = || source.named(&source.name_for(&i.label, &i.does)?);
                Item {
                    label: i.label.clone(),
                    icon: chosen.or_else(own),
                }
            };
            let shown = Menu {
                title: menu.title.clone(),
                items: menu.items.iter().map(item).collect(),
            };
            self.menu = Some((menu.clone(), shown));
            self.picture = None;
        }
        // The one in the card, so that it is clear which that is.
        let light = selected.or(pointed);
        let scale = ui.ctx().pixels_per_point() * side / real;
        let menu = &self.menu.as_ref().expect("made above").1;
        let drawn = match &mut self.picture {
            Some(picture) if picture.scale == scale => picture.light(ui, light),
            old => Picture::new(ui, menu, scale, light).map(|new| *old = Some(new)),
        };
        if let Err(e) = drawn {
            tidy_ui::error(ui, &e);
        }
        if let Some(Picture { texture, .. }) = &self.picture {
            let white = egui::Color32::WHITE;
            let whole = Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
            ui.painter().image(texture.id(), rect, whole, white);
        }
    }
}
