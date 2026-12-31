//! Client state: initialisation, open connections and reconnect.
//!
//! Provenance: siappdll x64 4.3.26171.3006 (SHA-256 `f15edf12…d362`):
//! SiInitialize `0x18001e090`, terminate `0x18001e570`, handle lookup
//! `0x180023460`, open `0x18001e890` / `0x18001f0b0`, reopen `0x18001d8c0`,
//! reconnect `0x18001d660`, grab attach `0x1800247e0`.
//!
//! One lock guards everything. It is never held across a call that can run
//! the app's code (message retrieval, window creation and destruction,
//! callbacks), because that code may call back into this DLL.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use tidy3dmouse_spw_proto::command::{
    self, DevPort, OPEN_MAGIC, OPEN_MASK, OpenPortReply, OpenReply,
};
use tidy3dmouse_spw_proto::sync::{Opcode, item};
use tidy3dmouse_spw_proto::{Command, HandleWidth, OpenTarget, Writer, names};
use windows_sys::Win32::Foundation::{CloseHandle, HWND};
use windows_sys::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
    GetModuleFileNameW, GetModuleHandleExW,
};
use windows_sys::Win32::System::Threading::{
    CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW, CreateProcessW, NORMAL_PRIORITY_CLASS,
    PROCESS_INFORMATION, STARTF_USESHOWWINDOW, STARTUPINFOW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ChangeWindowMessageFilter, FindWindowW, MSGFLT_ADD, PostMessageW, RegisterWindowMessageW,
    SW_SHOW,
};

use crate::appext::App;
use crate::ipc::{EventRing, Failure, Ipc, code};
use crate::poll::Poll;
use crate::types::SiSpwEvent;
use crate::{registry, wide};

/// `SpwErrorVal` codes, named after what `SpwErrorString` says about them.
pub mod err {
    pub const OK: i32 = 0;
    pub const FAILED: i32 = 1;
    pub const BAD_HANDLE: i32 = 2;
    pub const BAD_VALUE: i32 = 4;
    pub const IS_EVENT: i32 = 5;
    pub const SKIP_EVENT: i32 = 6;
    pub const NOT_EVENT: i32 = 7;
    pub const NO_DRIVER: i32 = 8;
    pub const NO_RESPONSE: i32 = 9;
    pub const UNSUPPORTED: i32 = 10;
    pub const UNINITIALIZED: i32 = 11;
    pub const WRONG_DRIVER: i32 = 12;
    pub const INTERNAL: i32 = 13;
    pub const TOO_SMALL: i32 = 0x14;
}

/// The server always runs on 64-bit Windows (spec §3).
pub const H: HandleWidth = HandleWidth::Eight;

/// The stock DLL's map from transport errors to `SpwErrorVal`
/// (`0x180023660`).
pub fn spw_error(f: Failure) -> i32 {
    match f.code {
        -0xE => err::UNSUPPORTED,
        code::BAD_LENGTH => err::INTERNAL,
        code::REPLY_TIMEOUT | code::LOCK_TIMEOUT => err::NO_RESPONSE,
        code::SERVER_GONE => err::NO_DRIVER,
        _ => err::FAILED,
    }
}

/// Where the library stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Normal,
    /// Tearing down because the server is being replaced: connections stay
    /// in the list, dead, to be reopened.
    Replacing,
    /// The server is gone; its successor's announcement or `SiTerminate`
    /// ends this phase.
    Lost,
}

/// What an app passes to the open functions.
#[derive(Debug, Clone)]
pub struct OpenParams {
    /// Application name, without the NUL.
    pub name: Vec<u16>,
    pub target: OpenTarget,
    /// `SI_EVENT` = 1, `SI_POLL` = 2.
    pub mode: u32,
    /// The app's window (an HWND).
    pub hwnd: usize,
    pub trans_ctl: usize,
    pub process_id: u32,
    pub exe_file: [u16; 260],
    pub lib_flag: i32,
    /// `SiOpenData+0x220`, unknown, always 0 so far.
    pub hints_kind: u32,
    pub hints: Vec<u8>,
}

