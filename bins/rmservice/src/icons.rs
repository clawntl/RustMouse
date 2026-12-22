//! Icons for the radial menus, from the application itself: RustMouse ships
//! none of theirs.
//!
//! - What the application sent for its commands when it connected (Onshape,
//!   KiCad): siappdll keeps that in the images file of its process
//!   (`docs/spec/spaceware-ipc.md` §8).
//! - SolidWorks: the toolbar icons in `swStyleBlueu.dll`, by name.
//! - Fusion and OrcaSlicer: files in their installation.
//! - Views, Esc and general commands: drawn here.
//!
//! An icon that is not there leaves the label alone. Names seen in SolidWorks
//! R2027x, Fusion (deployment `dad436f0…`) and OrcaSlicer, 2026-12-22.
//!
//! This is a Windows-API boundary module, so `unsafe` is allowed here; every
//! block states its invariant.

use std::path::{Path, PathBuf};

use rustmouse_appext::{DIRECTORY, image_data};
use rustmouse_hid::VirtualKey;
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
use crate::profile::{Action, Menu, Profile};

/// The menu as it is shown for a process, with its icons. Reads files.
pub fn menu(menu: &Menu, exe: &Path, pid: u32) -> rustmouse_radial::Menu {
    let mut icons = Icons::new(exe, pid);
    rustmouse_radial::Menu {
        title: menu.title.into(),
        items: menu
            .items
            .iter()
            .map(|&(label, action)| rustmouse_radial::Item {
                label: label.into(),
                icon: icons.find(label, action),
            })
            .collect(),
    }
}

/// The icons for items of a menu, for an application that may not be
/// running.
pub fn preview(app: Option<&Profile>, items: &[(String, Option<Action>)]) -> Vec<Option<Vec<u8>>> {
    let exe = app.and_then(|p| installed(p.title)).unwrap_or_default();
    let images = app.and_then(|p| sent_file(p, "images"));
    let mut icons = Icons::from(&exe, images);
    items
        .iter()
        .map(|(label, action)| icons.find(label, (*action)?))
        .collect()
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
    for p in pixels.chunks_exact_mut(4) {
        p.swap(0, 2);
    }
    // Without transparency it is an old one, whose mask is not worth it.
    (lines == side && pixels.chunks_exact(4).any(|p| p[3] != 0)).then_some(pixels)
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

/// Where the icons of one process come from.
struct Icons {
    /// Folder of the executable.
    folder: PathBuf,
    /// The images file.
    sent: Option<String>,
    /// SolidWorks' icons.
    library: Option<Library>,
}

impl Icons {
    fn new(exe: &Path, pid: u32) -> Self {
        Self::from(exe, images_file(pid))
    }

    fn from(exe: &Path, images: Option<PathBuf>) -> Self {
        let folder = exe.parent().unwrap_or(Path::new("")).to_owned();
        let solidworks = exe
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("SLDWORKS.exe"));
        Self {
            sent: images.and_then(|f| std::fs::read_to_string(f).ok()),
            library: solidworks
                .then(|| Library::open(&folder.join("swStyleBlueu.dll")))
                .flatten(),
            folder,
        }
    }

    fn find(&mut self, label: &str, action: Action) -> Option<Vec<u8>> {
        let svg = |s: String| Some(s.into_bytes());
        match action {
            Action::Command(id) => self
                .sent
                .as_deref()
                .and_then(|s| image_data(s, id))
                .or_else(|| self.library.as_ref()?.png(solidworks(id)?))
                .or_else(|| {
                    let path =
                        format!(r"Fusion\UI\FusionUI\Resources\{}\32x32@2x.png", fusion(id)?);
                    std::fs::read(self.folder.join(path)).ok()
                })
                .or_else(|| svg(general(label)?)),
            Action::Key(key) => svg(cube(key)?),
            Action::Keys(_) => {
                let file =
                    |name| std::fs::read(self.folder.join(r"resources\images").join(name)).ok();
                orca(label).and_then(file).or_else(|| svg(general(label)?))
            }
            Action::Settings => svg(general("Settings")?),
            Action::Menu(_) | Action::Nothing => None,
        }
    }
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

/// SolidWorks' name for the icon of a command.
fn solidworks(id: &str) -> Option<&'static str> {
    Some(match id {
        "APP_0" => "STANDARD_OPEN",
        "APP_1" => "STANDARD_NEW",
        "APP_8" => "FEATURES_EXTRUDE_BOSS",
        "APP_9" => "FEATURES_FILLET",
        "APP_10" => "FEATURES_EXTRUDE_CUT",
        "APP_11" => "FEATURES_CHAMFER",
        "APP_13" => "ASSEMBLIES_INSERT_COMPONENTS",
        "APP_18" => "FEATURES_LINEAR_PATTERN",
        "APP_20" => "ASSEMBLIES_MOVE_COMPONENT",
        "APP_24" => "FEATURES_REVOLVED_BOSS_BASE",
        "APP_28" => "DRAWINGS_PROJ_VIEW",
        "APP_33" => "DRAWINGS_AUX_VIEW",
        "APP_34" => "DRAWINGS_SECTION_VIEW",
        "APP_35" => "DRAWINGS_DETAIL_VIEW",
        "APP_37" => "ANNOTATIONS_BALLOON",
        "APP_38" => "LAYOUT_SMART_DIM",
        "APP_39" => "FEATURES_HOLE_WIZARD",
        "APP_43" => "SKETCH_LINE",
        "APP_44" => "SKETCH_CPRPT_ARC",
        "APP_45" => "SKETCH_SKETCH",
        "APP_46" => "SKETCH_CIRCLE",
        "APP_49" => "SKETCH_CENTERLINE",
        "APP_58" => "ANNOTATIONS_GEO_TOLERANCE",
        "APP_72" => "SKETCH_POINT",
        "APP_77" => "DRAWINGS_MODEL_VIEW",
        "APP_79" => "SKETCH_CORNER_RECT",
        "APP_83" => "FEATURES_MIRROR",
        "APP_90" => "ASSEMBLIES_MATE",
        "APP_95" => "ANNOTATIONS_CENTERMARK",
        "APP_110" => "DRAWINGS_BREAK",
        "APP_112" => "ANNOTATIONS_SURFACE_FINISH",
        "APP_119" => "ASSEMBLIES_EDIT_COMPONENT",
        "APP_121" => "ANNOTATIONS_CALLOUT",
        "APP_131" => "ANNOTATIONS_WELD_SYMBOL",
        "APP_305" => "SKETCH_POLYGON",
        "APP_328" => "DRAWINGS_BROKEN_OUT_SECTION",
        "APP_425" => "ANNOTATIONS_CENTERLINE",
        "APP_554" => "SKETCH_PLANE",
        "APP_587" => "STANDARD_REDO",
        "APP_619" => "STANDARD_FULL_SCREEN",
        "APP_620" => "STANDARD_SAVEAS",
        "APP_656" => "STANDARD_UNDO",
        "APP_1638" => "ASSEMBLIES_MIRROR_COMPONENTS",
        "APP_1941" => "ASSEMBLIES_LINEAR_COMP_PATTERN",
        "APP_1942" => "ASSEMBLIES_CIRCULAR_COMPONENT_PATTERN",
        "APP_2142" => "ASSEMBLIES_MOTION_STUDY",
        _ => return None,
    })
}

