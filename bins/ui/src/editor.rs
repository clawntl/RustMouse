//! Choosing what a key or a menu item does.

use eframe::egui::{self, Align, Layout, Rect, Ui, vec2};
use rmservice::commands::Command;
use rmservice::profile::{Click, Motion, Profile};
use rmservice::settings::{Does, ItemText, MENU_ITEMS, MenuText, key_name};
use rmservice::shortcut;
use rmservice::{drawings, icons};
use rustmouse_hid::VirtualKey;
use tidy_ui::{Button, Choice, Glyph, Icon, Row, size};

use crate::app::view_title;
use crate::pictures::Pictures;
use crate::preview::Preview;
use crate::windows;

/// Where the key is.
pub struct Context<'a> {
    pub profile: Option<&'static Profile>,
    /// The application's commands.
    pub commands: &'a [&'a Command],
    /// Shortcuts with a name, for every application.
    pub everywhere: &'a [Command],
    /// Whether the application gets views and motion from RustMouse.
    pub connected: bool,
    /// The key may be left without an action of its own.
    pub optional: bool,
    /// What the key does if nothing is set.
    pub untouched: &'static str,
    /// What it does without the user's change, and whether there is one.
    pub default: Option<Does>,
    pub own: bool,
}

/// The state of the fields.
#[derive(Default)]
pub struct Editor {
    in_menu: bool,
    item: Option<usize>,
    preview: Preview,
    search: String,
    /// A shortcut being typed that is none yet.
    typing: Option<String>,
    recording: bool,
    /// A list with a search field is open.
    listed: Option<String>,
}

/// The views of [`Kind::View`].
const VIEWS: [VirtualKey; 11] = {
    use VirtualKey::*;
    [
        Fit, Top, Front, Right, Iso1, Bottom, Back, Left, Iso2, RollCw, RollCcw,
    ]
};

/// The kinds of actions, without their details.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Untouched,
    Command,
    View,
    Keys,
    Text,
    Open,
    Click,
    Motion,
    Menu,
    Settings,
    Nothing,
}

const CLICKS: [(Click, &str); 4] = [
    (Click::Left, "Left Click"),
    (Click::Double, "Double Click"),
    (Click::Right, "Right Click"),
    (Click::Middle, "Middle Click"),
];

const MOTIONS: [(Motion, &str); 5] = [
    (Motion::Turn, "Lock Rotation"),
    (Motion::Move, "Lock Movement"),
    (Motion::Dominant, "One Direction"),
    (Motion::Faster, "Faster"),
    (Motion::Slower, "Slower"),
];

/// What a click or a change of the motion is called.
pub fn click_title(click: Click) -> &'static str {
    CLICKS.iter().find(|c| c.0 == click).map_or("", |c| c.1)
}

pub fn motion_title(motion: Motion) -> &'static str {
    MOTIONS.iter().find(|m| m.0 == motion).map_or("", |m| m.1)
}

impl Kind {
    fn of(does: Option<&Does>) -> Self {
        match does {
            None => Kind::Untouched,
            Some(Does::Nothing) => Kind::Nothing,
            Some(Does::Command(_)) => Kind::Command,
            Some(Does::Button(_)) => Kind::View,
            Some(Does::Keys(_)) => Kind::Keys,
            Some(Does::Text(_)) => Kind::Text,
            Some(Does::Open(_)) => Kind::Open,
            Some(Does::Click(_)) => Kind::Click,
            Some(Does::Motion(_)) => Kind::Motion,
            Some(Does::Menu(_)) => Kind::Menu,
            Some(Does::Settings) => Kind::Settings,
        }
    }

