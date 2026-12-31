//! What the window needs from Windows: the programs that
//! run, a file dialog, and the device: its light, movements and keys.
//!
//! This is a Windows-API boundary module, so `unsafe` is allowed here; every
//! block states its invariant.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use eframe::egui::ColorImage;
use rmservice::icons;
use rmservice::profile::{PROFILES, Profile};
use rmservice::settings::{self, Light, Program, Settings};
use tidy3dmouse_hid::{Decoder, button_to_vkey};
use tidy3dmouse_siapp::{Connection, Event};
use windows_sys::Win32::Foundation::{CloseHandle, HWND, LPARAM};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
use windows_sys::Win32::Storage::FileSystem::{
    GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows_sys::Win32::UI::Controls::Dialogs::{
    GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_HIDEREADONLY, OFN_NOCHANGEDIR, OPENFILENAMEW,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, EnumWindows, GW_OWNER, GWL_EXSTYLE, GetMessageW, GetWindow,
    GetWindowLongW, GetWindowTextLengthW, GetWindowThreadProcessId, HWND_MESSAGE, IsWindowVisible,
    MSG, SetTimer, WM_TIMER, WS_EX_TOOLWINDOW,
};
use windows_sys::core::BOOL;

use crate::news::{News, Teller, title};

/// What device keys do can be set up here.
pub const KEYS: bool = true;
/// The window can look for new versions and install them.
pub const UPDATES: bool = true;
/// The card for what follows.
pub const DESKTOP: &str = "Windows and browsers";
/// The switch for starting when the user signs in, and why.
pub const START: &str = "Start with Windows";
pub const START_HINT: &str = "Most applications only find the device while Tidy3DMouse runs";
/// What setting up web pages needs, and what to say if it fails.
pub const WEB_HINT: &str = "Needs a certificate for this computer. Windows asks you to allow it";
pub const WEB_FAILED: &str = "Web pages are not set up: Windows did not add the certificate";
/// What the browser needs besides that: a name, a hint and a page.
pub const SCRIPT: Option<(&str, &str, &str)> = None;
/// The options for a server that stays.
pub const STAY: &[&str] = &["--stay"];
pub use rmservice::startup::{installed as installed_server, run_server, web_is_set_up};
/// What the look "System" follows.
pub const FOLLOWS: &str = "System follows the setting of Windows";
/// What the light can be, for people.
pub const LIGHTS: [(Light, &str); 3] = [
    (Light::Applications, "Automatic"),
    (Light::On, "On"),
    (Light::Off, "Off"),
];
/// What the first of them does.
pub const LIGHT: &str = "Automatic keeps it on, unless an application turns it off";
/// How to choose another application.
pub const CHOOSE: &str = "Choose a running program, or browse for one.";
/// If there is none.
pub const NONE: &str = "No other programs with a window";

/// The applications that Tidy3DMouse knows.
pub fn known() -> Vec<&'static str> {
    PROFILES.iter().map(|p| p.title).collect()
}

/// Those of them that can be used here: Onshape once web pages are set up.
pub fn installed() -> Vec<&'static str> {
    let is = |p: &&Profile| match p.title {
        "Onshape" => web_is_set_up(),
        _ => icons::is_installed(p),
    };
    PROFILES.iter().filter(is).map(|p| p.title).collect()
}

/// The name that a program has in the settings.
pub fn app_name(program: &str) -> String {
    settings::app_name(program, "")
}

/// The icon of an application, whose program may be known.
pub fn app_icon(name: &str, path: Option<&Path>, size: u32) -> Option<ColorImage> {
    let of_file = |p| icons::of_file(p, 0, size);
    let rgba = path
        .and_then(of_file)
        .or_else(|| icons::application(name, size))?;
    Some(ColorImage::from_rgba_unmultiplied(
        [size as usize; 2],
        &rgba,
    ))
}

/// Tells the server about changed settings. It reads the file itself here.
pub struct Told;

impl Told {
    pub fn new() -> Self {
        Self
    }

    pub fn tell(&mut self, _: &Settings) {}

    pub fn error(&self) -> Option<String> {
        None
    }
}

/// What to do once when the window opens.
pub fn opened(_: &eframe::egui::Context) {}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The programs that have a window in the taskbar, by name.
pub fn programs() -> Vec<Program> {
    let mut windows: Vec<HWND> = Vec::new();
    // SAFETY: `add` gets the address of `windows`, which outlives the call.
    unsafe { EnumWindows(Some(add), &raw mut windows as LPARAM) };
    let mut paths: Vec<PathBuf> = windows
        .into_iter()
        .filter(|&w| in_taskbar(w))
        .filter_map(program_of)
        .collect();
    paths.sort();
    paths.dedup();
    let mut programs: Vec<_> = paths.into_iter().map(program).collect();
    programs.sort_by_key(|p| p.name.to_lowercase());
    programs
}

