//! `SiAppCmd*` and `SiAppCfg*`: an app's commands, images and settings.
//!
//! None of it goes over the IPC. Each connection that uses these functions
//! gets files the server reads (`tidy3dmouse_appext`), and a thread that
//! watches its settings file, because the server changes settings there too.
//! The thread calls the app's change handlers, for the app's own changes as
//! well.
//!
//! Provenance (siappdll x64 4.3.26171.3006): lookup and creation
//! `0x1800455d0`, `0x1800456c0`, `0x180039850`; get and set `0x18003a1c0`,
//! `0x18003a5c0`; change notification `0x18003ad10`; sync events
//! `0x180039a60`, `0x180039e80`; watcher `0x180048af0`, `0x180048660`; trees
//! `0x18003dba0` (`SiActionNodeEx`), `0x18003d860` (`SiActionNode`); images
//! `0x180026250`. `examples/appprobe.rs` compares the two DLLs.
//!
//! Where the stock DLL throws an exception through the app (null arguments),
//! ours returns [`err::BAD_VALUE`].

use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::null;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::SystemTime;

use tidy3dmouse_appext::{
    ACTION_SET, AppInfo, Commands, DIRECTORY, Element, Image, ImageSource, Images, Kind, Node,
    NodeKind, ResourceName, Settings,
};
use tidy3dmouse_spw_proto::sync::{HEADER_SIZE, Opcode, item};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_INVALID_PARAMETER, GetLastError, HANDLE, HWND, INVALID_HANDLE_VALUE,
    WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FindCloseChangeNotification,
    FindFirstChangeNotificationW, FindNextChangeNotification,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Threading::{
    CreateEventW, INFINITE, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, SetEvent,
    WaitForMultipleObjects, WaitForSingleObject,
};
use windows_sys::Win32::UI::Shell::{FOLDERID_LocalAppData, SHGetKnownFolderPath};
use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, PostMessageW};

use crate::client::{State, err, lock};
use crate::exports::{done, export};
use crate::types::Ptr;

/// Translation and rotation bits of the axes state.
const PAN_ZOOM: u32 = 0x07;
const ROTATION: u32 = 0x38;
/// The dominant-axis filter.
const DOMINANT: u32 = 3;
/// A change is looked at once the directory has been quiet this long.
const QUIET_MS: u32 = 50;
/// How long closing waits for a handler that is still running.
const STOP_MS: u32 = 2000;

/// `void handler(SiHdl, ULONG_PTR data)`, `__stdcall`.
type Changed = unsafe extern "system" fn(usize, usize);

/// What one connection has published.
pub struct App {
    info: AppInfo,
    dir: PathBuf,
    commands: Commands,
    images: Images,
    settings: Settings,
    /// Axes state and dominant filter, as last heard from the server.
    axes: u32,
    dominant: u32,
    /// The action set the server was last told to activate.
    active: String,
    handlers: Vec<(Changed, usize)>,
    watcher: Option<Watcher>,
}

struct Watcher {
    stop: Arc<OwnedHandle>,
    thread: JoinHandle<()>,
}

/// What a look at a changed settings file came to.
pub(crate) enum Seen {
    /// Nobody is interested any more.
    Gone,
    /// It cannot be read yet: another change will follow.
    HalfWritten,
    Told,
}

impl App {
    /// An app's files; none is written yet.
    pub(crate) fn new(sync_id: u32, transport: &str) -> Result<Self, i32> {
        let dir = directory().ok_or(err::FAILED)?;
        std::fs::create_dir_all(&dir).map_err(|_| err::FAILED)?;
        let exe = std::env::current_exe().unwrap_or_default();
        let exe = exe.file_name().unwrap_or_default().to_string_lossy();
        Ok(Self {
            info: AppInfo {
                executable: exe.into_owned(),
                sync_id,
                transport: transport.into(),
                process_id: std::process::id(),
            },
            dir,
            commands: Commands::default(),
            images: Images::default(),
            settings: Settings::default(),
            axes: PAN_ZOOM | ROTATION,
            dominant: 0,
            active: String::new(),
            handlers: Vec::new(),
            watcher: None,
        })
    }

