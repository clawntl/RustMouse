//! What the window needs from Windows: the programs that
//! run, a file dialog, and the device: its light, movements and keys.
//!
//! This is a Windows-API boundary module, so `unsafe` is allowed here; every
//! block states its invariant.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use rmservice::settings::Program;
use rustmouse_hid::{Decoder, VirtualKey, button_to_vkey};
use rustmouse_siapp::{Connection, Event};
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

/// The name of a file as a title: `blender` becomes `Blender`.
pub fn title(stem: &str) -> String {
    let mut letters = stem.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).collect()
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
    let models = rustmouse_hid::win::connected().unwrap_or_default();
    models.into_iter().map(|m| m.name).collect()
}

/// Tells about [`devices`] when they change, until nobody listens. `known` are
/// those from before.
pub fn watch_devices(
    ctx: eframe::egui::Context,
    mut known: Vec<&'static str>,
) -> Receiver<Vec<&'static str>> {
    let (tell, hear) = channel();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let now = devices();
            if now != known {
                known = now.clone();
                if tell.send(now).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        }
    });
    hear
}

/// Switches the light of the connected devices, for when the server does not
/// run. Does not wait for them.
pub fn light(on: bool) {
    std::thread::spawn(move || {
        for d in rustmouse_hid::win::enumerate().unwrap_or_default() {
            let report = rustmouse_hid::report::led_report(d.pid, on);
            if let Some(report) = report.filter(|_| d.model.is_some() && d.output_report_len > 0)
                && let Err(e) = rustmouse_hid::win::write_output_report(&d.path, &report)
            {
                eprintln!("{e}");
            }
        }
    });
}

/// What the device does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum News {
    /// Whether the server answers.
    Server(bool),
    /// The cap: three ways of moving, three of turning.
    Motion([i32; 6]),
    /// It is back in the middle.
    Rest,
    /// A key goes down or up.
    Key(VirtualKey, bool),
}

/// Listens to the device until it is dropped.
pub struct Listening {
    hear: Receiver<News>,
    stop: Arc<AtomicBool>,
}

impl Listening {
    /// What has happened since the last time.
    pub fn news(&self) -> impl Iterator<Item = News> + '_ {
        self.hear.try_iter()
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Passes on news to the window.
#[derive(Clone)]
struct Teller {
    tell: Sender<News>,
    stop: Arc<AtomicBool>,
    ctx: eframe::egui::Context,
}

impl Teller {
    fn say(&self, news: News) {
        if self.tell.send(news).is_ok() {
            self.ctx.request_repaint();
        }
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

/// Listens to the movements that the server sends us, and to the keys of the
/// connected devices.
pub fn listen(ctx: eframe::egui::Context) -> Listening {
    let (tell, hear) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let teller = Teller {
        tell,
        stop: stop.clone(),
        ctx,
    };
    let keys = teller.clone();
    std::thread::spawn(move || movements(&teller));
    std::thread::spawn(move || devices_with_keys(&keys));
    Listening { hear, stop }
}

/// As an application of the server, which is started if it does not run.
fn movements(teller: &Teller) {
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
            connection = Connection::open("RustMouse Settings", window as usize, &[]);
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
fn devices_with_keys(teller: &Teller) {
    let read = Arc::new(Mutex::new(HashSet::new()));
    while !teller.stopped() {
        for info in rustmouse_hid::win::enumerate().unwrap_or_default() {
            let Some(model) = info.model else { continue };
            let mut paths = read.lock().unwrap_or_else(PoisonError::into_inner);
            if !paths.insert(info.path.clone()) {
                continue;
            }
            drop(paths);
            let (teller, read) = (teller.clone(), read.clone());
            std::thread::spawn(move || {
                // Until it is unplugged.
                if let Ok(device) = rustmouse_hid::win::Device::open(&info) {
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
    mut device: rustmouse_hid::win::Device,
    model: &rustmouse_hid::devices::Model,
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