/// How a connection was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    Open,
    /// `SiGrabAttach_ProcessID(grabber, pid)`.
    Attach {
        grabber: usize,
        pid: u32,
    },
}

/// One open connection.
pub struct Conn {
    /// What the app holds as its `SiHdl`.
    pub id: usize,
    /// Server-side handle; meaningless once `events` is `None`.
    pub server: u64,
    pub dev_id: u32,
    pub message: u32,
    /// `None` when the server this was opened on is gone.
    pub events: Option<EventRing>,
    pub params: OpenParams,
    pub origin: Origin,
    /// The window notifications go to: the app's or the polling window.
    pub notify: usize,
    /// Motion since the last zero event.
    pub moving: bool,
    /// The last motion event, repeated when polled with nothing queued.
    pub last: SiSpwEvent,
    pub last_poll: u32,
    pub last_motion: u32,
    /// SiSync hash code (spec §7.1).
    pub hash: u32,
    pub sync_id: u32,
    pub grabs: [bool; 8],
}

/// Everything the DLL keeps.
pub struct State {
    /// Kernel object name prefix; only tests set it.
    pub prefix: String,
    /// Device count from SiInitialize; `None` when not initialised.
    pub devices: Option<u32>,
    pub phase: Phase,
    pub ipc: Option<Ipc>,
    pub message: u32,
    /// Newest first, like the stock list.
    pub conns: Vec<Conn>,
    next_id: usize,
    pub grab_sync_id: u32,
    pub poll: Option<Poll>,
    /// Commands and settings by connection id. They outlive a server.
    pub apps: BTreeMap<usize, App>,
}

static STATE: Mutex<State> = Mutex::new(State {
    prefix: String::new(),
    devices: None,
    phase: Phase::Normal,
    ipc: None,
    message: 0,
    conns: Vec::new(),
    next_id: 1,
    grab_sync_id: 0,
    poll: None,
    apps: BTreeMap::new(),
});

/// Locks the state. A panic elsewhere does not lock the app out.
pub fn lock() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

impl State {
    fn not_ready(&self) -> i32 {
        if self.phase == Phase::Normal {
            err::UNINITIALIZED
        } else {
            err::NO_DRIVER
        }
    }

    /// The transport, if the library is initialised and the server alive.
    pub fn ready(&self) -> Result<&Ipc, i32> {
        match &self.ipc {
            Some(ipc) if self.devices.is_some() => {
                if ipc.server_gone() {
                    Err(err::NO_DRIVER)
                } else {
                    Ok(ipc)
                }
            }
            _ => Err(self.not_ready()),
        }
    }

    /// Finds a connection by the app's handle. Apps that keep handles in 32
    /// bits work because ids are small.
    pub fn find(&self, id: usize) -> Result<usize, i32> {
        self.ready()?;
        let i = self
            .conns
            .iter()
            .position(|c| c.id == id)
            .ok_or(err::BAD_HANDLE)?;
        if self.conns[i].events.is_none() {
            return Err(err::NO_DRIVER);
        }
        Ok(i)
    }

    /// Sends a request without reply on a connection.
    pub fn send(&self, id: usize, cmd: Command, args: &[u8]) -> Result<(), i32> {
        let i = self.find(id)?;
        self.ready()?
            .send(cmd as u32, &self.payload(i, args))
            .map_err(spw_error)
    }

    /// Sends a request on a connection and returns the reply.
    pub fn call(&self, id: usize, cmd: Command, args: &[u8], cap: usize) -> Result<Vec<u8>, i32> {
        let i = self.find(id)?;
        self.ready()?
            .call(cmd as u32, &self.payload(i, args), cap)
            .map_err(spw_error)
    }

    /// The server handle of connection `i`, then `args`.
    pub fn payload(&self, i: usize, args: &[u8]) -> Vec<u8> {
        let mut w = Writer::new();
        w.handle(H, self.conns[i].server).bytes(args);
        w.into_bytes()
    }