    /// Has `changed` called, on a thread of its own, when the settings file
    /// has changed.
    pub(crate) fn watch(
        &mut self,
        changed: impl FnMut() -> Seen + Send + 'static,
    ) -> Result<(), i32> {
        self.watcher = Some(watch(&self.dir, self.path(Kind::Settings), changed)?);
        Ok(())
    }

    /// The same data under another sync id, not watched yet. The state must
    /// not be locked, like for [`App::finish`].
    pub(crate) fn renamed(mut self, sync_id: u32, transport: &str) -> Result<Self, i32> {
        self.load_settings();
        let mut new = Self::new(sync_id, transport)?;
        new.commands = std::mem::take(&mut self.commands);
        new.images = std::mem::take(&mut self.images);
        new.settings = std::mem::take(&mut self.settings);
        let had = |kind| self.path(kind).exists();
        let (commands, images, settings) =
            (had(Kind::Commands), had(Kind::Images), had(Kind::Settings));
        self.finish();
        if commands {
            new.write(Kind::Commands, &new.commands.document(&new.info))?;
        }
        if images {
            new.write(Kind::Images, &new.images.document(&new.info))?;
        }
        if settings {
            new.write(Kind::Settings, &new.settings.document(&new.info))?;
        }
        Ok(new)
    }

    pub(crate) fn write_commands(&mut self, sets: &[Node]) -> Result<(), i32> {
        self.commands.merge(sets);
        self.write(Kind::Commands, &self.commands.document(&self.info))
    }

    pub(crate) fn write_images(&mut self, list: Vec<Image>) -> Result<(), i32> {
        self.images.merge(list);
        self.write(Kind::Images, &self.images.document(&self.info))
    }

    pub(crate) fn get(&self, key: &str) -> Option<&str> {
        self.settings.get(key)
    }

    fn path(&self, kind: Kind) -> PathBuf {
        self.dir.join(self.info.file_name(kind))
    }

    fn write(&self, kind: Kind, document: &Element) -> Result<(), i32> {
        let (path, text) = (self.path(kind), document.to_file());
        patiently(|| std::fs::write(&path, &text)).map_err(|_| err::FAILED)
    }

    /// Takes over what the file says now, if it can be read.
    pub(crate) fn load_settings(&mut self) -> bool {
        let path = self.path(Kind::Settings);
        let file = patiently(|| std::fs::read_to_string(&path)).ok();
        let Some(s) = file.as_deref().and_then(Settings::parse) else {
            return false;
        };
        self.settings = s;
        true
    }

    pub(crate) fn set(&mut self, key: &str, value: &str) -> Result<(), i32> {
        // The server may have changed something the watcher has not seen yet.
        self.load_settings();
        self.settings.set(key, value);
        self.write(Kind::Settings, &self.settings.document(&self.info))
    }

    /// The names the DLL answers itself, from the server's state.
    fn special(&self, key: &str) -> Option<&'static str> {
        let on = match key {
            "3DxPanZoom" => self.axes & PAN_ZOOM != 0,
            "3DxRotation" => self.axes & ROTATION != 0,
            "3DxDominant" => self.dominant != 0,
            _ => return None,
        };
        Some(if on { "true" } else { "false" })
    }

    /// Stops the watcher and deletes the files. The state must not be
    /// locked, because a handler may be running.
    pub fn finish(mut self) {
        if let Some(w) = self.watcher.take() {
            // SAFETY: an event that lives as long as the watcher.
            unsafe { SetEvent(w.stop.as_raw_handle()) };
            // A handler may close its own connection.
            if w.thread.thread().id() != std::thread::current().id() {
                // SAFETY: the handle of a thread we own.
                unsafe { WaitForSingleObject(w.thread.as_raw_handle(), STOP_MS) };
            }
        }
        for kind in [Kind::Commands, Kind::Images, Kind::Settings] {
            // Most apps do not write all three.
            let _ = std::fs::remove_file(self.path(kind));
        }
    }
}

/// Tries again while another program has the file open, such as the server or
/// a virus scanner. A setting that is not written would be lost: the next one
/// starts from what the file says.
fn patiently<T>(mut access: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let mut tries = 0;
    loop {
        match access() {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound && tries < 40 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            done => return done,
        }
    }
}

