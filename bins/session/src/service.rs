//! The main loop: the server of `rmservice` with what Linux has for it.

use std::collections::{BTreeSet, HashMap};
use std::net::{SocketAddr, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use rmservice::bridge::{self, Listener};
use rmservice::input::Input;
use rmservice::profile::{self, Click, KeyStroke, PROFILES};
use rmservice::server::{Changed, Link, MenuControl, Platform, Server, ToApp};
use rmservice::settings::{Active, Light, Settings, SettingsFile};
use rmservice::{commands, icons};
use tidy3dmouse_hid::VirtualKey;
use tidy3dmouse_hid::linux::Places;
use tidy3dmouse_options::driver::{Driver, Keys, app_name};
use tidy3dmouse_spnavd::client::Client;

use crate::devices;
use crate::front::{self, Front};
use crate::magellan::Magellan;
use crate::pages::{self, Ask, Connections, Pages};
use crate::tray::Tray;
use crate::typing::Typist;

/// How often to look for changed settings, in milliseconds.
const SWEEP: u64 = 1000;
/// How often to look for what pages sent.
const KEEP: u64 = 5000;
/// Numbers for applications in front whose process is not known. Those of
/// processes are smaller.
const UNKNOWN: u32 = 1 << 31;
/// Windows' code of the Escape key.
const ESCAPE: u16 = 0x1B;

/// What the main loop is told.
pub enum News {
    Input(Input),
    /// Another window is in front, or it has another title.
    Front(Front),
    /// A connection of a page, by number.
    Page(u32, Ask),
}

impl From<Input> for News {
    fn from(input: Input) -> Self {
        Self::Input(input)
    }
}

/// How to run.
#[derive(Debug, Clone)]
pub struct Options {
    /// Where the devices are; `None` reads none.
    pub places: Option<Places>,
    /// The user's settings.
    pub settings: Option<PathBuf>,
    /// The port for SolidCraft.
    pub bridge: Option<u16>,
    /// Use the desktop: windows, the panel, typing, and older programs.
    pub desktop: bool,
    /// Tell the driver what it needs to know.
    pub driver: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            places: Some(Places::default()),
            settings: rmservice::settings::path(),
            bridge: Some(bridge::PORT),
            desktop: true,
            driver: true,
        }
    }
}

/// The name of a process's program.
pub fn program(pid: u32) -> Option<String> {
    tidy3dmouse_spnavd::linux::program(Path::new(&format!("/proc/{pid}")))
}

/// Starts a program and forgets it.
fn start(mut command: Command) {
    std::thread::spawn(move || match command.spawn() {
        // So that it does not stay as a zombie.
        Ok(mut child) => drop(child.wait()),
        Err(e) => tracing::error!(%e, ?command, "not started"),
    });
}

/// Opens the settings window.
pub fn open_settings() {
    const NAME: &str = "tidy3dmouse-settings";
    let own = std::env::current_exe().ok();
    let beside = own.map(|e| e.with_file_name(NAME)).filter(|p| p.is_file());
    start(Command::new(beside.unwrap_or(NAME.into())));
}

/// The process at the other end of a connection on this computer
/// (`/proc/net/tcp`), if it is the user's.
fn client_pid(stream: &TcpStream) -> Option<u32> {
    let (theirs, ours) = (stream.peer_addr().ok()?, stream.local_addr().ok()?);
    let text = |a: SocketAddr| match a {
        // The address as a number of this computer, in its byte order.
        SocketAddr::V4(a) => {
            let ip = u32::from_ne_bytes(a.ip().octets());
            format!("{ip:08X}:{:04X}", a.port())
        }
        SocketAddr::V6(_) => String::new(),
    };
    let (theirs, ours) = (text(theirs), text(ours));
    let table = std::fs::read_to_string("/proc/net/tcp").ok()?;
    let inode = table.lines().find_map(|l| {
        let f: Vec<&str> = l.split_whitespace().collect();
        (f.len() > 9 && f[1] == theirs && f[2] == ours).then(|| f[9].to_owned())
    })?;
    let socket = PathBuf::from(format!("socket:[{inode}]"));
    let mut all = std::fs::read_dir("/proc").ok()?.flatten();
    all.find_map(|p| {
        let pid = p.file_name().to_str()?.parse().ok()?;
        let mut files = std::fs::read_dir(p.path().join("fd")).ok()?.flatten();
        files
            .any(|f| std::fs::read_link(f.path()).is_ok_and(|t| t == socket))
            .then_some(pid)
    })
}