    /// `SiInitialize`.
    pub fn initialize(&mut self) -> Result<(), i32> {
        if self.devices.is_some() {
            return Ok(());
        }
        if self.phase != Phase::Normal {
            return Err(err::NO_DRIVER);
        }
        let ipc = self.connect()?;
        let name = wide(&format!("{}{}", self.prefix, names::window_message_name(0)));
        // SAFETY: NUL-terminated name; the filter call takes plain values
        // and lets a server of lower integrity post to an elevated app.
        self.message = unsafe {
            let m = RegisterWindowMessageW(name.as_ptr());
            ChangeWindowMessageFilter(m, MSGFLT_ADD);
            m
        };
        let first_u32 = |cmd: Command, args: &[u8]| {
            let r = ipc.call(cmd as u32, args, 4).map_err(spw_error)?;
            let r: [u8; 4] = r.try_into().map_err(|_| err::INTERNAL)?;
            Ok::<_, i32>(u32::from_le_bytes(r))
        };
        if first_u32(Command::Init, &1u64.to_le_bytes())? != 0 {
            return Err(err::WRONG_DRIVER);
        }
        self.devices = Some(first_u32(Command::NumDevices, &[])?);
        self.ipc = Some(ipc);
        Ok(())
    }

    /// Kernel object name prefix. In debug builds a program that loads the
    /// DLL (`tdxnavlib/examples/navprobe.rs`) can set it by environment; the
    /// window message then keeps its stock name, which TDxNavLib expects.
    fn prefix(&self) -> String {
        if cfg!(debug_assertions) && self.prefix.is_empty() {
            return std::env::var("TIDY3DMOUSE_PREFIX").unwrap_or_default();
        }
        self.prefix.clone()
    }

    /// Connects, starting the server if it is not running.
    fn connect(&self) -> Result<Ipc, i32> {
        const NOT_RUNNING: [i32; 3] = [code::NO_MAP, code::NO_VIEW, code::SERVER_GONE];
        const STEP: Duration = Duration::from_millis(500);
        let prefix = self.prefix();
        let connect = || Ipc::connect(&prefix);
        let error = match connect() {
            Ok(ipc) => return Ok(ipc),
            Err(e) if NOT_RUNNING.contains(&e.code) => e,
            Err(_) => return Err(err::FAILED),
        };
        if !prefix.is_empty() {
            // Tests run their own server and must not start the real one.
            return Err(spw_error(error).max(err::NO_DRIVER));
        }
        let exe = find_server(own_dir(), registry::home_dir()).ok_or(err::FAILED)?;
        let class = wide(names::DRIVER_WINDOW_CLASS);
        // SAFETY: NUL-terminated class name, no title filter.
        let running = || !unsafe { FindWindowW(class.as_ptr(), null()) }.is_null();
        if !running() {
            launch(&exe)?;
        }
        let mut seen = false;
        for _ in 0..10 {
            if running() {
                seen = true;
                break;
            }
            std::thread::sleep(STEP);
        }
        let mut last = error;
        for i in 0..if seen { 20 } else { 1 } {
            if i > 0 {
                std::thread::sleep(STEP);
            }
            match connect() {
                Ok(ipc) => return Ok(ipc),
                Err(e) => last = e,
            }
        }
        Err(if NOT_RUNNING.contains(&last.code) {
            err::NO_DRIVER
        } else {
            err::FAILED
        })
    }

    /// `SiTerminate`, also the first half of a reconnect. Returns a polling
    /// window to destroy once the lock is released.
    pub fn terminate(&mut self) -> usize {
        for i in 0..self.conns.len() {
            if self.phase == Phase::Normal && self.conns[i].events.is_some() {
                if let Some(ipc) = &self.ipc {
                    // A server that is gone needs no CLOSE.
                    let _ = ipc.send(Command::Close as u32, &self.payload(i, &[]));
                }
            }
            self.conns[i].events = None;
        }
        self.ipc = None;
        self.devices = None;
        if self.phase == Phase::Replacing {
            return 0;
        }
        self.conns.clear();
        self.phase = Phase::Normal;
        self.poll.take().map_or(0, |p| p.hwnd)
    }

