//! The window: pages for all applications and for each one.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::rc::Rc;
use std::time::Duration;

use eframe::egui::{self, Rect, Ui};
use rmservice::commands::{self, Command};
use rmservice::profile::{self, PROFILES, Profile};
use rmservice::settings::{
    self, Does, Light, Look, Press, Program, SPEED, Settings, Speed, key_name,
};
use tidy_store::Store;
use tidy_ui::{Button, Choice, Glyph, Icon, Row, Status};
use tidy_update_ui::{Asked, Options, Updates, update};
use tidy3dmouse_hid::VirtualKey;

use crate::device::{self, Device, Picture};
use crate::editor::{self, Editor};
use crate::graphics::Part;
use crate::news;
use crate::pictures::{self, Pictures};
use crate::system::{self, KEYS, Told, UPDATES};
use crate::trial::Trial;

/// Which page is open.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Page {
    /// The speeds of all applications.
    General,
    /// One application, by its name in the settings; "" for all without a
    /// page.
    App(String),
    /// To try the device.
    Test,
    /// Those of Tidy3DMouse itself.
    Settings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Buttons,
    Speed,
    /// Of our own add-in in the application.
    Options,
}

/// The parts of the page for Tidy3DMouse itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    General,
    Updates,
}

/// The dialog for another application.
struct Adding {
    /// Those that run.
    programs: Vec<Program>,
    search: String,
}

/// Where the window leaves its updater when it closes to start again.
pub type Restart = Rc<RefCell<Option<Updates>>>;

pub struct Window {
    store: Store<Settings>,
    /// What went wrong other than with the settings file.
    error: Option<String>,
    /// Shown instead of the look in the settings, which was the second one.
    look: Option<(Look, Look)>,
    page: Page,
    tab: Tab,
    bank: String,
    key: VirtualKey,
    /// Whose action the card shows.
    press: Press,
    section: Section,
    adding: Option<Adding>,
    updates: Updates,
    restart: Option<Restart>,
    /// It may use the network and the device: not in tests and pictures.
    live: bool,
    commands: Vec<Command>,
    everywhere: Vec<Command>,
    editor: Editor,
    pictures: Pictures,
    /// The device in the pages, and its picture.
    device: &'static Device,
    picture: Picture,
    /// The models that are connected, and news about them.
    connected: Vec<&'static str>,
    watched: Option<std::sync::mpsc::Receiver<Vec<&'static str>>>,
    had_focus: bool,
    /// The known applications that are here.
    installed: Vec<&'static str>,
    /// The driver, if it does not read the settings file itself.
    told: Told,
    /// Sets up web pages, or undoes it.
    web: Option<Child>,
    /// The test page, while it is open.
    trial: Option<Trial>,
    /// What that page shows. It is made once.
    part: Part,
}

impl Window {
    /// Lets the window use the network and the device. `restart` gets the
    /// updater if the user wants the new version started.
    /// With `watch`, it follows which devices are connected.
    pub fn live(mut self, ctx: &egui::Context, restart: Restart, watch: bool) -> Self {
        self.live = true;
        system::opened(ctx);
        // After the installation, an update, or Quit.
        if system::installed_server()
            && !self.store.value.manual_start
            && let Err(e) = system::run_server(system::STAY)
        {
            self.error = Some(format!("Tidy3DMouse's server does not start: {e}"));
        }
        let watched = || news::watch_devices(ctx.clone(), self.connected.clone());
        self.watched = watch.then(watched);
        self.restart = Some(restart);
        self
    }

    /// Looks for updates at another address than GitHub's.
    pub fn with_releases_at(mut self, ctx: &egui::Context, api: Option<String>) -> Self {
        if let Some(api) = api {
            self.updates = updates(Some(api));
            self.updates.poll(ctx, &Options::default());
        }
        self
    }

    /// With these models connected.
    pub fn with_devices(mut self, names: Vec<&'static str>) -> Self {
        self.connect(names);
        self
    }

    /// Other models are connected now. Shows one of them.
    fn connect(&mut self, names: Vec<&'static str>) {
        self.connected = names;
        let mut there = self.connected.iter().filter_map(|n| device::of_model(n));
        let first = there.clone().next();
        if let Some(first) = first.filter(|_| !there.any(|d| d.name == self.device.name)) {
            self.device = first;
        }
    }

    /// Whether a picture's model is connected.
    fn is_connected(&self, device: &Device) -> bool {
        let mut there = self.connected.iter().filter_map(|n| device::of_model(n));
        there.any(|d| d.name == device.name)
    }

    /// In this look, instead of the one in the settings.
    pub fn with_look(mut self, look: Option<Look>) -> Self {
        self.look = look.map(|look| (look, self.store.value.look));
        self
    }

    pub fn new(ctx: &egui::Context, path: Option<PathBuf>, page: Vec<String>) -> Self {
        tidy_ui::theme::install(ctx);
        let mut window = Self {
            store: Store::open(path),
            error: None,
            look: None,
            page: Page::General,
            tab: Tab::Buttons,
            bank: String::new(),
            key: VirtualKey::Menu,
            press: Press::Short,
            section: Section::General,
            adding: None,
            updates: updates(None),
            restart: None,
            live: false,
            commands: Vec::new(),
            everywhere: commands::everywhere(),
            editor: Editor::default(),
            pictures: Pictures::default(),
            device: device::of_model("SpaceMouse Pro").unwrap_or(&device::all()[0]),
            picture: Picture::default(),
            connected: Vec::new(),
            watched: None,
            had_focus: false,
            installed: system::installed(),
            told: Told::new(),
            web: None,
            trial: None,
            part: Part::default(),
        };
        // Which page to show, for pictures: see `main.rs`.
        let mut args = page.into_iter();
        match args.next().as_deref() {
            None | Some("general") => {}
            Some("other") => window.open(Page::App(String::new())),
            Some("test") => {
                window.open(Page::Test);
                if args.next().is_some() {
                    window.trial.insert(Trial::new(ctx, false)).sample();
                }
            }
            Some("settings") => window.open(Page::Settings),
            Some("updates") => {
                window.open(Page::Settings);
                window.section = Section::Updates;
            }
            Some("add") => window.start_adding(),
            Some(app) => window.open(Page::App(app.into())),
        }
        if let Some(bank) = args.next() {
            match bank.as_str() {
                "speed" => window.tab = Tab::Speed,
                "options" => window.tab = Tab::Options,
                _ => window.bank = bank,
            }
        }
        if let Some(key) = args.next() {
            let named = |k: &VirtualKey| key_name(*k) == key;
            let key = VirtualKey::ALL.into_iter().find(named);
            window.key = key.unwrap_or(window.key);
        }
        if let Some(item) = args.next().filter(|i| !i.is_empty()) {
            window.editor.open_menu(item.parse().ok());
        }
        window
    }

