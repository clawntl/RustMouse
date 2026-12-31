//! Finds what belongs to 3DxWare. Reads only.

use std::collections::HashSet;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use windows_registry::{Key, LOCAL_MACHINE, USERS};

use crate::sys;

const MAKER: &str = "3Dconnexion";
const VERSION: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion";
const LISTS: [&str; 2] = [
    r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
    r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
];
const SERVICES: &str = r"SYSTEM\CurrentControlSet\Services";
/// For 64-bit and 32-bit programs.
const CLASSES: [&str; 2] = [r"SOFTWARE\Classes", r"SOFTWARE\Classes\WOW6432Node"];
const ADDINS: &str = r"SOFTWARE\SolidWorks\Addins";

/// The part of the registry.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Hive {
    Machine,
    /// A user's, by its security identifier.
    User(String),
}

impl Hive {
    /// The root to open keys in, and the start of their paths.
    pub fn path(&self, key: &str) -> (&'static Key, String) {
        match self {
            Self::Machine => (LOCAL_MACHINE, key.into()),
            Self::User(sid) => (USERS, format!(r"{sid}\{key}")),
        }
    }

    fn open(&self, key: &str) -> Option<Key> {
        let (root, path) = self.path(key);
        root.open(path).ok()
    }
}

/// Something that belongs to 3DxWare.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Item {
    /// What has an uninstaller: its program and arguments.
    Product {
        name: String,
        program: PathBuf,
        args: String,
    },
    Process {
        id: u32,
        file: PathBuf,
    },
    Service(String),
    /// A driver package, by its name in Windows' `INF` folder.
    Driver {
        inf: String,
        original: String,
    },
    File(PathBuf),
    Folder {
        path: PathBuf,
        settings: bool,
    },
    Key {
        hive: Hive,
        key: String,
        settings: bool,
    },
    Value {
        hive: Hive,
        key: String,
        name: String,
    },
    /// An authority that this computer trusts, by its fingerprint.
    Certificate(String),
}

impl Item {
    /// Whether this holds what users have set up.
    pub fn is_settings(&self) -> bool {
        matches!(
            self,
            Self::Folder { settings: true, .. } | Self::Key { settings: true, .. }
        )
    }
}

impl fmt::Display for Item {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let root = |hive: &Hive| match hive {
            Hive::Machine => "HKLM".to_owned(),
            Hive::User(sid) => format!(r"HKU\{sid}"),
        };
        match self {
            Self::Product { name, .. } => write!(f, "product {name}"),
            Self::Process { file, .. } => write!(f, "running {}", file.display()),
            Self::Service(name) => write!(f, "service {name}"),
            Self::Driver { inf, original } => write!(f, "driver {original} ({inf})"),
            Self::File(path) => write!(f, "file {}", path.display()),
            Self::Folder { path, .. } => write!(f, "folder {}", path.display()),
            Self::Key { hive, key, .. } => write!(f, r"key {}\{key}", root(hive)),
            Self::Value { hive, key, name } => write!(f, r"value {}\{key} {name}", root(hive)),
            Self::Certificate(id) => write!(f, "trusted authority {id}"),
        }
    }
}

/// Windows' folders, as the registry has them: environment variables could be
/// anybody's.
pub struct Folders {
    pub windows: PathBuf,
    programs: Vec<PathBuf>,
    data: Option<PathBuf>,
    menu: Option<PathBuf>,
    desktop: Option<PathBuf>,
}

impl Folders {
    pub fn read() -> Self {
        let get = |key: &str, name: &str| {
            let text = LOCAL_MACHINE.open(key).ok()?.get_string(name).ok()?;
            Some(PathBuf::from(text)).filter(|p| p.is_absolute())
        };
        let shell = format!(r"{VERSION}\Explorer\Shell Folders");
        Self {
            windows: get(
                r"SOFTWARE\Microsoft\Windows NT\CurrentVersion",
                "SystemRoot",
            )
            .unwrap_or_else(|| r"C:\Windows".into()),
            programs: ["ProgramFilesDir", "ProgramFilesDir (x86)"]
                .into_iter()
                .filter_map(|n| get(VERSION, n))
                .collect(),
            data: get(&shell, "Common AppData"),
            menu: get(&shell, "Common Programs"),
            desktop: get(&shell, "Common Desktop"),
        }
    }