    /// The server said goodbye or vanished: connections stay, dead, until a
    /// new server announces itself.
    pub fn server_lost(&mut self) {
        self.phase = Phase::Replacing;
        self.terminate();
        self.phase = Phase::Lost;
    }

    /// A server announced itself (notification kind 0xFD). Reconnects and
    /// reopens everything, unless this is the server already in use, whose
    /// announcement can arrive after an app that started it has connected.
    pub fn server_announced(&mut self) {
        if self.phase == Phase::Normal && self.ready().is_ok() {
            return;
        }
        if self.phase != Phase::Lost {
            self.phase = Phase::Replacing;
            self.terminate();
        }
        self.phase = Phase::Normal;
        if self.initialize().is_err() {
            self.phase = Phase::Lost;
            return;
        }
        self.reopen_all();
    }

    fn reopen_all(&mut self) {
        let grab_sync_id = std::mem::take(&mut self.grab_sync_id);
        for i in 0..self.conns.len() {
            if self.conns[i].origin == Origin::Open && self.reopen(i).is_ok() {
                let c = &self.conns[i];
                let map_num = c.events.as_ref().map_or(0, |e| e.map_num);
                // SAFETY: a registered message without pointers. Tells the
                // app its settings are gone: event type 0x14.
                unsafe {
                    PostMessageW(
                        c.params.hwnd as HWND,
                        c.message,
                        map_num as usize,
                        0xFC_0014,
                    )
                };
                if c.sync_id != 0 {
                    let (id, sync_id) = (c.id, c.sync_id);
                    let _ = self.set_sync_id(id, sync_id);
                }
            }
        }
        for i in 0..self.conns.len() {
            if let Origin::Attach { grabber, pid } = self.conns[i].origin {
                if self.reattach(i, grabber, pid).is_ok() {
                    let id = self.conns[i].id;
                    for t in 0..8u32 {
                        if self.conns[i].grabs[t as usize] {
                            let _ = self.send(id, Command::GrabSetType, &t.to_le_bytes());
                        }
                    }
                }
            }
        }
        if grab_sync_id != 0 {
            if let Some(id) = self.conns.first().map(|c| c.id) {
                let _ = self.set_grab_sync_id(id, grab_sync_id);
            }
        }
    }

    fn reopen(&mut self, i: usize) -> Result<(), i32> {
        let c = &self.conns[i];
        let opened = self.open_on_server(&c.params, c.id, c.notify)?;
        let c = &mut self.conns[i];
        opened.apply(c);
        Ok(())
    }

    fn reattach(&mut self, i: usize, grabber: usize, pid: u32) -> Result<(), i32> {
        let opened = self.attach_on_server(grabber, pid)?;
        opened.apply(&mut self.conns[i]);
        Ok(())
    }

    /// An existing connection the open functions hand out again.
    pub fn reusable(&self, hwnd: usize, target: &OpenTarget) -> Option<usize> {
        self.conns
            .iter()
            .find(|c| {
                c.params.hwnd == hwnd
                    && match (target, &c.params.target) {
                        (OpenTarget::Device(d), _) => c.dev_id == *d,
                        (OpenTarget::Port(p), OpenTarget::Port(q)) => p.port_name == q.port_name,
                        (OpenTarget::Port(_), OpenTarget::Device(_)) => false,
                    }
            })
            .map(|c| c.id)
    }

    /// An id for the next connection.
    pub fn new_id(&mut self) -> usize {
        // Spaced and non-zero, to look like the pointers apps expect.
        let id = self.next_id << 4;
        self.next_id = if self.next_id >= 0x7FF_FFFF {
            1
        } else {
            self.next_id + 1
        };
        id
    }

