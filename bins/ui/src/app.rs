//! The window: pages for all applications and for each one.

use std::path::PathBuf;

use eframe::egui::{self, Align, Layout, Rect, Ui};
use rmservice::commands::{self, Command};
use rmservice::profile::{self, PROFILES, Profile};
use rmservice::settings::{Does, Look, SPEED, Settings, Speed, key_name};
use rustmouse_hid::VirtualKey;
use tidy_ui::{Button, Choice, Glyph, Icon, Row};

use crate::device::{self, Device, Picture};
use crate::editor::{self, Editor};
use crate::pictures::{self, Pictures};

/// Which page is open.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Page {
    /// The speeds of all applications.
    General,
    /// One application, by its name in the settings; "" for all without a
    /// page.
    App(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Buttons,
    Speed,
}

pub struct Window {
    path: Option<PathBuf>,
    settings: Settings,
    /// What the file has.
    saved: Settings,
    error: Option<String>,
    page: Page,
    tab: Tab,
    bank: String,
    key: VirtualKey,
    new_app: String,
    commands: Vec<Command>,
    editor: Editor,
    pictures: Pictures,
    /// The device in the pages, and its picture.
    device: &'static Device,
    picture: Picture,
    had_focus: bool,
    /// The file is there, but not as this program writes it.
    unreadable: bool,
    /// Draw a page to this file and exit: frames so far, and the file.
    file: Option<(u32, String)>,
    /// Clicked before that, one after the other.
    clicks: Vec<egui::Pos2>,
}

impl Window {
    /// Shows a device instead of the SpaceMouse Pro.
    pub fn with_device(mut self, device: Option<&'static Device>) -> Self {
        self.device = device.unwrap_or(self.device);
        self
    }

    /// In this look, instead of the one in the settings.
    pub fn with_look(mut self, look: Option<Look>) -> Self {
        if let Some(look) = look {
            self.settings.look = look;
            self.saved.look = look;
        }
        self
    }

    pub fn new(ctx: &egui::Context, path: Option<PathBuf>, picture: Option<Vec<String>>) -> Self {
        tidy_ui::theme::install(ctx);
        let mut window = Self {
            path,
            settings: Settings::default(),
            saved: Settings::default(),
            error: None,
            page: Page::General,
            tab: Tab::Buttons,
            bank: String::new(),
            key: VirtualKey::Menu,
            new_app: String::new(),
            commands: Vec::new(),
            editor: Editor::default(),
            pictures: Pictures::default(),
            device: device::of_model("SpaceMouse Pro").unwrap_or(&device::all()[0]),
            picture: Picture::default(),
            had_focus: false,
            unreadable: false,
            file: None,
            clicks: Vec::new(),
        };
        window.load();
        if let Some(args) = picture {
            let mut args = args.into_iter();
            window.file = args.next().map(|file| (0, file));
            match args.next().as_deref() {
                None | Some("general") => {}
                Some("other") => window.open(Page::App(String::new())),
                Some(app) => window.open(Page::App(app.into())),
            }
            if let Some(bank) = args.next() {
                if bank == "speed" {
                    window.tab = Tab::Speed;
                } else {
                    window.bank = bank;
                }
            }
            if let Some(key) = args.next() {
                let named = |k: &VirtualKey| key_name(*k) == key;
                window.key = VirtualKey::ALL
                    .into_iter()
                    .find(named)
                    .unwrap_or(window.key);
            }
            if let Some(item) = args.next().filter(|i| !i.is_empty()) {
                window.editor.open_menu(item.parse().ok());
            }
            for at in args {
                let (x, y) = at.split_once(',').unwrap_or_default();
                if let (Ok(x), Ok(y)) = (x.parse(), y.parse()) {
                    window.clicks.push(egui::pos2(x, y));
                }
            }
        }
        window
    }

