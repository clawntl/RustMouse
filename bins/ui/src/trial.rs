//! The page to try the device: a part that the cap moves, the six directions,
//! and the keys.
//!
//! The movement comes from the server, as for every application, so this also
//! tells whether that works and how the speeds feel. The keys are read from
//! the device itself: the server sends an application only what its profile
//! has for a key.

use eframe::egui::{self, Ui};
use tidy_ui::{Button, Theme};
use tidy3dmouse_hid::VirtualKey;

use crate::app::{MOVES, TURNS, button_title};
use crate::device::{Device, Picture};
use crate::graphics::Part;
use crate::model::{self, Pose, Turn, View};
use crate::news::{Listening, News, listen};
use crate::pictures;

/// Counts of the device for one unit of the model: with the cap pushed as far
/// as it goes, about a second across the page.
const PER_UNIT: f32 = 5_400.0;
/// Counts for a radian, as in our SolidWorks add-in.
const PER_RADIAN: f32 = 5_851.4;
/// The cap pushed as far as it goes.
const FULL: f32 = 350.0;
/// Seconds that a view key takes.
const GLIDE: f64 = 0.25;

/// Seconds in which the part gets most of the way to where the cap has moved
/// it. The device tells about 60 times a second where that is, and screens show
/// more pictures than that.
const SMOOTH: f32 = 0.02;

/// The page while it is open.
pub struct Trial {
    /// `None` in pictures and tests.
    heard: Option<Listening>,
    /// Whether the server answers. `None` while that is not known.
    server: Option<bool>,
    /// Where the cap has moved it.
    pose: Pose,
    /// Where it is shown, which follows.
    shown: Pose,
    /// Where it glides from and to, since when.
    glide: Option<(Pose, Pose, f64)>,
    axes: [i32; 6],
    held: Vec<VirtualKey>,
    /// The key that was pressed last.
    last: Option<VirtualKey>,
    tried: Vec<VirtualKey>,
}

impl Trial {
    /// Opens it; with `live`, it listens to the device.
    pub fn new(ctx: &egui::Context, live: bool) -> Self {
        Self {
            heard: live.then(|| listen(ctx.clone())),
            server: None,
            pose: Pose::start(),
            shown: Pose::start(),
            glide: None,
            axes: [0; 6],
            held: Vec::new(),
            last: None,
            tried: Vec::new(),
        }
    }

    /// As if the device was in use, for pictures.
    pub fn sample(&mut self) {
        self.server = Some(true);
        for key in [VirtualKey::Fit, VirtualKey::K1, VirtualKey::Shift] {
            self.hear(News::Key(key, true), 0.0, false);
            self.hear(News::Key(key, false), 0.0, false);
        }
        self.glide = None;
        self.pose = Pose::start();
        for _ in 0..12 {
            self.hear(News::Motion([120, -40, 0, 60, 210, -90]), 0.0, false);
        }
        self.hear(News::Key(VirtualKey::K3, true), 0.0, false);
        self.shown = self.pose;
    }

    /// Takes one piece of news at the time `now`. `glides` is whether things
    /// may move by themselves.
    fn hear(&mut self, news: News, now: f64, glides: bool) {
        match news {
            News::Server(there) => {
                self.server = Some(there);
                self.axes = [0; 6];
            }
            News::Rest => self.axes = [0; 6],
            News::Motion(axes) => {
                self.axes = axes;
                self.glide = None;
                let v = axes.map(|v| v as f32);
                // The device's z points away from the user.
                let shift = [v[0], v[1], -v[2]].map(|v| v / PER_UNIT);
                let turn = [v[3], v[4], -v[5]].map(|v| v / PER_RADIAN);
                self.pose = self.pose.moved(shift, turn);
            }
            News::Key(key, false) => self.held.retain(|k| *k != key),
            News::Key(key, true) => {
                if !self.held.contains(&key) {
                    self.held.push(key);
                }
                if !self.tried.contains(&key) {
                    self.tried.push(key);
                }
                self.last = Some(key);
                self.view_key(key, now, glides);
            }
        }
    }