/// Fusion's folder for the icon of a command.
fn fusion(id: &str) -> Option<&'static str> {
    Some(match id {
        "Extrude" => r"solid\extrude",
        "Revolve" => r"solid\revolve",
        "FusionHoleCommand" => r"solid\hole",
        "PatternRectangular" => r"pattern\pattern_rectangular",
        _ => return None,
    })
}

/// OrcaSlicer's file for an item of its menu.
fn orca(label: &str) -> Option<&'static str> {
    Some(match label {
        "Scale" => "toolbar_scale.svg",
        "Rotate" => "toolbar_rotate.svg",
        "Move" => "toolbar_move.svg",
        "Lay on Face" => "toolbar_flatten.svg",
        "Support Painting" => "toolbar_support.svg",
        "Undo" => "menu_undo.svg",
        "Redo" => "menu_redo.svg",
        _ => return None,
    })
}

/// A cube with the side that a view shows.
fn cube(key: VirtualKey) -> Option<String> {
    const TOP: &str = "12,2 21,7 12,12 3,7";
    const LEFT: &str = "3,7 12,12 12,22 3,17";
    const RIGHT: &str = "12,12 21,7 21,17 12,22";
    // The far sides, seen through the cube.
    const FAR_LEFT: &str = "12,2 12,12 3,17 3,7";
    const FAR_RIGHT: &str = "12,2 21,7 21,17 12,12";
    const FAR_BOTTOM: &str = "3,17 12,12 21,17 12,22";
    const NEAR_EDGES: &str = "M3 7 12 12 21 7M12 12V22";
    const FAR_EDGES: &str = "M3 17 12 12 21 17M12 12V2";
    let (sides, edges): (&[_], _) = match key {
        VirtualKey::Top => (&[TOP], NEAR_EDGES),
        VirtualKey::Front => (&[LEFT], NEAR_EDGES),
        VirtualKey::Right => (&[RIGHT], NEAR_EDGES),
        VirtualKey::Bottom => (&[FAR_BOTTOM], FAR_EDGES),
        VirtualKey::Left => (&[FAR_LEFT], FAR_EDGES),
        VirtualKey::Back => (&[FAR_RIGHT], FAR_EDGES),
        VirtualKey::Iso1 => (&[TOP, LEFT, RIGHT], NEAR_EDGES),
        VirtualKey::Iso2 => (&[FAR_BOTTOM, FAR_LEFT, FAR_RIGHT], FAR_EDGES),
        _ => return None,
    };
    let sides: String = sides
        .iter()
        .zip(["#3d8bd9", "#6aaae6", "#2a6cb0"])
        .map(|(points, fill)| format!(r#"<polygon points="{points}" fill="{fill}"/>"#))
        .collect();
    Some(drawing(&format!(
        r#"{sides}<path d="M12 2 21 7V17L12 22 3 17V7Z{edges}"/>"#
    )))
}

/// Icons for what no application has one of.
fn general(label: &str) -> Option<String> {
    let path = match label {
        "Esc" => "M12 3a9 9 0 1 0 0 18 9 9 0 1 0 0-18ZM8.5 8.5l7 7M15.5 8.5l-7 7",
        "Copy" => "M9 9H20V20H9ZM5 15H4V4H15V5",
        "Paste" => "M8 5H5V21H19V5H16M8 3H16V7H8ZM9 12H15M9 16H15",
        "Cut" => {
            "M6 15a3 3 0 1 0 0 6 3 3 0 1 0 0-6ZM18 15a3 3 0 1 0 0 6 3 3 0 1 0 0-6ZM16.3 15.5 7 3M7.7 15.5 17 3"
        }
        "Undo" => "M8 4 3 9l5 5M3 9H15a5.5 5.5 0 0 1 0 11H9",
        "Redo" => "M16 4l5 5-5 5M21 9H9a5.5 5.5 0 0 0 0 11h6",
        "Save" => "M4 4H16L20 8V20H4ZM8 4V9H15V4M7 20V13H17V20",
        "Select All" => {
            "M4 7V4H7M10.5 4h3M17 4h3V7M20 10.5v3M20 17v3H17M13.5 20h-3M7 20H4V17M4 13.5v-3M8 8H16V16H8Z"
        }
        "Slice Plate" => "M12 3 21 8 12 13 3 8ZM3 12l9 5 9-5M3 16l9 5 9-5",
        // Onshape sends no icons for these two.
        "Force" => "M4 20H20M12 3V16M7.5 11.5 12 16l4.5-4.5",
        "Moment" => "M5 16a8 8 0 1 1 14 0M19 16l1-5M19 16l-5-1.5M12 12v.1",
        "Settings" => {
            "M4 7H13M17 7H20M4 17H7M11 17H20M15 5a2 2 0 1 0 0 4 2 2 0 1 0 0-4ZM9 15a2 2 0 1 0 0 4 2 2 0 1 0 0-4Z"
        }
        "Find" => "M10.5 4a6.5 6.5 0 1 0 0 13 6.5 6.5 0 1 0 0-13ZM15.5 15.5 21 21",
        _ => return None,
    };
    Some(drawing(&format!(r#"<path d="{path}"/>"#)))
}

fn drawing(content: &str) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" width="24" height="24" fill="none" stroke="#333" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round">{content}</svg>"##
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile;

    /// Items typed or shared by applications have an icon that can be drawn,
    /// and every SolidWorks and Fusion command has a name.
    #[test]
    fn every_item_has_an_icon() {
        for (app, menu) in profile::menus() {
            for &(label, action) in menu.items {
                let own = match action {
                    Action::Key(key) => cube(key),
                    Action::Keys(_) | Action::Settings => general(label),
                    _ => None,
                };
                let found = match action {
                    Action::Command(id) => match app {
                        "SLDWORKS.EXE" => solidworks(id).is_some(),
                        "Fusion360.exe" => fusion(id).is_some(),
                        // They send theirs.
                        _ => true,
                    },
                    Action::Keys(_) if app == "orca-slicer.exe" => {
                        own.is_some() || orca(label).is_some()
                    }
                    _ => own.is_some(),
                };
                assert!(found, "{app}: {label}");
                if let Some(svg) = own {
                    let icon = rustmouse_radial::icon::draw(svg.as_bytes(), 32, false);
                    let drawn = icon.expect(label).iter().any(|&b| b != 0);
                    assert!(drawn, "{label}");
                }
            }
        }
    }
}