/// `%LOCALAPPDATA%\3Dconnexion\3DxWare\Cfg\Ext`.
fn directory() -> Option<PathBuf> {
    let mut p = std::ptr::null_mut();
    // SAFETY: an out pointer to a NUL-terminated string, which must be freed
    // in either case.
    let base = unsafe {
        let hr = SHGetKnownFolderPath(&FOLDERID_LocalAppData, 0, std::ptr::null_mut(), &mut p);
        let base = Ptr::new(p).string().filter(|_| hr >= 0);
        CoTaskMemFree(p.cast());
        base?
    };
    Some(Path::new(&String::from_utf16(&base).ok()?).join(DIRECTORY))
}

impl State {
    /// The connection's files, set up on first use.
    fn app(&mut self, id: usize) -> Result<&mut App, i32> {
        let i = self.find(id)?;
        if !self.apps.contains_key(&id) {
            // The server's handle for the connection. It replaces a sync id
            // the app has set, and the files keep it if the app sets one
            // later.
            let sync_id = self.conns[i].server as u32;
            let mut app = App::new(sync_id, "S80")?;
            self.set_sync_id(id, sync_id)?;
            app.watch(move || changed(id))?;
            self.apps.insert(id, app);
            self.refresh(id);
        }
        self.apps.get_mut(&id).ok_or(err::INTERNAL)
    }

    /// Asks the server for the axes state and dominant filter.
    fn refresh(&mut self, id: usize) {
        let read = |item: u32, args: &[u8], at: usize| {
            let cap = HEADER_SIZE + at + 4;
            let d = self
                .sync_get(id, item, args, HEADER_SIZE + args.len(), cap)
                .ok()?;
            let v = d.get(HEADER_SIZE + at..)?.first_chunk()?;
            Some(u32::from_le_bytes(*v))
        };
        let axes = read(item::AXES_STATE, &[], 0);
        let dominant = read(item::FILTER, &DOMINANT.to_le_bytes(), 4);
        self.server_state(id, axes, dominant);
    }

    /// Notes what the server says, and tells the app if that is news.
    fn server_state(&mut self, id: usize, axes: Option<u32>, dominant: Option<u32>) {
        let Some(app) = self.apps.get_mut(&id) else {
            return;
        };
        let new = (axes.unwrap_or(app.axes), dominant.unwrap_or(app.dominant));
        if new != (app.axes, app.dominant) {
            (app.axes, app.dominant) = new;
            self.settings_changed(id);
        }
    }

    /// Posts the "settings changed" event (type 0x13) to the app and has the
    /// server activate the action set, if that is a new one.
    fn settings_changed(&mut self, id: usize) {
        let Some(c) = self.conns.iter().find(|c| c.id == id) else {
            return;
        };
        let map_num = c.events.as_ref().map_or(0, |e| e.map_num);
        // SAFETY: a registered message without pointers.
        unsafe {
            PostMessageW(
                c.notify as HWND,
                c.message,
                map_num as usize & 0xFF,
                0xFC_0013,
            )
        };
        self.activate(id, false);
    }

    fn activate(&mut self, id: usize, again: bool) {
        let Some(app) = self.apps.get_mut(&id) else {
            return;
        };
        let Some(set) = app.settings.get(ACTION_SET) else {
            return;
        };
        if set.is_empty() || (!again && app.active == set) {
            return;
        }
        app.active = set.to_owned();
        let name: Vec<u8> = set
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        // The app's settings stand even if the server is gone.
        let _ = self.sync_send(id, Opcode::Set, item::CURRENT_BANK, &name);
    }

    /// A sync packet for the app went by: the server asks for its settings
    /// or tells it a new one. `packet` starts with the packet's size.
    pub fn sync_event(&mut self, id: usize, packet: &[u8]) {
        if !self.apps.contains_key(&id) {
            return;
        }
        let at = |i: usize| {
            let v = packet.get(i * 4..)?.first_chunk()?;
            Some(u32::from_le_bytes(*v))
        };
        let (Some(op), Some(what)) = (at(2), at(3)) else {
            return;
        };
        if op == Opcode::Command as u32 && what == item::QUERY {
            self.refresh(id);
            self.activate(id, true);
        }
        if op != Opcode::Set as u32 {
            return;
        }
        match what {
            item::AXES_STATE => self.server_state(id, at(4), None),
            item::FILTER if at(4) == Some(DOMINANT) => self.server_state(id, None, at(5)),
            item::FILTER => self.refresh(id),
            item::CURRENT_BANK => {
                let size = (at(0).unwrap_or(0) as usize).min(packet.len());
                let name: Vec<u16> = packet
                    .get(HEADER_SIZE..size)
                    .unwrap_or_default()
                    .chunks_exact(2)
                    .map(|c| u16::from_le_bytes([c[0], c[1]]))
                    .take_while(|c| *c != 0)
                    .collect();
                let name = String::from_utf16_lossy(&name);
                if let Some(app) = self.apps.get_mut(&id) {
                    if !name.is_empty() && app.settings.get(ACTION_SET) != Some(&name) {
                        // The watcher tells the app.
                        let _ = app.set(ACTION_SET, &name);
                    }
                }
            }
            _ => {}
        }
    }

