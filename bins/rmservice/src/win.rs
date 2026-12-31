//! Windows side of the server: shared memory, semaphores, the driver window,
//! notifications, foreground tracking and the main loop.
//!
//! This is a Windows-API boundary module, so `unsafe` is allowed here; every
//! block states its invariant.
//!
//! Object names, sizes and the exchange follow `docs/spec/spaceware-ipc.md`
//! §1–§2 and §6 (s80trans.dll 3.10.26171.3006 `0x180001870`, `0x180001e50`,
//! `0x180002100`, `0x180002190`).

use std::collections::HashMap;
use std::io;
use std::net::TcpStream;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use tidy3dmouse_spw_proto::names;
use tidy3dmouse_spw_proto::ring::{self, Notification, Ring};
use windows_sys::Wdk::Foundation::{NtQueryObject, ObjectBasicInformation};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_INSUFFICIENT_BUFFER, GetLastError, HANDLE, HWND,
    INVALID_HANDLE_VALUE, LPARAM, LRESULT, LocalFree, WAIT_FAILED, WAIT_OBJECT_0, WPARAM,
};
use windows_sys::Win32::NetworkManagement::IpHelper::{
    GetExtendedTcpTable, TCP_TABLE_OWNER_PID_CONNECTIONS,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::{
    CreateFileMappingW, FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, PAGE_READWRITE,
    UnmapViewOfFile,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, CreateMutexW, CreateSemaphoreW, GetCurrentThread, OpenMutexW, OpenProcess,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW,
    ReleaseSemaphore, SYNCHRONIZATION_SYNCHRONIZE, SetEvent, SetThreadPriority,
    THREAD_PRIORITY_TIME_CRITICAL, WaitForSingleObject,
};
use windows_sys::Win32::System::WindowsProgramming::PUBLIC_OBJECT_BASIC_INFORMATION;
use windows_sys::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, MAPVK_VK_TO_VSC, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
    MOUSEINPUT, MapVirtualKeyW, SendInput,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    AllowSetForegroundWindow, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
    EVENT_SYSTEM_FOREGROUND, FindWindowW, GetForegroundWindow, GetWindowThreadProcessId,
    HWND_BROADCAST, IsWindow, MSG, MsgWaitForMultipleObjects, PM_REMOVE, PeekMessageW,
    PostMessageW, PostQuitMessage, QS_ALLINPUT, RegisterClassW, RegisterWindowMessageW,
    SW_SHOWNORMAL, TranslateMessage, UnregisterClassW, WINEVENT_OUTOFCONTEXT, WM_CLOSE, WM_DESTROY,
    WM_QUIT, WNDCLASSW, WS_POPUP,
};

use crate::bridge::{self, News};
use crate::device::{Input, Monitor};
use crate::magellan;
use crate::profile::{Click, KeyStroke};
use crate::rpc::Endpoint;
use crate::server::{
    Link, MenuControl, Platform, Reply, STATUS_NO_REPLY, STATUS_SHORT, Server, ToApp,
};
use crate::settings::{SettingsFile, Updates};
use crate::tray::{Chosen, Tray};
use crate::{commands, icons, startup};

/// How often to look for dead clients and whether the server is still needed.
const SWEEP: u64 = 1000;
/// How often to look for what applications sent.
const KEEP: u64 = 5000;

/// How the server runs.
#[derive(Debug, Clone)]
pub struct Options {
    /// Prefix for every kernel object and window class name. Empty in real
    /// use; tests set it so they do not meet a running server.
    pub prefix: String,
    /// Keep the stock window message name despite a prefix, for clients that
    /// insist on it, and do not broadcast with it.
    pub stock_message: bool,
    /// Exit after this long without any client attached. `None` = never.
    pub idle_exit: Option<Duration>,
    /// Read real devices.
    pub hid: bool,
    /// Take this process as the one owning the foreground window, instead
    /// of asking Windows: tests use it so that their clients get events
    /// without taking the focus from the user.
    pub foreground: Option<u32>,
    /// The user's settings file.
    pub settings: Option<PathBuf>,
    /// The port SolidCraft connects to; 0 takes any.
    pub bridge: Option<u16>,
    /// RPC endpoint for CATIA. Only one server in a process can have one.
    pub rpc: Option<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            prefix: String::new(),
            stock_message: false,
            idle_exit: Some(Duration::from_secs(60)),
            hid: true,
            foreground: None,
            settings: None,
            bridge: None,
            rpc: None,
        }
    }
}

/// Why the server did not start or stopped with an error.
#[derive(Debug)]
pub enum Error {
    /// Another server (Tidy3DMouse or 3DxWare) is running.
    AlreadyRunning,
    /// A Windows call failed.
    Os(&'static str, io::Error),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AlreadyRunning => f.write_str("another 3D mouse server is already running"),
            Self::Os(what, e) => write!(f, "{what}: {e}"),
        }
    }
}

impl std::error::Error for Error {}

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Owned kernel handle, closed on drop.
struct Handle(HANDLE);

impl Handle {
    fn new(what: &'static str, h: HANDLE) -> Result<Self, Error> {
        if h.is_null() || h == INVALID_HANDLE_VALUE {
            Err(Error::Os(what, io::Error::last_os_error()))
        } else {
            Ok(Self(h))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a valid handle owned by this value.
        unsafe { CloseHandle(self.0) };
    }
}

// SAFETY: kernel handles may be used and closed from any thread.
unsafe impl Send for Handle {}
// SAFETY: as above; the calls made through a shared reference are thread-safe.
unsafe impl Sync for Handle {}

/// The security attributes every shared object gets (NULL DACL, low label).
struct Security {
    descriptor: PSECURITY_DESCRIPTOR,
}

impl Security {
    fn new() -> Result<Self, Error> {
        let sddl = wide(names::SDDL);
        let mut descriptor = null_mut();
        // SAFETY: `sddl` is NUL-terminated and `descriptor` is a valid out
        // pointer; the size out pointer may be null.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            )
        };
        if ok == 0 {
            return Err(Error::Os("security descriptor", io::Error::last_os_error()));
        }
        Ok(Self { descriptor })
    }