/// What the driver is told.
enum Tell {
    /// The speeds, and the keys that are ours.
    About(Driver, Keys),
    /// A key goes to the applications.
    Press(VirtualKey),
    /// Somebody uses the device through this program, or nobody.
    Used(bool),
}

/// Talks to the driver, so that nobody has to wait for it. It is only
/// connected for a moment each time, as the driver ends when nobody uses it.
fn driver(tell: &Receiver<Tell>) {
    const NAME: &str = "Tidy3DMouse";
    let mut used: Option<Client> = None;
    let mut told = String::new();
    while let Ok(first) = tell.recv() {
        let mut all = vec![first];
        all.extend(tell.try_iter());
        // Only the newest speeds count.
        let newest = all.iter().rposition(|t| matches!(t, Tell::About(..)));
        let mut work = || -> std::io::Result<()> {
            for (i, t) in all.iter().enumerate() {
                match t {
                    Tell::About(speeds, keys) if Some(i) == newest => {
                        let mut client = Client::open(NAME)?;
                        client.settings(speeds)?;
                        client.keys(keys)?;
                    }
                    Tell::About(..) => {}
                    Tell::Press(key) => {
                        let mut client = Client::open(NAME)?;
                        client.press(key.value(), true)?;
                        client.press(key.value(), false)?;
                    }
                    Tell::Used(true) => {
                        let mut client = Client::open(NAME)?;
                        client.quiet()?;
                        used = Some(client);
                    }
                    Tell::Used(false) => used = None,
                }
            }
            Ok(())
        };
        let problem = work().err().map(|e| e.to_string()).unwrap_or_default();
        if problem != told && !problem.is_empty() {
            tracing::warn!(problem, "the driver was not told");
        }
        told = problem;
    }
}

/// The driver's part of the settings, with what keys changed about the motion.
fn speeds(settings: &Settings, changed: Changed) -> Driver {
    let own = |(name, app): (&String, &rmservice::settings::App)| {
        Some((name.clone(), changed.apply(app.speed.as_ref()?)))
    };
    Driver {
        speed: changed.apply(&settings.speed),
        apps: settings.apps.iter().filter_map(own).collect(),
        dark: settings.light == Light::Off,
    }
}

/// The keys of a device that this program acts on, by application.
fn keys(settings: &Settings, device: u16) -> Keys {
    let mut active = Active::default();
    active.update(settings.clone());
    let taken = |exe: &str| -> Vec<u32> {
        let all = VirtualKey::ALL.into_iter();
        all.filter(|&k| active.takes(exe, device, k))
            .map(VirtualKey::value)
            .collect()
    };
    let known = PROFILES.iter().flat_map(|p| p.names.iter().copied());
    let title = |name: &&str| PROFILES.iter().all(|p| p.title != *name);
    let own = settings.apps.keys().map(String::as_str);
    let programs: BTreeSet<&str> = known.chain(own.filter(title)).collect();
    Keys {
        apps: programs
            .into_iter()
            .map(|exe| (app_name(exe), taken(exe)))
            .collect(),
        others: taken(""),
    }
}

/// [`Platform`] for Linux.
struct Desktop {
    news: Sender<News>,
    pages: Connections,
    /// SolidCraft's connections, with the process and its program.
    bridges: HashMap<u32, (Arc<TcpStream>, u32, String)>,
    typist: Option<Typist>,
    driver: Option<Sender<Tell>>,
    /// The last radial menu, and whether it is open.
    menu: tidy3dmouse_radial::Control,
    menu_open: Option<u32>,
    /// Applications in front whose process is not known.
    unknown: Vec<String>,
    front: Front,
}