    fn open_on_server(&self, p: &OpenParams, id: usize, notify: usize) -> Result<Opened, i32> {
        let ipc = self.ready()?;
        // Not `OpenRequest`: the app name must pass through unchanged even
        // if it is not valid UTF-16.
        let mut w = Writer::new();
        w.u32((p.name.len() * 2 + 2) as u32);
        for c in p.name.iter().chain([&0]) {
            w.u16(*c);
        }
        match &p.target {
            OpenTarget::Device(d) => {
                w.u32(*d);
            }
            OpenTarget::Port(port) => port.write(&mut w),
        }
        w.handle(H, id as u64)
            .u32(OPEN_MAGIC.0)
            .u32(OPEN_MAGIC.1)
            .u32(p.mode)
            .handle(H, handle64(notify))
            .handle(H, handle64(p.trans_ctl))
            .u32(OPEN_MASK)
            .i32(p.lib_flag)
            .u32(p.hints_kind)
            .u32(p.hints.len() as u32)
            .u64(0)
            .bytes(&p.hints);
        let request = w.into_bytes();
        let bad = |_| err::INTERNAL;
        let (status, server, dev_id, port, map_num, message) = match p.target {
            OpenTarget::Device(_) => {
                let d = ipc
                    .call(Command::Open as u32, &request, 0x20)
                    .map_err(spw_error)?;
                failed_status(&d)?;
                let r = OpenReply::decode(&d, H).map_err(bad)?;
                (r.status, r.handle, r.dev_id, None, r.map_num, r.message)
            }
            OpenTarget::Port(_) => {
                let d = ipc
                    .call(Command::OpenPort as u32, &request, OpenPortReply::RECV_SIZE)
                    .map_err(spw_error)?;
                failed_status(&d)?;
                let r = OpenPortReply::decode(&d, H).map_err(bad)?;
                let dev_id = r.port.dev_id;
                (
                    r.status,
                    r.handle,
                    dev_id,
                    Some(r.port),
                    r.map_num,
                    r.message,
                )
            }
        };
        Opened::new(ipc, status, server, dev_id, port, map_num, message)
    }

    fn attach_on_server(&self, grabber: usize, pid: u32) -> Result<Opened, i32> {
        let d = self.call(
            grabber,
            Command::GrabAttachProcessId,
            &pid.to_le_bytes(),
            0x14,
        )?;
        failed_status(&d)?;
        let mut r = tidy3dmouse_spw_proto::Reader::new(&d);
        let mut decode = || Ok((r.i32()?, r.handle(H)?, r.u32()?, r.u32()?));
        let (status, server, map_num, message) =
            decode().map_err(|_: tidy3dmouse_spw_proto::DecodeError| err::INTERNAL)?;
        Opened::new(self.ready()?, status, server, 0, None, map_num, message)
    }

    /// Opens a connection; `id` comes from [`State::new_id`].
    pub fn open(&mut self, params: OpenParams, id: usize, notify: usize) -> Result<usize, i32> {
        let opened = self.open_on_server(&params, id, notify)?;
        self.add(opened, params, id, notify, Origin::Open);
        if self.grab_sync_id != 0 {
            let _ = self.set_grab_sync_id(id, self.grab_sync_id);
        }
        Ok(id)
    }

    /// `SiGrabAttach_ProcessID`.
    pub fn attach(&mut self, grabber: usize, pid: u32) -> Result<usize, i32> {
        self.ready()?;
        if grabber == 0 {
            return Err(err::BAD_VALUE);
        }
        let opened = self.attach_on_server(grabber, pid)?;
        let id = self.new_id();
        let params = OpenParams {
            name: Vec::new(),
            target: OpenTarget::Device(0),
            mode: 0,
            hwnd: 0,
            trans_ctl: 0,
            process_id: 0,
            exe_file: [0; 260],
            lib_flag: 0,
            hints_kind: 0,
            hints: Vec::new(),
        };
        self.add(opened, params, id, 0, Origin::Attach { grabber, pid });
        Ok(id)
    }

    fn add(&mut self, o: Opened, params: OpenParams, id: usize, notify: usize, origin: Origin) {
        let mut conn = Conn {
            id,
            server: 0,
            dev_id: 0,
            message: 0,
            events: None,
            params,
            origin,
            notify,
            moving: false,
            last: SiSpwEvent::default(),
            last_poll: 0,
            last_motion: 0,
            hash: 0,
            sync_id: 0,
            grabs: [false; 8],
        };
        o.apply(&mut conn);
        self.conns.insert(0, conn);
    }

