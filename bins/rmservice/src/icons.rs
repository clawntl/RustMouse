//! Icons for the radial menus, mostly from the application itself: RustMouse
//! ships none of theirs.
//!
//! An icon has a name:
//!
//! - `own:<name>`: drawn for RustMouse ([`crate::drawings`]).
//! - `sent:<command>`: what the application sent for a command when it
//!   connected (Onshape, KiCad). siappdll keeps that in the images file of its
//!   process (`docs/spec/spaceware-ipc.md` §8).
//! - `app:<name>`: a file of the application's installation. SolidWorks: the
//!   toolbar icons in `swStyleBlueu.dll`. KiCad: `images.tar.gz`. Fusion: the
//!   folders of its toolbar icons. OrcaSlicer: its images.
//!
//! An icon that is not there leaves the label alone. Seen in SolidWorks
//! R2027x, KiCad 10.0, Fusion (deployment `dad436f0…`) and OrcaSlicer 2.5.3,
//! 2026-12-22.
//!
//! This is a Windows-API boundary module, so `unsafe` is allowed here; every
//! block states its invariant.

use std::cell::OnceCell;
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use rustmouse_appext::{DIRECTORY, image_data};
use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
use windows_sys::Win32::Graphics::Gdi::{
    BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits, ReleaseDC,
};
use windows_sys::Win32::System::LibraryLoader::{
    FindResourceW, LOAD_LIBRARY_AS_DATAFILE, LOAD_LIBRARY_AS_IMAGE_RESOURCE, LoadLibraryExW,
    LoadResource, LockResource, SizeofResource,
};
use windows_sys::Win32::System::Registry::{
    HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    DestroyIcon, GetIconInfo, ICONINFO, PrivateExtractIconsW,
};

use crate::commands::sent_file;
use crate::profile::{self, Action, Click, Menu, Motion, Profile};
use crate::settings::Does;
use crate::{drawings, tables};

/// The menu as it is shown for a process, with its icons. Reads files.
pub fn menu(menu: &Menu, exe: &Path, pid: u32) -> rustmouse_radial::Menu {
    let icons = Icons::of_process(exe, pid);
    let shown = |(i, &(label, action)): (usize, &(&str, Action))| {
        let chosen = menu.icons.get(i).copied().flatten();
        rustmouse_radial::Item {
            label: label.into(),
            icon: chosen
                .and_then(|name| icons.named(name))
                .or_else(|| icons.named(&icons.name_for(label, &action.into())?)),
        }
    };
    rustmouse_radial::Menu {
        title: menu.title.into(),
        items: menu.items.iter().enumerate().map(shown).collect(),
    }
}

/// The icon of an application's program, by its name in the settings: `size`
/// squared pixels, RGBA, not premultiplied.
pub fn application(name: &str, size: u32) -> Option<Vec<u8>> {
    let path = installed(name).or_else(|| registered(name))?;
    let own = (name == "SolidWorks").then(|| yearless(&path, size));
    own.flatten().or_else(|| of_file(&path, 0, size))
}

/// SolidWorks' icon without the year that its program's has: that of its
/// shortcut in the 3DEXPERIENCE edition, or else of its exit program. Seen in
/// R2027x.
fn yearless(exe: &Path, size: u32) -> Option<Vec<u8>> {
    let folder = exe.parent()?;
    let shortcut = r"win_b64\resources\graphic\icons\SWXCSWK_AP_Shortcut.ico";
    let shortcut = folder.parent()?.join(shortcut);
    of_file(&shortcut, 0, size).or_else(|| {
        let mut languages = std::fs::read_dir(folder.join("lang")).ok()?.flatten();
        // By its resource ID.
        languages.find_map(|l| of_file(&l.path().join("sldexitappresu.dll"), -128, size))
    })
}