    fn title(self, untouched: &'static str) -> &'static str {
        match self {
            Kind::Untouched => untouched,
            Kind::Command => "Run a command",
            Kind::View => "Go to a view",
            Kind::Keys => "Press a keyboard shortcut",
            Kind::Text => "Type text",
            Kind::Open => "Open a program, file or web page",
            Kind::Click => "Click the mouse",
            Kind::Motion => "Change the motion",
            Kind::Menu => "Open a radial menu",
            Kind::Settings => "Open the RustMouse settings",
            Kind::Nothing => "Do nothing",
        }
    }

    fn icon(self, ui: &Ui, pictures: &mut Pictures) -> Option<Icon> {
        let glyph = match self {
            Kind::Untouched => Glyph::Window,
            Kind::Command => Glyph::Play,
            Kind::View => Glyph::Cube,
            Kind::Keys => Glyph::Keyboard,
            Kind::Menu => Glyph::Radial,
            Kind::Settings => Glyph::Sliders,
            Kind::Nothing => Glyph::None,
            Kind::Open => Glyph::Folder,
            Kind::Text => return pictures.icon(ui.ctx(), None, "own:text"),
            Kind::Click => return pictures.icon(ui.ctx(), None, "own:mouse-left"),
            Kind::Motion => return pictures.icon(ui.ctx(), None, "own:move"),
        };
        Some(glyph.into())
    }

    /// An action of this kind to start from.
    fn start(self) -> Option<Does> {
        Some(match self {
            Kind::Untouched => return None,
            // Until one is chosen, the server keeps to the default.
            Kind::Command => Does::Command(String::new()),
            Kind::View => Does::Button(key_name(VirtualKey::Fit)),
            Kind::Keys => Does::Keys("Ctrl+Z".into()),
            Kind::Text => Does::Text(String::new()),
            Kind::Open => Does::Open(String::new()),
            Kind::Click => Does::Click(Click::Left),
            Kind::Motion => Does::Motion(Motion::Turn),
            Kind::Settings => Does::Settings,
            Kind::Nothing => Does::Nothing,
            Kind::Menu => Does::Menu(MenuText {
                title: "My menu".into(),
                items: ["Undo", "Redo", "Copy", "Paste"]
                    .map(|label| ItemText {
                        label: label.into(),
                        does: Does::Command(format!("windows.{}", label.to_lowercase())),
                        icon: None,
                    })
                    .into(),
            }),
        })
    }
}

/// The name of a command.
pub fn label_of<'a>(commands: impl IntoIterator<Item = &'a Command>, id: &str) -> String {
    if id.is_empty() {
        return "Choose a command".into();
    }
    let known = commands.into_iter().find(|c| c.id == id);
    known.map_or(id, |c| &c.label).into()
}

impl Editor {
    /// Whether the radial menu of the key takes the place of the device.
    pub fn in_menu(&self, does: Option<&Does>) -> bool {
        self.in_menu && matches!(does, Some(Does::Menu(_)))
    }

    /// The menu is open, and an item of it: the card shows something else then.
    pub fn view(&self) -> (bool, bool) {
        (self.in_menu, self.in_menu && self.item.is_some())
    }

    /// Opens the menu, and an item of it.
    pub fn open_menu(&mut self, item: Option<usize>) {
        self.in_menu = true;
        self.item = item;
    }

    /// The menu to edit; a click on an item selects it.
    pub fn menu(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        profile: Option<&'static Profile>,
        menu: &mut MenuText,
        pictures: &mut Pictures,
    ) {
        let before = self.item;
        self.preview
            .show(ui, area, profile, menu, &mut self.item, pictures);
        if self.item != before {
            self.forget();
        }
    }

    /// The card for a key. `None` leaves it to the application.
    pub fn key(
        &mut self,
        ui: &mut Ui,
        context: &Context,
        title: &str,
        does: &mut Option<Does>,
        pictures: &mut Pictures,
    ) {
        if self.in_menu(does.as_ref())
            && let Some(Does::Menu(menu)) = does
        {
            return self.menu_card(ui, context, title, menu, pictures);
        }
        self.kind(ui, context, does, true, pictures);
        if let Some(does) = does {
            self.details(ui, context, does, pictures);
        }
        let menu = matches!(does, Some(Does::Menu(_)));
        ui.add_space(2.0);
        ui.allocate_ui_with_layout(
            vec2(ui.available_width(), size::CONTROL),
            Layout::right_to_left(Align::Center),
            |ui| {
                if menu && tidy_ui::button(ui, "Edit menu", Button::Primary).clicked() {
                    self.open_menu(None);
                }
                if tidy_ui::button_enabled(ui, context.own, "Reset", Button::Normal).clicked() {
                    *does = context.default.clone();
                    self.forget();
                }
            },
        );
    }

    fn forget(&mut self) {
        self.search.clear();
        self.typing = None;
        self.recording = false;
    }