    fn load(&mut self) {
        let Some(path) = &self.path else {
            self.error = Some("There is no folder for the settings.".into());
            return;
        };
        match Settings::load(path) {
            Ok(s) => {
                self.settings = s.clone();
                self.saved = s;
                self.error = None;
                self.unreadable = false;
            }
            Err(e) => {
                // Not overwritten until the user changes something, and kept
                // then.
                self.unreadable = true;
                self.error = Some(format!("The settings file cannot be read: {e}"));
            }
        }
    }

    fn save(&mut self) {
        let Some(path) = &self.path else { return };
        if std::mem::take(&mut self.unreadable)
            && let Err(e) = std::fs::rename(path, path.with_extension("json.old"))
        {
            eprintln!("{e}");
        }
        // Also after a failure: once is enough, until the next change.
        self.saved = self.settings.clone();
        self.error = self
            .settings
            .save(path)
            .err()
            .map(|e| format!("The settings cannot be saved: {e}"));
    }

    fn open(&mut self, page: Page) {
        self.bank = String::new();
        self.commands = Vec::new();
        self.key = VirtualKey::Menu;
        self.tab = Tab::Buttons;
        if let Some(p) = profile_of(&page) {
            self.bank = p.banks[0].0.into();
            self.commands = commands::known(p);
        }
        self.editor = Editor::default();
        self.page = page;
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        let mut open = None;
        let mut names: Vec<&str> = PROFILES.iter().map(|p| p.title).collect();
        let added = self.settings.apps.keys().map(String::as_str);
        names.extend(added.filter(|n| !n.is_empty() && profile_named(n).is_none()));
        // The field for another one stays below the list.
        let height = ui.available_height() - 104.0;
        egui::ScrollArea::vertical()
            .max_height(height)
            .show(ui, |ui| {
                tidy_ui::groove(ui, |ui| {
                    let mut entry = |ui: &mut Ui, page: Page, name: &str, icon: Icon| {
                        let selected = self.page == page;
                        let row = Row {
                            name,
                            icon: Some(icon),
                            selected,
                            ..Row::default()
                        };
                        if tidy_ui::list_row(ui, row).clicked() && !selected {
                            open = Some(page);
                        }
                    };
                    let grid = Glyph::Grid.into();
                    entry(ui, Page::General, "All applications", grid);
                    for name in names {
                        let icon = self.pictures.app(ui.ctx(), name);
                        entry(ui, Page::App(name.into()), name, icon);
                    }
                    let icon = self.pictures.app(ui.ctx(), "");
                    entry(ui, Page::App(String::new()), "Everything else", icon);
                });
            });
        tidy_ui::group(ui, "Add an application");
        let (enter, add) = ui
            .horizontal(|ui| {
                let field = tidy_ui::text_field(ui, &mut self.new_app, "name.exe", 124.0);
                let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let ready = exe_name(&self.new_app).is_some();
                let add = tidy_ui::button_enabled(ui, ready, "Add", Button::Normal);
                (enter, add.clicked())
            })
            .inner;
        if let Some(name) = exe_name(&self.new_app).filter(|_| add || enter) {
            // One with a profile has a page already.
            let name = rmservice::settings::app_name(&name, "");
            if profile_named(&name).is_none() {
                self.settings.apps.entry(name.clone()).or_default();
            }
            self.new_app.clear();
            open = Some(Page::App(name));
        }
        if let Some(page) = open {
            self.open(page);
        }
    }

    fn general(&mut self, ui: &mut Ui) {
        let hint = "Speeds for every application that does not have its own. OrcaSlicer, \
                    SolidCraft and others that read the device themselves have their own settings.";
        tidy_ui::heading_with(ui, "All applications", hint, |ui| {
            let devices: Vec<_> = device::all()
                .iter()
                .map(|d| Choice {
                    value: d.name.clone(),
                    name: &d.name,
                    icon: None,
                })
                .collect();
            let mut name = self.device.name.clone();
            if tidy_ui::dropdown(ui, "Device", &mut name, &devices, 220.0) {
                self.device = device::of_model(&name).unwrap_or(self.device);
            }
        });
        let Self {
            picture,
            device,
            settings,
            ..
        } = self;
        tidy_ui::stage(
            ui,
            SPEEDS,
            |ui, free| {
                picture.show(ui, free, device, None, |_| Default::default());
            },
            |ui| speeds(ui, &mut settings.speed, None),
        );
    }