unsafe extern "system" fn add(window: HWND, list: LPARAM) -> BOOL {
    // SAFETY: `list` is the address that `programs` passes on, and nothing
    // else uses the list during the call.
    unsafe { (*(list as *mut Vec<HWND>)).push(window) };
    1
}

fn in_taskbar(window: HWND) -> bool {
    let mut cloaked = 0u32;
    // SAFETY: the calls take any window handle, also of a window closed
    // meanwhile; the attribute is a u32, which `cloaked` has room for.
    unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED as u32,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        );
        IsWindowVisible(window) != 0
            && cloaked == 0
            && GetWindow(window, GW_OWNER).is_null()
            && GetWindowTextLengthW(window) > 0
            && GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW == 0
    }
}

fn program_of(window: HWND) -> Option<PathBuf> {
    let mut pid = 0;
    let mut path = [0u16; 1024];
    let mut len = path.len() as u32;
    // SAFETY: `path` has room for `len` characters, and the handle is closed
    // once.
    let ok = unsafe {
        GetWindowThreadProcessId(window, &mut pid);
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return None;
        }
        let ok = QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len);
        CloseHandle(process);
        ok
    };
    let path = String::from_utf16(path.get(..len as usize)?).ok()?;
    (ok != 0).then(|| path.into())
}

/// A program with the name its maker gave it, or else its file's.
pub fn program(path: PathBuf) -> Program {
    let name = description(&path).unwrap_or_else(|| {
        let stem = path.file_stem().unwrap_or_default().to_string_lossy();
        title(&stem)
    });
    Program { name, path }
}

/// The file description in a program's version information.
fn description(path: &Path) -> Option<String> {
    let file = wide(path.to_str()?);
    // SAFETY: `file` ends with a zero; `info` has the size asked for. The
    // values VerQueryValueW gives are inside `info`, as long as it says: a
    // table of u16 pairs, and text.
    unsafe {
        let size = GetFileVersionInfoSizeW(file.as_ptr(), std::ptr::null_mut());
        // Aligned for the u16 values in it.
        let mut info = vec![0u32; (size as usize).div_ceil(4)];
        if size == 0 || GetFileVersionInfoW(file.as_ptr(), 0, size, info.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let find = |name: &str| -> Option<&[u16]> {
            let (mut at, mut len) = (std::ptr::null_mut(), 0u32);
            let ok = VerQueryValueW(info.as_ptr().cast(), wide(name).as_ptr(), &mut at, &mut len);
            // Bytes for the table, characters for text.
            let count = if name.contains("Translation") {
                len / 2
            } else {
                len
            } as usize;
            (ok != 0 && count > 0 && !at.is_null())
                .then(|| std::slice::from_raw_parts(at.cast::<u16>(), count))
        };
        let language = find(r"\VarFileInfo\Translation")?;
        let (language, page) = (*language.first()?, *language.get(1)?);
        let name = format!(r"\StringFileInfo\{language:04x}{page:04x}\FileDescription");
        let text = find(&name)?;
        let end = text.iter().position(|&c| c == 0).unwrap_or(text.len());
        let text = String::from_utf16_lossy(&text[..end]);
        let text = text.trim();
        (!text.is_empty()).then(|| text.to_owned())
    }
}

/// Asks for a program, or for any file. Waits until the user has chosen.
pub fn browse(program: bool) -> Option<PathBuf> {
    let (filter, title) = match program {
        true => ("Programs (*.exe)\0*.exe\0", "Choose a program"),
        false => ("All files (*.*)\0*.*\0", "Choose a program or a file"),
    };
    let (filter, title) = (wide(filter), wide(title));
    let mut file = [0u16; 1024];
    // SAFETY: all-zero is valid for this structure: null pointers and none of
    // the options.
    let mut options: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    options.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    // SAFETY: trivially safe.
    options.hwndOwner = unsafe { GetActiveWindow() };
    options.lpstrFilter = filter.as_ptr();
    options.lpstrFile = file.as_mut_ptr();
    options.nMaxFile = file.len() as u32;
    options.lpstrTitle = title.as_ptr();
    options.Flags = OFN_FILEMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR;
    // SAFETY: the texts end with zeros (the filter with two), and all of them
    // and `file` live until the call returns.
    let chosen = unsafe { GetOpenFileNameW(&mut options) } != 0;
    let end = file.iter().position(|&c| c == 0)?;
    let path = String::from_utf16(&file[..end]).ok()?;
    chosen.then(|| path.into())
}

/// The names of the connected models.
pub fn devices() -> Vec<&'static str> {
    let models = tidy3dmouse_hid::win::connected().unwrap_or_default();
    models.into_iter().map(|m| m.name).collect()
}