    /// `SiClose`. Returns a polling window to destroy once the lock is
    /// released.
    pub fn close(&mut self, id: usize) -> Result<usize, i32> {
        let i = self.find(id)?;
        let _ = self.send(id, Command::Close, &[]);
        let conn = self.conns.remove(i);
        if conn.sync_id == self.grab_sync_id {
            self.grab_sync_id = 0;
        }
        Ok(self.poll.take_if(|p| p.owner == id).map_or(0, |p| p.hwnd))
    }

    /// `SiSyncSetSyncID`.
    pub fn set_sync_id(&mut self, id: usize, sync_id: u32) -> Result<(), i32> {
        self.sync_send(id, Opcode::Set, item::SYNC_ID, &sync_id.to_le_bytes())?;
        let i = self.find(id)?;
        self.conns[i].sync_id = sync_id;
        Ok(())
    }

    /// `SiSyncSetGrabSyncID`: a new id goes to every connection without a
    /// sync id of its own, a known one only to `id`.
    pub fn set_grab_sync_id(&mut self, id: usize, sync_id: u32) -> Result<(), i32> {
        self.find(id)?;
        let args = sync_id.to_le_bytes();
        if self.grab_sync_id == sync_id {
            return self.sync_send(id, Opcode::Set, item::SYNC_ID, &args);
        }
        self.grab_sync_id = sync_id;
        for c in self.conns.iter().filter(|c| c.sync_id == 0) {
            self.sync_send(c.id, Opcode::Set, item::SYNC_ID, &args)?;
        }
        Ok(())
    }

    /// `SiGrabSet_GrabType` / `SiGrabRemove_GrabType`.
    pub fn grab_type(&mut self, id: usize, kind: u32, set: bool) -> Result<(), i32> {
        self.ready()?;
        if id == 0 || kind > 7 {
            return Err(err::BAD_VALUE);
        }
        self.find(id)?;
        if set && kind == 2 {
            // Exclusive: taken away from whoever has it.
            let others: Vec<usize> = self
                .conns
                .iter()
                .filter(|c| c.id != id && c.grabs[2])
                .map(|c| c.id)
                .collect();
            for other in others {
                let _ = self.grab_type(other, 2, false);
            }
        }
        let cmd = if set {
            Command::GrabSetType
        } else {
            Command::GrabRemoveType
        };
        self.send(id, cmd, &kind.to_le_bytes())?;
        let i = self.find(id)?;
        self.conns[i].grabs[kind as usize] = set;
        Ok(())
    }
}

/// Handles go over the wire sign-extended to 64 bits, like WOW64 does it.
fn handle64(h: usize) -> u64 {
    h as isize as i64 as u64
}

/// A reply that is only a non-zero status.
fn failed_status(d: &[u8]) -> Result<(), i32> {
    match d.first_chunk::<4>().map(|s| i32::from_le_bytes(*s)) {
        Some(0) => Ok(()),
        Some(status) if d.len() < 0x14 => Err(status),
        Some(_) => Ok(()),
        None => Err(err::INTERNAL),
    }
}

/// The server's side of a new connection.
struct Opened {
    server: u64,
    dev_id: u32,
    port: Option<DevPort>,
    message: u32,
    events: EventRing,
}

impl Opened {
    fn new(
        ipc: &Ipc,
        status: i32,
        server: u64,
        dev_id: u32,
        port: Option<DevPort>,
        map_num: u32,
        message: u32,
    ) -> Result<Self, i32> {
        let events = if status == 0 && server != 0 {
            ipc.events(map_num)
        } else {
            None
        };
        match events {
            Some(events) => Ok(Self {
                server,
                dev_id,
                port,
                message,
                events,
            }),
            None => {
                if server != 0 {
                    let close = command::handle_args(H, server, &[]);
                    let _ = ipc.send(Command::Close as u32, &close);
                }
                Err(if status == 0 { err::FAILED } else { status })
            }
        }
    }

