//! The running add-in: the cap's movements, view keys and commands, on
//! SolidWorks' main thread.
//!
//! The device's events come as messages to a hidden window. SolidWorks may
//! handle messages while it is being called, so events are put into a queue
//! first, and nothing is handled while something else is.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use tidy3dmouse_options::{File, SolidWorks};
use tidy3dmouse_siapp::{Connection, Event};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ScreenToClient;
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, IsWindowEnabled, VK_MBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, GetClassNameW, GetCursorPos,
    GetWindowThreadProcessId, KillTimer, MSG, PM_REMOVE, PeekMessageW, PostMessageW,
    RegisterClassW, SB_LINEDOWN, SB_LINELEFT, SB_LINERIGHT, SB_LINEUP, SetTimer, WINDOW_EX_STYLE,
    WINDOW_STYLE, WM_APP, WM_COMMAND, WM_HSCROLL, WM_TIMER, WM_VSCROLL, WNDCLASSW, WindowFromPoint,
};
use windows::core::{HSTRING, PCWSTR};

use crate::marker::Marker;
use crate::math::{self, Bounds, Input, Rot, Steps, Transform, Vec3, View};
use crate::model::{self, Document, Drag, Dragging, Kind};
use crate::object::Object;

/// The name the server sees.
const NAME: &str = "Tidy3DMouse for SolidWorks";
/// The open hint for V3DCMD events (`tdxnavlib::siapp`).
const HINTS: &[u32] = &[3];
/// 3Dconnexion's add-in. While it is loaded, ours does nothing.
const STOCK: &str = "{7B9E5423-5CD9-401A-94A8-D87AF12415CE}";

/// A command is waiting.
const RUN: u32 = WM_APP + 1;
/// How often things are looked after.
const TICK: Duration = Duration::from_millis(250);
/// How often the server is tried again, and the stock add-in looked for.
const RETRY: Duration = Duration::from_secs(5);
/// A movement of which nothing more comes is over.
const LOST: Duration = Duration::from_millis(1000);
/// How long a quarter turn takes: about the stock add-in's 15 steps.
const TURN: Duration = Duration::from_millis(250);
/// The timer for that.
const STEP: usize = 2;
/// After this, SolidWorks' own transition to another view is over.
const SETTLED: Duration = Duration::from_millis(1200);
/// Not more movements than this are skipped at once.
const SKIP: usize = 64;

/// The add-in's own commands (`bins/rmservice/src/commands/solidworks.tsv`).
/// These two are in the settings files of users, from when this was called
/// RustMouse: never change them.
const MOVE_PARTS: &str = "RustMouse_MoveParts";
const CENTRE_HERE: &str = "RustMouse_CentreHere";

/// `V3DCMD` numbers (`tidy3dmouse_navlib::engine::v3dcmd`, from 3Dconnexion's
/// `V3DCMD.h`).
mod v3dcmd {
    pub const FIT: u32 = 2;
    pub const TOP: u32 = 3;
    pub const LEFT: u32 = 4;
    pub const RIGHT: u32 = 5;
    pub const FRONT: u32 = 6;
    pub const BOTTOM: u32 = 7;
    pub const BACK: u32 = 8;
    pub const ROLL_CW: u32 = 9;
    pub const ROLL_CCW: u32 = 10;
    pub const ISO1: u32 = 11;
    pub const ISO2: u32 = 12;
    pub const SPIN_CW: u32 = 0x22;
    pub const SPIN_CCW: u32 = 0x23;
    pub const TILT_CW: u32 = 0x24;
    pub const TILT_CCW: u32 = 0x25;
    pub const VIEW_1: u32 = 0x4C;
    pub const SAVE_VIEW_1: u32 = 0x70;
}

thread_local! {
    static ADDIN: RefCell<Option<Rc<Addin>>> = const { RefCell::new(None) };
}

fn current() -> Option<Rc<Addin>> {
    ADDIN.with_borrow(Clone::clone)
}