    fn open(&mut self, page: Page) {
        self.error = None;
        self.bank = String::new();
        self.commands = Vec::new();
        self.key = VirtualKey::Menu;
        self.press = Press::Short;
        self.tab = if KEYS { Tab::Buttons } else { Tab::Speed };
        if let Some(p) = profile_of(&page) {
            self.bank = p.banks[0].0.into();
            self.commands = commands::known(p);
        }
        self.editor = Editor::default();
        // It stops listening to the device.
        self.trial = None;
        self.page = page;
    }

    fn sidebar(&mut self, ui: &mut Ui) {
        let mut open = None;
        let names = listed(&self.store.value, &self.installed);
        // What is below the list stays in sight.
        let options = options(&self.store.value);
        let update = if self.updates.reminds(&options) {
            38.0
        } else {
            0.0
        };
        let height = ui.available_height() - 134.0 - update;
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
                        let program = self.store.value.apps.get(name);
                        let program = program.and_then(|a| a.program.as_ref());
                        let path = program.map(|p| p.path.as_path());
                        let icon = self.pictures.app(ui.ctx(), name, path);
                        let title = title_of(&self.store.value, name);
                        entry(ui, Page::App(name.into()), &title, icon);
                    }
                    // Their speed is that of all.
                    if KEYS {
                        let icon = self.pictures.app(ui.ctx(), "", None);
                        entry(ui, Page::App(String::new()), OTHERS, icon);
                    }
                });
            });
        ui.add_space(2.0);
        if tidy_ui::wide_button(ui, Glyph::Plus, "Add application", Button::Normal).clicked() {
            self.start_adding();
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            tidy_ui::groove(ui, |ui| {
                let row = Row {
                    name: "Settings",
                    icon: Some(Glyph::Gear.into()),
                    selected: self.page == Page::Settings,
                    // There is something new.
                    changed: self.updates.available(&options),
                    ..Row::default()
                };
                if tidy_ui::list_row(ui, row).clicked() && self.page != Page::Settings {
                    open = Some(Page::Settings);
                }
                // Above it: this goes from the bottom up.
                let row = Row {
                    name: "Test",
                    icon: Some(Glyph::Cube.into()),
                    selected: self.page == Page::Test,
                    ..Row::default()
                };
                if tidy_ui::list_row(ui, row).clicked() && self.page != Page::Test {
                    open = Some(Page::Test);
                }
            });
            self.updates.reminder(ui, &options);
        });
        if let Some(page) = open {
            self.open(page);
        }
    }

    /// What is connected, and whether the settings are saved.
    fn status_bar(&self, ui: &mut Ui) {
        tidy_ui::status_bar(
            ui,
            |ui| {
                for name in &self.connected {
                    tidy_ui::status(ui, Status::Good, &format!("{name} connected"));
                }
                if self.connected.is_empty() {
                    tidy_ui::status(ui, Status::Idle, "No device connected");
                }
            },
            |ui| {
                let error = self.error.as_deref().or(self.store.error());
                match error.map(Into::into).or_else(|| self.told.error()) {
                    Some(e) => tidy_ui::status(ui, Status::Error, &e),
                    None => tidy_ui::status(ui, Status::Plain, "Changes are saved automatically"),
                };
            },
        );
    }

    fn start_adding(&mut self) {
        self.adding = Some(Adding {
            programs: system::programs(),
            search: String::new(),
        });
    }

    /// Chooses another application, from those that run or by its file.
    fn add_dialog(&mut self, ui: &Ui) {
        let Some(adding) = &mut self.adding else {
            return;
        };
        let there = listed(&self.store.value, &self.installed);
        let pictures = &mut self.pictures;
        let mut open = true;
        let mut cancel = false;
        let chosen = tidy_ui::dialog(ui, "Add application", 420.0, &mut open, |ui| {
            tidy_ui::note(ui, system::CHOOSE);
            ui.add_space(6.0);
            let width = ui.available_width();
            tidy_ui::search(ui, &mut adding.search, "Search", width);
            ui.add_space(4.0);
            let words = adding.search.trim().to_lowercase();
            let mut chosen = None;
            tidy_ui::list(ui, "programs", |ui| {
                let mut none = true;
                for p in &adding.programs {
                    // Those that have a page are in the list already.
                    let Some(name) = name_of(&p.path).filter(|n| !there.contains(&&**n)) else {
                        continue;
                    };
                    if !p.name.to_lowercase().contains(&words) && !name.contains(&words) {
                        continue;
                    }
                    none = false;
                    let row = Row {
                        name: &p.name,
                        icon: Some(pictures.app(ui.ctx(), &name, Some(&p.path))),
                        note: &name,
                        ..Row::default()
                    };
                    if tidy_ui::list_row(ui, row).clicked() {
                        chosen = Some(p.clone());
                    }
                }
                if none {
                    tidy_ui::group(ui, system::NONE);
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let browse = "Browse\u{2026}";
                if KEYS && tidy_ui::icon_button(ui, Glyph::Folder, browse, Button::Normal).clicked()
                {
                    chosen = system::browse(true).map(system::program);
                }
                let right = egui::Layout::right_to_left(egui::Align::Center);
                ui.with_layout(right, |ui| {
                    cancel = tidy_ui::button(ui, "Cancel", Button::Quiet).clicked();
                });
            });
            chosen
        });
        let chosen = chosen.flatten();
        if !open || cancel || chosen.is_some() {
            self.adding = None;
        }
        if let Some(program) = chosen
            && let Some(name) = name_of(&program.path)
        {
            // Or it is in the list already.
            if !there.contains(&&*name) {
                self.store
                    .value
                    .apps
                    .entry(name.clone())
                    .or_default()
                    .program = Some(program);
            }
            self.open(Page::App(name));
        }
    }

    /// Closes the window, if an update needs that.
    fn leave(&mut self, ctx: &egui::Context, asked: Option<Asked>) {
        if asked == Some(Asked::Restart)
            && let Some(restart) = &self.restart
        {
            let updates = std::mem::replace(&mut self.updates, updates(None));
            *restart.borrow_mut() = Some(updates);
        }
        if asked.is_some() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    /// The page for Tidy3DMouse itself.
    fn own_settings(&mut self, ui: &mut Ui) {
        tidy_ui::heading(ui, "Settings", "");
        if UPDATES {
            let sections = [
                (Section::General, Glyph::Gear, "General"),
                (Section::Updates, Glyph::Download, "Updates"),
            ];
            tidy_ui::icon_tabs(ui, &mut self.section, &sections);
        }
        if UPDATES && self.section == Section::Updates {
            let mut options = options(&self.store.value);
            let asked = self.updates.page(ui, &mut options);
            self.store.value.updates = settings::Updates {
                preview: options.preview,
                automatic: options.automatic,
            };
            self.leave(ui.ctx(), asked);
            return;
        }
        tidy_ui::card(ui, Some("Appearance"), |ui| {
            tidy_ui::row(ui, "Theme", system::FOLLOWS, |ui| {
                let looks = [
                    (Look::System, "System"),
                    (Look::Light, "Light"),
                    (Look::Dark, "Dark"),
                ];
                tidy_ui::segments(ui, &mut self.store.value.look, &looks);
            });
        });
        tidy_ui::card(ui, Some(system::DESKTOP), |ui| {
            tidy_ui::row(ui, system::START, system::START_HINT, |ui| {
                let mut on = !self.store.value.manual_start;
                tidy_ui::switch(ui, system::START, &mut on);
                self.store.value.manual_start = !on;
            });
            self.web(ui);
        });
        tidy_ui::card(ui, Some("Device"), |ui| {
            let hint = system::LIGHT;
            tidy_ui::row(ui, "Status light", hint, |ui| {
                let light = &mut self.store.value.light;
                // The server does the same if it runs.
                if tidy_ui::segments(ui, light, &system::LIGHTS) && self.live {
                    system::light(*light != Light::Off);
                }
            });
        });
        tidy_ui::card(ui, Some("About"), |ui| {
            let version = concat!("Version ", env!("CARGO_PKG_VERSION"));
            tidy_ui::row(ui, "Tidy3DMouse", version, |ui| {
                if tidy_ui::button(ui, "View on GitHub", Button::Normal).clicked() {
                    let page = concat!("https://github.com/", "clawntl/Tidy3DMouse");
                    if let Err(e) = update::open_page(page) {
                        self.error = Some(format!("The browser does not open: {e}"));
                    }
                }
            });
        });
    }

    fn test(&mut self, ui: &mut Ui) {
        let connected = self.is_connected(self.device);
        let live = self.live;
        let trial = self.trial.get_or_insert_with(|| Trial::new(ui.ctx(), live));
        let pictures = (&self.part, &mut self.picture);
        trial.show(ui, self.device, connected, pictures, CARD);
    }

    /// The certificate for web pages such as Onshape.
    fn web(&mut self, ui: &mut Ui) {
        if let Some(child) = &mut self.web {
            let failed = match child.try_wait() {
                Ok(None) => None,
                Ok(Some(status)) => Some(!status.success()),
                Err(_) => Some(true),
            };
            if let Some(failed) = failed {
                self.web = None;
                self.installed = system::installed();
                if failed {
                    self.error = Some(system::WEB_FAILED.into());
                }
            }
            ui.ctx().request_repaint_after(Duration::from_millis(300));
        }
        let ready = system::web_is_set_up();
        let hint = match ready {
            true => "Ready. Restart browsers that were open during the setup",
            false => system::WEB_HINT,
        };
        tidy_ui::row(ui, "Web pages such as Onshape", hint, |ui| {
            let (text, option) = match ready {
                true => ("Turn off", "--remove-web"),
                false => ("Set up", "--set-up-web"),
            };
            let button = tidy_ui::button_enabled(ui, self.web.is_none(), text, Button::Normal);
            // Not from tests or pictures.
            if button.clicked() && self.live {
                match system::run_server(&[option]) {
                    Ok(child) => self.web = Some(child),
                    Err(e) => {
                        self.error = Some(format!("Tidy3DMouse's server does not start: {e}"))
                    }
                }
            }
        });
        if let Some((name, hint, page)) = system::SCRIPT.filter(|_| ready) {
            tidy_ui::row(ui, name, hint, |ui| {
                let button = tidy_ui::button(ui, "Open", Button::Normal);
                if button.clicked()
                    && self.live
                    && let Err(e) = update::open_page(page)
                {
                    self.error = Some(format!("The browser does not open: {e}"));
                }
            });
        }
    }

    fn general(&mut self, ui: &mut Ui) {
        let hint = "Speeds for every application without its own. OrcaSlicer has its own settings.";
        tidy_ui::heading_with(ui, "All applications", hint, |ui| {
            let mut devices: Vec<_> = device::all()
                .iter()
                .map(|d| {
                    let enabled = self.is_connected(d);
                    Choice {
                        enabled,
                        note: if enabled { "Connected" } else { "" },
                        ..Choice::new(d.name.clone(), &d.name)
                    }
                })
                .collect();
            devices.sort_by_key(|d| !d.enabled);
            let mut name = self.device.name.clone();
            if tidy_ui::dropdown(ui, "Device", &mut name, &devices, 220.0) {
                self.device = device::of_model(&name).unwrap_or(self.device);
            }
        });
        let Self {
            picture,
            device,
            store,
            ..
        } = self;
        tidy_ui::beside(
            ui,
            CARD,
            |ui, free| {
                picture.show(ui, free, device, None, |_| Default::default());
            },
            |ui| {
                tidy_ui::appear(ui, "card", "speeds of all", |ui| {
                    speeds(ui, &mut store.value.speed, None);
                });
            },
        );
    }

    fn application(&mut self, ui: &mut Ui, app: &str) {
        let profile = profile_named(app);
        let changed = self
            .store
            .value
            .apps
            .get(app)
            .is_some_and(|a| *a != Default::default())
            || app == SOLIDWORKS && self.store.value.solidworks != Default::default();
        let own = !app.is_empty() && !system::known().contains(&app);
        let title = title_of(&self.store.value, app);
        let hint = match app {
            "" => {
                "For every application that is not in the list and does not support the device itself."
            }
            "OrcaSlicer" => {
                "Its speeds are in OrcaSlicer: View, Show 3Dconnexion Settings. If it is slow, try \
                 Translate 25, Zoom 3 and Rotation 3."
            }
            "SolidCraft" if KEYS => {
                "In SolidCraft, turn on \"Navigate with a device app on this computer\" under \
                 Preferences, Input, 3D mouse. Until then only buttons 1 to 4 work from here."
            }
            SOLIDWORKS if self.tab == Tab::Options => {
                "For Tidy3DMouse's add-in in SolidWorks, from the next movement on."
            }
            app if own => app,
            _ => "",
        };
        let reset = if own { "Remove" } else { "Reset all" };
        let reset = tidy_ui::heading_with(ui, &title, hint, |ui| {
            tidy_ui::button_enabled(ui, changed || own, reset, Button::Normal).clicked()
        });
        if reset {
            self.store.value.apps.remove(app);
            if app == SOLIDWORKS {
                self.store.value.solidworks = Default::default();
            }
            self.editor = Editor::default();
            // One that is not installed was there only for its settings.
            let stays = listed(&self.store.value, &self.installed).contains(&app);
            if !stays && !app.is_empty() {
                self.open(Page::General);
                return;
            }
        }
        if KEYS && !app.is_empty() && !profile.is_some_and(|p| p.reads_device) {
            let mut tabs = vec![
                (Tab::Buttons, Glyph::Radial, "Buttons"),
                (Tab::Speed, Glyph::Meter, "Speed"),
            ];
            if app == SOLIDWORKS {
                tabs.push((Tab::Options, Glyph::Sliders, "Options"));
            }
            tidy_ui::icon_tabs(ui, &mut self.tab, &tabs);
        }
        ui.add_space(14.0);
        match self.tab {
            Tab::Buttons => self.buttons(ui, app, profile),
            Tab::Speed => self.speed(ui, app),
            Tab::Options => {
                tidy_ui::appear(ui, "card", "options", |ui| {
                    solidworks(ui, &mut self.store.value.solidworks);
                });
            }
        }
    }

    fn speed(&mut self, ui: &mut Ui, app: &str) {
        let general = self.store.value.speed;
        let own = self.store.value.apps.get(app).and_then(|a| a.speed);
        let mut same = own.is_none();
        let mut shown = own.unwrap_or(general);
        let (picture, device) = (&mut self.picture, self.device);
        tidy_ui::beside(
            ui,
            CARD,
            |ui, free| {
                picture.show(ui, free, device, None, |_| Default::default());
            },
            |ui| {
                tidy_ui::appear(ui, "card", ("speed", app), |ui| {
                    speeds(ui, &mut shown, Some(&mut same));
                });
            },
        );
        let new = (!same).then_some(shown);
        if own != new {
            self.store.value.apps.entry(app.into()).or_default().speed = new;
        }
    }

    /// The device with the card for the chosen key, or the key's menu.
    fn buttons(&mut self, ui: &mut Ui, app: &str, profile: Option<&'static Profile>) {
        // The device stays where it is; what is about another thing fades in.
        let menu = self.editor.view().0;
        let picture = (menu, menu.then(|| (app.to_owned(), self.bank.clone())));
        let card = (app, self.bank.clone(), self.key as u32, self.editor.view());
        // Both parts change `self`; one after the other.
        let window = std::cell::RefCell::new(self);
        tidy_ui::beside(
            ui,
            CARD,
            |ui, free| {
                tidy_ui::appear(ui, "picture", picture, |ui| {
                    window.borrow_mut().device(ui, free, app, profile);
                });
            },
            |ui| {
                tidy_ui::appear(ui, "card", card, |ui| {
                    window.borrow_mut().key_card(ui, app, profile);
                });
            },
        );
    }

    fn device(&mut self, ui: &mut Ui, free: Rect, app: &str, profile: Option<&'static Profile>) {
        let does = self.does(app, profile, self.key, self.press);
        if self.device.keys_known()
            && self.editor.in_menu(does.as_ref())
            && let Some(Does::Menu(mut menu)) = does
        {
            let before = menu.clone();
            self.editor
                .menu(ui, free, profile, &mut menu, &mut self.pictures);
            if menu != before {
                self.change(app, profile, Some(Does::Menu(menu)));
            }
            return;
        }
        let mut picture = std::mem::take(&mut self.picture);
        let clicked = picture.show(ui, free, self.device, Some(self.key), |key| {
            let of = |press| self.does(app, profile, key, press);
            let mut text = self.describe(app, of(Press::Short).as_ref(), key);
            for (press, name) in [(Press::Long, "Long"), (Press::Double, "Double")] {
                if let Some(does) = of(press) {
                    text += &format!("\n{name} press: {}", self.describe(app, Some(&does), key));
                }
            }
            let changed = Press::ALL
                .into_iter()
                .any(|press| self.own(app, key, press).is_some());
            (text, changed)
        });
        self.picture = picture;
        if let Some(key) = clicked.filter(|&k| k != self.key) {
            self.key = key;
            self.press = Press::Short;
            self.editor = Editor::default();
        }
    }

    fn key_card(&mut self, ui: &mut Ui, app: &str, profile: Option<&'static Profile>) {
        if !self.device.keys_known() {
            tidy_ui::title(ui, &self.device.name);
            let text = if self.device.has_cap() {
                "Tidy3DMouse does not know yet which signal belongs to which button of this \
                 model, so they cannot be set up. The cap works, with the speeds."
            } else {
                "Tidy3DMouse does not change the buttons and keys of this model yet."
            };
            tidy_ui::note(ui, text);
            return;
        }
        let key = self.key;
        let does = self.does(app, profile, key, self.press);
        if let Some(p) = profile.filter(|p| p.banks.len() > 1)
            && !self.editor.in_menu(does.as_ref())
        {
            let banks = p.banks.iter().map(|(bank, _)| Choice {
                icon: Some(bank_icon(bank).into()),
                ..Choice::new((*bank).into(), bank_title(p, bank))
            });
            let banks: Vec<Choice<String>> = banks.collect();
            let changed = tidy_ui::field(ui, "Used in", |ui| {
                let width = ui.available_width();
                tidy_ui::dropdown(ui, "Used in", &mut self.bank, &banks, width)
            });
            if changed {
                self.editor = Editor::default();
            }
            tidy_ui::rule(ui);
        }
        let title = button_title(key);
        let short = self.does(app, profile, key, Press::Short);
        // Held as long as the device's key, so there is nothing to wait for.
        let keyboard = short.is_none() && profile::keyboard_key(key).is_some();
        if !self
            .editor
            .in_menu(self.does(app, profile, key, self.press).as_ref())
        {
            tidy_ui::title(ui, &title);
            if !keyboard {
                let names = [
                    (Press::Short, Glyph::Short, "Short"),
                    (Press::Long, Glyph::Long, "Long"),
                    (Press::Double, Glyph::Double, "Double"),
                ];
                if tidy_ui::compact_tabs(ui, &mut self.press, &names) {
                    self.editor = Editor::default();
                }
                ui.add_space(4.0);
            }
        }
        let press = self.press;
        let before = self.does(app, profile, key, press);
        let mut does = before.clone();
        let bank = self.bank.clone();
        let mut commands: Vec<_> = self
            .commands
            .iter()
            .filter(|c| c.bank == bank || c.bank.is_empty())
            .collect();
        // Those of this bank before the same ones for all.
        let mut seen = std::collections::HashSet::new();
        commands.sort_by_key(|c| c.bank.is_empty());
        commands.retain(|c| seen.insert(&c.id));
        commands.sort_by_key(|c| c.label.to_lowercase());
        let default = self.default(profile, app, key, press);
        let context = editor::Context {
            profile,
            commands: &commands,
            everywhere: &self.everywhere,
            // Only a connected application has views and motion.
            connected: !app.is_empty() && !profile.is_some_and(|p| p.reads_device),
            optional: press != Press::Short,
            untouched: match press {
                Press::Short => untouched(app, key),
                _ => "Not used",
            },
            default,
            own: self.own(app, key, press).is_some(),
        };
        self.editor
            .key(ui, &context, &title, &mut does, &mut self.pictures);
        if !self.editor.in_menu(does.as_ref()) {
            match press {
                Press::Short => {}
                Press::Long => tidy_ui::note(ui, "Hold the button for about half a second."),
                Press::Double => tidy_ui::note(
                    ui,
                    "Press the button twice quickly. With a double press set, a short press \
                     acts a moment later.",
                ),
            }
        }
        if does != before {
            self.change(app, profile, does);
        }
    }

    /// The chosen key does something else now.
    fn change(&mut self, app: &str, profile: Option<&Profile>, does: Option<Does>) {
        let default = self.default(profile, app, self.key, self.press);
        // Back to what it was: nothing to remember.
        self.set(app, does.filter(|d| Some(d) != default.as_ref()));
    }

    /// What the user set.
    fn own(&self, app: &str, key: VirtualKey, press: Press) -> Option<&Does> {
        self.set_in(app, &self.bank, key, press)
    }

    fn set_in(&self, app: &str, bank: &str, key: VirtualKey, press: Press) -> Option<&Does> {
        let a = self.store.value.apps.get(app)?;
        a.of(press).get(bank)?.get(&key_name(key))
    }

    /// What it does without that.
    fn default(
        &self,
        profile: Option<&Profile>,
        app: &str,
        key: VirtualKey,
        press: Press,
    ) -> Option<Does> {
        // The server's order: this bank, then the bank "", the user before
        // the profile in each. No profile has long or double presses.
        let profile_has = |bank: &str| {
            let profile = profile.filter(|_| press == Press::Short)?;
            profile.in_bank(bank, key).map(Does::from)
        };
        let user_has = |app: &str| self.set_in(app, "", key, press).cloned();
        if !self.bank.is_empty() {
            return profile_has(&self.bank)
                .or_else(|| user_has(app))
                .or_else(|| profile_has(""));
        }
        if profile.is_some() {
            return profile_has("");
        }
        let general = || {
            let action = profile::general(key).filter(|_| press == Press::Short);
            action.map(Does::from)
        };
        let rest = (!app.is_empty()).then(|| user_has("")).flatten();
        rest.or_else(general)
    }

    fn does(
        &self,
        app: &str,
        profile: Option<&Profile>,
        key: VirtualKey,
        press: Press,
    ) -> Option<Does> {
        let own = self.own(app, key, press).cloned();
        own.or_else(|| self.default(profile, app, key, press))
    }

    fn set(&mut self, app: &str, does: Option<Does>) {
        let a = self.store.value.apps.entry(app.into()).or_default();
        let buttons = a.of_mut(self.press);
        let keys = buttons.entry(self.bank.clone()).or_default();
        match does {
            Some(does) => keys.insert(key_name(self.key), does),
            None => keys.remove(&key_name(self.key)),
        };
        buttons.retain(|_, keys| !keys.is_empty());
        // An application the user added stays in the list.
        if *a == Default::default() && (app.is_empty() || profile_named(app).is_some()) {
            self.store.value.apps.remove(app);
        }
    }

    /// One line about what a key does.
    fn describe(&self, app: &str, does: Option<&Does>, key: VirtualKey) -> String {
        match does {
            None => untouched(app, key).into(),
            Some(Does::Nothing) => "Nothing".into(),
            Some(Does::Command(id)) => {
                editor::label_of(self.commands.iter().chain(&self.everywhere), id)
            }
            Some(Does::Button(name)) => {
                let named = |k: &VirtualKey| key_name(*k) == *name;
                let key = VirtualKey::ALL.into_iter().find(named);
                format!("View: {}", key.map_or("?", view_title))
            }
            Some(Does::Keys(keys)) => keys.clone(),
            Some(Does::Text(text)) => format!("Type: {text}"),
            Some(Does::Open(target)) => format!("Open: {target}"),
            Some(Does::Click(click)) => editor::click_title(*click).into(),
            Some(Does::Motion(motion)) => editor::motion_title(*motion).into(),
            Some(Does::Menu(menu)) => format!("Menu: {}", menu.title),
            Some(Does::Settings) => "Tidy3DMouse settings".into(),
        }
    }
}

impl eframe::App for Window {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.frame(ui);
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.save();
    }
}