impl Desktop {
    /// The number of the application in front: its process, or one of ours.
    fn front(&mut self) -> u32 {
        let front = &self.front;
        // `org.kicad.kicad`
        let class = front.class.rsplit('.').next().unwrap_or_default();
        let class = class.to_ascii_lowercase();
        let by_pid = front.pid.and_then(program);
        let known = |name: &str| profile::find(name, "").is_some();
        let by_pid = by_pid.filter(|p| known(p) || !known(&class));
        let name = by_pid.as_deref().unwrap_or(&class);
        // SolidCraft's connection knows its process better than a window does.
        let same = |b: &&(Arc<TcpStream>, u32, String)| b.2.eq_ignore_ascii_case(name);
        if let Some((_, pid, _)) = self.bridges.values().find(same) {
            return *pid;
        }
        if let (Some(pid), true) = (front.pid, by_pid.is_some()) {
            return pid;
        }
        if name.is_empty() {
            return 0;
        }
        let i = self.unknown.iter().position(|n| n == name);
        let i = i.unwrap_or_else(|| {
            self.unknown.push(name.into());
            self.unknown.len() - 1
        });
        UNKNOWN | i as u32
    }

    fn tell(&self, what: Tell) {
        if let Some(driver) = &self.driver {
            let _ = driver.send(what);
        }
    }
}

impl Platform for Desktop {
    fn open_link(&mut self, hwnd: u64) -> Option<Link> {
        let map_num = u32::try_from(hwnd).ok()?;
        let pid = std::process::id();
        self.pages.has(map_num).then(|| Link {
            map_num,
            pid,
            exe: commands::SERVER.into(),
        })
    }

    fn close_link(&mut self, map_num: u32) {
        self.pages.remove(map_num);
        self.bridges.remove(&map_num);
    }

    fn send(&mut self, map_num: u32, _kind: u32, _counter: u8, data: &[u8]) {
        self.pages.send(map_num, data);
    }

    fn resync(&mut self, _map_num: u32) -> u16 {
        0
    }

    /// The driver has the device's light.
    fn write_report(&mut self, _path: &str, _report: &[u8]) {}

    fn open_magellan(&mut self, _hwnd: u64) -> Option<Link> {
        None
    }

    fn send_magellan(&mut self, _hwnd: u64, _message: ToApp) {}

    fn send_bridge(&mut self, map_num: u32, lines: &str) {
        if let Some((stream, ..)) = self.bridges.get(&map_num) {
            bridge::send(stream, lines);
        }
    }

    fn type_keys(&mut self, keys: &[KeyStroke]) {
        // An open menu does not have the keyboard.
        if self.menu_open.is_some() && keys == [(ESCAPE, true)] {
            self.menu.close();
        } else if let Some(typist) = &mut self.typist {
            typist.keys(keys);
        }
    }

    fn type_text(&mut self, text: &str) {
        if let Some(typist) = &mut self.typist {
            typist.text(text);
        }
    }

    fn click(&mut self, click: Click) {
        if let Some(typist) = &mut self.typist {
            typist.click(click);
        }
    }

    fn launch(&mut self, target: &str) {
        let is_program = std::fs::metadata(target)
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
        let mut command = Command::new(if is_program { target } else { "xdg-open" });
        if !is_program {
            command.arg(target);
        }
        start(command);
    }

    fn open_settings(&mut self) {
        open_settings();
    }