    /// The view keys do here what they do in applications.
    fn view_key(&mut self, key: VirtualKey, now: f64, glides: bool) {
        use VirtualKey::{Fit, RollCcw, RollCw};
        let from = self.glide.map_or(self.pose, |(_, to, _)| to);
        let quarter = std::f32::consts::FRAC_PI_2;
        let roll = |angle| from.turn.then(Turn::about([0.0, 0.0, angle]));
        let to = match key {
            Fit => Pose {
                place: [0.0; 3],
                ..from
            },
            RollCw => Pose {
                turn: roll(-quarter),
                ..from
            },
            RollCcw => Pose {
                turn: roll(quarter),
                ..from
            },
            key => match model::view(key) {
                Some(turn) => Pose { turn, ..from },
                None => return,
            },
        };
        self.go(to, now, glides);
    }

    fn go(&mut self, to: Pose, now: f64, glides: bool) {
        if glides {
            self.glide = Some((self.pose, to, now));
        } else {
            self.pose = to;
        }
    }

    fn follow(&mut self, ui: &Ui) {
        let (now, focus) = ui.input(|i| (i.time, i.focused));
        let glides = ui.style().animation_time > 0.0;
        let news: Vec<News> = self.heard.iter().flat_map(Listening::news).collect();
        for news in news {
            // Keys pressed for another application are none of ours.
            if focus || !matches!(news, News::Key(_, true)) {
                self.hear(news, now, glides);
            }
        }
        if !focus && self.heard.is_some() {
            self.axes = [0; 6];
        }
        if let Some((from, to, start)) = self.glide {
            let part = ((now - start) / GLIDE).clamp(0.0, 1.0) as f32;
            // Slow at both ends.
            self.pose = from.towards(to, part * part * (3.0 - 2.0 * part));
            if part < 1.0 {
                ui.ctx().request_repaint();
            } else {
                self.glide = None;
            }
            self.shown = self.pose;
        } else if self.shown != self.pose {
            let passed = ui.input(|i| i.stable_dt).min(0.1);
            self.shown = match glides {
                true => self.shown.follow(self.pose, 1.0 - (-passed / SMOOTH).exp()),
                false => self.pose,
            };
            ui.ctx().request_repaint();
        }
    }