    fn set_value(&mut self, id: usize, key: &str, value: &str) -> Result<(), i32> {
        let on = value != "false";
        let app = self.app(id)?;
        let mask = match key {
            "3DxPanZoom" => PAN_ZOOM,
            "3DxRotation" => ROTATION,
            "3DxDominant" => {
                if (app.dominant != 0) == on {
                    return Ok(());
                }
                app.dominant = u32::from(on);
                let args = [DOMINANT.to_le_bytes(), app.dominant.to_le_bytes()].concat();
                return self.sync_send(id, Opcode::Set, item::FILTER, &args);
            }
            _ => return app.set(key, value),
        };
        let axes = if on {
            app.axes | mask
        } else {
            app.axes & !mask
        };
        if axes == app.axes {
            return Ok(());
        }
        app.axes = axes;
        self.sync_send(id, Opcode::Set, item::AXES_STATE, &axes.to_le_bytes())
    }
}

/// A directory change notification.
struct Changes(HANDLE);

// SAFETY: a kernel handle, which any thread may use.
unsafe impl Send for Changes {}

impl Drop for Changes {
    fn drop(&mut self) {
        // SAFETY: opened by `watch`, closed only here.
        unsafe { FindCloseChangeNotification(self.0) };
    }
}

/// The settings file of a connection has changed.
fn changed(id: usize) -> Seen {
    let handlers = {
        let mut s = lock();
        let Some(app) = s.apps.get_mut(&id) else {
            return Seen::Gone;
        };
        if !app.load_settings() {
            return Seen::HalfWritten;
        }
        let handlers = app.handlers.clone();
        s.settings_changed(id);
        handlers
    };
    for (func, data) in handlers {
        // SAFETY: the app's handler, registered for exactly this call; the
        // state is not locked.
        unsafe { func(id, data) };
    }
    Seen::Told
}

/// Starts the thread that watches a settings file.
fn watch(
    dir: &Path,
    file: PathBuf,
    mut changed: impl FnMut() -> Seen + Send + 'static,
) -> Result<Watcher, i32> {
    let wide: Vec<u16> = dir.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: default arguments; the handle is checked and has one owner.
    let stop = unsafe {
        let stop = CreateEventW(null(), 1, 0, null());
        if stop.is_null() {
            return Err(err::FAILED);
        }
        Arc::new(OwnedHandle::from_raw_handle(stop))
    };
    // SAFETY: a NUL-terminated path.
    let changes = unsafe {
        FindFirstChangeNotificationW(
            wide.as_ptr(),
            0,
            FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE,
        )
    };
    if changes == INVALID_HANDLE_VALUE {
        return Err(err::FAILED);
    }
    let changes = Changes(changes);
    let stopped = Arc::clone(&stop);
    let thread = std::thread::Builder::new()
        .name("siappdll settings".into())
        .spawn(move || {
            // The app must survive whatever goes wrong here.
            let run = std::panic::AssertUnwindSafe(|| {
                run_watcher(&file, &stopped, &changes, &mut changed);
            });
            let _ = std::panic::catch_unwind(run);
        })
        .map_err(|_| err::FAILED)?;
    Ok(Watcher { stop, thread })
}