/// Starts the add-in in the SolidWorks `app`, on this thread.
pub fn start(app: Object) -> bool {
    start_with(app, tidy3dmouse_options::path())
}

/// The same with another settings file.
#[doc(hidden)]
pub fn start_with(app: Object, settings: Option<PathBuf>) -> bool {
    stop();
    let Some(window) = create_window() else {
        tracing::error!(error = %windows::core::Error::from_thread(), "no window");
        return false;
    };
    let addin = Rc::new(Addin {
        window,
        connection: RefCell::new(None),
        tried: Cell::new(None),
        idle: Cell::new(None),
        events: RefCell::default(),
        commands: RefCell::default(),
        state: RefCell::new(State::new(app.clone(), File::new(settings))),
        app,
    });
    ADDIN.set(Some(addin));
    // The server is reached at the first tick: SolidWorks' start does not wait
    // for it.
    // SAFETY: our own window.
    unsafe { SetTimer(Some(window), 1, TICK.as_millis() as u32, None) != 0 }
}

/// Stops it.
pub fn stop() {
    if let Some(addin) = ADDIN.take() {
        // SAFETY: our own window; the timer goes with it.
        let _ = unsafe { DestroyWindow(addin.window) };
    }
}

struct Addin {
    window: HWND,
    app: Object,
    connection: RefCell<Option<Connection>>,
    tried: Cell<Option<Instant>>,
    /// Whether it had no connection when that was last logged.
    idle: Cell<Option<bool>>,
    events: RefCell<VecDeque<Event>>,
    /// Commands for SolidWorks, which are run when nothing else is.
    commands: RefCell<VecDeque<String>>,
    state: RefCell<State>,
}

impl Addin {
    /// Whether the message was for us.
    fn message(&self, message: u32, wparam: usize, lparam: isize) -> bool {
        match message {
            WM_TIMER if wparam == STEP => {
                let Ok(mut state) = self.state.try_borrow_mut() else {
                    return true;
                };
                state.step();
                if state.turning.is_none() {
                    // SAFETY: our own window.
                    let _ = unsafe { KillTimer(Some(self.window), STEP) };
                }
            }
            WM_TIMER => self.tick(),
            RUN => {
                let command = self.commands.borrow_mut().pop_front();
                if let Some(id) = command {
                    self.run(&id);
                }
            }
            _ => {
                let Some(event) = self.event(message, wparam, lparam) else {
                    return false;
                };
                let moved = matches!(event, Event::Motion(..));
                self.events.borrow_mut().push_back(event);
                if moved {
                    self.more(message);
                }
                self.handle();
            }
        }
        true
    }

    fn event(&self, message: u32, wparam: usize, lparam: isize) -> Option<Event> {
        let connection = self.connection.try_borrow().ok()?;
        connection.as_ref()?.event(message, wparam, lparam)
    }

    /// Takes what else has already arrived, so that only the newest movement
    /// is drawn when SolidWorks is slow.
    fn more(&self, message: u32) {
        for _ in 0..SKIP {
            let mut m = MSG::default();
            // SAFETY: our own window.
            let found = unsafe {
                PeekMessageW(&mut m, Some(self.window), message, message, PM_REMOVE).as_bool()
            };
            if !found {
                break;
            }
            let event = self.event(m.message, m.wParam.0, m.lParam.0);
            self.events.borrow_mut().extend(event);
        }
    }

    /// The next event; of movements that follow each other, the last.
    fn next(&self) -> Option<Event> {
        let mut events = self.events.borrow_mut();
        let mut event = events.pop_front()?;
        while matches!(event, Event::Motion(..))
            && matches!(events.front(), Some(Event::Motion(..)))
        {
            event = events.pop_front()?;
        }
        Some(event)
    }