/// An icon of a program, a library or an icon file, by its index or its
/// negative resource ID: `size` squared pixels, RGBA, not premultiplied.
pub fn of_file(path: &Path, index: i32, size: u32) -> Option<Vec<u8>> {
    let path = wide(path.to_str()?);
    // The function reads exactly this many characters.
    let mut file = [0; 260];
    file.get_mut(..path.len())?.copy_from_slice(&path);
    let side = i32::try_from(size).ok()?;
    let mut icon = std::ptr::null_mut();
    // SAFETY: `file` ends with a zero, and one icon is asked for and written.
    let count = unsafe {
        let id = std::ptr::null_mut();
        PrivateExtractIconsW(file.as_ptr(), index, side, side, &mut icon, id, 1, 0)
    };
    if count != 1 || icon.is_null() {
        return None;
    }
    let mut pixels = vec![0u8; size as usize * size as usize * 4];
    // SAFETY: all-zero is valid for both, plain data with null handles.
    let (mut parts, mut info): (ICONINFO, BITMAPINFO) = unsafe { std::mem::zeroed() };
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32,
        biWidth: side,
        // From the top down.
        biHeight: -side,
        biPlanes: 1,
        biBitCount: 32,
        ..info.bmiHeader
    };
    // SAFETY: `icon` is valid until it is destroyed; its bitmaps are ours to
    // delete, once each; `pixels` has room for `size` lines of the format in
    // `info`, which has no colour table.
    let lines = unsafe {
        let mut lines = 0;
        if GetIconInfo(icon, &mut parts) != 0 {
            let dc = GetDC(std::ptr::null_mut());
            let to = pixels.as_mut_ptr().cast();
            if !parts.hbmColor.is_null() {
                lines = GetDIBits(dc, parts.hbmColor, 0, size, to, &mut info, DIB_RGB_COLORS);
                DeleteObject(parts.hbmColor);
            }
            DeleteObject(parts.hbmMask);
            ReleaseDC(std::ptr::null_mut(), dc);
        }
        DestroyIcon(icon);
        lines
    };
    for p in pixels.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
    }
    // Without transparency it is an old one, whose mask is not worth it.
    (lines == side && pixels.as_chunks::<4>().0.iter().any(|p| p[3] != 0)).then_some(pixels)
}

/// Where a program is, if its installer has told Windows.
fn registered(name: &str) -> Option<PathBuf> {
    if !name.ends_with(".exe") {
        return None;
    }
    let key = wide(&format!(
        r"Software\Microsoft\Windows\CurrentVersion\App Paths\{name}"
    ));
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .find_map(|root| {
            let mut text = [0u16; 260];
            let mut size = size_of_val(&text) as u32;
            // SAFETY: `key` ends with a zero, and `size` is the size of
            // `text` in bytes.
            let error = unsafe {
                let (value, kind) = (std::ptr::null(), std::ptr::null_mut());
                let to = text.as_mut_ptr().cast();
                RegGetValueW(
                    root,
                    key.as_ptr(),
                    value,
                    RRF_RT_REG_SZ,
                    kind,
                    to,
                    &mut size,
                )
            };
            let length = text.iter().position(|&c| c == 0)?;
            let path = String::from_utf16(&text[..length]).ok()?;
            let path = PathBuf::from(path.trim_matches('"'));
            (error == 0 && path.exists()).then_some(path)
        })
}