    /// The choice of a kind. Menus cannot be in menus.
    fn kind(
        &mut self,
        ui: &mut Ui,
        context: &Context,
        does: &mut Option<Does>,
        key: bool,
        pictures: &mut Pictures,
    ) {
        let before = Kind::of(does.as_ref());
        let mut kind = before;
        let offered = |k: Kind| {
            k == before
                || match k {
                    // Or only what it is already: "Reset" goes back.
                    Kind::Untouched => key && context.optional,
                    Kind::View | Kind::Motion => context.connected,
                    Kind::Menu => key,
                    Kind::Nothing => key && !context.optional,
                    _ => true,
                }
        };
        let kinds: Vec<_> = [
            Kind::Untouched,
            Kind::Command,
            Kind::View,
            Kind::Keys,
            Kind::Menu,
            Kind::Text,
            Kind::Open,
            Kind::Click,
            Kind::Motion,
            Kind::Settings,
            Kind::Nothing,
        ]
        .into_iter()
        .filter(|&k| offered(k))
        .map(|k| Choice {
            icon: k.icon(ui, pictures),
            ..Choice::new(k, k.title(context.untouched))
        })
        .collect();
        let changed = tidy_ui::field(ui, "Action", |ui| {
            let width = ui.available_width();
            tidy_ui::dropdown(ui, "Action", &mut kind, &kinds, width)
        });
        if changed {
            *does = kind.start();
            self.forget();
        }
    }