    /// Handles all events, unless one is being handled.
    fn handle(&self) {
        loop {
            let Ok(mut state) = self.state.try_borrow_mut() else {
                return;
            };
            let Some(event) = self.next() else { return };
            match event {
                Event::Motion(axes, _) => state.moved(Input::from_device(axes)),
                Event::Zero(_) => state.rest(),
                Event::Command(function, true) => {
                    let began = Instant::now();
                    let command = state.view_key(function);
                    let ms = began.elapsed().as_millis();
                    tracing::info!(function, ms, "view key");
                    if state.turning.is_some() {
                        // SAFETY: our own window.
                        unsafe { SetTimer(Some(self.window), STEP, 10, None) };
                    }
                    if let Some(id) = command {
                        self.later(id);
                    }
                }
                Event::App(id, true) if id == MOVE_PARTS => state.toggle_parts(),
                Event::App(id, true) if id == CENTRE_HERE => state.centre_here(),
                Event::App(id, true) => self.later(id),
                Event::Reconnected | Event::DeviceChange => state.bank = None,
                _ => {}
            }
        }
    }

    /// Runs a command when nothing else is.
    fn later(&self, id: String) {
        self.commands.borrow_mut().push_back(id);
        // SAFETY: our own window.
        let _ = unsafe { PostMessageW(Some(self.window), RUN, WPARAM(0), LPARAM(0)) };
    }

    /// A command by its identifier: `APP_` and SolidWorks' number for it
    /// (`swCommands_e`), `MNU_` or `TLB_` and that of a menu item.
    fn run(&self, id: &str) {
        let Some((kind, number)) = id.split_once('_') else {
            return;
        };
        let (Ok(number), Some(frame)) = (number.parse::<i32>(), model::frame(&self.app)) else {
            return;
        };
        let frame = HWND(frame as *mut _);
        // While a dialog is open, SolidWorks takes no commands.
        // SAFETY: plain call.
        if !unsafe { IsWindowEnabled(frame) }.as_bool() {
            return;
        }
        let menu = match (kind, crate::commands::menu(number)) {
            ("APP", Some(menu)) => menu,
            // Slower: Full Screen took over a second this way.
            ("APP", None) => {
                let began = Instant::now();
                let done = self.app.call("RunCommand", vec![number.into(), "".into()]);
                let ms = began.elapsed().as_millis();
                tracing::info!(id, ms, error = ?done.err(), "command");
                return;
            }
            ("MNU" | "TLB", _) => number as usize,
            _ => return,
        };
        tracing::info!(id, menu, "command");
        // SAFETY: SolidWorks' own window, with one of its own commands.
        let _ = unsafe { PostMessageW(Some(frame), WM_COMMAND, WPARAM(menu), LPARAM(0)) };
    }

    fn tick(&self) {
        let again = self.tried.get().is_none_or(|t| t.elapsed() >= RETRY);
        if again {
            self.tried.set(Some(Instant::now()));
            let stock = self.app.object("GetAddInObject", vec![STOCK.into()]);
            let connected = self.connection.borrow().is_some();
            if stock.is_some() {
                if self.idle.replace(Some(true)) != Some(true) {
                    tracing::info!("idle: 3Dconnexion's add-in is loaded");
                }
                self.connection.take();
            } else if !connected {
                let new = Connection::open(NAME, self.window.0 as usize, HINTS);
                let failed = new.is_none();
                if self.idle.replace(Some(failed)) != Some(failed) {
                    tracing::info!(connected = !failed, "connection to the server");
                }
                self.connection.replace(new);
            }
        }
        if let (Ok(mut state), Ok(connection)) =
            (self.state.try_borrow_mut(), self.connection.try_borrow())
        {
            state.tick(connection.as_ref());
        }
    }
}

/// What the cap moves at the moment.
enum Movement {
    /// Nothing: no document.
    Nothing,
    /// A tree is scrolled.
    Tree(HWND, Steps, Steps),
    /// The view, about this centre.
    View {
        document: Document,
        view: Object,
        shown: Option<Box<Shown>>,
        centre: Vec3,
        /// It turns together with others, which SolidWorks does itself.
        linked: bool,
    },
    /// A drawing with a sheet of this size.
    Drawing {
        document: Document,
        view: Object,
        sheet: [f64; 2],
    },
    /// A part about this centre.
    Part {
        document: Document,
        view: Object,
        drag: Drag,
        centre: Vec3,
    },
}

