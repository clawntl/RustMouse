//! Runs an app on Tidy3DMouse without installing it, for live tests:
//!
//! `runwith <app.exe> [arguments]`
//!
//! It starts our `rmservice`, starts the app with our `siappdll.dll` and
//! `TDxNavLib.dll` already loaded, and stops the server when the app has
//! ended. Apps load both by bare name, and Windows then uses the loaded ones
//! instead of those in System32. Nothing on disk or in the registry changes.
//!
//! Development only: Tidy3DMouse itself installs its DLLs. Needs a build of
//! the workspace in the same profile.

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    match imp::run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("runwith: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
mod imp {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::CommandExt;
    use std::path::Path;
    use std::process::{Child, Command};
    use std::ptr::{null, null_mut};
    use std::time::Duration;

    use windows_sys::Win32::Foundation::{
        CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0,
    };
    use windows_sys::Win32::System::Diagnostics::Debug::WriteProcessMemory;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEM_RESERVE, PAGE_READWRITE, VirtualAllocEx,
    };
    use windows_sys::Win32::System::Threading::{
        CREATE_SUSPENDED, CreateRemoteThread, GetExitCodeThread, OpenThread, ResumeThread,
        THREAD_SUSPEND_RESUME, WaitForSingleObject,
    };

    type Result<T> = std::result::Result<T, String>;

    /// Ends the child when dropped: nothing we start stays behind.
    struct Owned(Child);

    impl Drop for Owned {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn os(what: &str) -> String {
        format!("{what}: {}", std::io::Error::last_os_error())
    }

    pub fn run() -> Result<()> {
        let mut args = std::env::args_os().skip(1);
        let app = args.next().ok_or("usage: runwith <app.exe> [arguments]")?;
        let me = std::env::current_exe().map_err(|e| e.to_string())?;
        // target/<profile>/examples/runwith.exe
        let dir = me.ancestors().nth(2).ok_or("where am I?")?;
        let file = |name: &str| {
            let p = dir.join(name);
            p.is_file()
                .then_some(p)
                .ok_or(format!("{name} is not in {}", dir.display()))
        };
        // siappdll first: TDxNavLib loads it by name.
        let dlls = [file("siappdll.dll")?, file("TDxNavLib.dll")?];

        let mut server = Owned(
            Command::new(file("rmservice.exe")?)
                .arg("--stay")
                .spawn()
                .map_err(|e| format!("rmservice: {e}"))?,
        );
        std::thread::sleep(Duration::from_millis(700));
        if let Ok(Some(status)) = server.0.try_wait() {
            return Err(format!(
                "our server did not start ({status}). Is 3DxService or another rmservice running?"
            ));
        }

        let mut app = Owned(
            Command::new(app)
                .args(args)
                .creation_flags(CREATE_SUSPENDED)
                .spawn()
                .map_err(|e| format!("the app: {e}"))?,
        );
        for dll in &dlls {
            load(&app.0, dll)?;
            println!("loaded {}", dll.display());
        }
        resume(app.0.id())?;
        println!("running; the server stops when the app is closed");
        let status = app.0.wait().map_err(|e| e.to_string())?;
        println!("the app ended ({status})");
        Ok(())
    }

    /// Has a process load a DLL, in a thread of its own.
    fn load(app: &Child, dll: &Path) -> Result<()> {
        let process: HANDLE = app.as_raw_handle();
        let path: Vec<u16> = dll.as_os_str().encode_wide().chain([0]).collect();
        let size = path.len() * 2;
        let kernel: Vec<u16> = "kernel32.dll\0".encode_utf16().collect();
        // SAFETY: a process handle with full access (we made the process);
        // the remote buffer has `size` bytes and stays allocated.
        // kernel32 has the same address in all processes of one kind until
        // the next boot, and LoadLibraryW takes one pointer, as a thread
        // start routine does.
        unsafe {
            let remote = VirtualAllocEx(
                process,
                null(),
                size,
                MEM_COMMIT | MEM_RESERVE,
                PAGE_READWRITE,
            );
            if remote.is_null() {
                return Err(os("VirtualAllocEx"));
            }
            if WriteProcessMemory(process, remote, path.as_ptr().cast(), size, null_mut()) == 0 {
                return Err(os("WriteProcessMemory"));
            }
            let entry = GetProcAddress(
                GetModuleHandleW(kernel.as_ptr()),
                c"LoadLibraryW".as_ptr().cast(),
            )
            .ok_or("no LoadLibraryW")?;
            let entry = std::mem::transmute::<
                unsafe extern "system" fn() -> isize,
                unsafe extern "system" fn(*mut std::ffi::c_void) -> u32,
            >(entry);
            let thread = CreateRemoteThread(process, null(), 0, Some(entry), remote, 0, null_mut());
            if thread.is_null() {
                return Err(os("CreateRemoteThread"));
            }
            let done = WaitForSingleObject(thread, 20_000) == WAIT_OBJECT_0;
            let mut module = 0;
            GetExitCodeThread(thread, &mut module);
            CloseHandle(thread);
            if !done || module == 0 {
                return Err(format!("the app could not load {}", dll.display()));
            }
        }
        Ok(())
    }

    /// Lets the suspended main thread run.
    fn resume(process: u32) -> Result<()> {
        // SAFETY: a snapshot we close, an entry with its size set, and
        // handles that are checked and closed.
        unsafe {
            let all = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
            if all == INVALID_HANDLE_VALUE {
                return Err(os("CreateToolhelp32Snapshot"));
            }
            let mut entry: THREADENTRY32 = std::mem::zeroed();
            entry.dwSize = size_of::<THREADENTRY32>() as u32;
            let mut more = Thread32First(all, &mut entry);
            let mut resumed = false;
            while more != 0 {
                if entry.th32OwnerProcessID == process {
                    let thread = OpenThread(THREAD_SUSPEND_RESUME, 0, entry.th32ThreadID);
                    if !thread.is_null() {
                        resumed |= ResumeThread(thread) == 1;
                        CloseHandle(thread);
                    }
                }
                more = Thread32Next(all, &mut entry);
            }
            CloseHandle(all);
            resumed.then_some(()).ok_or(os("ResumeThread"))
        }
    }
}