    /// Whether a command or path names something in 3DxWare's own folders.
    fn is_theirs(&self, text: &str) -> bool {
        let text = text.trim_start_matches('"').to_lowercase();
        let ours = |p: &PathBuf| format!(r"{}\{MAKER}\", p.display()).to_lowercase();
        self.programs.iter().any(|p| text.starts_with(&ours(p)))
    }
}

/// Everything, in the order in which it should go.
pub fn all() -> Vec<Item> {
    let folders = Folders::read();
    let mut all = products(&folders);
    all.extend(processes(&folders));
    all.extend(services(&folders));
    all.extend(drivers(&folders.windows));
    all.extend(registry(&folders));
    all.extend(certificates());
    all.extend(files(&folders));
    all.extend(settings(&folders));
    all
}

/// Whether an entry of Windows' list of apps is one of 3DxWare's. Their
/// development kit is not: it installs no driver.
fn is_product(name: &str, publisher: &str) -> bool {
    publisher == MAKER && name.starts_with(MAKER) && !name.contains("SDK")
}

/// A Windows Installer product: `{61803D1D-2214-4611-9CED-DD7E36BDE125}`.
fn is_guid(text: &str) -> bool {
    let bytes = text.as_bytes();
    let dash = |i| [9, 14, 19, 24].contains(&i);
    text.len() == 38
        && bytes.iter().enumerate().all(|(i, b)| match i {
            0 => *b == b'{',
            37 => *b == b'}',
            i if dash(i) => *b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

/// The program and the arguments of a command.
fn split(command: &str) -> Option<(PathBuf, String)> {
    let (program, args) = match command.trim().strip_prefix('"') {
        Some(rest) => rest.split_once('"')?,
        None => command
            .trim()
            .split_once(' ')
            .unwrap_or((command.trim(), "")),
    };
    let program = PathBuf::from(program);
    program
        .is_absolute()
        .then(|| (program, args.trim().to_owned()))
}

/// The bundle first: it takes most of the others with it.
fn products(folders: &Folders) -> Vec<Item> {
    let (mut bundles, mut others) = (Vec::new(), Vec::new());
    for list in LISTS {
        let Ok(list) = LOCAL_MACHINE.open(list) else {
            continue;
        };
        for id in list.keys().into_iter().flatten() {
            let Ok(entry) = list.open(&id) else { continue };
            let text = |name| entry.get_string(name).unwrap_or_default();
            let name = text("DisplayName");
            if !is_product(&name, &text("Publisher")) {
                continue;
            }
            if entry.get_u32("WindowsInstaller").is_ok_and(|v| v == 1) && is_guid(&id) {
                others.push(Item::Product {
                    name,
                    program: folders.windows.join(r"System32\msiexec.exe"),
                    args: format!("/x {id} /qn /norestart"),
                });
            } else if let Some((program, args)) = split(&text("QuietUninstallString")) {
                bundles.push(Item::Product {
                    name,
                    program,
                    args: format!("{args} /norestart"),
                });
            }
        }
    }
    bundles.append(&mut others);
    bundles
}

fn processes(folders: &Folders) -> Vec<Item> {
    let theirs = |(_, file): &(u32, PathBuf)| folders.is_theirs(&file.to_string_lossy());
    sys::processes()
        .into_iter()
        .filter(theirs)
        .map(|(id, file)| Item::Process { id, file })
        .collect()
}

/// Their service, and their drivers, which have the same list.
fn services(folders: &Folders) -> Vec<Item> {
    const DRIVERS: [&str; 3] = ["3dxhid.sys", "3dxkmj.sys", "3dxshim.sys"];
    let Ok(list) = LOCAL_MACHINE.open(SERVICES) else {
        return Vec::new();
    };
    let theirs = |name: &String| {
        let path = list.open(name).and_then(|k| k.get_string("ImagePath"));
        path.is_ok_and(|p| {
            let file = p.rsplit('\\').next().unwrap_or_default().to_lowercase();
            folders.is_theirs(&p) || DRIVERS.contains(&file.as_str())
        })
    };
    list.keys()
        .into_iter()
        .flatten()
        .filter(theirs)
        .map(Item::Service)
        .collect()
}

/// The text of an `.inf` file, which is UTF-16 or has one byte a character.
fn inf_text(data: &[u8]) -> String {
    match data.strip_prefix(&[0xFF, 0xFE]) {
        Some(wide) => {
            let units: Vec<u16> = wide
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            String::from_utf16_lossy(&units)
        }
        None => String::from_utf8_lossy(data).into_owned(),
    }
}

/// Who an `.inf` file says it is from, and its catalog, which has the name of
/// the original file.
fn inf_provider(text: &str) -> Option<(String, String)> {
    let get = |section: &str, name: &str| {
        let mut inside = false;
        text.lines().find_map(|line| {
            let line = line.split(';').next().unwrap_or_default().trim();
            if let Some(s) = line.strip_prefix('[') {
                inside = s.trim_end_matches(']').eq_ignore_ascii_case(section);
                return None;
            }
            let (key, value) = line.split_once('=').filter(|_| inside)?;
            let found = key.trim().eq_ignore_ascii_case(name);
            found.then(|| value.trim().trim_matches('"').to_owned())
        })
    };
    let provider = get("Version", "Provider")?;
    let provider = match provider.strip_prefix('%').and_then(|p| p.strip_suffix('%')) {
        Some(name) => get("Strings", name)?,
        None => provider,
    };
    let catalog = ["CatalogFile", "CatalogFile.NTamd64", "CatalogFile.NT"]
        .iter()
        .find_map(|n| get("Version", n));
    Some((provider, catalog.unwrap_or_default()))
}

fn drivers(windows: &Path) -> Vec<Item> {
    let mut all = Vec::new();
    for file in fs::read_dir(windows.join("INF"))
        .into_iter()
        .flatten()
        .flatten()
    {
        let inf = file.file_name().to_string_lossy().to_lowercase();
        if !(inf.starts_with("oem") && inf.ends_with(".inf")) {
            continue;
        }
        let Ok(data) = fs::read(file.path()) else {
            continue;
        };
        if let Some((_, catalog)) = inf_provider(&inf_text(&data)).filter(|(p, _)| p == MAKER) {
            let original = catalog.to_lowercase().replace(".cat", ".inf");
            all.push(Item::Driver { inf, original });
        }
    }
    all
}

/// The users who are signed in: only their registry is loaded.
fn users() -> Vec<String> {
    let person = |k: &String| {
        (k.starts_with("S-1-5-21-") || k.starts_with("S-1-12-1-")) && !k.ends_with("_Classes")
    };
    USERS.keys().into_iter().flatten().filter(person).collect()
}

fn registry(folders: &Folders) -> Vec<Item> {
    let machine = |key: String| Item::Key {
        hive: Hive::Machine,
        key,
        settings: false,
    };
    let mut all = Vec::new();
    let mut hives = vec![Hive::Machine];
    hives.extend(users().into_iter().map(Hive::User));
    for hive in &hives {
        for key in [
            format!(r"{VERSION}\Run"),
            r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Run".into(),
        ] {
            let Some(run) = hive.open(&key) else { continue };
            for (name, _) in run.values().into_iter().flatten() {
                if run.get_string(&name).is_ok_and(|c| folders.is_theirs(&c)) {
                    let (hive, key) = (hive.clone(), key.clone());
                    all.push(Item::Value { hive, key, name });
                }
            }
        }
    }
    for classes in CLASSES {
        all.extend(com(folders, classes).into_iter().map(machine));
    }
    if let Ok(list) = LOCAL_MACHINE.open(ADDINS) {
        for id in list.keys().into_iter().flatten() {
            let title = list.open(&id).and_then(|k| k.get_string("Title"));
            if !title.is_ok_and(|t| t.starts_with(MAKER)) {
                continue;
            }
            all.push(machine(format!(r"{ADDINS}\{id}")));
            for hive in &hives {
                let key = format!(r"SOFTWARE\SolidWorks\AddInsStartup\{id}");
                if hive.open(&key).is_some() {
                    all.push(Item::Key {
                        hive: hive.clone(),
                        key,
                        settings: false,
                    });
                }
            }
        }
    }
    for path in [r"SOFTWARE\3Dconnexion", r"SOFTWARE\WOW6432Node\3Dconnexion"] {
        if let Ok(key) = LOCAL_MACHINE.open(path) {
            let home = key.open("3DxWare").and_then(|k| k.get_string(HOME));
            let ours = home.is_ok_and(|h| is_our_home(Path::new(&h)));
            let names = key.keys().into_iter().flatten().collect();
            all.extend(their_keys(path, names, ours).into_iter().map(machine));
        }
    }
    all
}

/// Where applications look for 3DxWare, and find Tidy3DMouse once it is
/// installed (`tidy.toml`).
const HOME: &str = "Home Directory";

fn is_our_home(home: &Path) -> bool {
    // The second one is that of versions up to 0.2.2.
    let ours = ["tidy3dmouse-settings.exe", "rustmouse-settings.exe"];
    home.is_absolute() && ours.iter().any(|f| home.join(f).exists())
}

/// What goes of their key: all of it, unless Tidy3DMouse has written its own
/// values there. Then only what those are not in.
fn their_keys(path: &str, names: Vec<String>, ours: bool) -> Vec<String> {
    if !ours {
        return vec![path.into()];
    }
    let theirs = |n: &String| !["3DxWare", "3DxSoftware"].contains(&n.as_str());
    let names = names.into_iter().filter(theirs);
    names.map(|n| format!(r"{path}\{n}")).collect()
}

/// Their COM classes and type libraries, and what points to those.
fn com(folders: &Folders, classes: &str) -> Vec<String> {
    let mut all = Vec::new();
    let mut ids = HashSet::new();
    let list = |name: &str| {
        let path = format!(r"{classes}\{name}");
        let key = LOCAL_MACHINE.open(&path).ok()?;
        let names: Vec<String> = key.keys().ok()?.collect();
        Some((path, key, names))
    };
    let value = |key: &Key, path: &str| key.open(path).and_then(|k| k.get_string("")).ok();
    if let Some((path, key, names)) = list("CLSID") {
        for id in names {
            let theirs = ["InprocServer32", "LocalServer32"]
                .iter()
                .any(|s| value(&key, &format!(r"{id}\{s}")).is_some_and(|v| folders.is_theirs(&v)));
            if theirs {
                all.push(format!(r"{path}\{id}"));
                ids.insert(id.to_uppercase());
            }
        }
    }
    let mut libraries = HashSet::new();
    if let Some((path, key, names)) = list("TypeLib") {
        for id in names {
            let Ok(library) = key.open(&id) else { continue };
            let versions = library.keys().into_iter().flatten();
            let theirs = versions.into_iter().any(|v| {
                ["win64", "win32"].iter().any(|p| {
                    value(&library, &format!(r"{v}\0\{p}")).is_some_and(|v| folders.is_theirs(&v))
                })
            });
            if theirs {
                all.push(format!(r"{path}\{id}"));
                libraries.insert(id.to_uppercase());
            }
        }
    }
    if libraries.is_empty() && ids.is_empty() {
        return all;
    }
    if let Some((path, key, names)) = list("Interface") {
        for id in names {
            let library = value(&key, &format!(r"{id}\TypeLib"));
            if library.is_some_and(|l| libraries.contains(&l.to_uppercase())) {
                all.push(format!(r"{path}\{id}"));
            }
        }
    }
    // The names of classes: `TDxInput.Device`.
    if let Ok(key) = LOCAL_MACHINE.open(classes) {
        for name in key.keys().into_iter().flatten() {
            let class = value(&key, &format!(r"{name}\CLSID"));
            if class.is_some_and(|c| ids.contains(&c.to_uppercase())) {
                all.push(format!(r"{classes}\{name}"));
            }
        }
    }
    all
}

fn contains(data: &[u8], what: &[u8]) -> bool {
    data.windows(what.len()).any(|w| w == what)
}

/// Whether a certificate is the authority that 3DxNLServer makes for itself.
fn is_their_authority(data: &[u8]) -> bool {
    contains(data, b"3Dconnexion CA (auto-generated)") && contains(data, b"3Dconnexion SAM")
}

fn certificates() -> Vec<Item> {
    const STORE: &str = r"SOFTWARE\Microsoft\SystemCertificates\ROOT\Certificates";
    let Ok(store) = LOCAL_MACHINE.open(STORE) else {
        return Vec::new();
    };
    let theirs = |id: &String| {
        let blob = store.open(id).and_then(|k| k.get_value("Blob"));
        blob.is_ok_and(|b| is_their_authority(&b))
    };
    store
        .keys()
        .into_iter()
        .flatten()
        .filter(theirs)
        .map(Item::Certificate)
        .collect()
}

/// Whether a library is 3Dconnexion's. Tidy3DMouse's have the same names, and
/// name 3Dconnexion's registry keys. But they are made with Rust, whose
/// standard library reads `RUST_BACKTRACE`; theirs are not. (Their
/// `spwini.dll` has no version information to tell it by.)
fn is_their_library(data: &[u8]) -> bool {
    let wide = |t: &str| -> Vec<u8> { t.encode_utf16().flat_map(u16::to_le_bytes).collect() };
    (contains(data, MAKER.as_bytes()) || contains(data, &wide(MAKER)))
        && !contains(data, b"RUST_BACKTRACE")
}

fn files(folders: &Folders) -> Vec<Item> {
    let mut all = Vec::new();
    for folder in ["System32", "SysWOW64"] {
        for name in [
            "siappdll.dll",
            "spwini.dll",
            "TDxNavLib.dll",
            "Launch3DxGUI.cpl",
        ] {
            let file = folders.windows.join(folder).join(name);
            if fs::read(&file).is_ok_and(|d| is_their_library(&d)) {
                all.push(Item::File(file));
            }
        }
    }
    for name in ["3dxkmj.sys", "3dxshim.sys", "3dxhid.sys"] {
        let file = folders.windows.join(r"System32\drivers").join(name);
        if file.exists() {
            all.push(Item::File(file));
        }
    }
    let shortcut = |d: &PathBuf| d.join("3Dconnexion Home.lnk");
    let shortcut = folders.desktop.iter().map(shortcut);
    all.extend(shortcut.filter(|s| s.exists()).map(Item::File));
    let own = folders.programs.iter().chain(&folders.menu);
    let own = own.map(|p| p.join(MAKER));
    // Its program for notifications has a shortcut in a folder of its own.
    let notifications = |m: &PathBuf| m.join("3Dconnexion Notifications");
    let own = own.chain(folders.menu.iter().map(notifications));
    for path in own.filter(|p| p.exists()) {
        all.push(Item::Folder {
            path,
            settings: false,
        });
    }
    all
}

/// Of all users.
fn settings(folders: &Folders) -> Vec<Item> {
    const PROFILES: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\ProfileList";
    let mut places: Vec<PathBuf> = folders.data.iter().cloned().collect();
    if let Ok(profiles) = LOCAL_MACHINE.open(PROFILES) {
        for sid in profiles.keys().into_iter().flatten() {
            let home = profiles
                .open(&sid)
                .and_then(|k| k.get_string("ProfileImagePath"));
            if let Some(home) = home.ok().map(PathBuf::from).filter(|h| h.is_absolute()) {
                places.extend([r"AppData\Roaming", r"AppData\Local"].map(|f| home.join(f)));
            }
        }
    }
    let mut all: Vec<Item> = places
        .into_iter()
        .map(|p| p.join(MAKER))
        .filter(|p| p.exists())
        .map(|path| Item::Folder {
            path,
            settings: true,
        })
        .collect();
    let key = r"SOFTWARE\3Dconnexion";
    for hive in users().into_iter().map(Hive::User) {
        if hive.open(key).is_some() {
            all.push(Item::Key {
                hive,
                key: key.into(),
                settings: true,
            });
        }
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_their_products() {
        assert!(is_product("3Dconnexion 3DxWare 10", MAKER));
        for (name, publisher) in [
            ("3Dconnexion SDK 4", MAKER),
            ("3Dconnexion Helper", "Somebody"),
            ("Tidy3DMouse", "clawntl"),
            ("", ""),
        ] {
            assert!(!is_product(name, publisher), "{name}");
        }
        assert!(is_guid("{61803D1D-2214-4611-9CED-DD7E36BDE125}"));
        for bad in [
            "",
            "{}",
            "{61803D1D-2214-4611-9CED-DD7E36BDE12 }",
            "61803D1D",
        ] {
            assert!(!is_guid(bad), "{bad}");
        }
    }

    #[test]
    fn commands() {
        let (program, args) =
            split(r#""C:\ProgramData\Package Cache\{7}\install.exe"  /uninstall /quiet"#).unwrap();
        assert_eq!(
            program,
            Path::new(r"C:\ProgramData\Package Cache\{7}\install.exe")
        );
        assert_eq!(args, "/uninstall /quiet");
        assert_eq!(
            split("install.exe /quiet"),
            None,
            "not whatever is found first"
        );
        assert_eq!(split(""), None);
    }

    #[test]
    fn paths_in_their_folders() {
        let folders = Folders {
            windows: r"C:\Windows".into(),
            programs: vec![r"C:\Program Files".into()],
            data: None,
            menu: None,
            desktop: None,
        };
        assert!(folders.is_theirs(r#""C:\Program Files\3Dconnexion\3DxWare\a.exe" -quiet"#));
        assert!(folders.is_theirs(r"c:\program files\3dconnexion\a.dll"));
        for other in [
            r"C:\Program Files\3Dconnexion Tools\a.exe",
            r"C:\Program Files\Other\3Dconnexion\a.exe",
            "a.exe",
            "",
        ] {
            assert!(!folders.is_theirs(other), "{other}");
        }
    }

    #[test]
    fn files_outside_their_folder() {
        let name = format!("remove3dx-files-{}", std::process::id());
        let root = std::env::temp_dir().join(name);
        let folders = Folders {
            windows: root.join("Windows"),
            programs: Vec::new(),
            data: None,
            menu: Some(root.join("Programs")),
            desktop: Some(root.join("Desktop")),
        };
        let theirs = [
            r"Windows\System32\Launch3DxGUI.cpl",
            r"Desktop\3Dconnexion Home.lnk",
            r"Programs\3Dconnexion Notifications\3Dconnexion.lnk",
        ];
        for file in theirs.into_iter().chain([r"Desktop\Other.lnk"]) {
            let file = root.join(file);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, MAKER).unwrap();
        }
        let found: Vec<String> = files(&folders).iter().map(Item::to_string).collect();
        fs::remove_dir_all(&root).unwrap();
        let path = |f: &str| root.join(f).display().to_string();
        let expected = [
            format!("file {}", path(theirs[0])),
            format!("file {}", path(theirs[1])),
            format!("folder {}", path(r"Programs\3Dconnexion Notifications")),
        ];
        assert_eq!(found, expected);
    }

    #[test]
    fn our_own_registry_values_stay() {
        let names = || {
            ["3DxSoftware", "3DxViewer10", "3DxWare"]
                .map(String::from)
                .to_vec()
        };
        assert_eq!(their_keys("K", names(), false), ["K"]);
        assert_eq!(their_keys("K", names(), true), [r"K\3DxViewer10"]);

        let home = std::env::temp_dir().join(format!("remove3dx-home-{}", std::process::id()));
        fs::create_dir_all(&home).unwrap();
        let before = is_our_home(&home);
        fs::write(home.join("tidy3dmouse-settings.exe"), "").unwrap();
        let after = is_our_home(&home);
        fs::remove_dir_all(&home).unwrap();
        assert!(!before && after && !is_our_home(Path::new("")));
    }

    #[test]
    fn driver_files() {
        let inf = "; one\r\n[Version]\r\nSignature=\"$WINDOWS NT$\"\r\nProvider = %MFG% ; who\r\n\
            CatalogFile=3dxhid.cat\r\n[Other]\r\nMFG=\"no\"\r\n[Strings]\r\nMFG=\"3Dconnexion\"\r\n";
        let expected = Some((MAKER.to_owned(), "3dxhid.cat".to_owned()));
        assert_eq!(inf_provider(&inf_text(inf.as_bytes())), expected);
        let wide: Vec<u8> = inf.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let wide = [vec![0xFF, 0xFE], wide].concat();
        assert_eq!(inf_provider(&inf_text(&wide)), expected);
        assert_eq!(inf_provider(""), None);
    }

    #[test]
    fn libraries_and_authorities() {
        let wide: Vec<u8> = MAKER.encode_utf16().flat_map(u16::to_le_bytes).collect();
        assert!(is_their_library(&wide) && is_their_library(b"..3Dconnexion.."));
        assert!(!is_their_library(b"3Dconnexion RUST_BACKTRACE") && !is_their_library(b""));
        assert!(
            !is_their_authority(b"3Dconnexion SAM"),
            "not a certificate that others issued"
        );
    }
}