impl Window {
    fn frame(&mut self, ui: &mut Ui) {
        let ctx = &ui.ctx().clone();
        let set = self.store.value.look;
        let shown = self.look.filter(|(_, was)| *was == set);
        let look = match shown.map_or(set, |(look, _)| look) {
            Look::System => egui::ThemePreference::System,
            Look::Light => egui::ThemePreference::Light,
            Look::Dark => egui::ThemePreference::Dark,
        };
        if ctx.options(|o| o.theme_preference) != look {
            ctx.set_theme(look);
        }
        // Another window may have changed the file meanwhile.
        let focus = ctx.input(|i| i.focused);
        if focus && !std::mem::replace(&mut self.had_focus, focus) {
            if !self.store.changed() {
                self.store.reload();
            }
            // Or something was installed.
            if self.live {
                self.installed = system::installed();
            }
        }
        self.had_focus = focus;
        let mut options = options(&self.store.value);
        options.automatic &= self.live && UPDATES;
        self.updates.poll(ctx, &options);
        let news = self.watched.as_ref().and_then(|w| w.try_iter().last());
        if let Some(names) = news {
            self.connect(names);
        }
        self.status_bar(ui);
        tidy_ui::sidebar(ui, |ui| self.sidebar(ui));
        let kind = std::mem::discriminant(&self.page);
        let kind = [Page::Test, Page::Settings].map(|p| std::mem::discriminant(&p) == kind);
        tidy_ui::page(ui, |ui| {
            tidy_ui::appear(ui, "page", kind, |ui| match self.page.clone() {
                Page::General => self.general(ui),
                Page::App(app) => self.application(ui, &app),
                Page::Test => self.test(ui),
                Page::Settings => self.own_settings(ui),
            });
        });
        self.add_dialog(ui);
        if UPDATES {
            let asked = self.updates.prompt(ui, &options);
            self.leave(ctx, asked);
        }
        // Not for every step of a slider.
        if !ctx.input(|i| i.pointer.any_down()) {
            self.save();
        }
    }

