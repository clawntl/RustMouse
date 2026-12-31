//! A navigation instance: what `NlCreate` returns a handle to.
//!
//! Everything that happens to an instance (device events, frames, the app's
//! writes) is a [`Work`] item. Whichever thread brings one does it at once,
//! unless the instance is busy, in this thread (an app writing a property
//! from inside a callback) or in another one; then whoever keeps it busy
//! does it afterwards. So the library never waits for one of the app's
//! threads while it is inside another one's callback.

use std::collections::{BTreeMap, HashMap, VecDeque};
#[cfg(windows)]
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, RwLock, TryLockError};
use std::thread::ThreadId;
use std::time::{Duration, Instant};

use tidy3dmouse_navlib::{App, Engine, Settings, Value};
use tidy3dmouse_nl_proto::property::Property;
use tidy3dmouse_siapp::{Action, Image};

use crate::config;
use crate::siapp::{self, Connection, Event};
use crate::window::Window;

const ACTIVE_SET: &str = "commands.activeSet";
/// The frame times come from the app (`frame.time`) instead of a timer.
const APP_TIMING: i32 = 1;

type Registry = RwLock<BTreeMap<u32, Arc<Instance>>>;
static INSTANCES: LazyLock<Registry> = LazyLock::new(Default::default);

/// The instance behind a handle.
pub fn get(handle: u64) -> Option<Arc<Instance>> {
    let id = u32::try_from(handle).ok()?;
    let all = INSTANCES.read().unwrap_or_else(|e| e.into_inner());
    all.get(&id).cloned()
}

/// The app's side of an instance: its properties. The calls come from the
/// thread that created the instance, or with `multithreaded` from any.
pub trait Client: Send + Sync {
    /// Whether the app can be asked for the property. If not, what it
    /// wrote last counts.
    fn readable(&self, name: &str) -> bool;
    /// Whether the app takes values for the property.
    fn writable(&self, name: &str) -> bool;
    /// Asks the app for a property.
    fn read(&self, name: &str) -> Option<Value>;
    /// Sets a property of the app, if it has it.
    fn write(&self, name: &str, value: &Value);
}

/// What `NlCreate` was given.
pub struct Setup {
    pub name: String,
    pub client: Box<dyn Client>,
    /// Callbacks may come from a thread of the library's own.
    pub multithreaded: bool,
    /// Matrices have the translation in the last column.
    #[cfg_attr(not(windows), expect(dead_code))]
    pub row_major: bool,
    /// Frames may interrupt a wait for sent messages.
    #[cfg_attr(not(windows), expect(dead_code))]
    pub nonqueued: bool,
}

enum Work {
    Written(&'static Property, Value),
    Device(Event),
    /// The settings as siappdll has them now.
    Settings(Settings),
    Tick,
}

pub struct Instance {
    pub id: u32,
    name: String,
    client: Box<dyn Client>,
    #[cfg(windows)]
    row_major: bool,
    #[cfg(windows)]
    pub nonqueued: bool,
    /// Whether the timer should run.
    pub ticking: AtomicBool,
    /// A timer message is on its way.
    pub tick_pending: AtomicBool,
    closed: AtomicBool,
    /// `focus`, or `active` for apps that never write `focus`.
    focused: AtomicBool,
    created: Instant,
    work: Mutex<VecDeque<Work>>,
    engine: Mutex<Core>,
    /// The thread that has `engine`.
    busy: Mutex<Option<ThreadId>>,
    /// Last known property values, by whoever set them.
    values: Mutex<HashMap<&'static str, Value>>,
    window: Mutex<Option<Window>>,
    device: Mutex<Option<Connection>>,
}

#[derive(Default)]
struct Core {
    engine: Engine,
    settings_changed: i32,
}

/// Locks a mutex, whatever happened to its last owner.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// The message all servers announce themselves with.
#[cfg(windows)]
fn announcement() -> u32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::RegisterWindowMessageW;

