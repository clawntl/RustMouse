//! The window: pages for all applications and for each one.

use std::path::PathBuf;

use eframe::egui::{self, Ui};
use rmservice::commands::{self, Command};
use rmservice::profile::{self, PROFILES, Profile};
use rmservice::settings::{Does, SPEED, Settings, Speed, key_name};
use rustmouse_hid::VirtualKey;
use tidy_ui::{Button, Row, size};

use crate::editor::{self, Editor};
use crate::preview::Preview;

/// The keys of a SpaceMouse Pro, as they are printed on it.
const PRO: [VirtualKey; 15] = {
    use VirtualKey::*;
    [
        Menu, Fit, Top, Right, Front, RollCw, K1, K2, K3, K4, Esc, Alt, Shift, Ctrl, Rotate,
    ]
};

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
    all_keys: bool,
    new_app: String,
    commands: Vec<Command>,
    editor: Editor,
    preview: Preview,
    had_focus: bool,
    /// The file is there, but not as this program writes it.
    unreadable: bool,
    /// Draw a page to this file and exit: frames so far, and the file.
    picture: Option<(u32, String)>,
}

impl Window {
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
            all_keys: false,
            new_app: String::new(),
            commands: Vec::new(),
            editor: Editor::default(),
            preview: Preview::default(),
            had_focus: false,
            unreadable: false,
            picture: None,
        };
        window.load();
        if let Some(args) = picture {
            let mut args = args.into_iter();
            window.picture = args.next().map(|file| (0, file));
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
        tidy_ui::group(ui, "General");
        let mut open = None;
        let mut entry = |ui: &mut Ui, page: Page, name: &str| {
            let selected = self.page == page;
            let row = Row {
                name,
                selected,
                ..Row::default()
            };
            if tidy_ui::list_row(ui, row).clicked() && !selected {
                open = Some(page);
            }
        };
        entry(ui, Page::General, "All applications");
        tidy_ui::group(ui, "Applications");
        for p in &PROFILES {
            entry(ui, Page::App(p.title.into()), p.title);
        }
        for name in self.settings.apps.keys() {
            if !name.is_empty() && !PROFILES.iter().any(|p| p.title == name) {
                entry(ui, Page::App(name.clone()), name);
            }
        }
        entry(ui, Page::App(String::new()), "Everything else");
        tidy_ui::group(ui, "Add an application");
        let field = tidy_ui::text_field(ui, &mut self.new_app, "name.exe", size::FIELD);
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let name = exe_name(&self.new_app);
        let add = tidy_ui::button_enabled(ui, name.is_some(), "Add", Button::Normal).clicked();
        if let Some(name) = name.filter(|_| add || enter) {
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
        let hint = "Speeds for every application that does not have its own.";
        let speed = &mut self.settings.speed;
        tidy_ui::heading_with(ui, "All applications", hint, |ui| reset_speeds(ui, speed));
        speeds(ui, speed);
        tidy_ui::note(ui, DIRECT);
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
        if !app.is_empty() && app != "OrcaSlicer" {
            let tabs = [(Tab::Buttons, "Buttons and menus"), (Tab::Speed, "Speed")];
            tidy_ui::tabs(ui, &mut self.tab, &tabs);
        }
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
        tidy_ui::card(ui, None, |ui| {
            let name = "Same as all applications";
            tidy_ui::row(ui, name, "", |ui| tidy_ui::switch(ui, name, &mut same));
        });
        ui.add_enabled_ui(!same, |ui| speeds(ui, &mut shown));
        let new = (!same).then_some(shown);
        if own != new {
            self.settings.apps.entry(app.into()).or_default().speed = new;
        }
        if profile_named(app).is_none() {
            tidy_ui::note(ui, DIRECT);
        }
    }

    fn buttons(&mut self, ui: &mut Ui, app: &str, profile: Option<&'static Profile>) {
        if let Some(p) = profile.filter(|p| p.banks.len() > 1) {
            let banks: Vec<(String, &str)> = p
                .banks
                .iter()
                .map(|(bank, _)| ((*bank).into(), bank_title(p, bank)))
                .collect();
            if tidy_ui::tabs(ui, &mut self.bank, &banks) {
                self.editor = Editor::default();
            }
        }
        let chosen = (app.to_owned(), self.bank.clone(), self.key.value());
        // Both sides change `self`; one after the other.
        let window = std::cell::RefCell::new(self);
        tidy_ui::columns(
            ui,
            chosen,
            |ui| window.borrow_mut().keys(ui, app, profile),
            |ui| window.borrow_mut().key_page(ui, app, profile),
        );
    }

    /// The list of keys with what they do.
    fn keys(&mut self, ui: &mut Ui, app: &str, profile: Option<&'static Profile>) {
        let keys: &[_] = if self.all_keys {
            &VirtualKey::ALL
        } else {
            &PRO
        };
        for &key in keys {
            let does = self.does(app, profile, key);
            let row = Row {
                name: key_title(key),
                detail: &self.describe(app, does.as_ref(), key),
                selected: self.key == key,
                changed: self.own(app, key).is_some(),
            };
            if tidy_ui::list_row(ui, row).clicked() {
                self.key = key;
                self.editor = Editor::default();
            }
        }
        let name = "Show keys of other models";
        tidy_ui::row(ui, name, "", |ui| {
            tidy_ui::switch(ui, name, &mut self.all_keys)
        });
    }

    fn key_page(&mut self, ui: &mut Ui, app: &str, profile: Option<&'static Profile>) {
        let key = self.key;
        let own = self.own(app, key).is_some();
        let title = match key_title(key) {
            n if n.parse::<u8>().is_ok() => format!("Button {n}"),
            name => format!("{name} button"),
        };
        let reset = tidy_ui::heading_with(ui, &title, "", |ui| {
            tidy_ui::button_enabled(ui, own, "Use default", Button::Normal).clicked()
        });
        if reset {
            self.set(app, key, None);
            self.editor = Editor::default();
        }
        let before = self.does(app, profile, key);
        let mut does = before.clone();
        let bank = self.bank.clone();
        let commands: Vec<_> = self
            .commands
            .iter()
            .filter(|c| c.bank == bank || c.bank.is_empty())
            .collect();
        // Only a connected application has views and commands.
        let connected = !app.is_empty() && app != "OrcaSlicer";
        let context = editor::Context {
            profile,
            commands: &commands,
            connected,
            untouched: untouched(app, key),
        };
        self.editor.key(ui, &context, &mut does, &mut self.preview);
        if does != before {
            // Back to what it was: nothing to remember.
            let default = self.default(profile, app, key);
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
        let Some((frames, file)) = &mut self.picture else {
            return;
        };
        *frames += 1;
        if *frames == 8 {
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
        // Another window may have changed the file meanwhile.
        let focus = ctx.input(|i| i.focused);
        if focus && !std::mem::replace(&mut self.had_focus, focus) && self.settings == self.saved {
            self.load();
        }
        self.had_focus = focus;
        tidy_ui::sidebar(ui, |ui| self.sidebar(ui));
        tidy_ui::footer(ui, |ui| match &self.error {
            Some(e) => tidy_ui::error(ui, e),
            None => tidy_ui::note(ui, "Changes are saved and used at once."),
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

fn reset_speeds(ui: &mut Ui, speed: &mut Speed) {
    let changed = *speed != Speed::default();
    if tidy_ui::button_enabled(ui, changed, "Reset", Button::Normal).clicked() {
        *speed = Speed::default();
    }
}

/// The controls for one set of speeds.
fn speeds(ui: &mut Ui, speed: &mut Speed) {
    const AXES: [(&str, &str); 6] = [
        ("Left / right", "Push the cap sideways"),
        ("Up / down", "Pull the cap up or press it down"),
        ("Forward / back", "Push the cap away or towards you"),
        ("Tilt", "Tip the cap forwards or backwards"),
        ("Spin", "Twist the cap like a knob"),
        ("Roll", "Tip the cap to the left or right"),
    ];
    egui::ScrollArea::vertical().show(ui, |ui| {
        tidy_ui::card(ui, None, |ui| {
            tidy_ui::row(ui, "Overall speed", "", |ui| {
                tidy_ui::slider(ui, "Overall speed", &mut speed.overall, SPEED)
            });
            tidy_ui::rule(ui);
            let (name, hint) = (
                "One direction at a time",
                "Only the strongest movement counts",
            );
            tidy_ui::row(ui, name, hint, |ui| {
                tidy_ui::switch(ui, name, &mut speed.dominant)
            });
        });
        for (title, axes) in [("Moving", 0..3), ("Turning", 3..6)] {
            tidy_ui::card(ui, Some(title), |ui| {
                for i in axes {
                    if i % 3 != 0 {
                        tidy_ui::rule(ui);
                    }
                    let (name, hint) = AXES[i];
                    tidy_ui::row(ui, name, hint, |ui| {
                        let mut on = !speed.off[i];
                        tidy_ui::switch(ui, name, &mut on);
                        speed.off[i] = !on;
                        ui.add_enabled_ui(on, |ui| {
                            let ways = [(false, "Normal"), (true, "Reverse")];
                            tidy_ui::segments(ui, &mut speed.reversed[i], &ways);
                            tidy_ui::slider(ui, name, &mut speed.axes[i], SPEED);
                        });
                    });
                }
            });
        }
    });
}

/// Applications the speeds do not reach.
const DIRECT: &str = "OrcaSlicer, SolidCraft and other applications that read the SpaceMouse \
                      themselves have their own speed settings; these do not change them.";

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

/// A key as it is printed on the device.
fn key_title(key: VirtualKey) -> &'static str {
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
                .with_size([1060.0, 1100.0])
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
            self.window.get_by_role(Role::ComboBox).click();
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
        t.window
            .get_all_by_role(Role::TextInput)
            .last()
            .unwrap()
            .focus();
        t.window.run();
        search(&t);
        t.window.run();
        t.click("Measure");
        assert_eq!(four(&t), Some(Does::Command("APP_92".into())));
        // Another bank keeps its own.
        t.click("Part");
        assert_eq!(t.saved("SolidWorks", "swDocPART", "K4"), None);
        t.click("Drawing");
        t.click("Use default");
        assert_eq!(four(&t), None);
    }

    #[test]
    fn a_menu_changed_in_its_picture() {
        let mut t = Test::new("menu");
        t.click("OrcaSlicer");
        // The item at the top.
        let picture = t.window.get_by_label("Radial menu").rect();
        let at = picture.center() - egui::vec2(0.0, 130.0);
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