fn run_watcher(
    file: &Path,
    stop: &OwnedHandle,
    changes: &Changes,
    changed: &mut dyn FnMut() -> Seen,
) {
    let mut last: Option<SystemTime> = None;
    let mut timeout = INFINITE;
    let handles = [stop.as_raw_handle(), changes.0];
    loop {
        // SAFETY: two handles that outlive the call.
        let woken = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, timeout) };
        if woken == WAIT_OBJECT_0 + 1 {
            // Something in the directory changed; wait until it is quiet.
            timeout = QUIET_MS;
            // SAFETY: the change notification handle.
            unsafe { FindNextChangeNotification(changes.0) };
            continue;
        }
        if woken != WAIT_TIMEOUT {
            return;
        }
        timeout = INFINITE;
        let now = std::fs::metadata(file).and_then(|m| m.modified()).ok();
        if now.is_none() || now == last {
            continue;
        }
        match changed() {
            Seen::Gone => return,
            Seen::HalfWritten => {}
            Seen::Told => last = now,
        }
    }
}

pub(crate) fn text(p: Ptr<u8>) -> Option<String> {
    p.string().map(|s| String::from_utf8_lossy(&s).into_owned())
}

const PTR: usize = size_of::<usize>();

/// Where the fields of the two node types are.
pub(crate) struct Layout {
    /// The first field, if it must hold the node's size.
    size: Option<u32>,
    kind: usize,
    next: usize,
    children: usize,
    id: usize,
    label: usize,
    description: Option<usize>,
}

/// `SiActionNodeEx`: size, type, next, children, id, label, description.
pub(crate) const NODE_EX: Layout = Layout {
    size: Some(8 + 5 * PTR as u32),
    kind: 4,
    next: 8,
    children: 8 + PTR,
    id: 8 + 2 * PTR,
    label: 8 + 3 * PTR,
    description: Some(8 + 4 * PTR),
};

/// `SiActionNode`: next, children, id, label, type.
const NODE: Layout = Layout {
    size: None,
    kind: 4 * PTR,
    next: 0,
    children: PTR,
    id: 2 * PTR,
    label: 3 * PTR,
    description: None,
};

/// Follows a pointer in a struct the app passed.
fn follow<T>(p: Ptr<u8>, at: usize) -> Ptr<T> {
    let p = p.at::<*mut T>(at).get().unwrap_or(std::ptr::null_mut());
    // SAFETY: part of the app's argument, so null or valid like the argument
    // itself until the exported function returns.
    unsafe { Ptr::new(p) }
}

/// Reads a chain of nodes and what is below them. `None` if it is not a
/// tree the stock DLL accepts.
pub(crate) fn nodes(first: Ptr<u8>, layout: &Layout, top: bool) -> Option<Vec<Node>> {
    let mut out = Vec::new();
    let mut p = first;
    while !p.is_null() {
        if top && layout.size.is_some() && p.cast::<u32>().get() != layout.size {
            return None;
        }
        let kind = match p.at::<u32>(layout.kind).get() {
            Some(0) => Some(NodeKind::Set),
            Some(1) => Some(NodeKind::Category),
            Some(2) => Some(NodeKind::Action),
            _ => None,
        };
        let id = text(follow(p, layout.id));
        // Only the first node at the top has to be a set with an id; the
        // rest are taken for sets.
        if top && out.is_empty() && (kind != Some(NodeKind::Set) || id.is_none()) {
            return None;
        }
        if let Some(kind) = kind.or(top.then_some(NodeKind::Set)) {
            out.push(Node {
                kind,
                id,
                label: text(follow(p, layout.label)),
                description: layout.description.and_then(|d| text(follow(p, d))),
                children: nodes(follow(p, layout.children), layout, false)?,
            });
        }
        p = follow(p, layout.next);
    }
    Some(out)
}

fn write_commands(h: usize, tree: Ptr<u8>, layout: &Layout) -> Result<(), i32> {
    let mut s = lock();
    s.find(h)?;
    if tree.is_null() {
        return Err(err::BAD_VALUE);
    }
    // Like in the stock DLL, a tree that is none is ignored without error.
    let Some(sets) = nodes(tree, layout, true) else {
        return Ok(());
    };
    s.app(h)?.write_commands(&sets)
}

/// Size of an `SiImage`; its union has 32 bytes on x86 and x64.
const IMAGE_SIZE: usize = 8 + PTR + 32;

