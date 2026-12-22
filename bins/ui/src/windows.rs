//! What the window needs from Windows: its other instance, the programs that
//! run, a file dialog, and the light of the device.
//!
//! This is a Windows-API boundary module, so `unsafe` is allowed here; every
//! block states its invariant.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use rmservice::settings::Program;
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
    EnumWindows, FindWindowW, GW_OWNER, GWL_EXSTYLE, GetWindow, GetWindowLongW,
    GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, SW_RESTORE,
    SetForegroundWindow, ShowWindow, WS_EX_TOOLWINDOW,
};
use windows_sys::core::BOOL;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Brings an open window with this title to the front. `false` if there is
/// none.
pub fn show_open(title: &str) -> bool {
    let title = wide(title);
    // SAFETY: `title` ends with a zero; the other calls take any window
    // handle, also of a window closed meanwhile.
    unsafe {
        let window = FindWindowW(std::ptr::null(), title.as_ptr());
        if window.is_null() {
            return false;
        }
        if IsIconic(window) != 0 {
            ShowWindow(window, SW_RESTORE);
        }
        SetForegroundWindow(window);
    }
    true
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

/// Asks for a program file. Waits until the user has chosen.
pub fn browse() -> Option<PathBuf> {
    let filter = wide("Programs (*.exe)\0*.exe\0");
    let title = wide("Choose a program");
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
            let report = rmservice::server::led_report(d.pid, on);
            if let Some(report) = report.filter(|_| d.model.is_some() && d.output_report_len > 0)
                && let Err(e) = rustmouse_hid::win::write_output_report(&d.path, &report)
            {
                eprintln!("{e}");
            }
        }
    });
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
