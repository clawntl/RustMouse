//! What the window needs from Linux: the driver (`tidy3dmouse-spnavd`), the
//! program in the session (`tidy3dmouse-session`), the device, and the names and
//! icons of applications.
//!
//! Desktops with Wayland do not tell which windows are open, so the programs to
//! choose from are the running ones with an entry in the desktop's menu, and
//! those that use the driver.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use eframe::egui::{self, ColorImage};
use rmservice::profile::{PROFILES, Profile};
use rmservice::settings::{Light, Program, Settings};
use tidy3dmouse_hid::devices::Model;
use tidy3dmouse_hid::linux::{Device, Places, enumerate};
use tidy3dmouse_hid::{Decoder, button_to_vkey};
use tidy3dmouse_options::driver::{self, Driver};
use tidy3dmouse_spnavd::client::Client;
use tidy3dmouse_spnavd::proto::event;

use crate::news::{News, Teller, title};

/// What device keys do can be set up here.
pub const KEYS: bool = true;
/// The packages are not in the releases yet, and the system's package manager
/// installs them.
pub const UPDATES: bool = false;
/// The card for what follows.
pub const DESKTOP: &str = "Desktop and browsers";
/// The switch for starting when the user signs in, and why.
pub const START: &str = "Start at sign-in";
pub const START_HINT: &str = "Buttons, menus and web pages only work while Tidy3DMouse runs";
/// What setting up web pages needs, and what to say if it fails.
pub const WEB_HINT: &str = "Adds a certificate for this computer to those that your browsers trust";
pub const WEB_FAILED: &str = "Web pages are not set up. This needs the program certutil, from the \
                              package nss or libnss3-tools";
/// What the browser needs besides that: a name, a hint and a page.
pub const SCRIPT: Option<(&str, &str, &str)> = Some((
    "Script for Onshape",
    "Onshape ignores 3D mice on Linux without it. Needs an extension such as Violentmonkey",
    "https://127.51.68.120:8181/tidy3dmouse.user.js",
));
/// The options for a server that stays.
pub const STAY: &[&str] = &[];
/// What the look "System" follows.
pub const FOLLOWS: &str = "System follows the setting of the desktop";
/// What the light can be, for people.
pub const LIGHTS: [(Light, &str); 2] = [(Light::Applications, "Automatic"), (Light::Off, "Off")];
/// What the first of them does.
pub const LIGHT: &str = "Automatic switches it on while an application uses the device";
/// How to choose another application.
pub const CHOOSE: &str = "Choose a running program. If yours is missing, start it and open this \
                          list again.";
/// If there is none.
pub const NONE: &str = "No other programs run";

/// How the window calls itself to the driver.
const NAME: &str = "Tidy3DMouse Settings";

/// The applications that Tidy3DMouse knows.
pub fn known() -> Vec<&'static str> {
    PROFILES.iter().map(|p| p.title).collect()
}

/// The name that a program has in the settings.
pub fn app_name(program: &str) -> String {
    match rmservice::profile::find(program, "") {
        Some(p) => p.title.into(),
        None => driver::app_name(program),
    }
}

/// The program that does what keys do: next to this one, or where programs are.
fn server() -> Option<PathBuf> {
    const NAME: &str = "tidy3dmouse-session";
    let beside = std::env::current_exe().ok()?.with_file_name(NAME);
    beside.is_file().then_some(beside)
}

/// Whether it is there, so that it can run.
pub fn installed_server() -> bool {
    server().is_some()
}

/// Starts it with these options. A second one ends at once.
pub fn run_server(args: &[&str]) -> std::io::Result<Child> {
    let server = server().ok_or(std::io::ErrorKind::NotFound)?;
    Command::new(server).args(args).spawn()
}

/// Whether web pages can use the device: `ca.crt` is written last.
pub fn web_is_set_up() -> bool {
    tidy3dmouse_logs::local_folder().is_some_and(|f| f.join("web/ca.crt").is_file())
}

/// Those of them that are installed: they have a menu entry, or a program in
/// the usual folders. Onshape is once web pages are set up.
pub fn installed() -> Vec<&'static str> {
    let menu = Menu::read(&folders());
    let path = std::env::var_os("PATH").unwrap_or_default();
    let path: Vec<_> = std::env::split_paths(&path).collect();
    let there = |p: &&str| path.iter().any(|f| f.join(p).is_file());
    let is = |p: &&Profile| match p.title {
        "Onshape" => web_is_set_up(),
        _ => menu.entry(p.names).is_some() || p.names.iter().any(there),
    };
    PROFILES.iter().filter(is).map(|p| p.title).collect()
}

