//! Choosing what a key or a menu item does.

use eframe::egui::{self, Ui};
use rmservice::commands::Command;
use rmservice::profile::Profile;
use rmservice::settings::{Does, ItemText, MENU_ITEMS, MenuText, key_name};
use rmservice::shortcut;
use rustmouse_hid::VirtualKey;
use tidy_ui::{Button, Row, size};

use crate::app::view_title;
use crate::preview::Preview;

/// Where the key is.
pub struct Context<'a> {
    pub profile: Option<&'a Profile>,
    /// The commands to choose from.
    pub commands: &'a [&'a Command],
    /// Whether the application takes commands and views.
    pub connected: bool,
    /// What the key does if nothing is set.
    pub untouched: &'static str,
}

/// The state of the fields.
#[derive(Default)]
pub struct Editor {
    item: Option<usize>,
    search: String,
    /// A shortcut being typed that is none yet.
    typing: Option<String>,
    recording: bool,
    /// The list of commands already shows the chosen one.
    shown: bool,
}

/// The kinds of actions, without their details.
/// The views of [`Kind::View`].
const VIEWS: [VirtualKey; 11] = {
    use VirtualKey::*;
    [
        Fit, Top, Front, Right, Iso1, Bottom, Back, Left, Iso2, RollCw, RollCcw,
    ]
};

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
    /// What a key does. `None` leaves it to the application.
    pub fn key(
        &mut self,
        ui: &mut Ui,
        context: &Context,
        does: &mut Option<Does>,
        preview: &mut Preview,
    ) {
        tidy_ui::title(ui, "What it does");
        self.kind(ui, context, does, true);
        match does {
            Some(Does::Menu(menu)) => self.menu(ui, context, menu, preview),
            Some(does) => {
                self.details(ui, context, does);
            }
            None => {}
        }
    }

    /// The choice of a kind. Menus cannot be in menus.
    fn kind(&mut self, ui: &mut Ui, context: &Context, does: &mut Option<Does>, key: bool) {
        let before = Kind::of(does.as_ref());
        let mut kind = before;
        let offered = |k: Kind| {
            k == before
                || match k {
                    // Only what it is already: "Use default" goes back.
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
        .map(|k| (k, k.title(context.untouched)))
        .collect();
        let title = if key {
            "What it does"
        } else {
            "What the item does"
        };
        if tidy_ui::dropdown(ui, title, &mut kind, &kinds, size::WIDE) {
            *does = kind.start();
            self.search.clear();
            self.typing = None;
            self.recording = false;
            self.item = None;
            self.shown = false;
        }
    }

    /// The details of an action. Gives the name of a newly chosen one.
    fn details(&mut self, ui: &mut Ui, context: &Context, does: &mut Does) -> Option<String> {
        match does {
            Does::Command(id) => self.command(ui, context, id),
            Does::Button(name) => {
                let views: Vec<_> = VIEWS.map(|k| (key_name(k), view_title(k))).into();
                let changed = tidy_ui::dropdown(ui, "View", name, &views, size::WIDE);
                let view = views.iter().find(|v| v.0 == *name);
                view.filter(|_| changed).map(|v| v.1.to_owned())
            }
            Does::Keys(keys) => {
                self.keys(ui, keys);
                None
            }
            Does::Nothing | Does::Settings | Does::Menu(_) => None,
        }
    }

    /// The list of commands, with a search field.
    fn command(&mut self, ui: &mut Ui, context: &Context, id: &mut String) -> Option<String> {
        tidy_ui::search(ui, &mut self.search, "Search commands", size::WIDE);
        let search = self.search.to_lowercase();
        let found: Vec<_> = context
            .commands
            .iter()
            .filter(|c| c.label.to_lowercase().contains(&search))
            .collect();
        let mut chosen = None;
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
                let row = Row {
                    name: &c.label,
                    selected,
                    ..Row::default()
                };
                let row = tidy_ui::list_row(ui, row);
                if selected && !std::mem::replace(&mut self.shown, true) {
                    let jump = egui::style::ScrollAnimation::none();
                    row.scroll_to_me_animation(Some(egui::Align::Center), jump);
                }
                if row.on_hover_text(&c.id).clicked() {
                    *id = c.id.clone();
                    chosen = Some(c.label.clone());
                }
            }
        });
        chosen
    }

    fn keys(&mut self, ui: &mut Ui, keys: &mut String) {
        ui.horizontal(|ui| {
            let mut text = self.typing.clone().unwrap_or_else(|| keys.clone());
            ui.add_enabled_ui(!self.recording, |ui| {
                if tidy_ui::text_field(ui, &mut text, "Ctrl+S", size::FIELD).changed() {
                    self.typing = Some(text.clone());
                }
            });
            let (title, kind) = match self.recording {
                true => ("Press the keys\u{2026}", Button::Primary),
                false => ("Record", Button::Normal),
            };
            if tidy_ui::button(ui, title, kind).clicked() {
                self.recording = !self.recording;
            }
        });
        if self.recording
            && let Some(pressed) = ui.input_mut(recorded)
        {
            self.typing = Some(pressed);
            self.recording = false;
        }
        match self.typing.as_deref().map(|t| (t, shortcut::parse(t))) {
            Some((_, Some(strokes))) => {
                *keys = shortcut::text(&strokes);
                // Keep what was typed until it is done, like "f" for "F12".
                if self.typing.as_deref() == Some(keys) {
                    self.typing = None;
                }
            }
            Some((_, None)) => {
                tidy_ui::warning(ui, "Not a shortcut yet.");
            }
            None => {}
        }
        let hint = "For example Ctrl+Shift+S. With a comma, several one after the other: \
                    Ctrl+0, Ctrl+1.";
        tidy_ui::note(ui, hint);
    }

    fn menu(&mut self, ui: &mut Ui, context: &Context, menu: &mut MenuText, preview: &mut Preview) {
        tidy_ui::row(ui, "Title", "", |ui| {
            tidy_ui::text_field(ui, &mut menu.title, "Title", size::FIELD)
        });
        let before = self.item;
        preview.show(ui, context.profile, menu, &mut self.item);
        let chosen = self.item != before;
        if chosen {
            self.shown = false;
            self.search.clear();
            self.typing = None;
            self.recording = false;
        }
        self.item = self.item.filter(|&i| i < menu.items.len());
        let count = menu.items.len();
        ui.horizontal(|ui| {
            let room = count < *MENU_ITEMS.end();
            if ui
                .add_enabled(room, egui::Button::new("Add item"))
                .clicked()
            {
                let at = self.item.map_or(count, |i| i + 1);
                let does = Does::Keys("Ctrl+S".into());
                let label = "Save".into();
                menu.items.insert(at, ItemText { label, does });
                self.item = Some(at);
            }
            let Some(i) = self.item else {
                tidy_ui::note(ui, "Click an item in the menu to change it.");
                return;
            };
            let spare = menu.items.len() > *MENU_ITEMS.start();
            if tidy_ui::button_enabled(ui, spare, "Remove", Button::Normal).clicked() {
                menu.items.remove(i);
                self.item = None;
                return;
            }
            let count = menu.items.len();
            for (title, to) in [
                ("Move back", (i + count - 1) % count),
                ("Move on", (i + 1) % count),
            ] {
                if tidy_ui::button(ui, title, Button::Quiet).clicked() {
                    menu.items.swap(i, to);
                    self.item = Some(to);
                }
            }
        });
        let Some(item) = self.item.and_then(|i| menu.items.get_mut(i)) else {
            return;
        };
        let top = tidy_ui::row(ui, "Label", "", |ui| {
            tidy_ui::text_field(ui, &mut item.label, "Label", size::FIELD)
        });
        if chosen {
            top.scroll_to_me(None);
        }
        let selected = self.item;
        let mut does = Some(item.does.clone());
        self.kind(ui, context, &mut does, false);
        self.item = selected;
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
        if let Some(label) = self.details(ui, context, &mut item.does) {
            item.label = label;
        }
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