    /// Keeps what was changed, and tells the driver.
    fn save(&mut self) {
        self.store.save_changes();
        if self.live {
            self.told.tell(&self.store.value);
        }
    }
}

/// The directions of the cap, in the device's order.
pub const MOVES: [&str; 3] = ["Left / right", "Up / down", "Forward / back"];
pub const TURNS: [&str; 3] = ["Tilt", "Spin", "Roll"];

/// Width of the cards at the right.
const CARD: f32 = 440.0;

/// The controls for one set of speeds. `same` is for an application, which may
/// have the same as all.
fn speeds(ui: &mut Ui, speed: &mut Speed, same: Option<&mut bool>) {
    ui.horizontal(|ui| {
        ui.set_min_height(tidy_ui::size::CONTROL);
        tidy_ui::title(ui, "Speed");
        let right = egui::Layout::right_to_left(egui::Align::Center);
        ui.with_layout(right, |ui| {
            let own = same.as_ref().is_none_or(|same| !**same);
            if own
                && *speed != Speed::default()
                && tidy_ui::button(ui, "Reset", Button::Quiet).clicked()
            {
                *speed = Speed::default();
            }
        });
    });
    if let Some(same) = same {
        let name = "Same as all applications";
        tidy_ui::row(ui, name, "", |ui| tidy_ui::switch(ui, name, same));
        if *same {
            return;
        }
        tidy_ui::rule(ui);
        ui.add_space(4.0);
    }
    ui.spacing_mut().item_spacing.y = 2.0;
    let name = "Overall";
    let gauge = |ui: &Ui, rect: Rect| pictures::overall(ui, rect);
    tidy_ui::picture_row(ui, gauge, name, |ui| {
        // As long as the others, which have a button here.
        ui.add_space(40.0);
        tidy_ui::level(ui, name, &mut speed.overall, None, SPEED);
    });
    for (first, title, names) in [(0, "Move", MOVES), (3, "Turn", TURNS)] {
        ui.add_space(14.0);
        tidy_ui::caption(ui, title);
        ui.add_space(2.0);
        for (i, name) in (first..).zip(names) {
            let (moves, reversed) = (!speed.off[i], speed.reversed[i]);
            let mut on = moves;
            tidy_ui::picture_row(
                ui,
                |ui, rect| pictures::motion(ui, rect, i, reversed, moves),
                name,
                |ui| {
                    let way = format!("Reverse {}", name.to_lowercase());
                    tidy_ui::icon_toggle(ui, Glyph::Swap, &way, &mut speed.reversed[i]);
                    tidy_ui::level(ui, name, &mut speed.axes[i], Some(&mut on), SPEED);
                },
            );
            speed.off[i] = !on;
        }
    }
    ui.add_space(12.0);
    tidy_ui::rule(ui);
    let name = "One direction at a time";
    tidy_ui::row(ui, name, "Only the strongest movement counts", |ui| {
        tidy_ui::switch(ui, name, &mut speed.dominant)
    });
}