    fn application(&mut self, ui: &mut Ui, app: &str) {
        let profile = profile_named(app);
        let changed = self
            .settings
            .apps
            .get(app)
            .is_some_and(|a| *a != Default::default());
        let own = profile.is_none() && !app.is_empty();
        let (title, hint) = match app {
            "" => (
                "Everything else",
                "Applications that are not in the list and do not use the device themselves.",
            ),
            "OrcaSlicer" => (app, "OrcaSlicer has its own speed settings."),
            app => (app, ""),
        };
        let reset = if own { "Remove" } else { "Reset all" };
        let reset = tidy_ui::heading_with(ui, title, hint, |ui| {
            tidy_ui::button_enabled(ui, changed || own, reset, Button::Normal).clicked()
        });
        if reset {
            self.settings.apps.remove(app);
            self.editor = Editor::default();
            if own {
                self.open(Page::General);
                return;
            }
        }
        ui.horizontal(|ui| {
            if !app.is_empty() && app != "OrcaSlicer" {
                let tabs = [(Tab::Buttons, "Buttons and menus"), (Tab::Speed, "Speed")];
                tidy_ui::segments(ui, &mut self.tab, &tabs);
                ui.add_space(8.0);
            }
            if let Some(p) = profile.filter(|p| p.banks.len() > 1)
                && self.tab == Tab::Buttons
            {
                let banks: Vec<(String, &str)> = p
                    .banks
                    .iter()
                    .map(|(bank, _)| ((*bank).into(), bank_title(p, bank)))
                    .collect();
                if tidy_ui::segments(ui, &mut self.bank, &banks) {
                    self.editor = Editor::default();
                }
            }
        });
        match self.tab {
            Tab::Buttons => self.buttons(ui, app, profile),
            Tab::Speed => self.speed(ui, app),
        }
    }

    fn speed(&mut self, ui: &mut Ui, app: &str) {
        let general = self.settings.speed;
        let own = self.settings.apps.get(app).and_then(|a| a.speed);
        let mut same = own.is_none();
        let mut shown = own.unwrap_or(general);
        let (picture, device) = (&mut self.picture, self.device);
        tidy_ui::stage(
            ui,
            SPEEDS,
            |ui, free| {
                picture.show(ui, free, device, None, |_| Default::default());
            },
            |ui| speeds(ui, &mut shown, Some(&mut same)),
        );
        let new = (!same).then_some(shown);
        if own != new {
            self.settings.apps.entry(app.into()).or_default().speed = new;
        }
    }

    /// The device with the card for the chosen key, or the key's menu.
    fn buttons(&mut self, ui: &mut Ui, app: &str, profile: Option<&'static Profile>) {
        // Both parts change `self`; one after the other.
        let window = std::cell::RefCell::new(self);
        tidy_ui::stage(
            ui,
            CARD,
            |ui, free| window.borrow_mut().device(ui, free, app, profile),
            |ui| window.borrow_mut().key_card(ui, app, profile),
        );
    }

    fn device(&mut self, ui: &mut Ui, free: Rect, app: &str, profile: Option<&'static Profile>) {
        let does = self.does(app, profile, self.key);
        if self.device.keys_known()
            && self.editor.in_menu(does.as_ref())
            && let Some(Does::Menu(menu)) = does
        {
            return self.editor.menu(ui, free, profile, &menu);
        }
        let mut picture = std::mem::take(&mut self.picture);
        let clicked = picture.show(ui, free, self.device, Some(self.key), |key| {
            let does = self.does(app, profile, key);
            let changed = self.own(app, key).is_some();
            (self.describe(app, does.as_ref(), key), changed)
        });
        self.picture = picture;
        if let Some(key) = clicked.filter(|&k| k != self.key) {
            self.key = key;
            self.editor = Editor::default();
        }
    }

