//! Pictures of radial menus, drawn like the real ones.

use eframe::egui::{self, ColorImage, Rect, Sense, TextureHandle, Ui, Vec2};
use rmservice::icons;
use rmservice::profile::Profile;
use rmservice::settings::MenuText;
use rustmouse_radial::{INNER, Item, MARGIN, Menu, OUTER, Theme, item_at, render};

#[derive(Default)]
pub struct Preview {
    /// The menu with its icons, and what it was made of.
    menu: Option<(MenuText, Menu)>,
    /// The picture, with the highlighted item and the scale.
    picture: Option<(Option<usize>, f32, TextureHandle)>,
}

impl Preview {
    /// Shows a menu in the middle of `area`; a click on an item selects it.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        profile: Option<&Profile>,
        menu: &MenuText,
        selected: &mut Option<usize>,
    ) {
        if self.menu.as_ref().is_none_or(|m| m.0 != *menu) {
            let items: Vec<_> = menu
                .items
                .iter()
                .map(|i| (i.label.clone(), i.does.action()))
                .collect();
            let icons = icons::preview(profile, &items);
            let shown = Menu {
                title: menu.title.clone(),
                items: items
                    .into_iter()
                    .zip(icons)
                    .map(|((label, _), icon)| Item { label, icon })
                    .collect(),
            };
            self.menu = Some((menu.clone(), shown));
            self.picture = None;
        }
        // As large as the real one, if there is room.
        let real = 2.0 * (OUTER + MARGIN);
        let side = real.min(area.width()).min(area.height()).max(100.0);
        let rect = Rect::from_center_size(area.center(), Vec2::splat(side));
        let response = ui.interact(rect, ui.scope_id().with("menu"), Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Radial menu"));
        let pointed = response.hover_pos().and_then(|p| {
            let p = (p - rect.center()) * real / side;
            let inside = (INNER..=OUTER).contains(&p.length());
            item_at(menu.items.len(), p.x, p.y).filter(|_| inside)
        });
        if response.clicked() && pointed.is_some() {
            *selected = pointed;
        }
        let light = pointed.or(*selected);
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

/// A 24-bit bitmap file.
pub fn bitmap(image: &ColorImage) -> Vec<u8> {
    let [width, height] = image.resolution();
    let row = (width * 3).next_multiple_of(4);
    let mut out = b"BM".to_vec();
    let size = (54 + row * height) as u32;
    let header = [size, 0, 54, 40, width as u32, height as u32];
    for v in header
        .into_iter()
        .chain([1 | 24 << 16, 0, 0, 2835, 2835, 0, 0])
    {
        out.extend(v.to_le_bytes());
    }
    for line in image.pixels().chunks(width).rev() {
        let start = out.len();
        for p in line {
            out.extend([p.b(), p.g(), p.r()]);
        }
        out.resize(start + row, 0);
    }
    out
}
