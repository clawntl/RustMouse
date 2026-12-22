//! Pictures of radial menus, drawn like the real ones.

use crate::pictures::Pictures;
use eframe::egui::{self, ColorImage, Rect, Sense, TextureHandle, Ui, Vec2};
use rmservice::profile::Profile;
use rmservice::settings::{ItemText, MenuText};
use rustmouse_radial::{INNER, Item, MARGIN, Menu, OUTER, Theme, item_at, render};

#[derive(Default)]
pub struct Preview {
    /// The menu with its icons, and what it was made of.
    menu: Option<(MenuText, Menu)>,
    /// The picture, with the highlighted item and the scale.
    picture: Option<(Option<usize>, f32, TextureHandle)>,
    /// The item that is being moved.
    dragged: Option<usize>,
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
        let old = self.picture.as_ref();
        if old.is_none_or(|(l, s, _)| (*l, *s) != (light, scale)) {
            let menu = &self.menu.as_ref().expect("made above").1;
            match render(menu, Theme::system(), scale, light) {
                Ok((mut pixels, size)) => {
                    for p in pixels.as_chunks_mut::<4>().0 {
                        p.swap(0, 2);
                    }
                    let image = ColorImage::from_rgba_premultiplied([size, size], &pixels);
                    let texture =
                        ui.ctx()
                            .load_texture("menu", image, egui::TextureOptions::LINEAR);
                    self.picture = Some((light, scale, texture));
                }
                Err(e) => {
                    tidy_ui::error(ui, &e.to_string());
                }
            }
        }
        if let Some((.., texture)) = &self.picture {
            let white = egui::Color32::WHITE;
            ui.painter()
                .image(texture.id(), rect, crate::pictures::whole(), white);
        }
    }
}