    /// What is wrong, for the user.
    fn trouble(&self, connected: bool) -> Option<&'static str> {
        match (self.server, connected) {
            (_, false) => Some("No device is connected."),
            (Some(false), _) => {
                Some("Tidy3DMouse's server does not answer, so the part cannot move. Trying again.")
            }
            _ => None,
        }
    }

    /// Shows the page.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        device: &'static Device,
        connected: bool,
        (part, picture): (&Part, &mut Picture),
        width: f32,
    ) {
        self.follow(ui);
        let hint = "Move the cap and press the keys. The part follows, at the speed that is set.";
        let reset = tidy_ui::heading_with(ui, "Test", hint, |ui| {
            tidy_ui::button(ui, "Start again", Button::Normal).clicked()
        });
        if reset {
            let (now, glides) = (ui.input(|i| i.time), ui.style().animation_time > 0.0);
            self.tried.clear();
            self.last = None;
            self.go(Pose::start(), now, glides);
        }
        if let Some(trouble) = self.trouble(connected).filter(|_| self.heard.is_some()) {
            tidy_ui::warning(ui, trouble);
        }
        if part.failed() {
            let old = "The graphics driver is too old to draw the part.";
            tidy_ui::warning(ui, old);
        }
        let trial = std::cell::RefCell::new(self);
        tidy_ui::beside(
            ui,
            width,
            |ui, free| trial.borrow_mut().part(ui, free, part),
            |ui| trial.borrow_mut().card(ui, device, picture),
        );
    }

    fn part(&mut self, ui: &mut Ui, free: egui::Rect, part: &Part) {
        let size = [free.width(), free.height()];
        let view = View::new(self.shown, size, &Theme::of(ui.ctx()));
        pictures::part(ui, free, part.paint(free, view));
    }

    fn card(&self, ui: &mut Ui, device: &'static Device, picture: &mut Picture) {
        ui.spacing_mut().item_spacing.y = 2.0;
        for (first, title, names) in [(0, "Move", MOVES), (3, "Turn", TURNS)] {
            tidy_ui::caption(ui, title);
            for (i, name) in (first..).zip(names) {
                let value = self.axes[i];
                let arrow = |ui: &Ui, rect| pictures::motion(ui, rect, i, value < 0, value != 0);
                tidy_ui::picture_row(ui, arrow, name, |ui| {
                    pictures::deflection(ui, name, value as f32 / FULL);
                });
            }
            ui.add_space(8.0);
        }
        tidy_ui::rule(ui);
        ui.add_space(4.0);
        let held: Vec<String> = self.held.iter().map(|k| button_title(*k)).collect();
        let text = match (held.is_empty(), self.last) {
            (false, _) => held.join(", "),
            (_, Some(key)) => format!("Last: {}", button_title(key)),
            _ => "Press each key. Those that work get a dot.".into(),
        };
        tidy_ui::caption(ui, "Keys");
        tidy_ui::note(ui, &text);
        if device.keys_known() {
            let area = egui::vec2(ui.available_width(), 250.0);
            let (rect, _) = ui.allocate_exact_size(area, egui::Sense::hover());
            let place = egui::UiBuilder::new().id_salt("keys").max_rect(rect);
            let about = |key| match self.tried.contains(&key) {
                true => ("Works".into(), true),
                false => ("Not pressed yet".into(), false),
            };
            let held = self.held.last().copied();
            picture.show(&mut ui.new_child(place), rect, device, held, about);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trial() -> Trial {
        Trial::new(&egui::Context::default(), false)
    }

    #[test]
    fn the_part_follows_the_cap() {
        let mut t = trial();
        let start = t.pose;
        t.hear(News::Motion([100, 0, 0, 0, 0, 0]), 0.0, false);
        assert!(t.pose.place[0] > 0.0 && t.pose.turn == start.turn);
        // Pushed away from the user, it is farther away.
        t.hear(News::Motion([0, 0, 100, 0, 0, 0]), 0.0, false);
        assert!(t.pose.place[2] < 0.0);
        t.hear(News::Motion([0, 0, 0, 0, 100, 0]), 0.0, false);
        assert!(t.pose.turn != start.turn);
        assert_eq!(t.axes, [0, 0, 0, 0, 100, 0]);
        t.hear(News::Rest, 0.0, false);
        assert_eq!(t.axes, [0; 6]);
    }

    #[test]
    fn the_shown_part_arrives() {
        let goal = Pose::start().moved([0.4, -0.3, 0.2], [0.3, 0.2, -0.5]);
        let mut shown = Pose::start();
        // A tenth of a second on a screen with 200 pictures a second.
        for _ in 0..20 {
            shown = shown.follow(goal, 1.0 - (-0.005 / SMOOTH).exp());
        }
        let off = goal.place[0] - shown.place[0];
        assert!((0.0..0.01).contains(&off), "{off}");
        // It ends there, so that the window rests.
        for _ in 0..100 {
            shown = shown.follow(goal, 0.2);
        }
        assert_eq!(shown, goal);
    }

    #[test]
    fn keys_are_ticked_off_and_change_the_view() {
        let mut t = trial();
        t.hear(News::Motion([100, 0, 0, 0, 0, 0]), 0.0, false);
        t.hear(News::Key(VirtualKey::Fit, true), 0.0, false);
        assert_eq!(t.pose, Pose::start());
        t.hear(News::Key(VirtualKey::K1, true), 0.0, false);
        assert_eq!(t.held, [VirtualKey::Fit, VirtualKey::K1]);
        t.hear(News::Key(VirtualKey::Fit, false), 0.0, false);
        t.hear(News::Key(VirtualKey::K1, false), 0.0, false);
        assert!(t.held.is_empty());
        assert_eq!(t.tried, [VirtualKey::Fit, VirtualKey::K1]);
        // Two rolls right after each other are half a turn.
        let mut rolled = trial();
        for now in [0.0, 0.1] {
            rolled.hear(News::Key(VirtualKey::RollCw, true), now, true);
        }
        let (_, to, _) = rolled.glide.unwrap();
        let half = Turn::about([0.0, 0.0, std::f32::consts::PI]);
        let (a, b) = (to.turn, Pose::start().turn.then(half));
        let point = [0.3, 0.5, 0.7];
        let off = |i: usize| (a.apply(point)[i] - b.apply(point)[i]).abs();
        assert!((0..3).all(|i| off(i) < 1e-3));
    }
}