    /// The returned struct points into `self` and must not outlive it.
    fn attributes(&self) -> SECURITY_ATTRIBUTES {
        SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: self.descriptor,
            bInheritHandle: 0,
        }
    }
}

impl Drop for Security {
    fn drop(&mut self) {
        // SAFETY: the descriptor was allocated by the conversion call above
        // and is documented to be freed with LocalFree.
        unsafe { LocalFree(self.descriptor.cast()) };
    }
}

/// A named, mapped file mapping.
struct Mapping {
    handle: Handle,
    view: MEMORY_MAPPED_VIEW_ADDRESS,
    size: usize,
    existed: bool,
}

impl Mapping {
    fn create(name: &str, size: usize, security: &Security) -> Result<Self, Error> {
        let (name, attrs) = (wide(name), security.attributes());
        // SAFETY: `attrs` and `name` are valid for the call; an invalid file
        // handle asks for pagefile-backed memory.
        let handle = unsafe {
            CreateFileMappingW(
                INVALID_HANDLE_VALUE,
                &attrs,
                PAGE_READWRITE,
                0,
                size as u32,
                name.as_ptr(),
            )
        };
        // SAFETY: trivially safe; read before anything can change it.
        let existed = !handle.is_null() && unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let handle = Handle::new("create mapping", handle)?;
        // SAFETY: `handle` is a valid mapping. If an existing mapping is
        // smaller than `size`, the call fails.
        let view = unsafe { MapViewOfFile(handle.0, FILE_MAP_WRITE, 0, 0, size) };
        if view.Value.is_null() {
            return Err(Error::Os("map view", io::Error::last_os_error()));
        }
        Ok(Self {
            handle,
            view,
            size,
            existed,
        })
    }

    /// The u32 at `offset`, shared with other processes.
    fn atomic(&self, offset: usize) -> &AtomicU32 {
        assert!(offset.is_multiple_of(4) && offset + 4 <= self.size);
        // SAFETY: in bounds and aligned (views are page-aligned); the memory
        // is mapped as long as `self` lives, and AtomicU32 allows concurrent
        // modification.
        unsafe { &*self.view.Value.cast::<u8>().add(offset).cast::<AtomicU32>() }
    }

    fn copy_out(&self, offset: usize, len: usize) -> Vec<u8> {
        assert!(offset + len <= self.size);
        let mut out = vec![0u8; len];
        // SAFETY: both ranges are valid for `len` bytes and do not overlap.
        // Another process could write during the copy; that only yields
        // garbled bytes, which the decoders treat as untrusted input.
        unsafe {
            std::ptr::copy_nonoverlapping(
                self.view.Value.cast::<u8>().add(offset),
                out.as_mut_ptr(),
                len,
            );
        }
        out
    }

    fn copy_in(&self, offset: usize, data: &[u8]) {
        assert!(offset + data.len() <= self.size);
        // SAFETY: both ranges are valid for `data.len()` bytes and do not
        // overlap.
        unsafe {
            std::ptr::copy_nonoverlapping(
                data.as_ptr(),
                self.view.Value.cast::<u8>().add(offset),
                data.len(),
            );
        }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: `view` came from MapViewOfFile and is unmapped once.
        unsafe { UnmapViewOfFile(self.view) };
    }
}

/// Lets this thread run before those of other programs, for the threads that
/// movements pass through. They take microseconds for each and wait otherwise.
///
/// Windows raises the program in front from 8 to 10, so one that computes on
/// every core kept movements waiting for up to half a second (SolidCraft
/// rebuilding a design, 2026-12-31; `examples/busy.rs` shows it).
pub(crate) fn go_first() {
    // SAFETY: the pseudo handle is this thread's own.
    if unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) } == 0 {
        tracing::warn!("no higher priority: {}", io::Error::last_os_error());
    }
}

/// Sends device input to the server loop and wakes it.
#[derive(Clone)]
pub struct InputSender {
    tx: Sender<(Instant, Input)>,
    wake: Arc<Handle>,
}

impl InputSender {
    /// Queues one input.
    pub fn send(&self, input: Input) {
        if self.tx.send((Instant::now(), input)).is_ok() {
            // SAFETY: `wake` is a valid event handle.
            unsafe { SetEvent(self.wake.0) };
        }
    }
}

/// Movements that waited too long for the loop, for the log: whether a view
/// that lags does so because of us.
#[derive(Default)]
struct Late {
    count: u32,
    longest: Duration,
    /// When the log last said so.
    said: Option<Instant>,
}

impl Late {
    /// The device sends one every 8 ms or so; a lag of this length shows.
    const LIMIT: Duration = Duration::from_millis(100);
    /// The log gets at most a line in this time.
    const EVERY: Duration = Duration::from_secs(1);

    /// A movement was served after `waited`. Returns how many were late and
    /// the longest wait, when the log was told.
    fn moved(&mut self, waited: Duration, now: Instant) -> Option<(u32, Duration)> {
        if waited >= Self::LIMIT {
            self.count += 1;
            self.longest = self.longest.max(waited);
        }
        if self.count == 0 || self.said.is_some_and(|t| now - t < Self::EVERY) {
            return None;
        }
        let (count, longest) = (self.count, self.longest);
        tracing::warn!(
            count,
            longest_ms = longest.as_millis() as u64,
            "late movements"
        );
        *self = Self {
            said: Some(now),
            ..Self::default()
        };
        Some((count, longest))
    }
}

