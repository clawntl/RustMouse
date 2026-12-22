//! What has to be asked of Windows itself. The only module with `unsafe`.

use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::Threading::{
    OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE,
    QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
};
use windows_sys::Win32::UI::Shell::IsUserAnAdmin;

/// Closed when dropped.
struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: only valid handles are put in here, and closed only here.
        unsafe { CloseHandle(self.0) };
    }
}

pub fn is_admin() -> bool {
    // SAFETY: takes nothing.
    unsafe { IsUserAnAdmin() != 0 }
}

/// The running programs: process ID and file.
pub fn processes() -> Vec<(u32, PathBuf)> {
    // SAFETY: the snapshot is a valid handle until it is dropped, and the entry
    // says how large it is.
    let ids = unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return Vec::new();
        }
        let snapshot = Handle(snapshot);
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut ids = Vec::new();
        let mut more = Process32FirstW(snapshot.0, &mut entry);
        while more != 0 {
            ids.push(entry.th32ProcessID);
            more = Process32NextW(snapshot.0, &mut entry);
        }
        ids
    };
    let named = |id| Some((id, file_of(&open(id, PROCESS_QUERY_LIMITED_INFORMATION)?)?));
    ids.into_iter().filter_map(named).collect()
}

fn open(id: u32, access: u32) -> Option<Handle> {
    // SAFETY: takes numbers only.
    let handle = unsafe { OpenProcess(access, 0, id) };
    (!handle.is_null()).then_some(Handle(handle))
}

fn file_of(process: &Handle) -> Option<PathBuf> {
    let mut name = vec![0u16; 1024];
    let mut len = name.len() as u32;
    // SAFETY: the handle is valid, and `name` has room for `len` characters.
    let ok = unsafe { QueryFullProcessImageNameW(process.0, 0, name.as_mut_ptr(), &mut len) };
    (ok != 0).then(|| OsString::from_wide(&name[..len as usize]).into())
}

/// Ends a process if it still is this program.
pub fn end(id: u32, file: &Path) -> bool {
    let access = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE | PROCESS_SYNCHRONIZE;
    let Some(process) = open(id, access) else {
        return false;
    };
    if file_of(&process).as_deref() != Some(file) {
        return false;
    }
    // SAFETY: the handle is valid and has the rights for both.
    unsafe { TerminateProcess(process.0, 1) != 0 && WaitForSingleObject(process.0, 10_000) == 0 }
}

/// Lets Windows delete a file or an empty folder when it starts next.
pub fn delete_on_restart(path: &Path) -> io::Result<()> {
    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: the name ends with a zero; no new name means deleting.
    match unsafe { MoveFileExW(name.as_ptr(), std::ptr::null(), MOVEFILE_DELAY_UNTIL_REBOOT) } {
        0 => Err(io::Error::last_os_error()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn processes_have_files() {
        let this = (std::process::id(), std::env::current_exe().unwrap());
        assert!(processes().contains(&this));
        // Not one that only has the number.
        assert!(!end(this.0, Path::new(r"C:\other.exe")));
    }
}