    static ID: LazyLock<u32> = LazyLock::new(|| {
        // SAFETY: a NUL-terminated name.
        unsafe { RegisterWindowMessageW(tidy3dmouse_capi::wide("SpaceWareMessage00").as_ptr()) }
    });
    *ID
}

impl Instance {
    /// Creates and registers an instance and connects it to the device.
    /// Without a device server it still works: the server may come later.
    pub fn create(setup: Setup) -> Option<u64> {
        static NEXT: AtomicU32 = AtomicU32::new(1);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let instance = Arc::new(Self {
            id,
            name: setup.name,
            client: setup.client,
            #[cfg(windows)]
            row_major: setup.row_major,
            #[cfg(windows)]
            nonqueued: setup.nonqueued,
            ticking: AtomicBool::new(false),
            tick_pending: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            focused: AtomicBool::new(false),
            created: Instant::now(),
            work: Mutex::default(),
            engine: Mutex::default(),
            busy: Mutex::default(),
            values: Mutex::default(),
            window: Mutex::default(),
            device: Mutex::default(),
        });
        registry().insert(id, instance.clone());
        let Some(window) = Window::new(&instance, setup.multithreaded) else {
            registry().remove(&id);
            return None;
        };
        *lock(&instance.window) = Some(window);
        // Seen inside the stock NlCreate [kicad.navlib]. Before connecting:
        // from then on the instance's own thread may write, too.
        Host(&instance).set("hit.selectionOnly", Value::Bool(false));
        instance.connect();
        Some(id.into())
    }