    fn key_card(&mut self, ui: &mut Ui, app: &str, profile: Option<&'static Profile>) {
        if !self.device.keys_known() {
            tidy_ui::title(ui, &self.device.name);
            let text = if self.device.has_cap() {
                "RustMouse does not know yet which signal belongs to which button of this \
                 model, so they cannot be set up. The cap works, with the speeds."
            } else {
                "RustMouse does not change the buttons and keys of this model yet."
            };
            tidy_ui::note(ui, text);
            return;
        }
        let key = self.key;
        let before = self.does(app, profile, key);
        let mut does = before.clone();
        let bank = self.bank.clone();
        let commands: Vec<_> = self
            .commands
            .iter()
            .filter(|c| c.bank == bank || c.bank.is_empty())
            .collect();
        let default = self.default(profile, app, key);
        let context = editor::Context {
            profile,
            commands: &commands,
            // Only a connected application has views and commands.
            connected: !app.is_empty() && app != "OrcaSlicer",
            untouched: untouched(app, key),
            default: default.clone(),
            own: self.own(app, key).is_some(),
        };
        let title = button_title(key);
        self.editor
            .key(ui, &context, &title, &mut does, &mut self.pictures);
        if does != before {
            // Back to what it was: nothing to remember.
            self.set(app, key, does.filter(|d| Some(d) != default.as_ref()));
        }
    }

    /// What the user set.
    fn own(&self, app: &str, key: VirtualKey) -> Option<&Does> {
        let a = self.settings.apps.get(app)?;
        a.buttons.get(&self.bank)?.get(&key_name(key))
    }

    /// What it does without that.
    fn default(&self, profile: Option<&Profile>, app: &str, key: VirtualKey) -> Option<Does> {
        // The server's order: this bank, then the bank "", the user before
        // the profile in each.
        let any = || {
            let a = self.settings.apps.get(app)?;
            a.buttons.get("")?.get(&key_name(key)).cloned()
        };
        let built_in = |bank: &str| profile?.in_bank(bank, key).map(Does::from);
        if self.bank.is_empty() {
            built_in("").or_else(|| {
                let general = || profile::general(key).map(Does::from);
                if profile.is_some() {
                    None
                } else if app.is_empty() {
                    general()
                } else {
                    let rest = self.settings.apps.get("");
                    let rest = rest.and_then(|a| a.buttons.get("")?.get(&key_name(key)).cloned());
                    rest.or_else(general)
                }
            })
        } else {
            built_in(&self.bank).or_else(any).or_else(|| built_in(""))
        }
    }

    fn does(&self, app: &str, profile: Option<&Profile>, key: VirtualKey) -> Option<Does> {
        let own = self.own(app, key).cloned();
        own.or_else(|| self.default(profile, app, key))
    }

    fn set(&mut self, app: &str, key: VirtualKey, does: Option<Does>) {
        let a = self.settings.apps.entry(app.into()).or_default();
        let keys = a.buttons.entry(self.bank.clone()).or_default();
        match does {
            Some(does) => keys.insert(key_name(key), does),
            None => keys.remove(&key_name(key)),
        };
        a.buttons.retain(|_, keys| !keys.is_empty());
        // An application the user added stays in the list.
        if *a == Default::default() && (app.is_empty() || profile_named(app).is_some()) {
            self.settings.apps.remove(app);
        }
    }