/// One client's event ring and window.
struct EventLink {
    map: Mapping,
    hwnd: HWND,
    seq: u16,
    /// Client process, to notice when it dies.
    process: Option<Handle>,
}

/// [`Platform`] implementation.
struct WinPlatform {
    prefix: String,
    security: Security,
    message: u32,
    next_map: u32,
    links: HashMap<u32, EventLink>,
    magellan: magellan::Window,
    /// Windows of Magellan apps and their processes, by map number.
    apps: HashMap<u32, (HWND, Option<Handle>)>,
    next_app: u32,
    /// SolidCraft's connections, by map number.
    bridges: HashMap<u32, Arc<TcpStream>>,
    /// For the menu, which runs on its own thread.
    sender: InputSender,
    /// The last radial menu.
    open_menu: tidy3dmouse_radial::Control,
    /// Writes output reports on its own thread, in order, so a slow device
    /// never stalls the loop. Started on first use; ends with the platform.
    reports: Option<std::sync::mpsc::Sender<(std::ffi::OsString, Vec<u8>)>>,
}

impl WinPlatform {
    fn dead_links(&self) -> Vec<u32> {
        let links = self.links.iter().map(|(n, l)| (n, l.hwnd, &l.process));
        let apps = self.apps.iter().map(|(n, a)| (n, a.0, &a.1));
        links
            .chain(apps)
            .filter(|(_, hwnd, process)| {
                // SAFETY: IsWindow accepts any value.
                let window_gone = unsafe { IsWindow(*hwnd) } == 0;
                let exited = process.as_ref().is_some_and(|p| {
                    // SAFETY: `p` is a process handle with SYNCHRONIZE.
                    unsafe { WaitForSingleObject(p.0, 0) == WAIT_OBJECT_0 }
                });
                window_gone || exited
            })
            .map(|(&n, ..)| n)
            .collect()
    }
}

/// Has the installed server start with Windows, or not. If so, it also stays
/// when nobody needs it.
fn start_with_windows(options: &mut Options, on: bool) {
    // Tests have a prefix.
    if options.prefix.is_empty() && startup::installed() {
        startup::set(on);
        if on {
            options.idle_exit = None;
        }
    }
}

/// Looks for updates, if there is an icon that can say so.
fn watch_updates(tray: &mut Option<Tray>, wanted: Updates) {
    if let Some(tray) = tray {
        let folder = tidy3dmouse_logs::folders().cache();
        tray.watch_updates(wanted, folder.map(|f| f.join("update-told.txt")));
    }
}

/// Opens the settings window.
fn open_settings_window() {
    // Next to this program.
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let exe = exe.with_file_name("tidy3dmouse-settings.exe");
    match std::process::Command::new(&exe).spawn() {
        // SAFETY: takes any process id. It lets the window come to the
        // front, or bring one that is open there.
        Ok(child) => unsafe {
            AllowSetForegroundWindow(child.id());
        },
        Err(e) => tracing::error!(%e, exe = %exe.display(), "cannot open the settings"),
    }
}

/// The process at the other end of a connection on this computer.
fn client_pid(stream: &TcpStream) -> Option<u32> {
    const AF_INET: u32 = 2;
    // Ports are in network order, in the low half.
    let port = |port: u16| u32::from(port.to_be());
    let theirs = port(stream.peer_addr().ok()?.port());
    let ours = port(stream.local_addr().ok()?.port());
    // As u32, for the alignment. The table can grow between two calls.
    let mut table: Vec<u32> = Vec::new();
    for _ in 0..5 {
        let mut size = (table.len() * 4) as u32;
        // SAFETY: `table` is writable for `size` bytes and `size` is a valid
        // pointer; the reserved argument is 0.
        let status = unsafe {
            GetExtendedTcpTable(
                table.as_mut_ptr().cast(),
                &mut size,
                0,
                AF_INET,
                TCP_TABLE_OWNER_PID_CONNECTIONS,
                0,
            )
        };
        match status {
            0 if !table.is_empty() => break,
            0 | ERROR_INSUFFICIENT_BUFFER => table.resize(size as usize / 4 + 64, 0),
            _ => return None,
        }
    }
    // A count, then rows of state, local address and port, remote address and
    // port, and process (MIB_TCPROW_OWNER_PID).
    let (&count, rows) = table.split_first()?;
    rows.as_chunks::<6>()
        .0
        .iter()
        .take(count as usize)
        .find(|row| (row[2] & 0xFFFF, row[4] & 0xFFFF) == (theirs, ours))
        .map(|row| row[5])
}

/// Executable base name of a process and a handle to wait on.
fn process_info(pid: u32) -> (String, Option<Handle>) {
    let (path, h) = process_path(pid);
    let exe = path.rsplit('\\').next().unwrap_or_default().to_owned();
    (exe, h)
}

