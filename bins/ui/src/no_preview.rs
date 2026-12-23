//! In place of the pictures of radial menus, which Windows draws. There are no
//! menus on other systems yet, so nothing asks for them.

use eframe::egui::{Rect, Ui};
use rmservice::profile::Profile;
use rmservice::settings::MenuText;

use crate::pictures::Pictures;

#[derive(Default)]
pub struct Preview;

impl Preview {
    pub fn show(
        &mut self,
        _: &mut Ui,
        _: Rect,
        _: Option<&'static Profile>,
        _: &mut MenuText,
        _: &mut Option<usize>,
        _: &mut Pictures,
    ) {
    }
}