/// Where an application is installed, if it is one whose files have icons.
fn installed(title: &str) -> Option<PathBuf> {
    let folder = |name| std::env::var_os(name).map(PathBuf::from);
    let programs = folder("ProgramFiles")?;
    let inside = |folder: PathBuf| -> Vec<PathBuf> {
        let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
        entries.map(|e| e.path()).collect()
    };
    let found = match title {
        "KiCad" => {
            let mut versions = inside(programs.join("KiCad"));
            // The newest.
            versions.sort();
            versions
                .into_iter()
                .rev()
                .map(|f| f.join(r"bin\kicad.exe"))
                .collect()
        }
        "OrcaSlicer" => vec![programs.join(r"OrcaSlicer\orca-slicer.exe")],
        "SolidCraft" => vec![programs.join(r"SolidCraft\solidcraft.exe")],
        "Fusion" => inside(folder("LOCALAPPDATA")?.join(r"Autodesk\webdeploy\production"))
            .into_iter()
            .map(|f| f.join("Fusion360.exe"))
            .collect(),
        "SolidWorks" => ["SOLIDWORKS Corp", "Dassault Systemes"]
            .into_iter()
            .flat_map(|maker| {
                let maker = programs.join(maker);
                let versions = inside(maker.clone());
                versions.into_iter().chain([maker])
            })
            .map(|f| f.join(r"SOLIDWORKS\SLDWORKS.exe"))
            .collect(),
        _ => Vec::new(),
    };
    found.into_iter().find(|f| f.exists())
}

/// Where the icons of one application come from.
pub struct Icons {
    app: Option<&'static Profile>,
    /// Folder of the executable.
    folder: PathBuf,
    /// The images file.
    sent: Option<String>,
    /// SolidWorks' icons, once one was asked for.
    library: OnceCell<Option<Library>>,
}

impl Icons {
    /// Of an application that may not be running, or of none.
    pub fn of(app: Option<&'static Profile>) -> Self {
        let exe = app.and_then(|p| installed(p.title)).unwrap_or_default();
        Self::from(app, &exe, None)
    }

    fn of_process(exe: &Path, pid: u32) -> Self {
        let name = exe.file_name().unwrap_or_default().to_string_lossy();
        // Pages connect through the bridge, which is in this process.
        let page = pid == std::process::id();
        let app = profile::find(if page { "Onshape" } else { &name }, "");
        Self::from(app, exe, images_file(pid))
    }

    fn from(app: Option<&'static Profile>, exe: &Path, images: Option<PathBuf>) -> Self {
        let images = images.or_else(|| sent_file(app?, "images"));
        Self {
            app,
            folder: exe.parent().unwrap_or(Path::new("")).to_owned(),
            sent: images.and_then(|f| std::fs::read_to_string(f).ok()),
            library: OnceCell::new(),
        }
    }

    /// The file of an icon, SVG or PNG.
    pub fn named(&self, name: &str) -> Option<Vec<u8>> {
        if let Some(file) = own(name) {
            return Some(file);
        }
        let (kind, name) = name.split_once(':')?;
        match kind {
            "sent" => image_data(self.sent.as_deref()?, name),
            // Inside the application's folder only.
            "app" if !name.contains("..") && !name.contains(':') => self.of_app(name),
            _ => None,
        }
    }

    fn of_app(&self, name: &str) -> Option<Vec<u8>> {
        match self.app?.title {
            "SolidWorks" => {
                let open = || Library::open(&self.folder.join("swStyleBlueu.dll"));
                self.library.get_or_init(open).as_ref()?.png(name)
            }
            "KiCad" => kicad(&self.folder).get(name).cloned(),
            "Fusion" => {
                let folder = self.folder.join(FUSION).join(name);
                std::fs::read(folder.join(FUSION_FILE)).ok()
            }
            "OrcaSlicer" => {
                let file = self.folder.join(ORCASLICER).join(format!("{name}.svg"));
                std::fs::read(file).ok()
            }
            _ => None,
        }
    }

    /// The name of an action's own icon.
    pub fn name_for(&self, label: &str, does: &Does) -> Option<String> {
        let own = |name: &str| Some(format!("own:{name}"));
        let titled = || own(drawings::titled(label)?);
        match does {
            Does::Command(id) => {
                let sent = self.sent.as_deref();
                if sent.is_some_and(|s| image_data(s, id).is_some()) {
                    return Some(format!("sent:{id}"));
                }
                let mut all = tables::of(self.app.map_or("", |p| p.title))
                    .chain(tables::entries(tables::EVERYWHERE));
                let entry = all.find(|e| e.id == id && !e.icon.is_empty());
                entry.map(|e| e.icon.into()).or_else(titled)
            }
            Does::Keys(_) => titled().or_else(|| own("keyboard")),
            does => simple(does),
        }
    }