    /// The details of an action. Gives the name of a newly chosen one.
    fn details(
        &mut self,
        ui: &mut Ui,
        context: &Context,
        does: &mut Does,
        pictures: &mut Pictures,
    ) -> Option<String> {
        match does {
            Does::Command(id) => self.command(ui, context, id, pictures),
            Does::Button(name) => {
                let views = VIEWS.map(|k| (key_name(k), view_title(k)));
                choice(ui, "View", name, &views, Does::Button, pictures)
            }
            Does::Click(click) => choice(ui, "Click", click, &CLICKS, Does::Click, pictures),
            Does::Motion(motion) => {
                let label = choice(ui, "Change", motion, &MOTIONS, Does::Motion, pictures);
                let text = match motion {
                    Motion::Turn | Motion::Move | Motion::Dominant => {
                        "Once for on, once more for off."
                    }
                    Motion::Faster | Motion::Slower => {
                        "One step each time. The speed settings stay as they are."
                    }
                };
                tidy_ui::note(ui, text);
                label
            }
            Does::Text(text) => {
                tidy_ui::field(ui, "Text", |ui| {
                    tidy_ui::text_field(ui, text, "Text to type", ui.available_width())
                });
                tidy_ui::note(
                    ui,
                    "It is typed where the cursor is. Not for passwords: anyone who can read the settings can read it.",
                );
                None
            }
            Does::Open(target) => {
                tidy_ui::field(ui, "Open", |ui| {
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if tidy_ui::button(ui, "Browse", Button::Normal).clicked()
                            && let Some(path) = windows::browse(false)
                        {
                            *target = path.to_string_lossy().into_owned();
                        }
                        let hint = "A program, a file or https://\u{2026}";
                        tidy_ui::text_field(ui, target, hint, ui.available_width())
                    });
                });
                None
            }
            Does::Keys(keys) => {
                self.keys(ui, keys);
                None
            }
            Does::Menu(menu) => {
                let menu = &mut menu.title;
                tidy_ui::field(ui, "Title", |ui| {
                    tidy_ui::text_field(ui, menu, "Title", ui.available_width())
                });
                None
            }
            Does::Nothing | Does::Settings => None,
        }
    }

    /// The list of commands, with a search field.
    fn command(
        &mut self,
        ui: &mut Ui,
        context: &Context,
        id: &mut String,
        pictures: &mut Pictures,
    ) -> Option<String> {
        let app = context.profile;
        let groups = [
            (app.map_or("", |p| p.title), context.commands.to_vec()),
            ("Every application", context.everywhere.iter().collect()),
        ];
        let current = groups.iter().flat_map(|g| &g.1).find(|c| c.id == *id);
        let picture = current.and_then(|c| pictures.command(ui.ctx(), app, c));
        let shown = match (current, &**id) {
            (Some(c), _) => &c.label,
            (None, "") => "Choose a command",
            (None, id) => id,
        };
        let shown = (shown.to_owned(), picture.or(Some(Glyph::Play.into())));
        let mut rows = Vec::new();
        for (title, commands) in &groups {
            rows.extend((!commands.is_empty()).then_some(Entry::Group(title)));
            rows.extend(commands.iter().map(|c| Entry::Row {
                value: *c,
                name: &c.label,
            }));
        }
        let icon = |ui: &Ui, c: &&Command| {
            let own = pictures.command(ui.ctx(), app, c);
            own.or(Some(Glyph::Play.into()))
        };
        let selected = |c: &&Command| c.id == *id;
        let chosen = self.list(ui, "Command", shown, &rows, selected, icon)?;
        *id = chosen.id.clone();
        Some(chosen.label.clone())
    }

    /// The choice of an icon. `None` is the action's own.
    fn icon(
        &mut self,
        ui: &mut Ui,
        context: &Context,
        item: &mut ItemText,
        pictures: &mut Pictures,
    ) {
        let app = context.profile;
        let own = pictures.name_for(app, &item.label, &item.does);
        let name = item.icon.as_ref().or(own.as_ref());
        let picture = name.and_then(|n| pictures.icon(ui.ctx(), app, n));
        let shown = match &item.icon {
            Some(name) => icons::title(name),
            None => "Automatic".into(),
        };
        let offered = pictures.offered(app);
        let titles: Vec<_> = offered.iter().map(|n| icons::title(n)).collect();
        let ours: Vec<_> = drawings::all()
            .map(|(name, title)| (format!("own:{name}"), title))
            .collect();
        let mut rows = vec![Entry::Row {
            value: None,
            name: "Automatic",
        }];
        if let Some(app) = app.filter(|_| !offered.is_empty()) {
            rows.push(Entry::Group(app.title));
        }
        rows.extend(offered.iter().zip(&titles).map(|(value, name)| Entry::Row {
            value: Some(value),
            name,
        }));
        rows.push(Entry::Group("RustMouse"));
        rows.extend(ours.iter().map(|(value, name)| Entry::Row {
            value: Some(value),
            name,
        }));
        let icon =
            |ui: &Ui, name: &Option<&String>| pictures.icon(ui.ctx(), app, name.or(own.as_ref())?);
        let selected = |name: &Option<&String>| *name == item.icon.as_ref();
        let chosen = self.list(ui, "Icon", (shown, picture), &rows, selected, icon);
        if let Some(name) = chosen {
            item.icon = name.cloned();
        }
    }

    /// A field that opens a long list with a search field. Gives what was
    /// chosen.
    fn list<T: Clone>(
        &mut self,
        ui: &mut Ui,
        title: &str,
        (shown, picture): (String, Option<Icon>),
        rows: &[Entry<T>],
        selected: impl Fn(&T) -> bool,
        mut icon: impl FnMut(&Ui, &T) -> Option<Icon>,
    ) -> Option<T> {
        let mut chosen = None;
        let mut listed = false;
        tidy_ui::field(ui, title, |ui| {
            let width = ui.available_width();
            tidy_ui::picker(ui, title, &shown, picture, width, |ui| {
                listed = true;
                let hint = format!("Search {}s", title.to_lowercase());
                let width = ui.available_width();
                let search = tidy_ui::search(ui, &mut self.search, &hint, width);
                let first = self.listed.as_deref() != Some(title);
                if first {
                    self.listed = Some(title.into());
                    search.request_focus();
                }
                let text = self.search.to_lowercase();
                let mut found = false;
                // A group only if something follows.
                let mut group = None;
                tidy_ui::list(ui, title, |ui| {
                    for row in rows {
                        let (value, name) = match row {
                            Entry::Group(name) => {
                                group = Some(name);
                                continue;
                            }
                            Entry::Row { value, name } => (value, *name),
                        };
                        if !name.to_lowercase().contains(&text) {
                            continue;
                        }
                        found = true;
                        if let Some(name) = group.take() {
                            tidy_ui::group(ui, name);
                        }
                        let selected = selected(value);
                        // Reading a picture takes a moment: not for all.
                        let place = Rect::from_min_size(ui.cursor().min, vec2(1.0, size::ROW));
                        let icon = match ui.is_rect_visible(place) {
                            true => icon(ui, value),
                            false => None,
                        };
                        let row = Row {
                            name,
                            icon: icon.or(Some(Glyph::None.into())),
                            selected,
                            ..Row::default()
                        };
                        let row = tidy_ui::list_row(ui, row);
                        if selected && first {
                            let jump = egui::style::ScrollAnimation::none();
                            row.scroll_to_me_animation(Some(Align::Center), jump);
                        }
                        if row.clicked() {
                            chosen = Some(value.clone());
                        }
                    }
                    if !found {
                        tidy_ui::note(ui, "Nothing with that name.");
                    }
                });
                chosen.is_some()
            })
        });
        if !listed && self.listed.as_deref() == Some(title) {
            self.listed = None;
            self.search.clear();
        }
        chosen
    }

    fn keys(&mut self, ui: &mut Ui, keys: &mut String) {
        tidy_ui::field(ui, "Keys", |ui| {
            // The button at the right end, the field in the rest.
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let (title, kind) = match self.recording {
                    true => ("Press the keys\u{2026}", Button::Primary),
                    false => ("Record", Button::Normal),
                };
                if tidy_ui::button(ui, title, kind).clicked() {
                    self.recording = !self.recording;
                }
                let mut text = self.typing.clone().unwrap_or_else(|| keys.clone());
                ui.add_enabled_ui(!self.recording, |ui| {
                    let width = ui.available_width();
                    if tidy_ui::text_field(ui, &mut text, "Ctrl+S", width).changed() {
                        self.typing = Some(text.clone());
                    }
                });
            });
        });
        if self.recording
            && let Some(pressed) = ui.input_mut(recorded)
        {
            self.typing = Some(pressed);
            self.recording = false;
        }
        let typed = self.typing.as_deref().map(shortcut::parse);
        match typed {
            Some(Some(strokes)) => {
                *keys = shortcut::text(&strokes);
                // Keep what was typed until it is done, like "f" for "F12".
                if self.typing.as_deref() == Some(keys) {
                    self.typing = None;
                }
            }
            Some(None) => {
                tidy_ui::warning(ui, "Not a shortcut yet.");
                return;
            }
            None => {}
        }
        let hint = "Several one after the other with a comma: Ctrl+0, Ctrl+1.";
        tidy_ui::note(ui, hint);
    }

    /// The card while the menu is open: all items, or the chosen one.
    fn menu_card(
        &mut self,
        ui: &mut Ui,
        context: &Context,
        title: &str,
        menu: &mut MenuText,
        pictures: &mut Pictures,
    ) {
        self.item = self.item.filter(|&i| i < menu.items.len());
        let typing = ui.memory(|m| m.focused().is_some());
        if !typing && ui.input(|i| i.key_pressed(egui::Key::Delete)) {
            self.remove(menu);
        }
        match self.item {
            Some(i) => self.item_card(ui, context, menu, i, pictures),
            None => self.items_card(ui, context, title, menu, pictures),
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let count = menu.items.len();
            let most = *MENU_ITEMS.end();
            let add = tidy_ui::button_enabled(ui, count < most, "Add item", Button::Normal);
            if add.clicked() {
                let at = self.item.map_or(count, |i| i + 1);
                let item = ItemText {
                    label: "New item".into(),
                    does: Does::Command(String::new()),
                    icon: None,
                };
                menu.items.insert(at, item);
                self.item = Some(at);
                self.forget();
            }
            if self.item.is_some() {
                let spare = count > *MENU_ITEMS.start();
                let remove = tidy_ui::button_enabled(ui, spare, "Remove item", Button::Normal);
                if remove.clicked() {
                    self.remove(menu);
                }
            } else {
                tidy_ui::note(ui, &format!("{count} of {most} items"));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if tidy_ui::button(ui, "Done", Button::Primary).clicked() {
                    self.in_menu = false;
                    self.item = None;
                    self.forget();
                }
            });
        });
    }

    /// Takes the chosen item away.
    fn remove(&mut self, menu: &mut MenuText) {
        if let Some(i) = self.item
            && menu.items.len() > *MENU_ITEMS.start()
        {
            menu.items.remove(i);
            self.item = None;
            self.forget();
        }
    }

    fn items_card(
        &mut self,
        ui: &mut Ui,
        context: &Context,
        title: &str,
        menu: &mut MenuText,
        pictures: &mut Pictures,
    ) {
        tidy_ui::title(ui, &format!("{title}: radial menu"));
        tidy_ui::field(ui, "Title", |ui| {
            tidy_ui::text_field(ui, &mut menu.title, "Title", ui.available_width())
        });
        ui.add_space(4.0);
        tidy_ui::list(ui, "items", |ui| {
            for (i, item) in menu.items.iter().enumerate() {
                let own = || {
                    let source = pictures.source(context.profile);
                    source.name_for(&item.label, &item.does)
                };
                let name = item.icon.clone().or_else(own);
                let icon = name.and_then(|n| pictures.icon(ui.ctx(), context.profile, &n));
                let row = Row {
                    name: &item.label,
                    icon: icon.or(Some(Glyph::None.into())),
                    ..Row::default()
                };
                if tidy_ui::list_row(ui, row).clicked() {
                    self.item = Some(i);
                    self.forget();
                }
            }
        });
        tidy_ui::note(
            ui,
            "Click an item to change it. Drag it in the menu to move it.",
        );
    }

    fn item_card(
        &mut self,
        ui: &mut Ui,
        context: &Context,
        menu: &mut MenuText,
        i: usize,
        pictures: &mut Pictures,
    ) {
        let count = menu.items.len();
        ui.horizontal(|ui| {
            ui.set_min_height(size::CONTROL);
            tidy_ui::title(ui, &format!("Item {} of {count}", i + 1));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if tidy_ui::button(ui, "All items", Button::Quiet).clicked() {
                    self.item = None;
                    self.forget();
                }
            });
        });
        let item = &mut menu.items[i];
        tidy_ui::field(ui, "Label", |ui| {
            tidy_ui::text_field(ui, &mut item.label, "Label", ui.available_width())
        });
        self.icon(ui, context, item, pictures);
        let mut does = Some(item.does.clone());
        self.kind(ui, context, &mut does, false, pictures);
        if let Some(does) = does {
            if Kind::of(Some(&does)) != Kind::of(Some(&item.does)) {
                item.label = match &does {
                    Does::Button(_) => view_title(VirtualKey::Fit).into(),
                    Does::Settings => "Settings".into(),
                    Does::Click(click) => click_title(*click).into(),
                    Does::Motion(motion) => motion_title(*motion).into(),
                    _ => item.label.clone(),
                };
            }
            item.does = does;
        }
        if let Some(label) = self.details(ui, context, &mut item.does, pictures) {
            item.label = label;
        }
    }
}