/// The programs that run and are in the desktop's menu, and those that use the
/// driver, by name.
pub fn programs() -> Vec<Program> {
    let menu = Menu::read(&folders());
    let processes = fs::read_dir("/proc").into_iter().flatten().flatten();
    // Those of others do not tell what they run.
    let names = processes.filter_map(|p| {
        fs::read_link(p.path().join("exe")).ok()?;
        tidy3dmouse_spnavd::linux::program(&p.path())
    });
    let mut names: BTreeSet<String> = names.filter(|n| menu.entry(&[n]).is_some()).collect();
    match Client::open(NAME).and_then(|mut c| c.programs()) {
        Ok(theirs) => names.extend(theirs),
        Err(e) => eprintln!("tidy3dmouse-settings: {e}"),
    }
    let mut programs: Vec<_> = names.into_iter().map(|n| menu.program(n.into())).collect();
    programs.sort_by_key(|p| p.name.to_lowercase());
    programs
}

/// A program with the name that its menu entry has.
pub fn program(path: PathBuf) -> Program {
    Menu::read(&folders()).program(path)
}

/// Asks for a program, or for any file, with the dialog of KDE or GNOME. Waits
/// until the user has chosen.
pub fn browse(program: bool) -> Option<PathBuf> {
    let start = if program { "/usr/bin/" } else { "." };
    let kde = Command::new("kdialog")
        .args(["--title", "Tidy3DMouse", "--getopenfilename", start])
        .output();
    let answer = kde.or_else(|_| {
        let start = format!("--filename={start}");
        let args = ["--file-selection", "--title=Tidy3DMouse", &start];
        Command::new("zenity").args(args).output()
    });
    let answer = answer.inspect_err(|e| eprintln!("tidy3dmouse-settings: no file dialog: {e}"));
    let answer = String::from_utf8(answer.ok()?.stdout).ok()?;
    let path = answer.trim_end_matches('\n');
    (!path.is_empty()).then(|| path.into())
}

/// An application in the desktop's menu.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    name: String,
    icon: String,
    /// The programs it may be for, in lower case: the one it runs, and the one
    /// that it is named after.
    programs: [String; 2],
}

/// The desktop's menu: the user's own entries first.
struct Menu(Vec<Entry>);

/// Where menu entries and icons are: the folders of the XDG rules.
fn folders() -> Vec<PathBuf> {
    let set = |name| std::env::var(name).ok().filter(|v| !v.is_empty());
    let home = set("HOME").map(|h| format!("{h}/.local/share"));
    let own = set("XDG_DATA_HOME").or(home);
    let all = set("XDG_DATA_DIRS").unwrap_or("/usr/local/share:/usr/share".into());
    let all = own.into_iter().chain(all.split(':').map(Into::into));
    all.map(PathBuf::from).collect()
}

impl Menu {
    fn read(folders: &[PathBuf]) -> Self {
        let mut files: Vec<PathBuf> = folders
            .iter()
            .filter_map(|f| fs::read_dir(f.join("applications")).ok())
            .flat_map(|entries| entries.flatten().map(|e| e.path()))
            .filter(|f| f.extension().is_some_and(|e| e == "desktop"))
            .collect();
        // The same on each start; the folders keep their order.
        files.sort_by_key(|f| {
            let folder = folders.iter().position(|d| f.starts_with(d));
            (folder, f.clone())
        });
        let entry = |f: &PathBuf| read(&fs::read_to_string(f).ok()?, f.file_stem()?.to_str()?);
        Self(files.iter().filter_map(entry).collect())
    }

    /// The entry of the first of these programs that has one.
    fn entry(&self, programs: &[&str]) -> Option<&Entry> {
        programs.iter().find_map(|p| {
            let p = p.to_lowercase();
            self.0.iter().find(|e| e.programs.contains(&p))
        })
    }

    /// A program with the name that its entry has.
    fn program(&self, path: PathBuf) -> Program {
        let file = path.file_name().unwrap_or_default().to_string_lossy();
        let entry = self.entry(&[&file]);
        let name = entry.map_or_else(|| title(&file), |e| e.name.clone());
        Program { name, path }
    }
}

/// Reads a menu entry.
fn read(text: &str, stem: &str) -> Option<Entry> {
    // Other parts are actions such as "New window".
    let mut lines = text.lines().map(str::trim);
    lines.find(|l| *l == "[Desktop Entry]")?;
    let lines = lines.take_while(|l| !l.starts_with('['));
    let pairs = lines.filter_map(|l| l.split_once('='));
    let values: BTreeMap<&str, &str> = pairs.map(|(k, v)| (k.trim(), v.trim())).collect();
    if values.get("NoDisplay") == Some(&"true") {
        return None;
    }
    let mut words = values.get("Exec")?.split_whitespace();
    // `env NAME=value program`
    let word = words.find(|w| *w != "env" && !w.contains('='))?;
    let runs = word.trim_matches('"').rsplit('/').next()?;
    // `org.freecad.FreeCAD`, whose command may be another one.
    let stem = stem.rsplit('.').next()?;
    Some(Entry {
        name: values.get("Name").map_or(stem, |n| n).to_owned(),
        icon: values.get("Icon").copied().unwrap_or_default().to_owned(),
        programs: [runs.to_lowercase(), stem.to_lowercase()],
    })
}