    /// One line about what a key does.
    fn describe(&self, app: &str, does: Option<&Does>, key: VirtualKey) -> String {
        match does {
            None => untouched(app, key).into(),
            Some(Does::Nothing) => "Nothing".into(),
            Some(Does::Command(id)) => editor::label_of(&self.commands, id),
            Some(Does::Button(name)) => {
                let named = |k: &VirtualKey| key_name(*k) == *name;
                let key = VirtualKey::ALL.into_iter().find(named);
                format!("View: {}", key.map_or("?", view_title))
            }
            Some(Does::Keys(keys)) => keys.clone(),
            Some(Does::Menu(menu)) => format!("Menu: {}", menu.title),
            Some(Does::Settings) => "RustMouse settings".into(),
        }
    }

    /// Saves the picture once the page has settled.
    fn take_picture(&mut self, ctx: &egui::Context) {
        let Some((frames, file)) = &mut self.file else {
            return;
        };
        *frames += 1;
        if *frames == 12 + 8 * self.clicks.len() as u32 {
            let (file, window) = (file.clone(), ctx.clone());
            let done = egui::ScreenshotCallback::new(move |image| {
                if let Err(e) = std::fs::write(&file, crate::preview::bitmap(&image)) {
                    eprintln!("{e}");
                }
                window.send_viewport_cmd(egui::ViewportCommand::Close);
            });
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(done));
        }
        ctx.request_repaint();
    }
}

impl eframe::App for Window {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.frame(ui);
    }

    fn raw_input_hook(&mut self, _: &egui::Context, input: &mut egui::RawInput) {
        let Some((frames, _)) = self.file else { return };
        if let Some(&pos) = self.clicks.get(frames as usize / 8) {
            input.events.push(egui::Event::PointerMoved(pos));
            if let pressed @ (4 | 5) = frames % 8 {
                input.events.push(egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: pressed == 4,
                    modifiers: Default::default(),
                });
            }
        }
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        if self.settings != self.saved {
            self.save();
        }
    }
}

impl Window {
    fn frame(&mut self, ui: &mut Ui) {
        let ctx = &ui.ctx().clone();
        self.take_picture(ctx);
        let look = match self.settings.look {
            Look::System => egui::ThemePreference::System,
            Look::Light => egui::ThemePreference::Light,
            Look::Dark => egui::ThemePreference::Dark,
        };
        if ctx.options(|o| o.theme_preference) != look {
            ctx.set_theme(look);
        }
        // Another window may have changed the file meanwhile.
        let focus = ctx.input(|i| i.focused);
        if focus && !std::mem::replace(&mut self.had_focus, focus) && self.settings == self.saved {
            self.load();
        }
        self.had_focus = focus;
        tidy_ui::sidebar(ui, |ui| self.sidebar(ui));
        tidy_ui::footer(ui, |ui| {
            match &self.error {
                Some(e) => tidy_ui::error(ui, e),
                None => tidy_ui::note(ui, "Changes are saved and used at once."),
            };
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let looks = [
                    (Look::System, "Like Windows"),
                    (Look::Light, "Light"),
                    (Look::Dark, "Dark"),
                ];
                tidy_ui::segments(ui, &mut self.settings.look, &looks);
            });
        });
        tidy_ui::page(ui, |ui| match self.page.clone() {
            Page::General => self.general(ui),
            Page::App(app) => self.application(ui, &app),
        });
        // Not for every step of a slider.
        if self.settings != self.saved && !ctx.input(|i| i.pointer.any_down()) {
            self.save();
        }
    }
}

/// Widths of the cards.
const CARD: f32 = 460.0;
const SPEEDS: f32 = 780.0;