/// A view that turns by itself, after a key.
struct Turning {
    document: Document,
    view: Object,
    old: View,
    last: View,
    change: Change,
    started: Instant,
    pictures: u32,
}

enum Change {
    /// By this about this centre.
    Turn(Rot, Vec3),
    To(View),
}

/// The centre of rotation of a document.
struct Centre {
    title: String,
    at: Vec3,
    /// The user has set it.
    chosen: bool,
}

struct State {
    app: Object,
    file: File,
    options: SolidWorks,
    /// The user has switched moving parts with a key: until SolidWorks ends or
    /// the setting changes.
    parts: Option<bool>,
    movement: Option<(Movement, Instant)>,
    turning: Option<Turning>,
    centre: Option<Centre>,
    /// SolidWorks has begun to change the view then, and the centre is looked
    /// for afterwards.
    look: Option<Instant>,
    marker: Option<Marker>,
    /// The bank the server knows of.
    bank: Option<Kind>,
    saved: [Option<View>; 3],
}

impl State {
    fn new(app: Object, mut file: File) -> Self {
        let options = file.get().solidworks;
        Self {
            app,
            file,
            options,
            parts: None,
            movement: None,
            turning: None,
            centre: None,
            look: None,
            marker: None,
            bank: None,
            saved: [None; 3],
        }
    }

    fn read_options(&mut self) {
        let new = self.file.get().solidworks;
        if new.move_parts != self.options.move_parts {
            self.parts = None;
        }
        self.options = new;
    }

    fn toggle_parts(&mut self) {
        self.read_options();
        self.parts = Some(!self.parts.unwrap_or(self.options.move_parts));
    }

    fn tick(&mut self, connection: Option<&Connection>) {
        if self.movement.as_ref().is_some_and(|m| m.1.elapsed() > LOST) {
            self.rest();
        }
        if self.movement.is_none() && self.look.is_some_and(|l| l.elapsed() > SETTLED) {
            self.look_again();
        }
        let Some(connection) = connection else { return };
        let kind = model::document(&self.app).kind;
        if self.bank != Some(kind) && connection.activate_set(kind.bank()) {
            self.bank = Some(kind);
        }
    }

    /// Looks for the centre after a change that SolidWorks made.
    fn look_again(&mut self) {
        if self.look.take().is_none() {
            return;
        }
        let document = model::document(&self.app);
        if document.kind != Kind::Drawing
            && let Some(view) = document.view()
        {
            self.look_for_centre(&document, &view);
        }
    }

    /// The centre of rotation, looked for if it is not known.
    fn centre(&mut self, document: &Document, view: &Object) -> Vec3 {
        let title = document.title();
        if self.centre.as_ref().is_none_or(|c| c.title != title) {
            self.look_for_centre(document, view);
        }
        self.centre.as_ref().map_or([0.0; 3], |c| c.at)
    }

    /// Looks for the centre of rotation, as docs/spec/solidworks.md §4.3 says;
    /// with nothing found, it stays.
    fn look_for_centre(&mut self, document: &Document, view: &Object) {
        let title = document.title();
        let same = self.centre.as_ref().filter(|c| c.title == title);
        if same.is_some_and(|c| c.chosen) {
            return;
        }
        let known = same.is_some();
        let found = document.bounds().and_then(|bounds| {
            if !self.options.auto_centre {
                return Some(bounds.middle());
            }
            let found = Shown::of(view).and_then(|shown| {
                if shown.all_visible(&bounds) {
                    return Some(bounds.middle());
                }
                let [left, top, right, bottom] = shown.visible;
                let middle = [(left + right) / 2.0, (top + bottom) / 2.0];
                let radius = (right - left).max(bottom - top) / 60.0;
                let hit = |radius| shown.hit(document, middle, radius);
                hit(radius).or_else(|| hit(3.0 * radius))
            });
            // Something to turn about is better than the origin.
            found.or_else(|| (!known).then(|| bounds.middle()))
        });
        if let Some(at) = found {
            self.centre = Some(Centre {
                title,
                at,
                chosen: false,
            });
        }
    }