fn profile_named(app: &str) -> Option<&'static Profile> {
    PROFILES.iter().find(|p| KEYS && p.title == app)
}

fn profile_of(page: &Page) -> Option<&'static Profile> {
    match page {
        Page::General | Page::Test | Page::Settings => None,
        Page::App(app) => profile_named(app),
    }
}

/// Its page has options for our add-in.
const SOLIDWORKS: &str = "SolidWorks";

fn solidworks(ui: &mut Ui, options: &mut settings::SolidWorks) {
    let row = |ui: &mut Ui, name: &str, hint: &str, on: &mut bool| {
        tidy_ui::row(ui, name, hint, |ui| tidy_ui::switch(ui, name, on));
    };
    tidy_ui::card(ui, Some("Assemblies"), |ui| {
        let hint = "The part you have selected moves instead of the view, if it is free to";
        row(ui, "Move the selected part", hint, &mut options.move_parts);
        let hint = "Otherwise only sideways and up and down";
        row(
            ui,
            "Move parts into the depth",
            hint,
            &mut options.parts_depth,
        );
        let hint = "Slow in large assemblies";
        row(ui, "Stop at other parts", hint, &mut options.collisions);
        if options.collisions {
            row(ui, "Sound at a collision", "", &mut options.collision_sound);
        }
        let hint = "SolidWorks' SmartMates, for parts you move";
        row(
            ui,
            "Mate parts automatically",
            hint,
            &mut options.smart_mates,
        );
    });
    tidy_ui::card(ui, Some("View"), |ui| {
        let hint = "What is in the middle of the window. Otherwise the middle of the model";
        row(
            ui,
            "Automatic centre of rotation",
            hint,
            &mut options.auto_centre,
        );
        let hint = "While the view turns";
        row(
            ui,
            "Show the centre of rotation",
            hint,
            &mut options.show_centre,
        );
        let hint = "Such as the feature tree, instead of moving the view";
        row(
            ui,
            "Scroll the list under the cursor",
            hint,
            &mut options.scroll_trees,
        );
        let hint = "Lift the cap to zoom, push it forward or back to move up and down";
        row(
            ui,
            "Swap zoom and up/down in drawings",
            hint,
            &mut options.swap_drawing,
        );
    });
}

