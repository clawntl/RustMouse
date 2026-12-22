//! Choosing what a key or a menu item does.

use eframe::egui::{self, Align, Layout, Rect, Ui, vec2};
use rmservice::commands::Command;
use rmservice::profile::Profile;
use rmservice::settings::{Does, ItemText, MENU_ITEMS, MenuText, key_name};
use rmservice::shortcut;
use rustmouse_hid::VirtualKey;
use tidy_ui::{Button, Choice, Glyph, Row, size};

use crate::app::view_title;
use crate::pictures::Pictures;
use crate::preview::Preview;

/// Where the key is.
pub struct Context<'a> {
    pub profile: Option<&'static Profile>,
    /// The commands to choose from.
    pub commands: &'a [&'a Command],
    /// Whether the application takes commands and views.
    pub connected: bool,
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
    /// The list of commands is open.
    listed: bool,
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
    Menu,
    Settings,
    Nothing,
}

impl Kind {
    fn of(does: Option<&Does>) -> Self {
        match does {
            None => Kind::Untouched,
            Some(Does::Nothing) => Kind::Nothing,
            Some(Does::Command(_)) => Kind::Command,
            Some(Does::Button(_)) => Kind::View,
            Some(Does::Keys(_)) => Kind::Keys,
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
            Kind::Menu => "Open a radial menu",
            Kind::Settings => "Open the RustMouse settings",
            Kind::Nothing => "Do nothing",
        }
    }

    fn glyph(self) -> Glyph {
        match self {
            Kind::Untouched => Glyph::Window,
            Kind::Command => Glyph::Play,
            Kind::View => Glyph::Cube,
            Kind::Keys => Glyph::Keyboard,
            Kind::Menu => Glyph::Radial,
            Kind::Settings => Glyph::Sliders,
            Kind::Nothing => Glyph::None,
        }
    }