    /// The names of all icons of the application, to choose from.
    pub fn offered(&self) -> Vec<String> {
        let app = |name: String| format!("app:{name}");
        let mut all: Vec<String> = match self.app.map(|p| p.title) {
            Some("KiCad") => kicad(&self.folder).keys().cloned().map(app).collect(),
            Some("Fusion") => {
                let mut found = Vec::new();
                folders(&self.folder.join(FUSION), "", &mut found);
                found.into_iter().map(app).collect()
            }
            Some("OrcaSlicer") => {
                let files = std::fs::read_dir(self.folder.join(ORCASLICER));
                let names = files.into_iter().flatten().flatten().filter_map(|f| {
                    let name = f.file_name().into_string().ok()?;
                    let name = name.strip_suffix(".svg")?;
                    // The tools and menus; the rest are parts of its window.
                    let tool = ["toolbar_", "menu_", "design_", "align_"]
                        .iter()
                        .any(|start| name.starts_with(start));
                    let other = ["_dark", "_hover", "_disable"]
                        .iter()
                        .any(|end| name.ends_with(end));
                    (tool && !other).then(|| app(name.into()))
                });
                names.collect()
            }
            Some("SolidWorks") => {
                let icons = tables::of("SolidWorks").map(|e| e.icon.to_owned());
                icons.filter(|i| !i.is_empty()).collect()
            }
            _ => Vec::new(),
        };
        let sent = self.sent.as_deref().unwrap_or_default();
        let ids = sent.split("<AppCmdID>").skip(1);
        all.extend(ids.filter_map(|s| Some(format!("sent:{}", s.split_once('<')?.0))));
        all.sort();
        all.dedup();
        all
    }
}

/// The name of an icon for people.
pub fn title(name: &str) -> String {
    let (kind, name) = name.split_once(':').unwrap_or(("", name));
    if let ("own", Some((_, title))) = (kind, drawings::all().find(|d| d.0 == name)) {
        return title.into();
    }
    let mut title = String::new();
    for part in name.split(['_', '/', '-', '.']).filter(|p| !p.is_empty()) {
        let word = match part.chars().any(char::is_lowercase) {
            true => part.to_owned(),
            false => part.to_lowercase(),
        };
        if title.is_empty() {
            let mut letters = word.chars();
            title.extend(letters.next().into_iter().flat_map(char::to_uppercase));
            title.push_str(letters.as_str());
        } else {
            title.push(' ');
            title.push_str(&word);
        }
    }
    title
}

/// Fusion's toolbar icons: a folder for each, with this file in it.
const FUSION: &str = r"Fusion\UI\FusionUI\Resources";
const FUSION_FILE: &str = "32x32@2x.png";
const ORCASLICER: &str = r"resources\images";

/// The folders with an icon of Fusion, inside `folder`.
fn folders(folder: &Path, name: &str, found: &mut Vec<String>) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        let Ok(part) = entry.file_name().into_string() else {
            continue;
        };
        if path.is_dir() {
            let name = match name {
                "" => part,
                name => format!("{name}/{part}"),
            };
            if path.join(FUSION_FILE).exists() {
                found.push(name.clone());
            }
            folders(&path, &name, found);
        }
    }
}