    /// The point of the model under the cursor becomes the centre; beside the
    /// model, it is chosen automatically again.
    fn centre_here(&mut self) {
        self.rest();
        let document = model::document(&self.app);
        let Some(view) = document.view().filter(|_| document.kind != Kind::Drawing) else {
            return;
        };
        self.centre = None;
        // Only what is really under it.
        let under =
            Shown::of(&view).and_then(|shown| shown.hit(&document, cursor_in(shown.handle)?, 3.0));
        if let Some(at) = under {
            self.centre = Some(Centre {
                title: document.title(),
                at,
                chosen: true,
            });
        }
        if self.centre.is_none() {
            self.look_for_centre(&document, &view);
        }
    }

    fn begin(&mut self) -> Movement {
        self.read_options();
        self.look_again();
        if self.options.scroll_trees
            && let Some(tree) = tree_under_cursor()
        {
            return Movement::Tree(tree, Steps::default(), Steps::default());
        }
        let document = model::document(&self.app);
        let Some(view) = document.view() else {
            return Movement::Nothing;
        };
        if document.kind == Kind::Drawing {
            // Without the sheet's size, as if it were letter paper.
            let sheet = model::sheet(&document).unwrap_or([0.2794, 0.2159]);
            view.run("StartDynamics");
            return Movement::Drawing {
                document,
                view,
                sheet,
            };
        }
        if self.parts.unwrap_or(self.options.move_parts)
            && let Some((component, centre)) = document.movable()
        {
            let how = Dragging {
                collisions: self.options.collisions,
                sound: self.options.collision_sound,
                smart_mates: self.options.smart_mates,
            };
            if let Some(drag) = Drag::begin(&self.app, &document, &component, how) {
                view.run("StartDynamics");
                return Movement::Part {
                    document,
                    view,
                    drag,
                    centre,
                };
            }
        }
        let centre = self.centre(&document, &view);
        view.run("StartDynamics");
        Movement::View {
            shown: Shown::of(&view).map(Box::new),
            linked: view.get("Linked").unwrap_or(false),
            document,
            view,
            centre,
        }
    }

    /// One sample of the cap.
    fn moved(&mut self, input: Input) {
        // A touch does not leave a turn unfinished.
        if self.turning.is_some() {
            return;
        }
        let mut movement = match self.movement.take() {
            Some((m, _)) => m,
            None => self.begin(),
        };
        match &mut movement {
            Movement::Nothing => {}
            Movement::Tree(tree, x, y) => {
                let [tx, _, tz, ..] = input.0;
                // The stronger direction only.
                if tx.abs() > tz.abs() {
                    *y = Steps::default();
                    scroll(*tree, WM_HSCROLL, x.add(tx), SB_LINERIGHT.0, SB_LINELEFT.0);
                } else {
                    *x = Steps::default();
                    scroll(*tree, WM_VSCROLL, y.add(tz), SB_LINEDOWN.0, SB_LINEUP.0);
                }
            }
            Movement::View {
                document,
                view,
                shown,
                centre,
                linked,
            } => {
                if let Some(old) = model::read(view) {
                    let mut input = input;
                    if *linked {
                        input.0[3..].fill(0);
                    }
                    let new = match shown.as_ref().and_then(|s| s.zoom_place()) {
                        Some(at) => old.zoomed_at(&input, at),
                        None => old.moved(&input, *centre),
                    };
                    model::write(view, &old, &new);
                    document.object.run("GraphicsRedraw");
                    self.mark(shown.as_deref(), &new, *centre);
                }
            }
            Movement::Drawing {
                document,
                view,
                sheet,
            } => {
                if let Some(old) = model::read(view) {
                    let mut input = input;
                    if self.options.swap_drawing {
                        let [_, ty, tz, ..] = input.0;
                        input.0[1] = tz.saturating_neg();
                        input.0[2] = ty;
                    }
                    let new = old.moved_sheet(&input, *sheet);
                    model::write(view, &old, &new);
                    document.object.run("GraphicsRedraw2");
                }
            }
            Movement::Part {
                document,
                view,
                drag,
                centre,
            } => {
                if let Some(seen) = model::read(view) {
                    let depth = self.options.parts_depth;
                    let (change, new) = math::part_moved(&seen, &input, *centre, depth);
                    if drag.by(&change) {
                        *centre = new;
                    }
                    document.object.run("GraphicsRedraw");
                }
            }
        }
        self.movement = Some((movement, Instant::now()));
    }