/// Executable of a process, empty if unknown, and a handle to wait on.
fn process_path(pid: u32) -> (String, Option<Handle>) {
    // SAFETY: plain call; failure returns null.
    let h = unsafe {
        OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
            0,
            pid,
        )
    };
    let Ok(h) = Handle::new("open client process", h) else {
        return (String::new(), None);
    };
    let mut buf = [0u16; 1024];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` is writable for `len` characters.
    let ok = unsafe { QueryFullProcessImageNameW(h.0, 0, buf.as_mut_ptr(), &mut len) };
    let path = if ok != 0 {
        String::from_utf16_lossy(&buf[..len as usize])
    } else {
        String::new()
    };
    (path, Some(h))
}

fn window_pid(hwnd: HWND) -> u32 {
    let mut pid = 0;
    // SAFETY: any HWND value is accepted; `pid` is a valid out pointer.
    unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
    pid
}

impl Platform for WinPlatform {
    fn open_link(&mut self, hwnd: u64) -> Option<Link> {
        let hwnd = hwnd as usize as HWND;
        let pid = window_pid(hwnd);
        if pid == 0 {
            return None;
        }
        for _ in 0..names::MAX_CONNECTIONS {
            let map_num = self.next_map;
            self.next_map = (self.next_map + 1) % names::MAX_CONNECTIONS;
            if self.links.contains_key(&map_num) {
                continue;
            }
            let name = self.prefix.clone() + &names::event_map_name(map_num);
            let map = match Mapping::create(&name, names::EVENT_MAP_SIZE, &self.security) {
                Ok(m) => m,
                Err(e) => {
                    tracing::warn!(map_num, %e, "event map");
                    continue;
                }
            };
            // An old client may still hold a map of an earlier connection.
            if map.existed {
                continue;
            }
            map.atomic(ring::HEAD).store(0, Ordering::Release);
            map.atomic(ring::TAIL).store(0, Ordering::Release);
            let (exe, process) = process_info(pid);
            self.links.insert(
                map_num,
                EventLink {
                    map,
                    hwnd,
                    seq: 1,
                    process,
                },
            );
            return Some(Link { map_num, pid, exe });
        }
        None
    }

    fn close_link(&mut self, map_num: u32) {
        self.links.remove(&map_num);
        self.apps.remove(&map_num);
        self.bridges.remove(&map_num);
    }

    fn send(&mut self, map_num: u32, kind: u32, counter: u8, data: &[u8]) {
        let Some(link) = self.links.get_mut(&map_num) else {
            return;
        };
        let head = link.map.atomic(ring::HEAD);
        let tail = link.map.atomic(ring::TAIL).load(Ordering::Acquire);
        let at = head.load(Ordering::Relaxed);
        // The client owns the tail and could write anything there.
        let pushed = if tail < names::RING_SIZE && at < names::RING_SIZE {
            // SAFETY: the ring area is in bounds of the view. Only this
            // thread writes it; the client only reads records between tail
            // and head, which `push` does not touch.
            let bytes = unsafe {
                std::slice::from_raw_parts_mut(
                    link.map.view.Value.cast::<u8>().add(ring::DATA),
                    names::RING_SIZE as usize,
                )
            };
            Ring::new(bytes)
                .ok()
                .and_then(|mut r| r.push(at, tail, link.seq, data))
        } else {
            None
        };
        let seq = match pushed {
            Some(new_head) => {
                head.store(new_head, Ordering::Release);
                let seq = link.seq;
                link.seq = seq.checked_add(1).unwrap_or(1);
                seq
            }
            None => {
                // Full: repeat the previous number, as the stock server does.
                tracing::debug!(map_num, "event ring full");
                match link.seq - 1 {
                    0 => u16::MAX,
                    s => s,
                }
            }
        };
        let (wparam, lparam) = Notification {
            map_num: map_num as u8,
            flags: usize::from(counter),
            seq,
            kind: kind as u16,
        }
        .to_params();
        // SAFETY: posting to any HWND value is allowed; it fails if the
        // window is gone, and the sweep then drops the client.
        if unsafe { PostMessageW(link.hwnd, self.message, wparam, lparam) } == 0 {
            tracing::debug!(map_num, e = %io::Error::last_os_error(), "post failed");
        }
    }

    fn resync(&mut self, map_num: u32) -> u16 {
        let Some(link) = self.links.get(&map_num) else {
            return 0;
        };
        let tail = link.map.atomic(ring::TAIL).load(Ordering::Acquire);
        if tail < names::RING_SIZE {
            link.map.atomic(ring::HEAD).store(tail, Ordering::Release);
        }
        link.seq
    }

    fn write_report(&mut self, path: &str, report: &[u8]) {
        let tx = self.reports.get_or_insert_with(|| {
            let (tx, rx) = std::sync::mpsc::channel::<(std::ffi::OsString, Vec<u8>)>();
            std::thread::spawn(move || {
                for (path, report) in rx {
                    if let Err(e) = tidy3dmouse_hid::win::write_output_report(&path, &report) {
                        tracing::warn!(%e, ?report, "output report not written");
                    }
                }
            });
            tx
        });
        let _ = tx.send((path.into(), report.to_vec()));
    }

    fn open_magellan(&mut self, hwnd: u64) -> Option<Link> {
        let hwnd = hwnd as usize as HWND;
        let pid = window_pid(hwnd);
        if pid == 0 || hwnd == self.magellan.hwnd() {
            return None;
        }
        // Above every event map number.
        self.next_app = self.next_app.wrapping_add(1).max(names::MAX_CONNECTIONS);
        let map_num = self.next_app;
        let (exe, process) = process_info(pid);
        self.apps.insert(map_num, (hwnd, process));
        Some(Link { map_num, pid, exe })
    }

    fn send_magellan(&mut self, hwnd: u64, message: ToApp) {
        self.magellan.send(hwnd, message);
    }

    fn send_bridge(&mut self, map_num: u32, lines: &str) {
        if let Some(stream) = self.bridges.get(&map_num) {
            bridge::send(stream, lines);
        }
    }

    fn type_keys(&mut self, keys: &[KeyStroke]) {
        let inputs: Vec<INPUT> = keys
            .iter()
            .map(|&(key, down)| {
                // Some programs look only at the scan code.
                // SAFETY: plain call without pointers.
                let scan = unsafe { MapVirtualKeyW(key.into(), MAPVK_VK_TO_VSC) } as u16;
                // Without this, arrows and the keys above them are those of
                // the number pad; Num/, Win and the media keys are only there.
                let extended = matches!(key, 0x21..=0x28 | 0x2D | 0x2E | 0x5B | 0x6F | 0xA6..=0xB7);
                let flags = if extended { KEYEVENTF_EXTENDEDKEY } else { 0 };
                key_input(key, scan, flags, down)
            })
            .collect();
        send_input(&inputs);
    }

    fn type_text(&mut self, text: &str) {
        let units = text.encode_utf16().filter(|&c| c != 0x0D);
        let inputs: Vec<INPUT> = units
            .flat_map(|c| {
                [true, false].map(|down| match c {
                    // Enter, as a key.
                    0x0A => key_input(0x0D, 0x1C, 0, down),
                    _ => key_input(0, c, KEYEVENTF_UNICODE, down),
                })
            })
            .collect();
        send_input(&inputs);
    }

    fn click(&mut self, click: Click) {
        let once = match click {
            Click::Left | Click::Double => [MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP],
            Click::Right => [MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP],
            Click::Middle => [MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP],
        };
        let times = if click == Click::Double { 2 } else { 1 };
        let events = std::iter::repeat_n(once, times).flatten();
        let inputs: Vec<INPUT> = events
            .map(|flags| INPUT {
                r#type: INPUT_MOUSE,
                Anonymous: INPUT_0 {
                    mi: MOUSEINPUT {
                        dx: 0,
                        dy: 0,
                        mouseData: 0,
                        dwFlags: flags,
                        time: 0,
                        dwExtraInfo: 0,
                    },
                },
            })
            .collect();
        send_input(&inputs);
    }

    fn launch(&mut self, target: &str) {
        let target = target.to_owned();
        // Windows may take a while, or ask something.
        std::thread::spawn(move || {
            let (verb, file) = (wide("open"), wide(&target));
            let none = std::ptr::null();
            // SAFETY: both texts end with a zero; the other pointers may be
            // null.
            let done = unsafe {
                let window = std::ptr::null_mut();
                ShellExecuteW(
                    window,
                    verb.as_ptr(),
                    file.as_ptr(),
                    none,
                    none,
                    SW_SHOWNORMAL,
                )
            };
            // Up to 32 are errors.
            if done as usize <= 32 {
                tracing::warn!(target, code = done as usize, "not opened");
            }
        });
    }

    fn open_settings(&mut self) {
        open_settings_window();
    }

    fn menu(&mut self, control: MenuControl) {
        match control {
            MenuControl::Open { number, menu, pid } => {
                let sender = self.sender.clone();
                let exe = process_path(pid).0;
                let menu = move || icons::menu(menu, exe.as_ref(), pid);
                let done = move |choice| sender.send(Input::Menu(number, choice));
                self.open_menu.close();
                self.open_menu = tidy3dmouse_radial::open(menu, done);
            }
            MenuControl::Key(true) => self.open_menu.pressed(),
            MenuControl::Key(false) => self.open_menu.released(),
        }
    }

    fn exe_name(&mut self, pid: u32) -> String {
        process_info(pid).0
    }
}

fn key_input(key: u16, scan: u16, flags: u32, down: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: key,
                wScan: scan,
                dwFlags: flags | if down { 0 } else { KEYEVENTF_KEYUP },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn send_input(inputs: &[INPUT]) {
    if inputs.is_empty() {
        return;
    }
    let size = size_of::<INPUT>() as i32;
    // SAFETY: `inputs` holds that many INPUTs of the size given.
    let sent = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), size) };
    if sent as usize != inputs.len() {
        tracing::warn!(e = %io::Error::last_os_error(), "SendInput failed");
    }
}

/// The global request buffer and its two semaphores.
struct Channel {
    map: Mapping,
    _app_lock: Handle,
    dvr_poke: Handle,
    app_poke: Handle,
}

impl Channel {
    fn create(prefix: &str, security: &Security) -> Result<Self, Error> {
        let attrs = security.attributes();
        let name = |n: &str| wide(&format!("{prefix}{n}"));
        let map = Mapping::create(
            &format!("{prefix}{}", names::MEM_MAP),
            names::MEM_MAP_SIZE,
            security,
        )?;
        let lock = name(names::APP_LOCK);
        // SAFETY: `attrs` and `lock` are valid for the call.
        let app_lock = unsafe { CreateMutexW(&attrs, 0, lock.as_ptr()) };
        let app_lock = Handle::new("app lock", app_lock)?;
        let semaphore = |n: &str| {
            let n = name(n);
            // SAFETY: `attrs` and `n` are valid for the call.
            let h = unsafe { CreateSemaphoreW(&attrs, 0, 1, n.as_ptr()) };
            let h = Handle::new("semaphore", h)?;
            // Objects survive while a client of an earlier server holds
            // them; drop a count it may have left.
            // SAFETY: `h` is a valid semaphore handle.
            unsafe { WaitForSingleObject(h.0, 0) };
            Ok::<_, Error>(h)
        };
        let (dvr_poke, app_poke) = (semaphore(names::DVR_POKE)?, semaphore(names::APP_POKE)?);
        let channel = Self {
            map,
            _app_lock: app_lock,
            dvr_poke,
            app_poke,
        };
        channel.write_status(0, &[]);
        // Clients only compare it. The stock server uses whole seconds, which
        // hides a restart within the same second from them.
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos() as u64);
        channel.set_token(now | 1);
        Ok(channel)
    }

    /// Non-zero = ready; a new value tells clients the server restarted.
    fn set_token(&self, token: u64) {
        let (lo, hi) = (token as u32, (token >> 32) as u32);
        self.map
            .atomic(names::HDR_TOKEN + 4)
            .store(hi, Ordering::Release);
        self.map
            .atomic(names::HDR_TOKEN)
            .store(lo, Ordering::Release);
    }

    fn write_status(&self, status: i32, payload: &[u8]) {
        self.map.copy_in(names::HDR_DATA, payload);
        self.map
            .atomic(names::HDR_LEN)
            .store(payload.len() as u32, Ordering::Release);
        self.map
            .atomic(names::HDR_CMD)
            .store(status as u32, Ordering::Release);
    }

    fn release_client(&self) {
        // SAFETY: valid semaphore handle; a null previous count is allowed.
        unsafe { ReleaseSemaphore(self.app_poke.0, 1, null_mut()) };
    }

    /// Takes the pending request, lets `handle` process it and replies.
    fn serve(&self, handle: impl FnOnce(i32, &[u8]) -> Option<Reply>) {
        let field = |offset| self.map.atomic(offset).load(Ordering::Acquire) as i32;
        let (cmd, wants_reply, len) = (
            field(names::HDR_CMD),
            field(names::HDR_WANTS_REPLY) != 0,
            field(names::HDR_LEN),
        );
        let payload = usize::try_from(len)
            .ok()
            .filter(|&l| l <= names::MAX_PAYLOAD as usize)
            .map(|l| self.map.copy_out(names::HDR_DATA, l));
        if !wants_reply {
            // The client waits even without a reply; let it go before the
            // work, like the stock dispatcher.
            self.release_client();
        }
        let reply = match payload {
            Some(p) => handle(cmd, &p).unwrap_or(Reply::Fail(STATUS_NO_REPLY)),
            None => Reply::Fail(STATUS_SHORT),
        };
        if wants_reply {
            match reply {
                Reply::Data(d) => self.write_status(names::STATUS_OK, &d),
                Reply::Fail(status) => self.write_status(status, &[]),
            }
            self.release_client();
        }
    }

    /// Whether any other process (or view) has the request buffer open. Every
    /// connected client does, with or without an open device.
    fn has_clients(&self) -> bool {
        let mut info = PUBLIC_OBJECT_BASIC_INFORMATION::default();
        // SAFETY: valid handle; `info` is writable for the given size.
        let status = unsafe {
            NtQueryObject(
                self.map.handle.0,
                ObjectBasicInformation,
                (&raw mut info).cast(),
                size_of_val(&info) as u32,
                null_mut(),
            )
        };
        status < 0 || info.HandleCount > 1
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        self.set_token(0);
    }
}

/// The hidden top-level window siappdll looks for, and the foreground hook.
struct DriverWindow {
    class: Vec<u16>,
    hwnd: HWND,
    hook: HWINEVENTHOOK,
}

/// # Safety
/// Called by Windows with a valid window and message.
unsafe extern "system" fn wndproc(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if message == WM_DESTROY {
        // SAFETY: trivially safe.
        unsafe { PostQuitMessage(0) };
        return 0;
    }
    // SAFETY: forwards the arguments Windows passed in.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

/// Nothing to do: delivering the event already woke the main loop, which
/// then looks at the foreground window.
unsafe extern "system" fn on_foreground(
    _: HWINEVENTHOOK,
    _: u32,
    _: HWND,
    _: i32,
    _: i32,
    _: u32,
    _: u32,
) {
}

impl DriverWindow {
    fn create(prefix: &str) -> Result<Self, Error> {
        let class = wide(&format!("{prefix}{}", names::DRIVER_WINDOW_CLASS));
        // SAFETY: null asks for this process's module.
        let instance = unsafe { GetModuleHandleW(null()) };
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: instance,
            lpszClassName: class.as_ptr(),
            ..Default::default()
        };
        // SAFETY: `wc` and the class name it points to are valid.
        if unsafe { RegisterClassW(&wc) } == 0 {
            return Err(Error::Os("register class", io::Error::last_os_error()));
        }
        let title = wide("SpaceWare Driver Window");
        // SAFETY: class and title are NUL-terminated; the rest may be null.
        // Not message-only: FindWindowW must find it.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                title.as_ptr(),
                WS_POPUP,
                0,
                0,
                0,
                0,
                null_mut(),
                null_mut(),
                instance,
                null(),
            )
        };
        if hwnd.is_null() {
            return Err(Error::Os("create window", io::Error::last_os_error()));
        }
        // SAFETY: the callback is a static function; out-of-context events
        // arrive through this thread's message loop.
        let hook = unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                null_mut(),
                Some(on_foreground),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        Ok(Self { class, hwnd, hook })
    }
}

impl Drop for DriverWindow {
    fn drop(&mut self) {
        // SAFETY: created by this thread; destroying an already destroyed
        // window or removing a null hook just fails.
        unsafe {
            UnhookWinEvent(self.hook);
            DestroyWindow(self.hwnd);
            UnregisterClassW(self.class.as_ptr(), GetModuleHandleW(null()));
        }
    }
}

/// Dispatches pending messages. Returns `false` after WM_QUIT.
fn pump_messages() -> bool {
    let mut msg = MSG::default();
    // SAFETY: `msg` is a valid out pointer; the messages belong to this
    // thread.
    unsafe {
        while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
            if msg.message == WM_QUIT {
                return false;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    true
}

/// Ends the running server, if there is one, and waits for that. The stock
/// server has a window of the same class, but not our mutex: it is left alone.
pub fn quit(prefix: &str, most: Duration) -> bool {
    let mutex = wide(&format!("{prefix}Tidy3DMouseServer"));
    let class = wide(&format!("{prefix}{}", names::DRIVER_WINDOW_CLASS));
    let running = || {
        // SAFETY: a NUL-terminated name; the handle is closed at once.
        unsafe {
            let handle = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, mutex.as_ptr());
            if !handle.is_null() {
                CloseHandle(handle);
            }
            !handle.is_null()
        }
    };
    let start = Instant::now();
    while running() {
        if start.elapsed() >= most {
            return false;
        }
        // Again each time: it may just be starting.
        // SAFETY: a NUL-terminated class name, no title filter. A window that
        // is gone by now only makes the call fail.
        unsafe {
            let window = FindWindowW(class.as_ptr(), null());
            if !window.is_null() {
                PostMessageW(window, WM_CLOSE, 0, 0);
            }
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    true
}

/// The server, ready to run on the thread that created it.
pub struct Service {
    options: Options,
    channel: Channel,
    platform: WinPlatform,
    window: DriverWindow,
    server: Server,
    inputs: Receiver<(Instant, Input)>,
    sender: InputSender,
    rpc: Option<Endpoint>,
    bridge: Option<bridge::Listener>,
    tray: Option<Tray>,
    _instance: Handle,
}

impl Service {
    /// Creates the kernel objects and the driver window.
    pub fn new(options: Options) -> Result<Self, Error> {
        let prefix = options.prefix.as_str();
        let class = wide(&format!("{prefix}{}", names::DRIVER_WINDOW_CLASS));
        // SAFETY: NUL-terminated class name, no title filter.
        if !unsafe { FindWindowW(class.as_ptr(), null()) }.is_null() {
            return Err(Error::AlreadyRunning);
        }
        // Closes the gap between two servers starting at the same time.
        let name = wide(&format!("{prefix}Tidy3DMouseServer"));
        // SAFETY: default security, NUL-terminated name.
        let instance = unsafe { CreateMutexW(null(), 0, name.as_ptr()) };
        // SAFETY: trivially safe.
        let exists = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
        let instance = Handle::new("instance mutex", instance)?;
        if exists {
            return Err(Error::AlreadyRunning);
        }

        let message_prefix = if options.stock_message { "" } else { prefix };
        let message = wide(&format!(
            "{message_prefix}{}",
            names::window_message_name(0)
        ));
        // SAFETY: NUL-terminated name.
        let message = unsafe { RegisterWindowMessageW(message.as_ptr()) };
        if message == 0 {
            return Err(Error::Os("register message", io::Error::last_os_error()));
        }
        // SAFETY: default security, auto-reset, unsignalled, unnamed.
        let wake = unsafe { CreateEventW(null(), 0, 0, null()) };
        let wake = Arc::new(Handle::new("wake event", wake)?);
        let (tx, inputs) = channel();
        let security = Security::new()?;
        let channel = Channel::create(prefix, &security)?;
        let magellan = magellan::Window::create(prefix)?;
        // CATIA has no 3D mouse if the window exists without the endpoint,
        // but every other app works without it.
        let rpc = options.rpc.as_deref().and_then(|name| {
            Endpoint::start(name, magellan.driver().clone())
                .inspect_err(|e| tracing::error!(%e, "no RPC endpoint"))
                .ok()
        });
        // Last: a client that sees the window expects the rest to be there.
        let window = DriverWindow::create(prefix)?;
        let sender = InputSender { tx, wake };
        // Every other app works without it.
        let bridge = options.bridge.and_then(|port| {
            let news = sender.clone();
            bridge::Listener::start(port, move |n| news.send(Input::Bridge(n)))
                .inspect_err(|e| tracing::error!(%e, port, "no bridge for SolidCraft"))
                .ok()
        });
        Ok(Self {
            platform: WinPlatform {
                prefix: prefix.to_owned(),
                security,
                message,
                next_map: 0,
                links: HashMap::new(),
                magellan,
                apps: HashMap::new(),
                next_app: 0,
                bridges: HashMap::new(),
                sender: sender.clone(),
                open_menu: tidy3dmouse_radial::Control::default(),
                reports: None,
            },
            options,
            channel,
            window,
            server: Server::new(message),
            inputs,
            sender,
            rpc,
            bridge,
            tray: None,
            _instance: instance,
        })
    }

    /// Shows the icon next to the clock.
    pub fn show_tray(&mut self) {
        let sender = self.sender();
        let chosen = move |chosen| match chosen {
            // It asks about an update by itself.
            Chosen::Settings | Chosen::Update => open_settings_window(),
            Chosen::Quit => sender.send(Input::Quit),
        };
        self.tray = Tray::start(self.options.settings.clone(), chosen)
            .inspect_err(|e| tracing::error!(%e, "no icon next to the clock"))
            .ok();
    }

    /// Where device input goes in.
    pub fn sender(&self) -> InputSender {
        self.sender.clone()
    }

    /// The driver window, for a clean stop with `WM_CLOSE`.
    pub fn hwnd(&self) -> HWND {
        self.window.hwnd
    }

    /// The port SolidCraft can connect to.
    pub fn bridge_port(&self) -> Option<u16> {
        self.bridge.as_ref().map(bridge::Listener::port)
    }

    /// The window Magellan apps talk to.
    pub fn magellan_hwnd(&self) -> HWND {
        self.platform.magellan.hwnd()
    }

    /// Tells apps that lost an earlier server to reconnect (s80trans
    /// `0x18000cc00`, end of `UdTransInit`).
    fn announce(&self) {
        if self.options.prefix.is_empty() {
            self.platform.magellan.announce();
        }
        if self.options.stock_message && !self.options.prefix.is_empty() {
            return;
        }
        let pid = std::process::id() as usize & 0xFFFF;
        // SAFETY: a registered message without pointers.
        unsafe { PostMessageW(HWND_BROADCAST, self.platform.message, pid, 0xFD_0000) };
    }

    /// Tells the remaining clients that the server is going away (s80trans
    /// `0x180001bd0`).
    fn say_goodbye(&self) {
        self.channel.set_token(0);
        for (map_num, link) in &self.platform.links {
            // SAFETY: a registered message without pointers; a window that
            // is gone just makes the call fail.
            unsafe {
                PostMessageW(
                    link.hwnd,
                    self.platform.message,
                    *map_num as usize,
                    0xFF_0000,
                )
            };
        }
    }

    /// Serves clients until the server is idle or told to quit.
    pub fn run(mut self) -> Result<(), Error> {
        self.announce();
        let result = self.serve();
        self.server.release_keyboard(&mut self.platform);
        self.platform.open_menu.close();
        self.say_goodbye();
        result
    }

    fn serve(&mut self) -> Result<(), Error> {
        go_first();
        let _monitor = self.options.hid.then(|| Monitor::start(self.sender()));
        let start = Instant::now();
        let p = &mut self.platform;
        let mut settings = SettingsFile::new(self.options.settings.clone());
        if let Some(s) = settings.changed() {
            start_with_windows(&mut self.options, !s.manual_start);
            watch_updates(&mut self.tray, s.updates);
            self.server.set_settings(s, p);
        } else if !settings.is_there() {
            // No file yet. One that cannot be read changes nothing.
            start_with_windows(&mut self.options, true);
            watch_updates(&mut self.tray, Updates::default());
        }
        let (mut last_sweep, mut last_client, mut calls) = (0, 0, 0);
        let mut last_keep = 0;
        let mut late = Late::default();
        tracing::info!("server running");
        loop {
            // Starting above the longest period, so the first event of a
            // connection gets the default one.
            let now = start.elapsed().as_millis() as u64 + 1000;
            let wake_at = self
                .server
                .deadline()
                .map_or(last_sweep + SWEEP, |d| d.min(last_sweep + SWEEP));
            let handles = [self.channel.dvr_poke.0, self.sender.wake.0];
            // SAFETY: both handles are valid for the whole call.
            let woken = unsafe {
                MsgWaitForMultipleObjects(
                    handles.len() as u32,
                    handles.as_ptr(),
                    0,
                    wake_at.saturating_sub(now) as u32,
                    QS_ALLINPUT,
                )
            };
            if woken == WAIT_FAILED {
                return Err(Error::Os("wait", io::Error::last_os_error()));
            }
            let now = start.elapsed().as_millis() as u64 + 1000;
            if !pump_messages() {
                tracing::info!("driver window closed");
                break;
            }
            // SAFETY: trivially safe.
            let foreground = self
                .options
                .foreground
                .unwrap_or_else(|| window_pid(unsafe { GetForegroundWindow() }));
            self.server.set_foreground(foreground, now, p);
            for message in p.magellan.received() {
                self.server.magellan(message, now, p);
            }
            if woken == WAIT_OBJECT_0 {
                let server = &mut self.server;
                self.channel
                    .serve(|cmd, payload| server.request(cmd, payload, now, p));
            }
            let mut next = None;
            while let Some((sent, input)) = next.take().or_else(|| self.inputs.try_recv().ok()) {
                if matches!(input, Input::Motion(_)) {
                    late.moved(sent.elapsed(), Instant::now());
                    // After a wait there are several. Only the last one says
                    // where the cap is now.
                    next = self.inputs.try_recv().ok();
                    if matches!(next, Some((_, Input::Motion(_)))) {
                        continue;
                    }
                }
                match input {
                    Input::Added(d) => self.server.device_added(d, p),
                    Input::Removed(path) => self.server.device_removed(&path, now, p),
                    Input::Motion(axes) => self.server.motion(axes, now, p),
                    Input::Button(key, pressed) => self.server.button(key, pressed, now, p),
                    Input::Bridge(News::Opened(map_num, stream)) => {
                        let pid = client_pid(&stream).unwrap_or(0);
                        let (exe, _) = process_info(pid);
                        p.bridges.insert(map_num, stream);
                        self.server
                            .bridge_opened(Link { map_num, pid, exe }, now, p);
                    }
                    Input::Bridge(News::Closed(n)) => self.server.clients_died(&[n], now, p),
                    Input::Event(event) => self.server.event(&event, p),
                    Input::Menu(number, choice) => self.server.menu_closed(number, choice, p),
                    Input::Quit => {
                        tracing::info!("quit by the user");
                        return Ok(());
                    }
                }
            }
            if let Some(tray) = &mut self.tray {
                tray.show_device(self.server.device_name());
            }
            self.server.tick(now, p);
            if self.server.quit_requested() {
                tracing::info!("quit requested by a client");
                break;
            }
            if now >= last_sweep + SWEEP {
                last_sweep = now;
                // Not in tests: they have a prefix.
                if self.options.prefix.is_empty() && now >= last_keep + KEEP {
                    last_keep = now;
                    std::thread::spawn(commands::keep);
                }
                if let Some(s) = settings.changed() {
                    start_with_windows(&mut self.options, !s.manual_start);
                    watch_updates(&mut self.tray, s.updates);
                    self.server.set_settings(s, p);
                }
                let dead = p.dead_links();
                self.server.clients_died(&dead, now, p);
                // Also when a call came in: CATIA asks before it registers.
                let called = p.magellan.driver().calls();
                if called != std::mem::replace(&mut calls, called) {
                    last_client = now;
                }
                if let Some(rpc) = &mut self.rpc {
                    rpc.claim();
                }
                if self.server.connections() > 0 || self.channel.has_clients() || last_client == 0 {
                    last_client = now;
                }
                if let Some(limit) = self.options.idle_exit
                    && now - last_client >= limit.as_millis() as u64
                {
                    tracing::info!("idle, exiting");
                    break;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn late_movements() {
        let mut late = Late::default();
        let ms = Duration::from_millis;
        let start = Instant::now();
        assert_eq!(late.moved(ms(5), start), None);
        assert_eq!(late.moved(ms(300), start), Some((1, ms(300))));
        // The next line comes a second later, with all since then.
        assert_eq!(late.moved(ms(200), start + ms(10)), None);
        assert_eq!(late.moved(ms(150), start + ms(20)), None);
        assert_eq!(late.moved(ms(5), start + ms(1010)), Some((2, ms(200))));
        assert_eq!(late.moved(ms(5), start + ms(3000)), None);
    }
}