    fn menu(&mut self, control: MenuControl) {
        match control {
            MenuControl::Open { number, menu, pid } => {
                let name = self.exe_name(pid);
                let exe = std::fs::read_link(format!("/proc/{pid}/exe"));
                // A program in Python, say, is not what its file is called.
                let exe = exe.unwrap_or_default().with_file_name(name);
                let news = self.news.clone();
                let menu = move || icons::menu(menu, &exe, pid);
                let done = move |choice| {
                    let _ = news.send(Input::Menu(number, choice).into());
                };
                self.menu.close();
                self.menu = tidy3dmouse_radial::open(menu, done);
                self.menu_open = Some(number);
            }
            MenuControl::Key(true) => self.menu.pressed(),
            MenuControl::Key(false) => self.menu.released(),
        }
    }

    fn exe_name(&mut self, pid: u32) -> String {
        if pid & UNKNOWN != 0 {
            let name = self.unknown.get((pid ^ UNKNOWN) as usize);
            return name.cloned().unwrap_or_default();
        }
        program(pid).unwrap_or_default()
    }

    fn bank(&mut self, _pid: u32) -> &'static str {
        profile::linux::bank(&self.front.title)
    }

    fn give_key(&mut self, key: VirtualKey) {
        self.tell(Tell::Press(key));
    }
}

/// The program, ready to run.
pub struct Service {
    options: Options,
    server: Server,
    desktop: Desktop,
    news: Receiver<News>,
    sender: Sender<News>,
    /// Ends when the desktop's sender is gone.
    telling: Option<std::thread::JoinHandle<()>>,
}

impl Service {
    pub fn new(options: Options) -> Self {
        let (sender, news) = channel();
        // Pages may come from now on.
        TDxNavLib::device::set_hub(Box::new(Pages::new(sender.clone())));
        let (driver_side, telling) = if options.driver {
            let (tell, hear) = channel();
            let thread = std::thread::spawn(move || driver(&hear));
            (Some(tell), Some(thread))
        } else {
            (None, None)
        };
        let desktop = Desktop {
            news: sender.clone(),
            pages: Connections::default(),
            bridges: HashMap::new(),
            typist: None,
            driver: driver_side,
            menu: tidy3dmouse_radial::Control::default(),
            menu_open: None,
            unknown: Vec::new(),
            front: Front::default(),
        };
        Self {
            options,
            server: Server::new(1),
            desktop,
            news,
            sender,
            telling,
        }
    }

    /// Where the devices' input goes in, and what else happens.
    pub fn sender(&self) -> Sender<News> {
        self.sender.clone()
    }