    /// Shows the centre of rotation where it is now. In perspective that place
    /// is not known (docs/spec/solidworks.md §8).
    fn mark(&mut self, shown: Option<&Shown>, new: &View, centre: Vec3) {
        let Some(shown) = shown.filter(|_| self.options.show_centre && !new.perspective) else {
            return;
        };
        if self.marker.is_none() {
            self.marker = model::frame(&self.app).and_then(Marker::new);
        }
        if let Some(marker) = &mut self.marker {
            let [x, y] = shown.pixel(new.on_screen(centre));
            marker.show(shown.handle, x, y);
        }
    }

    /// The cap is at rest.
    fn rest(&mut self) {
        let Some((movement, _)) = self.movement.take() else {
            return;
        };
        if let Some(marker) = &mut self.marker {
            marker.hide();
        }
        match movement {
            Movement::Nothing | Movement::Tree(..) => {}
            Movement::View { document, view, .. } => {
                view.run("StopDynamics");
                document.object.run("GraphicsRedraw");
                self.look_for_centre(&document, &view);
            }
            Movement::Drawing { document, view, .. } => {
                view.run("StopDynamics");
                document.object.run("GraphicsRedraw2");
            }
            Movement::Part {
                document,
                view,
                drag,
                ..
            } => {
                drag.end();
                view.run("StopDynamics");
                document.object.run("GraphicsRedraw");
                self.look_for_centre(&document, &view);
            }
        }
    }

    /// A key for a view (docs/spec/solidworks.md §5). SolidWorks' own command
    /// for it, if there is one: that has the user's transitions.
    fn view_key(&mut self, function: u32) -> Option<String> {
        use v3dcmd::*;
        self.rest();
        self.finish_turning();
        let document = model::document(&self.app);
        let view = document.view()?;
        // The items of its menus that the stock add-in uses (`0x32eb0`).
        let command = match function {
            FIT => 0x8534,
            FRONT => 0x832B,
            BACK => 0x832C,
            TOP => 0x832D,
            LEFT => 0x832E,
            RIGHT => 0x832F,
            BOTTOM => 0x8330,
            ISO1 => 0x8331,
            _ => 0,
        };
        if document.kind == Kind::Drawing && function != FIT {
            return None;
        }
        if command != 0 {
            if function == FIT {
                // Also back from a centre that the user has set.
                self.centre = None;
            }
            self.look = Some(Instant::now());
            return Some(format!("MNU_{command}"));
        }
        let old = model::read(&view)?;
        let quarter = std::f64::consts::FRAC_PI_2;
        // Clockwise as the user sees the model.
        let turn = match function {
            ROLL_CW => Rot::of([0.0, 0.0, -quarter]),
            ROLL_CCW => Rot::of([0.0, 0.0, quarter]),
            SPIN_CW => Rot::of([0.0, -quarter, 0.0]),
            SPIN_CCW => Rot::of([0.0, quarter, 0.0]),
            TILT_CW => Rot::of([-quarter, 0.0, 0.0]),
            TILT_CCW => Rot::of([quarter, 0.0, 0.0]),
            ISO2 => old.rot.inverse().then(&math::isometric_behind()),
            n if (VIEW_1..VIEW_1 + 3).contains(&n) => {
                let to = self.saved[(n - VIEW_1) as usize]?;
                self.turn(document, view, old, Change::To(to));
                return None;
            }
            n if (SAVE_VIEW_1..SAVE_VIEW_1 + 3).contains(&n) => {
                self.saved[(n - SAVE_VIEW_1) as usize] = Some(old);
                return None;
            }
            _ => return None,
        };
        let centre = self.centre(&document, &view);
        self.turn(document, view, old, Change::Turn(turn, centre));
        None
    }