/// The controls for one set of speeds. `same` is for an application, which may
/// have the same as all.
fn speeds(ui: &mut Ui, speed: &mut Speed, same: Option<&mut bool>) {
    const AXES: [&str; 6] = [
        "Left / right",
        "Up / down",
        "Forward / back",
        "Tilt",
        "Spin",
        "Roll",
    ];
    #[derive(Clone, PartialEq)]
    enum Way {
        Normal,
        Reverse,
        Off,
    }

    let mut on = true;
    if let Some(same) = same {
        let name = "Same as all applications";
        tidy_ui::row(ui, name, "", |ui| tidy_ui::switch(ui, name, same));
        on = !*same;
    }
    ui.add_enabled_ui(on, |ui| {
        let halves = |ui: &mut Ui, add: &mut dyn FnMut(&mut Ui, usize)| {
            ui.spacing_mut().item_spacing.x = 24.0;
            ui.columns(2, |sides| {
                for (i, ui) in sides.iter_mut().enumerate() {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    add(ui, i);
                }
            });
        };
        for line in 0..3 {
            halves(ui, &mut |ui, side| {
                let i = side * 3 + line;
                let name = AXES[i];
                let mut way = match (speed.off[i], speed.reversed[i]) {
                    (true, _) => Way::Off,
                    (_, true) => Way::Reverse,
                    _ => Way::Normal,
                };
                let (reversed, moves) = (speed.reversed[i], !speed.off[i]);
                let mut changed = false;
                tidy_ui::picture_field(
                    ui,
                    |ui, rect| pictures::motion(ui, rect, i, reversed, moves),
                    name,
                    |ui| {
                        let ways = [
                            (Way::Normal, "Normal"),
                            (Way::Reverse, "Reverse"),
                            (Way::Off, "Off"),
                        ];
                        changed = tidy_ui::segments(ui, &mut way, &ways);
                    },
                    |ui| {
                        ui.add_enabled_ui(moves, |ui| {
                            tidy_ui::slider(ui, name, &mut speed.axes[i], SPEED)
                        });
                    },
                );
                if changed {
                    speed.off[i] = way == Way::Off;
                    if way != Way::Off {
                        speed.reversed[i] = way == Way::Reverse;
                    }
                }
            });
        }
        tidy_ui::rule(ui);
        halves(ui, &mut |ui, side| {
            let name = ["Overall speed", "One direction at a time"][side];
            tidy_ui::row(ui, name, "", |ui| {
                if side == 0 {
                    tidy_ui::slider(ui, name, &mut speed.overall, SPEED);
                } else {
                    tidy_ui::switch(ui, name, &mut speed.dominant)
                        .on_hover_text("Only the strongest movement counts");
                    let changed = *speed != Speed::default();
                    if tidy_ui::button_enabled(ui, changed, "Reset", Button::Normal).clicked() {
                        *speed = Speed::default();
                    }
                }
            });
        });
    });
}

fn profile_named(app: &str) -> Option<&'static Profile> {
    PROFILES.iter().find(|p| p.title == app)
}

fn profile_of(page: &Page) -> Option<&'static Profile> {
    match page {
        Page::General => None,
        Page::App(app) => profile_named(app),
    }
}

/// The file name in what the user typed or pasted.
fn exe_name(text: &str) -> Option<String> {
    let text = text.trim().trim_matches('"');
    let name = text.rsplit(['\\', '/']).next()?.trim().to_ascii_lowercase();
    match name.strip_suffix(".exe").unwrap_or(&name) {
        "" => None,
        stem => Some(format!("{stem}.exe")),
    }
}

