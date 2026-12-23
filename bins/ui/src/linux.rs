//! What the window needs from Linux: the driver (`rustmouse-spnavd`), the
//! device, and the names and icons of applications.
//!
//! Which programs run is asked of the driver: desktops with Wayland do not
//! tell it, and only those that use the device matter.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::Duration;

use eframe::egui::{self, ColorImage};
use rmservice::settings::{Light, Program, Settings};
use rustmouse_hid::devices::Model;
use rustmouse_hid::linux::{Device, Places, enumerate};
use rustmouse_hid::{Decoder, button_to_vkey};
pub use rustmouse_options::driver::app_name;
use rustmouse_options::driver::{APPS, Driver};
use rustmouse_spnavd::client::Client;
use rustmouse_spnavd::proto::event;

use crate::news::{News, Teller, title};

/// The driver does not press keys or open menus yet.
pub const KEYS: bool = false;
/// The packages are not in the releases yet, and the system's package manager
/// installs them.
pub const UPDATES: bool = false;
/// What the look "System" follows.
pub const FOLLOWS: &str = "System follows the setting of the desktop";
/// What the light can be, for people.
pub const LIGHTS: [(Light, &str); 2] = [(Light::Applications, "Automatic"), (Light::Off, "Off")];
/// What the first of them does.
pub const LIGHT: &str = "Automatic switches it on while an application uses the device";
/// How to choose another application.
pub const CHOOSE: &str = "Choose a program that uses the device now. If yours is missing, start it \
                          and open this list again.";
/// If there is none.
pub const NONE: &str = "No other program uses the device now";

/// How the window calls itself to the driver.
const NAME: &str = "RustMouse Settings";

/// The applications that RustMouse knows.
pub fn known() -> Vec<&'static str> {
    APPS.iter().map(|a| a.0).collect()
}

/// Those of them that are installed: they have a menu entry, or a program in
/// the usual folders.
pub fn installed() -> Vec<&'static str> {
    let folders = folders();
    let path = std::env::var_os("PATH").unwrap_or_default();
    let path: Vec<_> = std::env::split_paths(&path).collect();
    let is = |programs: &[&str]| {
        let there = |p: &&str| path.iter().any(|f| f.join(p).is_file());
        entry(&folders, programs).is_some() || programs.iter().any(there)
    };
    let all = APPS.iter().filter(|a| is(a.1));
    all.map(|a| a.0).collect()
}

/// The user's programs that use the driver now, by name.
pub fn programs() -> Vec<Program> {
    let names = Client::open(NAME).and_then(|mut c| c.programs());
    let names = names.unwrap_or_else(|e| {
        eprintln!("rustmouse-settings: {e}");
        Vec::new()
    });
    let mut programs: Vec<_> = names.into_iter().map(|n| program(n.into())).collect();
    programs.sort_by_key(|p| p.name.to_lowercase());
    programs
}

/// A program with the name that its menu entry has.
pub fn program(path: PathBuf) -> Program {
    let file = path.file_name().unwrap_or_default().to_string_lossy();
    let entry = entry(&folders(), &[&file]);
    let name = entry.map_or_else(|| title(&file), |e| e.name);
    Program { name, path }
}

/// There is no dialog for files.
pub fn browse(_: bool) -> Option<PathBuf> {
    None
}

/// An application in the desktop's menu.
#[derive(Debug, PartialEq, Eq)]
struct Entry {
    name: String,
    icon: String,
}

/// Where menu entries and icons are: the folders of the XDG rules.
fn folders() -> Vec<PathBuf> {
    let set = |name| std::env::var(name).ok().filter(|v| !v.is_empty());
    let home = set("HOME").map(|h| format!("{h}/.local/share"));
    let own = set("XDG_DATA_HOME").or(home);
    let all = set("XDG_DATA_DIRS").unwrap_or("/usr/local/share:/usr/share".into());
    let all = own.into_iter().chain(all.split(':').map(Into::into));
    all.map(PathBuf::from).collect()
}

/// The menu entry of the first of these programs that has one.
fn entry(folders: &[PathBuf], programs: &[&str]) -> Option<Entry> {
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
    let texts: Vec<_> = files
        .iter()
        .filter_map(|f| Some((f.file_stem()?.to_str()?, fs::read_to_string(f).ok()?)))
        .collect();
    programs
        .iter()
        .find_map(|p| texts.iter().find_map(|(stem, text)| read(text, stem, p)))
}

/// Reads a menu entry, if it is that of `program`.
fn read(text: &str, stem: &str, program: &str) -> Option<Entry> {
    // Other parts are actions such as "New window".
    let mut lines = text.lines().map(str::trim);
    lines.find(|l| *l == "[Desktop Entry]")?;
    let lines = lines.take_while(|l| !l.starts_with('['));
    let pairs = lines.filter_map(|l| l.split_once('='));
    let values: BTreeMap<&str, &str> = pairs.map(|(k, v)| (k.trim(), v.trim())).collect();
    let mut words = values.get("Exec")?.split_whitespace();
    // `env NAME=value program`
    let word = words.find(|w| *w != "env" && !w.contains('='))?;
    let runs = word.trim_matches('"').rsplit('/').next()?;
    // `org.freecad.FreeCAD`, whose command may be another one.
    let stem = stem.rsplit('.').next()?;
    let is = |name: &str| name.eq_ignore_ascii_case(program);
    (is(runs) || is(stem)).then(|| Entry {
        name: values.get("Name").map_or(program, |n| n).to_owned(),
        icon: values.get("Icon").copied().unwrap_or_default().to_owned(),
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
    let known = APPS.iter().find(|a| a.0 == name);
    let programs: Vec<&str> = match known {
        Some(app) => app.1.to_vec(),
        None => file.into_iter().chain([name]).collect(),
    };
    let entry = entry(&folders, &programs)?;
    let file = fs::read(icon_file(&folders, &entry.icon)?).ok()?;
    let mut pixels = rustmouse_radial::draw_icon(&file, size, false)?;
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
        let folder = std::env::temp_dir().join(format!("rustmouse-menu-{}", std::process::id()));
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
        let of = |names: &[&str]| entry(&folders, names);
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