    fn turn(&mut self, document: Document, view: Object, old: View, change: Change) {
        view.run("StartDynamics");
        self.turning = Some(Turning {
            document,
            view,
            old,
            last: old,
            change,
            started: Instant::now(),
            pictures: 0,
        });
    }

    /// The next picture of a view that turns by itself. Each is a message of
    /// its own, as with the cap: SolidWorks only draws between messages.
    fn step(&mut self) {
        if let Some(t) = &self.turning {
            self.step_to(t.started.elapsed().as_secs_f64() / TURN.as_secs_f64());
        }
    }

    fn finish_turning(&mut self) {
        self.step_to(1.0);
    }

    fn step_to(&mut self, t: f64) {
        let Some(mut turning) = self.turning.take() else {
            return;
        };
        let (old, eased) = (&turning.old, math::eased(t));
        let new = match &turning.change {
            Change::Turn(turn, centre) => old.turned(&turn.part(eased), *centre),
            Change::To(to) => old.towards(to, eased),
        };
        model::write(&turning.view, &turning.last, &new);
        turning.last = new;
        turning.pictures += 1;
        if t < 1.0 {
            turning.document.object.run("GraphicsRedraw");
            self.turning = Some(turning);
        } else {
            let ms = turning.started.elapsed().as_millis();
            tracing::info!(ms, pictures = turning.pictures, "turned");
            turning.view.run("StopDynamics");
            turning.document.object.run("GraphicsRedraw");
            self.look_for_centre(&turning.document, &turning.view);
        }
    }
}

/// A view's window, and what it showed when it was asked.
struct Shown {
    handle: isize,
    seen: View,
    /// From the model to pixels.
    pixels: Transform,
    /// The pixels that nothing covers: left, top, right, bottom.
    visible: [f64; 4],
    /// Pixels for a metre on the screen.
    per_metre: f64,
    /// The pixel of the screen's point 0, 0.
    origin: [f64; 2],
}

impl Shown {
    fn of(view: &Object) -> Option<Self> {
        let (window, seen) = (model::window(view)?, model::read(view)?);
        let [left, top, right, bottom] = window.visible;
        let corner = |x: f64, y: f64| client(window.handle, [x as i32, y as i32]);
        let ([left, top], [right, bottom]) = (corner(left, top)?, corner(right, bottom)?);
        let pixels = window.pixels;
        let per_metre = pixels.scale / seen.scale;
        // The same point of the model both ways.
        let (pixel, metres) = (pixels.point([0.0; 3]), seen.on_screen([0.0; 3]));
        Some(Self {
            handle: window.handle,
            seen,
            pixels,
            visible: [left, top, right, bottom],
            per_metre,
            origin: [
                pixel[0] - metres[0] * per_metre,
                pixel[1] + metres[1] * per_metre,
            ],
        })
    }

    /// The pixel of a point on the screen. Not true for perspective.
    fn pixel(&self, p: Vec3) -> [f64; 2] {
        [
            self.origin[0] + p[0] * self.per_metre,
            self.origin[1] - p[1] * self.per_metre,
        ]
    }

    /// The point of the model at a pixel.
    fn hit(&self, document: &Document, [x, y]: [f64; 2], radius: f64) -> Option<Vec3> {
        let from = self.pixels.point_back([x, y, 0.0]);
        let away = self.seen.direction([0.0, 0.0, -1.0]);
        document.hit(from, away, radius / self.pixels.scale)
    }