/// The file of an icon: SVG, or a large PNG.
fn icon_file(folders: &[PathBuf], icon: &str) -> Option<PathBuf> {
    if icon.is_empty() {
        return None;
    }
    if icon.starts_with('/') {
        return Some(icon.into());
    }
    let sizes = [
        "scalable", "512x512", "256x256", "128x128", "64x64", "48x48",
    ];
    let themed = sizes.map(|s| format!("icons/hicolor/{s}/apps"));
    let places: Vec<_> = themed.into_iter().chain(["pixmaps".into()]).collect();
    folders
        .iter()
        .flat_map(|f| places.iter().map(move |p| f.join(p)))
        .flat_map(|f| ["svg", "png"].map(|end| f.join(format!("{icon}.{end}"))))
        .find(|f| f.is_file())
}

/// The icon of an application, whose program may be known.
pub fn app_icon(name: &str, path: Option<&Path>, size: u32) -> Option<ColorImage> {
    let folders = folders();
    let file = path.and_then(|p| p.file_name()?.to_str());
    let known = PROFILES.iter().find(|p| p.title == name);
    let programs: Vec<&str> = match known {
        Some(app) => app.names.to_vec(),
        None => file.into_iter().chain([name]).collect(),
    };
    let menu = Menu::read(&folders);
    let entry = menu.entry(&programs)?;
    let file = fs::read(icon_file(&folders, &entry.icon)?).ok()?;
    let mut pixels = tidy3dmouse_radial::draw_icon(&file, size, false)?;
    for p in pixels.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
    }
    Some(ColorImage::from_rgba_premultiplied(
        [size as usize; 2],
        &pixels,
    ))
}

/// The names of the connected models.
pub fn devices() -> Vec<&'static str> {
    let found = enumerate(&Places::default()).unwrap_or_default();
    let mut names: Vec<_> = found.iter().filter_map(|d| Some(d.model?.name)).collect();
    names.dedup();
    names
}

/// The driver switches the light when it is told the settings.
pub fn light(_: bool) {}

/// What to do once when the window opens: the look of the desktop, which only
/// its portal tells (`org.freedesktop.appearance`).
pub fn opened(ctx: &egui::Context) {
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        const ASK: [&str; 10] = [
            "--user",
            "--timeout=5",
            "call",
            "org.freedesktop.portal.Desktop",
            "/org/freedesktop/portal/desktop",
            "org.freedesktop.portal.Settings",
            "Read",
            "ss",
            "org.freedesktop.appearance",
            "color-scheme",
        ];
        let answer = Command::new("busctl").args(ASK).output();
        // `v v u 2`: 1 is dark, 2 light, 0 no preference.
        if answer.is_ok_and(|a| a.stdout.trim_ascii_end().ends_with(b" 2")) {
            ctx.options_mut(|o| o.fallback_theme = egui::Theme::Light);
            ctx.request_repaint();
        }
    });
}

/// The driver's part of the settings.
fn driver(settings: &Settings) -> Driver {
    let own = |(name, app): (&String, &rmservice::settings::App)| Some((name.clone(), app.speed?));
    Driver {
        speed: settings.speed,
        apps: settings.apps.iter().filter_map(own).collect(),
        dark: settings.light == Light::Off,
    }
}

/// Tells the driver about changed settings, and once when the window opens: it
/// may be new and know nothing. Dropping it waits until that is done.
#[derive(Default)]
pub struct Told {
    last: Option<Driver>,
    work: Option<(Sender<Driver>, JoinHandle<()>)>,
    error: Arc<Mutex<Option<String>>>,
}

impl Told {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn tell(&mut self, settings: &Settings) {
        let new = driver(settings);
        if self.last.as_ref() == Some(&new) {
            return;
        }
        self.last = Some(new.clone());
        let error = &self.error;
        let (work, _) = self.work.get_or_insert_with(|| {
            let (tell, hear) = channel::<Driver>();
            let error = error.clone();
            let work = std::thread::spawn(move || {
                while let Ok(first) = hear.recv() {
                    // Only the newest counts.
                    let new = hear.try_iter().last().unwrap_or(first);
                    let sent = Client::open(NAME).and_then(|mut c| c.settings(&new));
                    let text = |e| format!("The driver did not get the settings: {e}");
                    let sent = sent.err().map(text);
                    *error.lock().unwrap_or_else(PoisonError::into_inner) = sent;
                }
            });
            (tell, work)
        });
        let _ = work.send(new);
    }