/// The page of all applications without one.
const OTHERS: &str = "Other applications";

/// The name a program has in the settings. `None` for those that are no
/// application of their own.
fn name_of(path: &Path) -> Option<String> {
    let exe = path.file_name()?.to_str()?;
    let name = system::app_name(exe);
    let ours = [
        "tidy3dmouse-settings",
        "tidy3dmouse-session",
        "tidy3dmouse-settings.exe",
        "rmservice.exe",
        "3dxservice.exe",
    ];
    // The desktop, and the frame around apps from the Store.
    let system = ["explorer.exe", "applicationframehost.exe"];
    (!ours.contains(&&*name) && !system.contains(&&*name)).then_some(name)
}

/// The applications in the list: the known ones that are installed or have
/// settings, then those that the user added.
fn listed<'a>(settings: &'a Settings, installed: &[&'static str]) -> Vec<&'a str> {
    let known = system::known();
    let set = |name: &str| {
        let solidworks = name == SOLIDWORKS && settings.solidworks != Default::default();
        settings.apps.contains_key(name) || solidworks
    };
    let mut names: Vec<&str> = known.clone();
    names.retain(|n| installed.contains(n) || set(n));
    let added = settings.apps.keys().map(String::as_str);
    names.extend(added.filter(|n| !n.is_empty() && !known.contains(n)));
    names
}

/// The name of an application for people.
fn title_of(settings: &Settings, name: &str) -> String {
    let program = settings.apps.get(name).and_then(|a| a.program.as_ref());
    match (name, program) {
        ("", _) => OTHERS.into(),
        (_, Some(p)) => p.name.clone(),
        _ => match name.strip_suffix(".exe") {
            Some(stem) => news::title(stem),
            None => name.into(),
        },
    }
}

fn options(settings: &Settings) -> Options {
    Options {
        preview: settings.updates.preview,
        automatic: settings.updates.automatic,
    }
}

/// `api` is where GitHub is, for tests.
fn updates(api: Option<String>) -> Updates {
    let repo = "clawntl/Tidy3DMouse";
    let version = env!("CARGO_PKG_VERSION");
    let mut app = update::App::new(repo, "tidy3dmouse-settings", version);
    app.files = vec!["3DxService.exe".into()];
    app.api = api.unwrap_or(app.api);
    Updates::new("Tidy3DMouse", app)
}

fn bank_icon(bank: &str) -> Glyph {
    match bank {
        "swDocPART" | "EDA_3D_CANVAS" => Glyph::Cube,
        "swDocASSEMBLY" => Glyph::Parts,
        "swDocDRAWING" | "SCHEMATIC_EDITOR" => Glyph::Sheet,
        "PCB_DRAW_PANEL_GAL" => Glyph::Chip,
        _ => Glyph::None,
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

    #[cfg(windows)]
    #[test]
    fn names_of_programs() {
        let name = |s: &str| name_of(Path::new(s));
        assert_eq!(
            name(r"C:\Apps\Some App.EXE").as_deref(),
            Some("some app.exe")
        );
        assert_eq!(name(r"C:\x\SLDWORKS.exe").as_deref(), Some("SolidWorks"));
        assert_eq!(name(r"C:\Windows\explorer.exe"), None);
        let title = |s| title_of(&Settings::default(), s);
        assert_eq!(title("some app.exe"), "Some app");
        assert_eq!(title("KiCad"), "KiCad");
    }

    struct Test {
        window: Harness<'static, Option<Window>>,
        folder: PathBuf,
    }

    impl Test {
        fn new(name: &str) -> Self {
            let name = format!("tidy3dmouse-ui-{name}-{}", std::process::id());
            let folder = std::env::temp_dir().join(name);
            let path = folder.join("settings.json");
            let window = Harness::builder()
                .with_size([1200.0, 860.0])
                .build_ui_state(
                    move |ui, w: &mut Option<Window>| match w {
                        Some(w) => w.frame(ui),
                        // The fonts come with the next frame.
                        None => {
                            let new = Window::new(ui.ctx(), Some(path.clone()), Vec::new());
                            // Not what happens to be installed here.
                            *w = Some(Window {
                                installed: system::known(),
                                ..new
                            });
                        }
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

        /// Moves the pointer over the radial menu, in parts of its size from
        /// the middle, and presses or releases the button.
        fn pointer(&mut self, [x, y]: [f32; 2], pressed: Option<bool>) {
            let picture = self.window.get_by_label("Radial menu").rect();
            let pos = picture.center() + picture.height() * egui::vec2(x, y);
            let events = &mut self.window.input_mut().events;
            events.push(egui::Event::PointerMoved(pos));
            events.extend(pressed.map(|pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: Default::default(),
            }));
            self.window.run();
        }

        /// Types into the search field, which has the focus.
        fn search(&mut self, text: &str) {
            let fields = self.window.get_all_by_role(Role::TextInput);
            fields.last().unwrap().type_text(text);
            self.window.run();
        }

        /// Chooses for which part of the application the buttons are set up.
        fn used_in(&mut self, name: &str) {
            self.window
                .get_by_role_and_label(Role::ComboBox, "Used in")
                .click();
            self.window.run();
            self.click(name);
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
    fn the_test_page_opens_and_closes() {
        let mut t = Test::new("test");
        t.click("Test");
        t.window.get_by_label("The part that the cap moves");
        let window = |t: &Test| t.window.state().as_ref().unwrap().trial.is_some();
        assert!(window(&t));
        t.click("Start again");
        t.click("All applications");
        assert!(!window(&t), "it still listens");
        assert!(!t.folder.exists(), "testing changes nothing");
    }

    #[cfg(windows)]
    #[test]
    fn buttons_changed_and_reset() {
        let mut t = Test::new("button");
        t.click("SolidWorks");
        t.used_in("Drawing");
        t.click("4");
        assert!(!t.folder.exists(), "looking changes nothing");
        t.kind("Do nothing");
        let four = |t: &Test| t.saved("SolidWorks", "swDocDRAWING", "K4");
        assert_eq!(four(&t), Some(Does::Nothing));
        t.kind("Run a command");
        t.click("Command");
        t.search("meas");
        t.click("Measure");
        assert_eq!(four(&t), Some(Does::Command("APP_92".into())));
        // Another bank keeps its own.
        t.used_in("Part");
        assert_eq!(t.saved("SolidWorks", "swDocPART", "K4"), None);
        t.used_in("Drawing");
        t.click("Reset");
        assert_eq!(four(&t), None);
    }

    #[test]
    fn a_menu_changed_in_its_picture() {
        let mut t = Test::new("menu");
        t.click("OrcaSlicer");
        t.click("Edit menu");
        // The item at the top.
        t.pointer([0.0, -0.29], Some(true));
        t.pointer([0.0, -0.29], Some(false));
        t.click("Remove item");
        let menu = |t: &Test| match t.saved("OrcaSlicer", "", "Menu") {
            Some(Does::Menu(m)) => m,
            other => panic!("{other:?}"),
        };
        let labels: Vec<_> = menu(&t).items.into_iter().map(|i| i.label).collect();
        assert_eq!(labels.len(), 7);
        assert!(!labels.contains(&"Scale".into()), "{labels:?}");
        // From the top to the right: the second place of seven is near.
        t.pointer([0.0, -0.29], Some(true));
        t.pointer([0.1, -0.27], None);
        t.pointer([0.24, -0.18], None);
        t.pointer([0.24, -0.18], Some(false));
        let moved: Vec<_> = menu(&t).items.into_iter().map(|i| i.label).collect();
        assert_eq!(moved[..2], [labels[1].clone(), labels[0].clone()]);
        // The moved one is chosen; the new one comes after it.
        t.click("Add item");
        assert_eq!(menu(&t).items[2].label, "New item");
        t.click("Command");
        t.search("brim");
        t.click("Brim Ears");
        t.click("Icon");
        t.search("star");
        t.click("Star");
        let new = menu(&t).items.remove(2);
        assert_eq!(new.label, "Brim Ears");
        assert_eq!(new.does, Does::Command("orca.gizmo_brim_ears".into()));
        assert_eq!(new.icon.as_deref(), Some("own:star"));
        t.window.key_press(egui::Key::Delete);
        t.window.run();
        assert_eq!(menu(&t).items.len(), 7);
        t.click("Reset all");
        assert_eq!(t.saved("OrcaSlicer", "", "Menu"), None);
    }

    #[cfg(windows)]
    #[test]
    fn long_and_double_presses() {
        let mut t = Test::new("press");
        t.click("SolidWorks");
        t.click("4");
        t.click("Long");
        t.kind("Change the motion");
        t.click("Double");
        t.kind("Open a program, file or web page");
        let of = |t: &Test, press| {
            let s = Settings::load(&t.folder.join("settings.json")).unwrap();
            let app = s.apps.get("SolidWorks").cloned().unwrap_or_default();
            app.of(press)
                .get("swDocPART")
                .and_then(|k| k.get("K4").cloned())
        };
        let turn = Does::Motion(rmservice::profile::Motion::Turn);
        assert_eq!(of(&t, Press::Long), Some(turn));
        assert_eq!(of(&t, Press::Double), Some(Does::Open(String::new())));
        assert_eq!(of(&t, Press::Short), None);
        t.kind("Not used");
        t.click("Long");
        t.click("Reset");
        let s = Settings::load(&t.folder.join("settings.json")).unwrap();
        assert!(s.apps.is_empty());
        // The keyboard's own keys are held down as they are.
        t.click("Esc");
        assert!(t.window.query_by_label("Long").is_none());
    }

    #[test]
    fn only_applications_that_are_here() {
        let mut t = Test::new("installed");
        let (here, other) = ("SolidCraft", "KiCad");
        let w = t.window.state_mut().as_mut().unwrap();
        w.installed = vec![here];
        t.window.run();
        assert!(t.window.query_by_label(here).is_some());
        assert!(t.window.query_by_label(other).is_none());
        // It runs from another folder.
        let w = t.window.state_mut().as_mut().unwrap();
        let file = if cfg!(windows) { "kicad.exe" } else { "kicad" };
        let program = Program {
            name: "KiCad 10".into(),
            path: file.into(),
        };
        w.adding = Some(Adding {
            programs: vec![program],
            search: String::new(),
        });
        t.window.run();
        t.click("KiCad 10");
        let path = t.folder.join("settings.json");
        assert!(Settings::load(&path).unwrap().apps.contains_key(other));
        t.click("Reset all");
        assert!(Settings::load(&path).unwrap().apps.is_empty());
        assert!(t.window.query_by_label("KiCad 10").is_none());
    }

    #[test]
    fn devices_come_and_go() {
        let mut t = Test::new("device");
        assert!(t.window.query_by_label("No device connected").is_some());
        let connect = |t: &mut Test, names: &[&'static str]| {
            let w = t.window.state_mut().as_mut().unwrap();
            w.connect(names.to_vec());
            let shown = w.device.name.clone();
            t.window.run();
            shown
        };
        let shown = connect(&mut t, &["SpaceMouse Compact", "CadMouse"]);
        assert_eq!(shown, "SpaceMouse Compact");
        let status = "SpaceMouse Compact connected";
        assert!(t.window.query_by_label(status).is_some());
        // Only what is there can be chosen.
        for (name, then) in [("SpaceNavigator", shown), ("CadMouse", "CadMouse".into())] {
            t.window
                .get_by_role_and_label(Role::ComboBox, "Device")
                .click();
            t.window.run();
            t.click(name);
            assert_eq!(t.window.state().as_ref().unwrap().device.name, then);
        }
        // The chosen one stays while it is there, and when there is none.
        assert_eq!(connect(&mut t, &["SpaceMouse Pro", "CadMouse"]), "CadMouse");
        assert_eq!(connect(&mut t, &[]), "CadMouse");
        // A receiver for any device has no picture.
        assert_eq!(connect(&mut t, &["Universal Receiver"]), "CadMouse");
        let wireless = "SpaceMouse Pro Wireless Receiver";
        assert_eq!(connect(&mut t, &[wireless]), "SpaceMouse Pro");
    }

    #[cfg(windows)]
    #[test]
    fn speeds_and_added_applications() {
        let mut t = Test::new("speed");
        t.click("Reverse left / right");
        let path = t.folder.join("settings.json");
        assert!(Settings::load(&path).unwrap().speed.reversed[0]);
        let w = t.window.state_mut().as_mut().unwrap();
        // Not what happens to run here.
        let program = |name: &str, file: &str| Program {
            name: name.into(),
            path: Path::new(r"C:\no").join(file),
        };
        w.adding = Some(Adding {
            programs: vec![
                program("Blender 5", "blender.exe"),
                program("SOLIDWORKS", "sldworks.exe"),
            ],
            search: String::new(),
        });
        t.window.run();
        assert!(t.window.query_by_label("SOLIDWORKS").is_none());
        t.click("Blender 5");
        t.click("Speed");
        t.click("Same as all applications");
        t.click("One direction at a time");
        let s = Settings::load(&path).unwrap();
        let own = s.apps["blender.exe"].speed.unwrap();
        assert!(own.dominant && own.reversed[0] && !s.speed.dominant);
        t.click("Remove");
        assert!(Settings::load(&path).unwrap().apps.is_empty());
        t.click("SolidWorks");
        t.click("Options");
        t.click("Move the selected part");
        assert!(Settings::load(&path).unwrap().solidworks.move_parts);
        t.click("Reset all");
        assert!(!Settings::load(&path).unwrap().solidworks.move_parts);
        t.click("Settings");
        t.click("Light");
        t.click("Off");
        let s = Settings::load(&path).unwrap();
        assert_eq!((s.look, s.light), (Look::Light, Light::Off));
        t.click(system::START);
        assert!(Settings::load(&path).unwrap().manual_start);
        t.click("Updates");
        t.click("Preview");
        t.click("Check for updates automatically");
        let s = Settings::load(&path).unwrap().updates;
        assert!(s.preview && !s.automatic);
    }

    #[cfg(not(windows))]
    #[test]
    fn speeds_of_applications() {
        let mut t = Test::new("speed");
        let path = t.folder.join("settings.json");
        t.click("KiCad");
        // A key, which the editor has a shortcut for.
        t.used_in("Schematic Editor");
        t.click("4");
        t.kind("Do nothing");
        assert_eq!(
            t.saved("KiCad", "SCHEMATIC_EDITOR", "K4"),
            Some(Does::Nothing)
        );
        t.click("Reset");
        t.click("Speed");
        t.click("Same as all applications");
        t.click("Reverse left / right");
        let s = Settings::load(&path).unwrap();
        assert!(s.apps["KiCad"].speed.unwrap().reversed[0] && !s.speed.reversed[0]);
        let program = |name: &str, file: &str| Program {
            name: name.into(),
            path: file.into(),
        };
        let w = t.window.state_mut().as_mut().unwrap();
        w.adding = Some(Adding {
            programs: vec![
                program("A Tool", "tool-bin"),
                program("PCB Editor", "pcbnew"),
                program("Tidy3DMouse Settings", "tidy3dmouse-settings"),
            ],
            search: String::new(),
        });
        t.window.run();
        for ours in ["PCB Editor", "Tidy3DMouse Settings"] {
            assert!(t.window.query_by_label(ours).is_none(), "{ours}");
        }
        t.click("A Tool");
        t.click("Speed");
        t.click("Same as all applications");
        t.click("One direction at a time");
        let s = Settings::load(&path).unwrap();
        assert!(s.apps["tool-bin"].speed.unwrap().dominant);
        t.click("Remove");
        t.click("KiCad");
        t.click("Reset all");
        assert!(Settings::load(&path).unwrap().apps.is_empty());
        t.click("Settings");
        assert!(t.window.query_by_label("Updates").is_none());
        t.click("Off");
        assert_eq!(Settings::load(&path).unwrap().light, Light::Off);
    }

    #[test]
    fn an_unreadable_file_is_kept() {
        let mut t = Test::new("bad");
        std::fs::create_dir_all(&t.folder).unwrap();
        let path = t.folder.join("settings.json");
        std::fs::write(&path, "mine").unwrap();
        t.window.state_mut().as_mut().unwrap().store.reload();
        t.window.run();
        assert_eq!(std::fs::read(&path).unwrap(), b"mine");
        t.click("One direction at a time");
        assert!(Settings::load(&path).unwrap().speed.dominant);
        let old = std::fs::read(t.folder.join("settings.json.old")).unwrap();
        assert_eq!(old, b"mine");
    }
}