    /// An action of this kind to start from.
    fn start(self) -> Option<Does> {
        Some(match self {
            Kind::Untouched => return None,
            // Until one is chosen, the server keeps to the default.
            Kind::Command => Does::Command(String::new()),
            Kind::View => Does::Button(key_name(VirtualKey::Fit)),
            Kind::Keys => Does::Keys("Ctrl+Z".into()),
            Kind::Settings => Does::Settings,
            Kind::Nothing => Does::Nothing,
            Kind::Menu => Does::Menu(MenuText {
                title: "My menu".into(),
                items: ["Undo", "Redo", "Copy", "Paste"]
                    .into_iter()
                    .zip(["Ctrl+Z", "Ctrl+Y", "Ctrl+C", "Ctrl+V"])
                    .map(|(label, keys)| ItemText {
                        label: label.into(),
                        does: Does::Keys(keys.into()),
                    })
                    .collect(),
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

    /// Opens the menu, and an item of it.
    pub fn open_menu(&mut self, item: Option<usize>) {
        self.in_menu = true;
        self.item = item;
    }

    /// The menu to edit; a click on an item selects it.
    pub fn menu(&mut self, ui: &mut Ui, area: Rect, profile: Option<&Profile>, menu: &MenuText) {
        let before = self.item;
        self.preview.show(ui, area, profile, menu, &mut self.item);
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
        tidy_ui::title(ui, title);
        self.kind(ui, context, does, true);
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
    fn kind(&mut self, ui: &mut Ui, context: &Context, does: &mut Option<Does>, key: bool) {
        let before = Kind::of(does.as_ref());
        let mut kind = before;
        let offered = |k: Kind| {
            k == before
                || match k {
                    // Only what it is already: "Reset" goes back.
                    Kind::Untouched => false,
                    Kind::Command | Kind::View => context.connected,
                    Kind::Menu | Kind::Nothing => key,
                    Kind::Keys | Kind::Settings => true,
                }
        };
        let kinds: Vec<_> = [
            Kind::Untouched,
            Kind::Command,
            Kind::View,
            Kind::Keys,
            Kind::Menu,
            Kind::Settings,
            Kind::Nothing,
        ]
        .into_iter()
        .filter(|&k| offered(k))
        .map(|k| Choice {
            icon: Some(k.glyph().into()),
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
                let views = VIEWS.map(|k| {
                    let value = key_name(k);
                    let icon = pictures.view(ui.ctx(), &value);
                    let icon = icon.or(Some(Glyph::Cube.into()));
                    let name = view_title(k);
                    Choice {
                        icon,
                        ..Choice::new(value, name)
                    }
                });
                let changed = tidy_ui::field(ui, "View", |ui| {
                    let width = ui.available_width();
                    tidy_ui::dropdown(ui, "View", name, &views, width)
                });
                let view = views.iter().find(|v| v.value == *name);
                view.filter(|_| changed).map(|v| v.name.to_owned())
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
        if let Some(p) = context.profile {
            pictures.read(p, context.commands);
        }
        let mut icon = |ui: &Ui, id: &str| {
            let own = pictures.command(ui.ctx(), context.profile?, id);
            own.or(Some(Glyph::Play.into()))
        };
        let shown = label_of(context.commands.iter().copied(), id);
        let picture = icon(ui, id);
        let mut chosen = None;
        let mut listed = false;
        tidy_ui::field(ui, "Command", |ui| {
            let width = ui.available_width();
            tidy_ui::picker(ui, "Command", &shown, picture, width, |ui| {
                listed = true;
                let search = tidy_ui::search(
                    ui,
                    &mut self.search,
                    "Search commands",
                    ui.available_width(),
                );
                let first = !std::mem::replace(&mut self.listed, true);
                if first {
                    search.request_focus();
                }
                let text = self.search.to_lowercase();
                let found: Vec<_> = context
                    .commands
                    .iter()
                    .filter(|c| c.label.to_lowercase().contains(&text))
                    .collect();
                tidy_ui::list(ui, "commands", |ui| {
                    if found.is_empty() {
                        let text = if context.commands.is_empty() {
                            "This application has not told RustMouse its commands. \
                             Use a keyboard shortcut instead."
                        } else {
                            "No command with that name."
                        };
                        tidy_ui::note(ui, text);
                    }
                    for c in found {
                        let selected = *id == c.id;
                        // Reading a picture takes a moment: not for all.
                        let place = Rect::from_min_size(ui.cursor().min, vec2(1.0, size::ROW));
                        let icon = match ui.is_rect_visible(place) {
                            true => icon(ui, &c.id),
                            false => Some(Glyph::Play.into()),
                        };
                        let row = Row {
                            name: &c.label,
                            icon,
                            selected,
                            ..Row::default()
                        };
                        let row = tidy_ui::list_row(ui, row);
                        if selected && first {
                            let jump = egui::style::ScrollAnimation::none();
                            row.scroll_to_me_animation(Some(Align::Center), jump);
                        }
                        if row.on_hover_text(&c.id).clicked() {
                            chosen = Some((c.id.clone(), c.label.clone()));
                        }
                    }
                });
                chosen.is_some()
            })
        });
        if !listed {
            self.listed = false;
            self.search.clear();
        }
        let (new, label) = chosen?;
        *id = new;
        Some(label)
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

    /// The card while the menu is open.
    fn menu_card(
        &mut self,
        ui: &mut Ui,
        context: &Context,
        title: &str,
        menu: &mut MenuText,
        pictures: &mut Pictures,
    ) {
        self.item = self.item.filter(|&i| i < menu.items.len());
        let Some(i) = self.item else {
            tidy_ui::title(ui, &format!("{title}: radial menu"));
            tidy_ui::field(ui, "Title", |ui| {
                tidy_ui::text_field(ui, &mut menu.title, "Title", ui.available_width())
            });
            tidy_ui::note(ui, "Click an item in the menu to change it.");
            self.menu_buttons(ui, menu);
            return;
        };
        let item = &mut menu.items[i];
        tidy_ui::field(ui, "Label", |ui| {
            tidy_ui::text_field(ui, &mut item.label, "Label", ui.available_width())
        });
        let mut does = Some(item.does.clone());
        self.kind(ui, context, &mut does, false);
        if let Some(does) = does {
            if Kind::of(Some(&does)) != Kind::of(Some(&item.does)) {
                item.label = match &does {
                    Does::Button(_) => view_title(VirtualKey::Fit).into(),
                    Does::Settings => "Settings".into(),
                    _ => item.label.clone(),
                };
            }
            item.does = does;
        }
        if let Some(label) = self.details(ui, context, &mut item.does, pictures) {
            item.label = label;
        }
        self.menu_buttons(ui, menu);
    }

    fn menu_buttons(&mut self, ui: &mut Ui, menu: &mut MenuText) {
        ui.add_space(6.0);
        if let Some(i) = self.item {
            let count = menu.items.len();
            ui.horizontal(|ui| {
                for (title, to) in [
                    ("Move back", (i + count - 1) % count),
                    ("Move on", (i + 1) % count),
                ] {
                    if tidy_ui::button(ui, title, Button::Normal).clicked() {
                        menu.items.swap(i, to);
                        self.item = Some(to);
                    }
                }
                let spare = count > *MENU_ITEMS.start();
                if tidy_ui::button_enabled(ui, spare, "Remove", Button::Normal).clicked() {
                    menu.items.remove(i);
                    self.item = None;
                    self.forget();
                }
            });
        }
        ui.horizontal(|ui| {
            let count = menu.items.len();
            let room = count < *MENU_ITEMS.end();
            if tidy_ui::button_enabled(ui, room, "Add item", Button::Normal).clicked() {
                let at = self.item.map_or(count, |i| i + 1);
                let does = Does::Keys("Ctrl+S".into());
                let label = "Save".into();
                menu.items.insert(at, ItemText { label, does });
                self.item = Some(at);
                self.forget();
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