    pub fn error(&self) -> Option<String> {
        let error = self.error.lock();
        error.unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl Drop for Told {
    fn drop(&mut self) {
        if let Some((tell, work)) = self.work.take() {
            drop(tell);
            let _ = work.join();
        }
    }
}

/// As an application of the driver, which systemd starts if it does not run.
pub fn movements(teller: &Teller) {
    while !teller.stopped() {
        let mut client = Client::open(NAME).ok();
        teller.say(News::Server(client.is_some()));
        while let Some(c) = client.as_mut().filter(|_| !teller.stopped()) {
            match c.next(Duration::from_millis(100)) {
                Ok(Some([event::MOTION, axes @ .., _])) => teller.say(match axes {
                    [0, 0, 0, 0, 0, 0] => News::Rest,
                    axes => News::Motion(axes),
                }),
                Ok(_) => {}
                Err(_) => client = None,
            }
        }
        for _ in 0..20 {
            if !teller.stopped() {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

/// Reads the keys of every device, also of those that are connected later.
pub fn devices_with_keys(teller: &Teller) {
    let mut open: Vec<(PathBuf, &Model, Device, Decoder)> = Vec::new();
    let mut rounds = 0u32;
    while !teller.stopped() {
        if rounds.is_multiple_of(100) {
            for info in enumerate(&Places::default()).unwrap_or_default() {
                if let Some(model) = info.model
                    && open.iter().all(|(path, ..)| *path != info.path)
                    && let Ok(device) = Device::open(&info.path)
                {
                    open.push((info.path, model, device, Decoder::new()));
                }
            }
        }
        rounds = rounds.wrapping_add(1);
        open.retain_mut(|(_, model, device, decoder)| {
            loop {
                let report = match device.read() {
                    Ok(Some(report)) => report,
                    Ok(None) => return true,
                    Err(_) => return false,
                };
                if let Ok(event) = decoder.feed(report) {
                    for (bit, down) in event.button_changes() {
                        if let Some(key) = button_to_vkey(model, bit) {
                            teller.say(News::Key(key, down));
                        }
                    }
                }
            }
        });
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[cfg(test)]
mod tests {
    use rmservice::settings::{App, Speed};

    use super::*;

    #[test]
    fn menu_entries_and_icons() {
        let folder = std::env::temp_dir().join(format!("tidy3dmouse-menu-{}", std::process::id()));
        let folders = [folder.join("own"), folder.join("all")];
        let put = |file: &str, text: &str| {
            let file = folder.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        };
        put(
            "all/applications/org.freecad.FreeCAD.desktop",
            "[Desktop Entry]\nName=FreeCAD\nName[de]=X\nExec=freecad-start %F\nIcon=org.freecad.FreeCAD\n\
             [Desktop Action New]\nName=New\nExec=freecad --new\n",
        );
        put(
            "all/applications/tool.desktop",
            "[Desktop Entry]\nName = A Tool\nExec=env A=b \"/opt/tool/bin/tool-bin\" %u\nIcon=/opt/t.png\n",
        );
        put("all/icons/hicolor/64x64/apps/org.freecad.FreeCAD.png", "");
        let of = |names: &[&str]| Menu::read(&folders).entry(names).cloned();
        let freecad = of(&["nothing", "freecad"]).unwrap();
        assert_eq!(freecad.name, "FreeCAD");
        let file = icon_file(&folders, &freecad.icon).unwrap();
        assert!(file.ends_with("64x64/apps/org.freecad.FreeCAD.png"));
        let tool = of(&["tool-bin"]).unwrap();
        assert_eq!(tool.name, "A Tool");
        assert_eq!(icon_file(&folders, &tool.icon), Some("/opt/t.png".into()));
        assert_eq!(of(&["nothing"]), None);
        assert_eq!(icon_file(&folders, "nothing"), None);
        // The user's own comes first.
        put(
            "own/applications/x.desktop",
            "[Desktop Entry]\nName=Mine\nExec=freecad\n",
        );
        put(
            "own/applications/a.desktop",
            "[Desktop Entry]\nName=Hidden\nExec=freecad\nNoDisplay=true\n",
        );
        assert_eq!(of(&["freecad"]).unwrap().name, "Mine");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn what_the_driver_is_told() {
        let mut settings = Settings::default();
        assert_eq!(driver(&settings), Driver::default());
        let fast = Speed {
            overall: 2.0,
            ..Speed::default()
        };
        let app = App {
            speed: Some(fast),
            ..App::default()
        };
        settings.apps.insert("KiCad".into(), app);
        settings.apps.insert("same".into(), App::default());
        settings.light = Light::Off;
        let told = driver(&settings);
        assert_eq!(told.speed("KiCad").overall, 2.0);
        assert!(told.dark && told.apps.len() == 1);
    }
}