/// KiCad's icons by name, from the archive next to its program folder. Read
/// once: they are about a megabyte.
fn kicad(programs: &Path) -> &'static HashMap<String, Vec<u8>> {
    static ALL: OnceLock<HashMap<String, Vec<u8>>> = OnceLock::new();
    ALL.get_or_init(|| {
        let archive = programs.join(r"..\share\kicad\resources\images.tar.gz");
        let mut tar = Vec::new();
        // KiCad 10.0's has 15 megabytes; what follows a limit is left out.
        let read = std::fs::File::open(archive).and_then(|f| {
            let f = flate2::read::GzDecoder::new(std::io::BufReader::new(f));
            f.take(100 << 20).read_to_end(&mut tar)
        });
        if let Err(e) = read {
            tracing::warn!(%e, "KiCad's icons");
        }
        unpack(&tar)
            .filter_map(|(path, file)| {
                let name = path.rsplit('/').next()?.strip_suffix("_64.png")?;
                (!name.ends_with("_dark")).then(|| (name.to_owned(), file.to_vec()))
            })
            .collect()
    })
}

/// The files in a tar archive with short names (POSIX ustar).
fn unpack(mut tar: &[u8]) -> impl Iterator<Item = (&str, &[u8])> {
    const BLOCK: usize = 512;
    let text = |field: &'static std::ops::Range<usize>, header: &[u8]| {
        let field = &header[field.clone()];
        field.iter().position(|&b| b == 0).unwrap_or(field.len())
    };
    std::iter::from_fn(move || {
        let (header, rest) = tar.split_at_checked(BLOCK)?;
        let name = std::str::from_utf8(&header[..text(&(0..100), header)]).ok()?;
        let size = &header[124..][..text(&(124..136), header)];
        let size = std::str::from_utf8(size).ok()?.trim();
        // Two empty blocks end the archive.
        let size = usize::from_str_radix(size, 8).ok()?;
        let file = rest.get(..size)?;
        tar = rest.get(size.next_multiple_of(BLOCK)..).unwrap_or_default();
        Some((name, file))
    })
}

/// The newest images file of a process. It has one for each connection, with
/// the same commands.
fn images_file(pid: u32) -> Option<PathBuf> {
    let folder = Path::new(&std::env::var_os("LOCALAPPDATA")?).join(DIRECTORY);
    let start = format!("{pid}.");
    std::fs::read_dir(folder)
        .ok()?
        .flatten()
        .filter(|f| {
            let name = f.file_name();
            let name = name.to_string_lossy();
            name.starts_with(&start) && name.ends_with(".images.xml")
        })
        .max_by_key(|f| f.metadata().and_then(|m| m.modified()).ok())
        .map(|f| f.path())
}

/// A DLL opened for its resources only; none of its code runs.
struct Library(HMODULE);

impl Library {
    fn open(path: &Path) -> Option<Self> {
        let flags = LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE;
        // SAFETY: a NUL-terminated path.
        let h = unsafe {
            LoadLibraryExW(
                wide(&path.to_string_lossy()).as_ptr(),
                std::ptr::null_mut(),
                flags,
            )
        };
        (!h.is_null()).then_some(Self(h))
    }