/// What a bank of a profile is, for people.
fn bank_title(profile: &Profile, bank: &'static str) -> &'static str {
    match bank {
        "swDocPART" => "Part",
        "swDocASSEMBLY" => "Assembly",
        "swDocDRAWING" => "Drawing",
        "PCB_DRAW_PANEL_GAL" => "PCB Editor",
        "EDA_3D_CANVAS" => "3D Viewer",
        "SCHEMATIC_EDITOR" => "Schematic Editor",
        "" if profile.title == "SolidWorks" => "No document",
        "" => "Elsewhere",
        bank => bank,
    }
}

/// A key by name.
pub fn button_title(key: VirtualKey) -> String {
    match key_title(key) {
        n if n.parse::<u8>().is_ok() => format!("Button {n}"),
        name => format!("{name} button"),
    }
}

/// A key as it is printed on the device.
pub fn key_title(key: VirtualKey) -> &'static str {
    use VirtualKey::*;
    match key {
        Menu => "Menu",
        Fit => "Fit",
        Top => "T",
        Left => "L",
        Right => "R",
        Front => "F",
        Bottom => "B",
        Back => "BK",
        RollCw => "Roll",
        RollCcw => "Roll left",
        Iso1 => "ISO 1",
        Iso2 => "ISO 2",
        K1 => "1",
        K2 => "2",
        K3 => "3",
        K4 => "4",
        K5 => "5",
        K6 => "6",
        K7 => "7",
        K8 => "8",
        K9 => "9",
        K10 => "10",
        Esc => "Esc",
        Alt => "Alt",
        Shift => "Shift",
        Ctrl => "Ctrl",
        Rotate => "Lock",
        PanZoom => "Pan/zoom",
        Dominant => "Dominant",
        Plus => "+",
        Minus => "\u{2212}",
    }
}

/// The view a key stands for.
pub fn view_title(key: VirtualKey) -> &'static str {
    use VirtualKey::*;
    match key {
        Fit => "Fit",
        Top => "Top",
        Left => "Left",
        Right => "Right",
        Front => "Front",
        Bottom => "Bottom",
        Back => "Back",
        RollCw => "Roll right",
        RollCcw => "Roll left",
        Iso1 => "Isometric",
        Iso2 => "Isometric 2",
        key => key_title(key),
    }
}

/// What a key does if neither the user nor a profile says so.
fn untouched(app: &str, key: VirtualKey) -> &'static str {
    use VirtualKey::*;
    match key {
        Esc | Alt | Shift | Ctrl => "The keyboard key",
        Rotate => "Lock rotation",
        // Nobody listens there.
        _ if app.is_empty() => "Nothing",
        Fit | Top | Left | Right | Front | Bottom | Back | RollCw | RollCcw | Iso1 | Iso2 => {
            "The application's view"
        }
        _ => "Up to the application",
    }
}