    fn apply(self, c: &mut Conn) {
        c.server = self.server;
        c.dev_id = self.dev_id;
        if let Some(port) = self.port {
            c.params.target = OpenTarget::Port(port);
        }
        c.message = self.message;
        c.events = Some(self.events);
        c.moving = false;
        c.last_poll = 0;
        c.last_motion = 0;
    }
}

/// The folder this DLL (or the program it is linked into) is in.
fn own_dir() -> Option<PathBuf> {
    let mut module = null_mut();
    let mut path = [0u16; 1024];
    // SAFETY: with FROM_ADDRESS the "name" is any address in the module, here
    // a static; the reference count stays as it is. `path` has the given
    // length.
    let n = unsafe {
        static HERE: u8 = 0;
        let flags =
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT;
        if GetModuleHandleExW(flags, (&raw const HERE).cast(), &mut module) == 0 {
            return None;
        }
        GetModuleFileNameW(module, path.as_mut_ptr(), path.len() as u32) as usize
    };
    // A full buffer means the path was cut off.
    let path = path.get(..n).filter(|p| !p.is_empty() && n < 1024)?;
    Some(Path::new(&OsString::from_wide(path)).parent()?.to_owned())
}

/// The Tidy3DMouse server to start: `rmservice.exe` next to this DLL (a build
/// folder), or `3DxService.exe` in the installed home directory, where the
/// stock DLL looks. Never 3DxWare's own server, which has its transports in
/// `UdTrans`: it would stay resident and take the device.
fn find_server(own: Option<PathBuf>, home: Option<PathBuf>) -> Option<PathBuf> {
    let built = own.map(|d| d.join("rmservice.exe"));
    let installed = home
        .filter(|h| !h.join("UdTrans").exists())
        .map(|h| h.join("3DxService.exe"));
    [built, installed]
        .into_iter()
        .flatten()
        .find(|exe| exe.is_file())
}

/// Starts the server, without a console window.
fn launch(exe: &Path) -> Result<(), i32> {
    let home = exe.parent().ok_or(err::FAILED)?;
    let path = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    let (exe, home) = (path(exe), path(home));
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        dwFlags: STARTF_USESHOWWINDOW,
        wShowWindow: SW_SHOW as u16,
        ..Default::default()
    };
    let mut process = PROCESS_INFORMATION::default();
    // SAFETY: all strings are NUL-terminated and outlive the call; the
    // command line is null, so nothing is modified; the returned handles are
    // closed right away.
    unsafe {
        let ok = CreateProcessW(
            exe.as_ptr(),
            null_mut(),
            null(),
            null(),
            0,
            CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP | NORMAL_PRIORITY_CLASS,
            null(),
            home.as_ptr(),
            &startup,
            &mut process,
        );
        if ok == 0 {
            return Err(err::NO_DRIVER);
        }
        CloseHandle(process.hThread);
        CloseHandle(process.hProcess);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_only_our_server() {
        let root = std::env::temp_dir().join(format!("rmtest-home-{}", std::process::id()));
        let (own, home) = (root.join("own"), root.join("home"));
        std::fs::create_dir_all(&own).unwrap();
        std::fs::create_dir_all(&home).unwrap();
        let find = || find_server(Some(own.clone()), Some(home.clone()));
        assert_eq!(find(), None);
        let installed = home.join("3DxService.exe");
        std::fs::write(&installed, "").unwrap();
        assert_eq!(find(), Some(installed));
        // 3DxWare's folder.
        std::fs::create_dir(home.join("UdTrans")).unwrap();
        assert_eq!(find(), None);
        let built = own.join("rmservice.exe");
        std::fs::write(&built, "").unwrap();
        assert_eq!(find(), Some(built));
        assert_eq!(find_server(None, None), None);
        std::fs::remove_dir_all(&root).unwrap();
        // This test program's own folder.
        let exe = std::env::current_exe().unwrap();
        assert_eq!(own_dir().as_deref(), exe.parent());
    }
}