    /// Runs until the user quits, or the session ends.
    pub fn run(mut self) {
        pages::clean();
        let start = Instant::now();
        let now = || start.elapsed().as_millis() as u64 + 1000;
        if let Some(places) = self.options.places.clone() {
            let news = self.sender();
            std::thread::spawn(move || devices::read(&places, &news));
        }
        let mut tray = None;
        let mut older = None;
        if self.options.desktop {
            let wayland = crate::typing::is_wayland();
            self.desktop.typist = Some(Typist::new(wayland));
            let news = self.sender();
            std::thread::spawn(move || front::watch(wayland, &news));
            tray = Tray::start(self.sender())
                .inspect_err(|e| tracing::warn!(%e, "no icon in the panel"))
                .ok();
            older = Magellan::start()
                .inspect_err(|e| tracing::info!(%e, "older programs are not served"))
                .ok();
        }
        let _bridge = self.options.bridge.and_then(|port| {
            let news = self.sender();
            Listener::start(port, move |n| {
                let _ = news.send(Input::Bridge(n).into());
            })
            .inspect_err(|e| tracing::error!(%e, port, "no bridge for SolidCraft"))
            .ok()
        });

        let p = &mut self.desktop;
        let server = &mut self.server;
        let mut file = SettingsFile::new(self.options.settings.clone());
        let mut settings = file.changed().unwrap_or_default();
        server.set_settings(settings.clone(), p);
        let mut device = 0;
        let mut told = None;
        let mut used = false;
        let (mut last_sweep, mut last_keep) = (now(), 0);
        tracing::info!("running");
        loop {
            // Movements are changed by the driver as they are here.
            let changed = server.changed();
            if told != Some((changed, device)) {
                told = Some((changed, device));
                p.tell(Tell::About(
                    speeds(&settings, changed),
                    keys(&settings, device),
                ));
            }
            if used != (server.connections() > 0) {
                used = !used;
                p.tell(Tell::Used(used));
            }
            if let Some(tray) = &mut tray {
                tray.show_device(server.device_name());
            }
            let sweep = last_sweep + SWEEP;
            let until = server.deadline().map_or(sweep, |d| d.min(sweep));
            let wait = Duration::from_millis(until.saturating_sub(now()));
            let first = match self.news.recv_timeout(wait) {
                Ok(news) => Some(news),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            let now = now();
            let mut quit = false;
            for news in first.into_iter().chain(self.news.try_iter()) {
                match news {
                    News::Front(front) => {
                        p.front = front;
                        tracing::debug!(front = ?p.front, "in front");
                        let pid = p.front();
                        // The menu was for the other one.
                        if server.foreground() != pid && p.menu_open.is_some() {
                            p.menu.close();
                        }
                        server.set_foreground(pid, now, p);
                    }
                    News::Page(number, ask) => {
                        pages::serve(number, ask, server, now, p, |p| &mut p.pages);
                    }
                    News::Input(input) => match input {
                        Input::Added(d) => {
                            device = d.pid;
                            server.device_added(d, p);
                        }
                        Input::Removed(path) => server.device_removed(&path, now, p),
                        Input::Motion(axes) => server.motion(axes, now, p),
                        Input::Button(key, down) => server.button(key, down, now, p),
                        Input::Bridge(bridge::News::Opened(map_num, stream)) => {
                            let pid = client_pid(&stream).unwrap_or(0);
                            let exe = program(pid).unwrap_or_default();
                            p.bridges.insert(map_num, (stream, pid, exe.clone()));
                            server.bridge_opened(Link { map_num, pid, exe }, now, p);
                            let pid = p.front();
                            server.set_foreground(pid, now, p);
                        }
                        Input::Bridge(bridge::News::Closed(n)) => {
                            server.clients_died(&[n], now, p);
                        }
                        Input::Event(event) => server.event(&event, p),
                        Input::Menu(number, choice) => {
                            p.menu_open.take_if(|n| *n == number);
                            server.menu_closed(number, choice, p);
                        }
                        Input::Quit => quit = true,
                    },
                }
            }
            server.tick(now, p);
            if quit || server.quit_requested() {
                break;
            }
            if now >= last_sweep + SWEEP {
                last_sweep = now;
                if let Some(new) = file.changed() {
                    settings = new;
                    told = None;
                    server.set_settings(settings.clone(), p);
                }
                if used && now >= last_keep + KEEP {
                    last_keep = now;
                    std::thread::spawn(commands::keep);
                }
            }
        }
        tracing::info!("ending");
        server.release_keyboard(p);
        p.menu.close();
        // The driver gives the applications every key again.
        p.tell(Tell::About(
            speeds(&settings, Changed::NOTHING),
            Keys::default(),
        ));
        p.driver = None;
        if let Some(telling) = self.telling.take() {
            let _ = telling.join();
        }
        drop((tray, older));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_driver_is_told() {
        let mut settings = Settings::default();
        let pro = 0xC62B;
        let menu = VirtualKey::Menu.value();
        let fit = VirtualKey::Fit.value();
        let k = keys(&settings, pro);
        assert!(k.has("KiCad", menu) && k.has("FreeCAD", fit));
        // Blender has its own keys for views.
        assert!(k.has("Blender", menu) && !k.has("Blender", fit));
        let app = rmservice::settings::App::default();
        settings.apps.insert("some-program".into(), app);
        assert!(keys(&settings, pro).apps.contains_key("some-program"));
        assert_eq!(speeds(&settings, Changed::NOTHING), Driver::default());
    }

    #[test]
    fn who_is_connected() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let _client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let (stream, _) = listener.accept().unwrap();
        assert_eq!(client_pid(&stream), Some(std::process::id()));
    }
}