/// Reads an `SiImage`: size, type, id, then a union by type. `None` if
/// something it needs is missing.
fn image(p: Ptr<u8>) -> Option<Image> {
    let data = p.at::<u8>(8 + PTR);
    let word = |i: usize| data.at::<usize>(i * PTR).get().unwrap_or(0);
    let index = |i: usize| data.at::<u32>(i * PTR).get().unwrap_or(0);
    // `MAKEINTRESOURCE`: small values are numbers, not pointers.
    let name = |i: usize| match u16::try_from(word(i)) {
        Ok(n) => Some(ResourceName::Number(n)),
        Err(_) => text(follow(data, i * PTR)).map(ResourceName::Name),
    };
    let source = match p.at::<u32>(4).get()? {
        1 => ImageSource::File {
            file: text(follow(data, 0))?,
            index: index(1),
        },
        2 => ImageSource::Resource {
            file: text(follow(data, 0))?,
            id: name(1).filter(|n| *n != ResourceName::Number(0))?,
            kind: name(2)?,
            index: index(3),
        },
        3 => {
            let bytes = follow::<u8>(data, 0);
            if bytes.is_null() {
                return None;
            }
            ImageSource::Data {
                data: bytes.get_n(word(1)),
                index: index(2),
            }
        }
        4 => ImageSource::Glyph {
            font: text(follow(data, 0))?,
            glyphs: follow::<u16>(data, PTR)
                .string()
                .map(|g| String::from_utf16_lossy(&g))
                .unwrap_or_default(),
        },
        _ => ImageSource::None,
    };
    Some(Image {
        id: text(follow(p, 8))?,
        source,
    })
}

/// The images of an array that make sense. One bad image makes the stock DLL
/// write none at all.
pub(crate) fn image_list(images: Ptr<u8>, count: usize) -> Vec<Image> {
    if images.is_null() {
        return Vec::new();
    }
    (0..count)
        .filter_map(|i| image(images.at(i * IMAGE_SIZE)))
        .collect()
}

/// Whether no process has this id any more.
fn is_gone(pid: u32) -> bool {
    // SAFETY: a query for a handle that is closed again.
    unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() {
            return GetLastError() == ERROR_INVALID_PARAMETER;
        }
        CloseHandle(p);
        false
    }
}

/// The process id in the name of an Ext file.
fn file_owner(name: &str) -> Option<u32> {
    let mut parts = name.splitn(3, '.');
    let pid = parts.next()?.parse().ok()?;
    parts.next()?.parse::<u32>().ok()?;
    matches!(
        parts.next()?,
        "commands.xml" | "images.xml" | "settings.xml"
    )
    .then_some(pid)
}

/// Deletes what apps that were killed have left behind. (The stock DLL goes
/// by age instead: it deletes what is older than the user's logon,
/// `0x180047e30`.)
fn clean_up() -> Option<()> {
    for entry in std::fs::read_dir(directory()?).ok()?.flatten() {
        if file_owner(&entry.file_name().to_string_lossy()).is_some_and(is_gone) {
            // Someone else may have been faster.
            let _ = std::fs::remove_file(entry.path());
        }
    }
    Some(())
}