    /// Whether the window shows the whole model, more or less: the stock
    /// add-in makes the box a fifth smaller first (`0x58750`).
    fn all_visible(&self, bounds: &Bounds) -> bool {
        let [left, top, right, bottom] = self.visible;
        bounds.corners(0.8).iter().all(|&c| {
            let [x, y, _] = self.pixels.point(c);
            (left..=right).contains(&x) && (top..=bottom).contains(&y)
        })
    }

    /// While the middle mouse button is held: the place under the cursor.
    fn zoom_place(&self) -> Option<[f64; 2]> {
        // SAFETY: plain calls.
        let held = unsafe {
            GetAsyncKeyState(VK_MBUTTON.0.into()) < 0 && is_ours(WindowFromPoint(cursor()?))
        };
        let [x, y] = cursor_in(self.handle).filter(|_| held)?;
        Some([
            (x - self.origin[0]) / self.per_metre,
            (self.origin[1] - y) / self.per_metre,
        ])
    }
}

/// A point of the screen as one of the window `handle`.
fn client(handle: isize, [x, y]: [i32; 2]) -> Option<[f64; 2]> {
    let mut p = POINT { x, y };
    // SAFETY: plain call; it fails if the window is gone.
    unsafe { ScreenToClient(HWND(handle as *mut _), &mut p) }
        .as_bool()
        .then(|| [p.x.into(), p.y.into()])
}

fn cursor() -> Option<POINT> {
    let mut p = POINT::default();
    // SAFETY: plain call.
    unsafe { GetCursorPos(&mut p) }.ok().map(|()| p)
}

fn cursor_in(handle: isize) -> Option<[f64; 2]> {
    let p = cursor()?;
    client(handle, [p.x, p.y])
}

fn is_ours(window: HWND) -> bool {
    let mut process = 0;
    // SAFETY: plain call; no window has no process.
    unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
    process == std::process::id()
}

/// The tree of SolidWorks that the cursor is over.
fn tree_under_cursor() -> Option<HWND> {
    // SAFETY: plain call.
    let window = unsafe { WindowFromPoint(cursor()?) };
    let mut name = [0; 32];
    // SAFETY: a buffer with its length.
    let n = unsafe { GetClassNameW(window, &mut name) } as usize;
    let is_tree = String::from_utf16_lossy(&name[..n]) == "SysTreeView32";
    (is_tree && is_ours(window)).then_some(window)
}

/// Scrolls by lines: with `more` if positive, with `less` if negative.
fn scroll(window: HWND, message: u32, lines: i32, more: i32, less: i32) {
    let line = if lines > 0 { more } else { less };
    for _ in 0..lines.unsigned_abs().min(20) {
        // SAFETY: plain call; it fails if the window is gone.
        let _ = unsafe { PostMessageW(Some(window), message, WPARAM(line as usize), LPARAM(0)) };
    }
}

/// The hidden window. The module is pinned with its class, as the procedure
/// must outlive it.
fn create_window() -> Option<HWND> {
    static CLASS: OnceLock<HSTRING> = OnceLock::new();
    let class = CLASS.get_or_init(|| {
        let name = HSTRING::from("Tidy3DMouse SolidWorks");
        let mut module = Default::default();
        // SAFETY: an address in this module, and a complete class.
        unsafe {
            let _ = GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
                PCWSTR(procedure as *const () as *const u16),
                &mut module,
            );
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: module.into(),
                lpszClassName: PCWSTR(name.as_ptr()),
                ..Default::default()
            });
        }
        name
    });
    // SAFETY: a registered class; everything else may be null. It is a top
    // level window, so the server's broadcasts reach it.
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class.as_ptr()),
            None,
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        )
    }
    .ok()
}

unsafe extern "system" fn procedure(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // Never a panic across the boundary.
    let handled = std::panic::catch_unwind(|| {
        current()
            .filter(|a| a.window == window)
            .is_some_and(|a| a.message(message, wparam.0, lparam.0))
    })
    .unwrap_or(true);
    if handled {
        return LRESULT(0);
    }
    // SAFETY: the arguments of this call.
    unsafe { DefWindowProcW(window, message, wparam, lparam) }
}