/// Switches the light of the connected devices, for when the server does not
/// run. Does not wait for them.
pub fn light(on: bool) {
    std::thread::spawn(move || {
        for d in tidy3dmouse_hid::win::enumerate().unwrap_or_default() {
            let report = tidy3dmouse_hid::report::led_report(d.pid, on);
            if let Some(report) = report.filter(|_| d.model.is_some() && d.output_report_len > 0)
                && let Err(e) = tidy3dmouse_hid::win::write_output_report(&d.path, &report)
            {
                eprintln!("{e}");
            }
        }
    });
}

/// As an application of the server, which is started if it does not run.
pub fn movements(teller: &Teller) {
    /// How often it looks whether to stop, in milliseconds.
    const LOOK: u32 = 100;
    let class = wide("STATIC");
    // SAFETY: a class of Windows' own; the window belongs to this thread and
    // only gets messages.
    let window = unsafe {
        CreateWindowExW(
            0,
            class.as_ptr(),
            std::ptr::null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null(),
        )
    };
    if window.is_null() {
        return teller.say(News::Server(false));
    }
    // SAFETY: our own window.
    unsafe { SetTimer(window, 1, LOOK, None) };
    let mut connection = None;
    // Ticks until the next try.
    let mut wait = 0;
    while !teller.stopped() {
        if connection.is_none() && wait == 0 {
            connection = Connection::open("Tidy3DMouse Settings", window as usize, &[]);
            teller.say(News::Server(connection.is_some()));
            wait = 20;
        }
        // SAFETY: all-zero is valid for this structure.
        let mut m: MSG = unsafe { std::mem::zeroed() };
        // SAFETY: `m` is valid. The timer ends the wait.
        if unsafe { GetMessageW(&mut m, window, 0, 0) } <= 0 {
            break;
        }
        if m.message == WM_TIMER {
            wait = u32::saturating_sub(wait, 1);
            continue;
        }
        let event = connection.as_ref();
        match event.and_then(|c: &Connection| c.event(m.message, m.wParam, m.lParam)) {
            Some(Event::Motion(axes, _)) => teller.say(News::Motion(axes)),
            Some(Event::Zero(_)) => teller.say(News::Rest),
            _ => {}
        }
    }
    drop(connection);
    // SAFETY: our own window, on its thread.
    unsafe { DestroyWindow(window) };
}

/// Reads the keys of every device, also of those that are connected later.
pub fn devices_with_keys(teller: &Teller) {
    let read = Arc::new(Mutex::new(HashSet::new()));
    while !teller.stopped() {
        for info in tidy3dmouse_hid::win::enumerate().unwrap_or_default() {
            let Some(model) = info.model else { continue };
            let mut paths = read.lock().unwrap_or_else(PoisonError::into_inner);
            if !paths.insert(info.path.clone()) {
                continue;
            }
            drop(paths);
            let (teller, read) = (teller.clone(), read.clone());
            std::thread::spawn(move || {
                // Until it is unplugged.
                if let Ok(device) = tidy3dmouse_hid::win::Device::open(&info) {
                    keys(device, model, &teller);
                }
                let mut paths = read.lock().unwrap_or_else(PoisonError::into_inner);
                paths.remove(&info.path);
            });
        }
        for _ in 0..10 {
            if !teller.stopped() {
                std::thread::sleep(Duration::from_millis(100));
            }
        }
    }
}

fn keys(
    mut device: tidy3dmouse_hid::win::Device,
    model: &tidy3dmouse_hid::devices::Model,
    teller: &Teller,
) {
    let mut decoder = Decoder::new();
    while !teller.stopped() {
        let report = match device.read(Some(Duration::from_millis(200))) {
            Ok(Some(report)) => report,
            Ok(None) => continue,
            Err(_) => return,
        };
        if let Ok(event) = decoder.feed(report) {
            for (bit, down) in event.button_changes() {
                if let Some(key) = button_to_vkey(model, bit) {
                    teller.say(News::Key(key, down));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_programs() {
        let system = std::env::var("SystemRoot").unwrap();
        let notepad = program(Path::new(&system).join(r"System32\notepad.exe"));
        assert_eq!(notepad.name, "Notepad");
        assert_eq!(program(r"C:\no\blender.exe".into()).name, "Blender");
        // Whatever runs here: no window of ours, and nothing twice.
        let paths: Vec<_> = programs().into_iter().map(|p| p.path).collect();
        let mut once = paths.clone();
        once.sort();
        once.dedup();
        assert_eq!(once.len(), paths.len());
    }
}