#[cfg(test)]
mod tests {
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT as _, Queryable as _};

    use super::*;

    #[test]
    fn names_of_programs() {
        let name = |s| exe_name(s);
        assert_eq!(name("Blender").as_deref(), Some("blender.exe"));
        assert_eq!(
            name(r#""C:\Apps\Some App.EXE""#).as_deref(),
            Some("some app.exe")
        );
        assert_eq!(name("  "), None);
        assert_eq!(name(".exe"), None);
    }

    struct Test {
        window: Harness<'static, Option<Window>>,
        folder: PathBuf,
    }

    impl Test {
        fn new(name: &str) -> Self {
            let name = format!("rustmouse-ui-{name}-{}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            let path = folder.join("settings.json");
            let window = Harness::builder()
                .with_size([1100.0, 820.0])
                .build_ui_state(
                    move |ui, w: &mut Option<Window>| match w {
                        Some(w) => w.frame(ui),
                        // The fonts come with the next frame.
                        None => *w = Some(Window::new(ui.ctx(), Some(path.clone()), None)),
                    },
                    None,
                );
            let mut window = window;
            window.run();
            Self { window, folder }
        }

        fn click(&mut self, name: &str) {
            // Not the text next to it, which has the same name.
            let all = self.window.get_all_by_label(name);
            let control = all
                .into_iter()
                .find(|n| n.accesskit_node().role() != Role::Label)
                .expect(name);
            control.click();
            self.window.run();
        }

        /// Chooses another kind of action.
        fn kind(&mut self, name: &str) {
            self.window
                .get_by_role_and_label(Role::ComboBox, "Action")
                .click();
            self.window.run();
            self.click(name);
        }

        /// What the file has for a key.
        fn saved(&self, app: &str, bank: &str, key: &str) -> Option<Does> {
            let s = Settings::load(&self.folder.join("settings.json")).unwrap();
            s.apps.get(app)?.buttons.get(bank)?.get(key).cloned()
        }
    }

    impl Drop for Test {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }

    #[test]
    fn buttons_changed_and_reset() {
        let mut t = Test::new("button");
        t.click("SolidWorks");
        t.click("Drawing");
        t.click("4");
        assert!(!t.folder.exists(), "looking changes nothing");
        t.kind("Do nothing");
        let four = |t: &Test| t.saved("SolidWorks", "swDocDRAWING", "K4");
        assert_eq!(four(&t), Some(Does::Nothing));
        t.kind("Run a command");
        let search = |t: &Test| {
            let fields = t.window.get_all_by_role(Role::TextInput);
            fields.last().unwrap().type_text("meas");
        };
        // The search field has the focus.
        t.click("Command");
        search(&t);
        t.window.run();
        t.click("Measure");
        assert_eq!(four(&t), Some(Does::Command("APP_92".into())));
        // Another bank keeps its own.
        t.click("Part");
        assert_eq!(t.saved("SolidWorks", "swDocPART", "K4"), None);
        t.click("Drawing");
        t.click("Reset");
        assert_eq!(four(&t), None);
    }

    #[test]
    fn a_menu_changed_in_its_picture() {
        let mut t = Test::new("menu");
        t.click("OrcaSlicer");
        t.click("Edit menu");
        // The item at the top.
        let picture = t.window.get_by_label("Radial menu").rect();
        let at = picture.center() - egui::vec2(0.0, 0.29 * picture.height());
        t.window
            .input_mut()
            .events
            .push(egui::Event::PointerMoved(at));
        for pressed in [true, false] {
            t.window
                .input_mut()
                .events
                .push(egui::Event::PointerButton {
                    pos: at,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                });
        }
        t.window.run();
        t.click("Remove");
        let menu = |t: &Test| match t.saved("OrcaSlicer", "", "Menu") {
            Some(Does::Menu(m)) => m,
            other => panic!("{other:?}"),
        };
        let labels: Vec<_> = menu(&t).items.into_iter().map(|i| i.label).collect();
        assert_eq!(labels.len(), 7);
        assert!(!labels.contains(&"Scale".into()), "{labels:?}");
        t.click("Add item");
        assert_eq!(menu(&t).items.last().unwrap().label, "Save");
        t.click("Reset all");
        assert_eq!(t.saved("OrcaSlicer", "", "Menu"), None);
    }

    #[test]
    fn speeds_and_added_applications() {
        let mut t = Test::new("speed");
        t.click("Reverse");
        let path = t.folder.join("settings.json");
        assert!(Settings::load(&path).unwrap().speed.reversed[0]);
        let w = t.window.state_mut().as_mut().unwrap();
        w.new_app = "Blender".into();
        t.click("Add");
        t.click("Speed");
        t.click("Same as all applications");
        t.click("One direction at a time");
        let s = Settings::load(&path).unwrap();
        let own = s.apps["blender.exe"].speed.unwrap();
        assert!(own.dominant && own.reversed[0] && !s.speed.dominant);
        t.click("Remove");
        assert!(Settings::load(&path).unwrap().apps.is_empty());
        t.click("Light");
        assert_eq!(Settings::load(&path).unwrap().look, Look::Light);
    }

    #[test]
    fn an_unreadable_file_is_kept() {
        let mut t = Test::new("bad");
        std::fs::create_dir_all(&t.folder).unwrap();
        let path = t.folder.join("settings.json");
        std::fs::write(&path, "mine").unwrap();
        t.window.state_mut().as_mut().unwrap().load();
        t.window.run();
        assert_eq!(std::fs::read(&path).unwrap(), b"mine");
        t.click("One direction at a time");
        assert!(Settings::load(&path).unwrap().speed.dominant);
        let old = std::fs::read(t.folder.join("settings.json.old")).unwrap();
        assert_eq!(old, b"mine");
    }
}