export! {
    fn SiAppCmdWriteActionSet(h: usize, set: Ptr<u8>) -> i32 {
        done(write_commands(h, set, &NODE))
    }

    fn SiAppCmdWriteActions(h: usize, actions: Ptr<u8>) -> i32 {
        done(write_commands(h, actions, &NODE_EX))
    }

    fn SiAppCmdActivateActionSet(h: usize, id: Ptr<u8>) -> i32 {
        let mut s = lock();
        let found = done(s.find(h).map(drop));
        if found != err::OK {
            return found;
        }
        let Some(id) = text(id) else {
            return err::BAD_VALUE;
        };
        done(s.app(h).and_then(|app| app.set(ACTION_SET, &id)))
    }

    fn SiAppCmdWriteActionImages(h: usize, images: Ptr<u8>, count: u32) -> i32 {
        let mut s = lock();
        let found = done(s.find(h).map(drop));
        if found != err::OK {
            return found;
        }
        if images.is_null() && count != 0 {
            return done(Err(err::BAD_VALUE));
        }
        let list = image_list(images, count as usize);
        if list.is_empty() {
            return err::OK;
        }
        done(s.app(h).and_then(|app| app.write_images(list)))
    }

    /// `len` is the buffer's size going in and the value's, with its NUL,
    /// coming out.
    fn SiAppCfgGetValue(h: usize, key: Ptr<u8>, value: Ptr<u8>, len: Ptr<u32>) -> i32 {
        /// No such setting.
        const UNKNOWN: i32 = 0x12;
        let s = lock();
        let found = done(s.find(h).map(drop));
        if found != err::OK {
            return found;
        }
        // The app has not used the other functions yet.
        let Some(app) = s.apps.get(&h) else {
            return err::TOO_SMALL;
        };
        let (Some(key), Some(room)) = (text(key), len.get()) else {
            return done(Err(err::BAD_VALUE));
        };
        let Some(found) = app.special(&key).or_else(|| app.settings.get(&key)) else {
            len.set(0);
            return UNKNOWN;
        };
        let needed = found.len() + 1;
        len.set(needed as u32);
        if value.is_null() || (room as usize) < needed {
            return err::TOO_SMALL;
        }
        value.set_all(found.as_bytes());
        value.at::<u8>(found.len()).set(0);
        err::OK
    }

    fn SiAppCfgSetValue(h: usize, key: Ptr<u8>, value: Ptr<u8>) -> i32 {
        let mut s = lock();
        let found = done(s.find(h).map(drop));
        if found != err::OK {
            return found;
        }
        let (Some(key), Some(value)) = (text(key), text(value)) else {
            return done(Err(err::BAD_VALUE));
        };
        done(s.set_value(h, &key, &value))
    }

    /// A handler already registered stays as it is.
    fn SiAppCfgAddValueChangedHandler(h: usize, func: Option<Changed>, data: usize) -> i32 {
        let mut s = lock();
        let found = done(s.find(h).map(drop));
        if found != err::OK {
            return found;
        }
        let Some(func) = func else {
            return done(Err(err::BAD_VALUE));
        };
        done(s.app(h).map(|app| {
            if !app.handlers.iter().any(|(f, _)| *f as usize == func as usize) {
                app.handlers.push((func, data));
            }
        }))
    }

    fn SiAppCfgRemoveValueChangedHandler(h: usize, func: Option<Changed>) -> i32 {
        let mut s = lock();
        let found = done(s.find(h).map(drop));
        if found != err::OK {
            return found;
        }
        let Some(func) = func else {
            return done(Err(err::BAD_VALUE));
        };
        if let Some(app) = s.apps.get_mut(&h) {
            app.handlers.retain(|(f, _)| *f as usize != func as usize);
        }
        err::OK
    }

    fn SiAppCleanUp() -> i32, else 1; {
        i32::from(clean_up().is_none())
    }

    /// The stock DLL shows a dialog of 3DxWare's own (COM class
    /// `TDx.Controls`); a plain message box serves the same purpose.
    fn SiMessageBox(owner: usize, text: Ptr<u16>, caption: Ptr<u16>, style: u32) -> i32, else 0; {
        // SAFETY: strings from the app, NUL-terminated or null, and a window
        // handle that Windows checks.
        let r = unsafe { MessageBoxW(owner as HWND, text.raw(), caption.raw(), style) };
        if r == 0 {
            done(Err(err::FAILED));
        }
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_ext_files_are_cleaned_up() {
        assert_eq!(file_owner("12.34.commands.xml"), Some(12));
        assert_eq!(file_owner("12.34.settings.xml"), Some(12));
        for other in [
            "12.commands.xml",
            "a.1.images.xml",
            "1.b.images.xml",
            "1.2.x.xml",
            "Base.xml",
        ] {
            assert_eq!(file_owner(other), None, "{other}");
        }
        assert!(!is_gone(std::process::id()));
        // Process ids are multiples of 4.
        assert!(is_gone(0xFFFF_FFF1));
    }

    #[test]
    fn a_file_in_use_is_written_later() {
        use std::os::windows::fs::OpenOptionsExt;

        let path = std::env::temp_dir().join(format!("siappdll-busy-{}", std::process::id()));
        std::fs::write(&path, "old").unwrap();
        let mut alone = std::fs::OpenOptions::new();
        let held = alone.read(true).share_mode(0).open(&path).unwrap();
        assert!(std::fs::write(&path, "new").is_err());
        let other = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(30));
            drop(held);
        });
        patiently(|| std::fs::write(&path, "new")).unwrap();
        other.join().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        std::fs::remove_file(&path).unwrap();
        assert!(
            patiently(|| std::fs::read(&path)).is_err(),
            "not there: no waiting"
        );
    }
}