    /// The 64-pixel version of a `PNG` resource.
    fn png(&self, name: &str) -> Option<Vec<u8>> {
        let (name, kind) = (wide(&format!("PNG_{name}_64")), wide("PNG"));
        // SAFETY: the module is open and the names are NUL-terminated. The
        // resource stays mapped while it is, and is copied here.
        unsafe {
            let found = FindResourceW(self.0, name.as_ptr(), kind.as_ptr());
            if found.is_null() {
                return None;
            }
            let data = LockResource(LoadResource(self.0, found));
            if data.is_null() {
                return None;
            }
            let len = SizeofResource(self.0, found) as usize;
            Some(std::slice::from_raw_parts(data.cast::<u8>(), len).to_vec())
        }
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: opened in `open`, closed once.
        unsafe { FreeLibrary(self.0) };
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// The drawing for a view, by the name of its key.
fn view(key: &str) -> Option<&'static str> {
    Some(match key {
        "Top" => "top",
        "Front" => "front",
        "Right" => "right",
        "Bottom" => "bottom",
        "Left" => "left",
        "Back" => "back",
        "Iso1" => "iso",
        "Iso2" => "iso-2",
        "Fit" => "full-screen",
        "RollCw" => "rotate-right",
        "RollCcw" => "rotate-left",
        _ => return None,
    })
}

/// The name of the icon of an action that is the same in every application.
pub fn simple(does: &Does) -> Option<String> {
    let own = |name: &str| Some(format!("own:{name}"));
    match does {
        Does::Button(key) => own(view(key)?),
        Does::Text(_) => own("text"),
        Does::Open(target) if target.contains("://") => own("globe"),
        Does::Open(_) => own("open"),
        Does::Click(click) => own(match click {
            Click::Left => "mouse-left",
            Click::Double => "mouse",
            Click::Right => "mouse-right",
            Click::Middle => "mouse-middle",
        }),
        Does::Motion(motion) => own(match motion {
            Motion::Turn => "lock-turn",
            Motion::Move => "lock-move",
            Motion::Dominant => "one-way",
            Motion::Faster => "faster",
            Motion::Slower => "slower",
        }),
        Does::Settings => own("settings"),
        Does::Menu(_) => own("circular-pattern"),
        Does::Keys(_) => own("keyboard"),
        Does::Command(_) | Does::Nothing => None,
    }
}

/// One of our own icons.
pub fn own(name: &str) -> Option<Vec<u8>> {
    drawings::named(name.strip_prefix("own:")?).map(String::into_bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every built-in item has an icon, also when the application was never
    /// connected.
    #[test]
    fn every_item_has_an_icon() {
        for (app, menu) in profile::menus() {
            let mut icons = Icons::from(profile::find(app, ""), Path::new(""), None);
            icons.sent = None;
            for &(label, action) in menu.items {
                let name = icons.name_for(label, &action.into());
                let name = name.unwrap_or_else(|| panic!("{app}: {label}"));
                if name.starts_with("own:") {
                    assert!(icons.named(&name).is_some(), "{app}: {label}: {name}");
                }
            }
        }
    }

    /// The icons in the lists are in the applications that are installed
    /// here, if any.
    #[test]
    fn icons_of_installed_applications() {
        for app in &profile::PROFILES {
            if installed(app.title).is_none() {
                continue;
            }
            let icons = Icons::of(Some(app));
            let missing: Vec<_> = tables::of(app.title)
                .filter(|e| !e.icon.is_empty() && icons.named(e.icon).is_none())
                .map(|e| e.icon)
                .collect();
            // Another version may have fewer.
            let all = tables::of(app.title).count();
            assert!(missing.len() * 10 < all, "{}: {missing:?}", app.title);
            // SolidCraft has its icons inside the program.
            let none = app.title == "SolidCraft";
            assert!(none || icons.offered().len() > 20, "{}", app.title);
        }
    }

    #[test]
    fn names() {
        assert_eq!(title("own:select-all"), "Select All");
        assert_eq!(title("app:FEATURES_EXTRUDE_BOSS"), "Features extrude boss");
        assert_eq!(title("app:solid/primitive_box"), "Solid primitive box");
        let icons = Icons::of(None);
        for bad in ["", "own", "own:nothing", r"app:..\x", "other:x", "sent:x"] {
            assert_eq!(icons.named(bad), None, "{bad}");
        }
    }

    #[test]
    fn archives() {
        let mut tar = Vec::new();
        for (name, file) in [("./a_64.png", &b"one"[..]), ("b", &[7; 600])] {
            let mut header = [0; 512];
            header[..name.len()].copy_from_slice(name.as_bytes());
            let size = format!("{:011o}", file.len());
            header[124..135].copy_from_slice(size.as_bytes());
            tar.extend(header);
            tar.extend(file);
            tar.resize(tar.len().next_multiple_of(512), 0);
        }
        tar.extend([0; 1024]);
        let files: Vec<_> = unpack(&tar).collect();
        assert_eq!(files, [("./a_64.png", &b"one"[..]), ("b", &[7; 600])]);
        // Cut off in the second file.
        assert_eq!(unpack(&tar[..1700]).count(), 1);
    }
}