    /// Ends an instance. No callback runs after this returns, unless the
    /// app closes it from inside one, or that one takes very long.
    pub fn close(&self) {
        const PATIENCE: Duration = Duration::from_secs(1);
        registry().remove(&self.id);
        self.closed.store(true, Ordering::SeqCst);
        self.ticking.store(false, Ordering::Release);
        let device = lock(&self.device).take();
        drop(device);
        let window = lock(&self.window).take();
        drop(window);
        let end = Instant::now() + PATIENCE;
        let here = Some(std::thread::current().id());
        loop {
            let busy = *lock(&self.busy);
            if busy.is_none() || busy == here || Instant::now() > end {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn connect(&self) {
        let settings = {
            let mut device = lock(&self.device);
            if device.is_some() {
                return;
            }
            let Some(target) = lock(&self.window).as_ref().map(Window::target) else {
                return;
            };
            *device = siapp::open(&self.name, target);
            let Some(d) = &*device else { return };
            if self.focused.load(Ordering::Relaxed) {
                d.grab(true);
            }
            let settings = config::load(&self.name);
            siapp::publish(d, settings);
            // The app may have been here first.
            if let Some(Value::Str(set)) = lock(&self.values).get(ACTIVE_SET) {
                d.activate_set(set);
            }
            settings
        };
        self.submit(Work::Settings(settings));
    }

    /// `commands.tree`: the commands the user can put on buttons. Without a
    /// device server they are lost, because the tree is only valid now.
    ///
    /// # Safety
    /// `tree` must be an `SiActionNodeEx` tree.
    #[cfg(windows)]
    pub unsafe fn publish_actions(&self, tree: *const c_void) {
        if let Some(d) = &*lock(&self.device) {
            // SAFETY: the caller's promise.
            unsafe { d.write_actions(tree) };
        }
    }

    /// `images`: the commands' icons, as with the commands.
    ///
    /// # Safety
    /// `images` must point to `count` `SiImage` structs.
    #[cfg(windows)]
    pub unsafe fn publish_images(&self, images: *const c_void, count: u32) {
        if let Some(d) = &*lock(&self.device) {
            // SAFETY: the caller's promise.
            unsafe { d.write_images(images, count) };
        }
    }

    /// [`Self::publish_actions`] for Rust callers.
    pub fn publish_sets(&self, sets: &[Action]) {
        if let Some(d) = &*lock(&self.device) {
            d.publish_actions(sets);
        }
    }

    /// [`Self::publish_images`] for Rust callers.
    pub fn publish_icons(&self, images: &[Image]) {
        if let Some(d) = &*lock(&self.device) {
            d.publish_images(images);
        }
    }

    /// How the app wants matrices.
    #[cfg(windows)]
    pub fn row_major(&self) -> bool {
        self.row_major
    }

    /// A timer message arrived.
    pub fn tick(&self) {
        self.submit(Work::Tick);
        self.tick_pending.store(false, Ordering::Release);
    }

    /// Any other message arrived at the window.
    #[cfg(windows)]
    pub fn message(&self, message: u32, wparam: usize, lparam: isize) {
        // Everything of interest is a registered message.
        if message < 0xC000 {
            return;
        }
        if message == announcement() && lock(&self.device).is_none() {
            self.connect();
            return;
        }
        let event = lock(&self.device)
            .as_ref()
            .and_then(|d| d.event(message, wparam, lparam));
        if let Some(event) = event {
            self.event(event);
        }
    }

    /// The device sent something.
    pub fn event(&self, event: Event) {
        match event {
            Event::Reconnected => {
                if self.focused.load(Ordering::Relaxed) {
                    if let Some(d) = &*lock(&self.device) {
                        d.grab(true);
                    }
                }
            }
            Event::Settings => {
                let settings = lock(&self.device)
                    .as_ref()
                    .map(|d| siapp::settings(d, Settings::default()));
                if let Some(s) = settings {
                    self.submit(Work::Settings(s));
                }
            }
            // A zero event is motion at rest; classic buttons are not used.
            Event::Zero(period) => self.submit(Work::Device(Event::Motion([0; 6], period))),
            Event::Buttons { .. } | Event::DeviceChange => {}
            e => self.submit(Work::Device(e)),
        }
    }

    /// `NlWriteValue` with a value of the right type.
    pub fn written(&self, property: &'static Property, value: Value) {
        {
            let mut values = lock(&self.values);
            if property.name == "pivot.position" {
                // The app's own pivot; stays until `pivot.user` is false.
                values.insert("pivot.user", Value::Bool(true));
            }
            values.insert(property.name, value.clone());
        }
        match (property.name, &value) {
            ("focus", Value::Bool(on)) => self.focus(*on),
            ("active", Value::Bool(on)) if !lock(&self.values).contains_key("focus") => {
                self.focus(*on);
            }
            (ACTIVE_SET, Value::Str(set)) => {
                if let Some(d) = &*lock(&self.device) {
                    d.activate_set(set);
                }
            }
            _ => {}
        }
        self.submit(Work::Written(property, value));
    }

    fn focus(&self, on: bool) {
        self.focused.store(on, Ordering::Relaxed);
        if on {
            self.connect();
        }
        if let Some(d) = &*lock(&self.device) {
            d.grab(on);
        }
    }

    /// `NlReadValue`: what the library last knew, or what the app says.
    #[cfg(windows)]
    pub fn value(&self, property: &'static Property) -> Option<Value> {
        if property.name == "device.present" {
            return Some(Value::Bool(lock(&self.device).is_some()));
        }
        if let Some(v) = lock(&self.values).get(property.name) {
            return Some(v.clone());
        }
        Host(self).get(property.name)
    }

    fn submit(&self, work: Work) {
        lock(&self.work).push_back(work);
        loop {
            {
                let mut core = match self.engine.try_lock() {
                    Ok(c) => c,
                    Err(TryLockError::Poisoned(e)) => e.into_inner(),
                    // Whoever has it sees the new work before or after
                    // letting go of it.
                    Err(TryLockError::WouldBlock) => return,
                };
                *lock(&self.busy) = Some(std::thread::current().id());
                while let Some(w) = self.next() {
                    self.process(&mut core, w);
                }
                *lock(&self.busy) = None;
            }
            if lock(&self.work).is_empty() {
                return;
            }
        }
    }

    fn next(&self) -> Option<Work> {
        lock(&self.work).pop_front()
    }

    fn process(&self, core: &mut Core, work: Work) {
        if self.closed.load(Ordering::SeqCst) {
            return;
        }
        let mut app = Host(self);
        let now = Instant::now();
        let engine = &mut core.engine;
        match work {
            Work::Tick => {
                if self.ticking.load(Ordering::Acquire) {
                    engine.frame(&mut app, (now - self.created).as_secs_f64(), now);
                }
            }
            Work::Written(p, value) => match (p.name, &value) {
                ("frame.time", Value::Double(ms)) => {
                    if self.app_timing() {
                        engine.frame(&mut app, ms / 1000.0, now);
                    }
                }
                ("focus" | "active", Value::Bool(_)) => {
                    if self.focused.load(Ordering::Relaxed) {
                        core.settings_changed += 1;
                        app.set("settings.changed", Value::Long(core.settings_changed));
                    } else {
                        engine.stop(&mut app);
                    }
                }
                ("motion", Value::Bool(false)) => engine.stop(&mut app),
                (name, value) => engine.notify(&mut app, name, value),
            },
            Work::Device(Event::Motion(m, _)) => {
                // Another view of the app may have the device now.
                if self.focused.load(Ordering::Relaxed) || m == [0; 6] {
                    engine.motion(&mut app, m, now);
                }
            }
            Work::Device(Event::Command(function, pressed)) => {
                match engine.settings().toggled(function) {
                    // It takes effect when siappdll reports it.
                    Some((name, value)) if pressed => {
                        if let Some(d) = &*lock(&self.device) {
                            d.set_value(name, &value);
                        }
                    }
                    Some(_) => {}
                    None => engine.command(&mut app, function, pressed, now),
                }
            }
            Work::Settings(settings) => {
                if *engine.settings() != settings {
                    engine.set_settings(&mut app, settings);
                    if settings != config::load(&self.name) {
                        config::save(&self.name, settings);
                    }
                }
                core.settings_changed += 1;
                app.set("settings.changed", Value::Long(core.settings_changed));
            }
            Work::Device(Event::App(id, pressed)) => {
                let id = if pressed { id } else { String::new() };
                app.set("commands.activeCommand", Value::Str(id));
            }
            Work::Device(
                Event::Reconnected
                | Event::Settings
                | Event::Zero(_)
                | Event::Buttons { .. }
                | Event::DeviceChange,
            ) => {}
        }
        let tick = engine.moving() && !self.app_timing();
        if tick != self.ticking.swap(tick, Ordering::AcqRel) && tick {
            if let Some(w) = &*lock(&self.window) {
                w.wake();
            }
        }
    }

    /// Whether the app times the frames.
    fn app_timing(&self) -> bool {
        const NAME: &str = "frame.timingSource";
        let known = lock(&self.values).get(NAME).cloned();
        let value = known.or_else(|| Host(self).get(NAME));
        // An app that has no such property does not want to time frames.
        if value.is_none() {
            lock(&self.values).insert(NAME, Value::Long(0));
        }
        value == Some(Value::Long(APP_TIMING))
    }
}

fn registry() -> std::sync::RwLockWriteGuard<'static, BTreeMap<u32, Arc<Instance>>> {
    INSTANCES.write().unwrap_or_else(|e| e.into_inner())
}

/// The app as the engine sees it.
struct Host<'a>(&'a Instance);

impl App for Host<'_> {
    fn get(&mut self, name: &'static str) -> Option<Value> {
        let i = self.0;
        if i.closed.load(Ordering::SeqCst) {
            return None;
        }
        if !i.client.readable(name) {
            // Apps may push values instead (`NlWriteValue`).
            return lock(&i.values).get(name).cloned();
        }
        let value = i.client.read(name)?;
        lock(&i.values).insert(name, value.clone());
        Some(value)
    }

    fn set(&mut self, name: &'static str, value: Value) {
        let i = self.0;
        if i.closed.load(Ordering::SeqCst) {
            return;
        }
        lock(&i.values).insert(name, value.clone());
        i.client.write(name, &value);
    }

    fn settable(&self, name: &'static str) -> bool {
        self.0.client.writable(name)
    }
}