/// A line of a long list.
enum Entry<'a, T> {
    Group(&'a str),
    Row { value: T, name: &'a str },
}

/// A choice of a few, with their icons. Gives the name of a newly chosen one.
fn choice<T: Clone + PartialEq>(
    ui: &mut Ui,
    title: &str,
    value: &mut T,
    all: &[(T, &'static str)],
    does: fn(T) -> Does,
    pictures: &mut Pictures,
) -> Option<String> {
    let choices: Vec<_> = all
        .iter()
        .map(|(value, name)| {
            let icon = icons::simple(&does(value.clone()));
            Choice {
                icon: icon.and_then(|i| pictures.icon(ui.ctx(), None, &i)),
                ..Choice::new(value.clone(), name)
            }
        })
        .collect();
    let changed = tidy_ui::field(ui, title, |ui| {
        let width = ui.available_width();
        tidy_ui::dropdown(ui, title, value, &choices, width)
    });
    let new = all.iter().find(|a| a.0 == *value);
    new.filter(|_| changed).map(|a| a.1.to_owned())
}

/// The shortcut that was just pressed, taken away from the window.
fn recorded(input: &mut egui::InputState) -> Option<String> {
    use egui::{Event, Key};

    let mut found = None;
    input.events.retain(|e| {
        let (key, m) = match e {
            // The window library makes these of the usual shortcuts.
            Event::Copy => ("C".to_owned(), None),
            Event::Cut => ("X".to_owned(), None),
            Event::Paste(_) => ("V".to_owned(), None),
            Event::Text(_) => return false,
            Event::Key {
                key,
                pressed: true,
                modifiers,
                ..
            } => {
                let name = match key {
                    Key::Escape => "Esc",
                    Key::ArrowLeft => "Left",
                    Key::ArrowRight => "Right",
                    Key::ArrowUp => "Up",
                    Key::ArrowDown => "Down",
                    Key::Comma => "Comma",
                    Key::Period => ".",
                    Key::Minus => "-",
                    Key::Equals | Key::Plus => "=",
                    Key::Slash => "/",
                    Key::Semicolon => ";",
                    Key::Backtick => "`",
                    Key::OpenBracket => "[",
                    Key::CloseBracket => "]",
                    Key::Backslash => "\\",
                    key => key.name(),
                };
                (name.to_owned(), Some(*modifiers))
            }
            _ => return true,
        };
        let mut text = String::new();
        for (name, held) in [
            ("Ctrl+", m.is_none_or(|m| m.ctrl)),
            ("Alt+", m.is_some_and(|m| m.alt)),
            ("Shift+", m.is_some_and(|m| m.shift)),
        ] {
            if held {
                text += name;
            }
        }
        text += &key;
        if found.is_none() && shortcut::parse(&text).is_some() {
            found = Some(text);
        }
        false
    });
    found
}
