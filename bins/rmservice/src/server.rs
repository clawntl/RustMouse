//! SpaceWare server state machine.
//!
//! Behaviour follows s80trans.dll 3.10.26171.3006 (SHA-256 `056e9d6e…3f72`):
//! dispatcher `0x180008930`, OPEN `0x180004850`, CLOSE `0x1800065f0`, event
//! builder `0x18000d7c0` / `0x18000d390`, and the oracle traces in
//! `crates/spw-proto/tests/traces`. Everything Windows-specific is behind
//! [`Platform`], and time is a millisecond count passed in by the caller.

use std::collections::VecDeque;

use tidy3dmouse_hid::report::led_report;
use tidy3dmouse_hid::{Axes, VirtualKey};
use tidy3dmouse_spw_proto::codec::utf16z;
use tidy3dmouse_spw_proto::command::{
    DevPort, DeviceInfoReply, DevicePortReply, DriverInfoReply, HandshakeReply, NAME_LEN,
    OpenPortReply, OpenReply, OpenRequest, split_handle,
};
use tidy3dmouse_spw_proto::event::{DEFAULT_PERIOD, Event, SpwEvent, kind};
use tidy3dmouse_spw_proto::magellan::{
    COPYDATA_APP_ACTION, COPYDATA_TAG, COPYDATA_V3DCMD, DEVICE_PORT_LPARAM, ServerSync, app_sync,
    button_press_lparam, command, message, server_sync,
};
use tidy3dmouse_spw_proto::sync::{Opcode, SyncPacket, SyncReply, item, server_hash_code, wstr_at};
use tidy3dmouse_spw_proto::{Command, DecodeError, HandleWidth, OpenTarget, Reader, Writer};

use crate::bridge;
use crate::profile::{self, Action, Click, KeyStroke, Menu, Motion, Profile};
use crate::settings::{self, Light, Press, SPEED, Settings, Speed};

/// Motion events are at least this far apart (stock: about 16 ms).
const MOTION_INTERVAL: u64 = 16;
/// A device report this close to the next motion slot is sent at once, so
/// report jitter does not turn into skipped slots.
const MOTION_SLACK: u64 = 3;
/// Delay between the OPEN reply and the query event, so the client has
/// mapped its ring (stock: 45–60 ms in the traces).
const OPEN_QUERY_DELAY: u64 = 50;
/// Longest period the stock server reports; anything else becomes
/// [`DEFAULT_PERIOD`] (s80trans `0x18000d7c0`).
const MAX_PERIOD: u64 = 160;

/// Reply header status for a payload that is too short (s80trans −0xD).
pub const STATUS_SHORT: i32 = -0x0D;
/// Reply header status for an unknown command (s80trans −0xE).
pub const STATUS_UNKNOWN: i32 = -0x0E;
/// Reply header status when a handler produced no reply (s80trans −0x10).
pub const STATUS_NO_REPLY: i32 = -0x10;

/// Payload status: generic error (`SPW_ERROR`).
const SPW_ERROR: i32 = 1;
/// Payload status for an unknown app handle (seen in every s80trans handler).
const BAD_HANDLE: i32 = 2;

/// Server-only command: quit (s80trans dispatcher case 4).
const CMD_QUIT: i32 = 4;

/// Axis bits of the translations and the rotations.
/// Grab types, by number (3DxService 17.9.26171.3006 `0x1400268d0`, SHA-256
/// `a7debf2d…0479`): 0 None, 1 Soft, 2 AppHard, 3 AppSoft, 4
/// PostFilterListener, 5 Filter, 6 Listener, 7 Hard. Each connection has one
/// flag per type (`0x14002fc20`). SiGrabDevice and SiReleaseDevice set and
/// remove AppSoft (s80trans 3.10.26171.3006 `0x180008930`, requests 0x78
/// and 0x79).
const GRAB_APP_SOFT: u32 = 3;
const GRAB_TYPES: u32 = 8;
/// Grab types that take the device away from the foreground application.
const GRABBING: u8 = 1 << 1 | 1 << 2 | 1 << 3 | 1 << 7;
/// Grab types that get a copy of what the focus gets: Listener, and
/// PostFilterListener while no filter is in the way.
const LISTENING: u8 = 1 << 4 | 1 << 6;
const GRAB_POST_FILTER_LISTENER: u32 = 4;
const GRAB_FILTER: u32 = 5;
/// Size of the SiGrabFilterResponse header: `SiGetEventData` (u32 msg,
/// u64 wParam, u64 lParam).
const FILTER_HEADER: usize = 20;

/// A key held this long is a long press, in milliseconds.
const LONG_PRESS: u64 = 450;
/// A key pressed again within this time after it was released is a double
/// press.
const DOUBLE_PRESS: u64 = 280;

const TRANSLATION: u32 = 0x07;
const ROTATION: u32 = 0x38;

/// What the platform knows about a new connection's client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link {
    /// Per-connection map number.
    pub map_num: u32,
    /// Process owning the client window.
    pub pid: u32,
    /// Base name of that process's executable.
    pub exe: String,
}

/// Windows side of the server.
pub trait Platform {
    /// Creates the event map for a client window. `None` if the window does
    /// not exist or no map is free.
    fn open_link(&mut self, hwnd: u64) -> Option<Link>;
    /// Destroys the event map.
    fn close_link(&mut self, map_num: u32);
    /// Queues an event record and notifies the client.
    fn send(&mut self, map_num: u32, kind: u32, counter: u8, data: &[u8]);
    /// Empties the ring; returns the sequence number the next event will use.
    fn resync(&mut self, map_num: u32) -> u16;
    /// Sends an output report (with its report-ID byte) to the device.
    fn write_report(&mut self, path: &str, report: &[u8]);
    /// Starts watching the window of a Magellan app. `None` if it does not
    /// exist or is the server's own. Its map number ends with
    /// [`Platform::close_link`] too, but it has no event map.
    fn open_magellan(&mut self, hwnd: u64) -> Option<Link>;
    /// Sends something to a Magellan app's window.
    fn send_magellan(&mut self, hwnd: u64, message: ToApp);
    /// Sends lines to SolidCraft, which has this map number.
    fn send_bridge(&mut self, map_num: u32, lines: &str);
    /// Types on the keyboard, in whatever window has the keyboard focus.
    fn type_keys(&mut self, keys: &[KeyStroke]);
    /// Types text, whatever keys the keyboard has for it.
    fn type_text(&mut self, text: &str);
    /// Clicks where the mouse pointer is.
    fn click(&mut self, click: Click);
    /// Opens a program, a file, a folder or a web page.
    fn launch(&mut self, target: &str);
    /// Opens the settings window.
    fn open_settings(&mut self);
    /// Works the radial menu. [`Server::menu_closed`] gets the outcome.
    fn menu(&mut self, control: MenuControl);
    /// Executable name of a process; empty if unknown.
    fn exe_name(&mut self, pid: u32) -> String;
    /// The button bank that a process uses now, if it has no connection to say
    /// so and that is known; else "".
    fn bank(&mut self, _pid: u32) -> &'static str {
        ""
    }
    /// Gives a key of the device to the application in front, which has no
    /// connection here, because the user chose it in a menu, or gave another
    /// key this meaning.
    fn give_key(&mut self, _key: VirtualKey) {}
}

/// What happens to the radial menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuControl {
    /// Opens a menu under this number, instead of the one that is open, for
    /// the process `pid`.
    Open {
        number: u32,
        menu: &'static Menu,
        pid: u32,
    },
    /// The key that opened it went down again, or up.
    Key(bool),
}

/// The open radial menu.
#[derive(Debug)]
struct OpenMenu {
    number: u32,
    menu: &'static Menu,
    /// The key that opened it.
    key: VirtualKey,
    /// The connection it is for, if the application has one.
    handle: Option<u64>,
}

/// What the server sends to a Magellan app (`docs/spec/magellan.md`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToApp {
    /// A posted message, by registered name.
    Post(&'static str, u32, u64),
    /// A `MotionEvent`, from the sample before scaling (SiApp frame).
    Motion([i32; 6]),
    /// A `WM_COPYDATA` with this dwData.
    CopyData(u64, Vec<u8>),
}

/// What a Magellan app sends to the server's hidden window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FromApp {
    /// `CommandEvent`: code and lParam.
    Command(u32, u64),
    /// One of the three sync messages, by name, with wParam and lParam.
    Sync(&'static str, u32, u32),
    /// A SiSync packet sent as `WM_COPYDATA`.
    Packet(Vec<u8>),
}

/// An event in the form a Magellan app gets it (mwmtrans `UdTransFlush`
/// `0x180004110` and `UdTransSendSync` `0x180004ab0`).
fn to_magellan(event: &Event) -> Option<ToApp> {
    let button = |mask: u32| mask.trailing_zeros();
    match event {
        Event::Spw(e) if e.kind == kind::MOTION => Some(ToApp::Motion(e.motion)),
        Event::Spw(e) if e.kind == kind::ZERO => Some(ToApp::Motion([0; 6])),
        Event::Spw(e) if e.kind == kind::BUTTON => Some(match (e.buttons[2], e.buttons[3]) {
            (0, 0) => return None,
            (0, up) => ToApp::Post(message::BUTTON_RELEASE, button(up), 0),
            (down, _) => {
                let n = button(down);
                ToApp::Post(message::BUTTON_PRESS, n, button_press_lparam(n).into())
            }
        }),
        Event::Spw(_) => None,
        Event::Sync(packet) => match server_sync(packet) {
            ServerSync::Post(name, w, l) => Some(ToApp::Post(name, w, l)),
            ServerSync::CopyData => Some(ToApp::CopyData(COPYDATA_TAG, packet.encode())),
            ServerSync::Unsupported => None,
        },
        // The records without their type word.
        Event::App { .. } => Some(ToApp::CopyData(
            COPYDATA_APP_ACTION,
            event.encode().split_off(4),
        )),
        Event::Cmd { .. } => Some(ToApp::CopyData(
            COPYDATA_V3DCMD,
            event.encode().split_off(4),
        )),
    }
}

/// The device the server reports to clients.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Device {
    /// USB product ID, used as the SiApp device type.
    pub pid: u16,
    /// bcdDevice.
    pub version: u16,
    /// Product name.
    pub name: String,
    /// Number of buttons.
    pub buttons: u32,
    /// HID interface path.
    pub path: String,
}

/// Reply to one request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    /// Header status 1 and this payload.
    Data(Vec<u8>),
    /// Negative header status, no payload.
    Fail(i32),
}

/// How a client wants its buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ButtonStyle {
    /// Type 1 events with bit masks.
    Classic,
    /// Type 0x11 events with a V3DCMD function.
    V3dCmd,
}

/// What a SiGrabAttach_ProcessID handle is attached to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Attached {
    /// The grabber itself (pid −1).
    Grabber(u64),
    /// Every connection of this process.
    Process(u32),
}

/// A key with a long or double press, while it is not clear which it is.
#[derive(Debug, Clone, Copy)]
struct Waiting {
    key: VirtualKey,
    /// It is up again.
    up: bool,
    until: u64,
}

/// What [`Motion`] actions changed.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Changed {
    /// Turning and moving are off.
    turn: bool,
    moves: bool,
    dominant: bool,
    speed: f32,
}

impl Changed {
    /// As the settings say.
    pub const NOTHING: Self = Self {
        turn: false,
        moves: false,
        dominant: false,
        speed: 1.0,
    };

    fn change(&mut self, motion: Motion) {
        // Doubles in three steps.
        const STEP: f32 = 1.26;
        match motion {
            Motion::Turn => self.turn = !self.turn,
            Motion::Move => self.moves = !self.moves,
            Motion::Dominant => self.dominant = !self.dominant,
            Motion::Faster => self.speed = (self.speed * STEP).min(*SPEED.end()),
            Motion::Slower => self.speed = (self.speed / STEP).max(*SPEED.start()),
        }
    }

    /// A speed with the changes.
    pub fn apply(&self, speed: &Speed) -> Speed {
        let mut speed = *speed;
        for (i, off) in speed.off.iter_mut().enumerate() {
            *off |= if i < 3 { self.moves } else { self.turn };
        }
        speed.dominant ^= self.dominant;
        speed.overall *= self.speed;
        speed
    }
}

#[derive(Debug)]
struct Conn {
    handle: u64,
    map_num: u32,
    hwnd: u64,
    dev_id: u32,
    /// Set for handles made by SiGrabAttach_ProcessID: their grabs count
    /// only while what they are attached to has the focus.
    attached: Option<Attached>,
    /// A listener: whether it was sent motion and no zero event since, and
    /// when its next motion event is due.
    heard: bool,
    next_heard: u64,
    pid: u32,
    app: String,
    hash: u32,
    /// Uses the Magellan window messages instead of an event map.
    magellan: bool,
    /// SolidCraft, over its navigation bridge: no event map and no window.
    bridge: bool,
    /// A Magellan app can turn its connection off (command 0x6C35).
    enabled: bool,
    style: ButtonStyle,
    profile: Option<&'static Profile>,
    /// Name of the application in the settings.
    settings: String,
    /// What the keys that are down did, so that the release means the same
    /// even if the bank changed in between.
    actions: Vec<(VirtualKey, Action)>,
    /// Classic button state (`bData` "current").
    button_mask: u32,
    last_event: u64,
    /// Enabled axes, TX..RZ in bits 0..5.
    axes_mask: u32,
    dominant: bool,
    /// Overall, then TX..RZ (items 0x0E..=0x14).
    scales: [f32; 7],
    /// One flag per grab type.
    grabs: u8,
    /// When the connection last took a grabbing type; the newest grabber
    /// gets the events.
    grab_seq: u64,
    /// Banks the client created, in order (SiSyncCreateButtonBank).
    banks: Vec<String>,
    /// Current button bank; empty until the client sets one.
    bank: String,
    /// Group of the current bank (SiSyncSetCurrentButtonBankGroup).
    bank_group: String,
}

/// What a hint is about.
#[derive(Debug, PartialEq, Eq)]
enum HintKey {
    Id(u32),
    Name(String),
}

/// A hint's value.
#[derive(Debug, PartialEq, Eq)]
enum Hint {
    /// Bool, int, or the bits of an `f32`.
    Number(u32),
    Text(String),
}

/// Parses the OPEN hint blob, entries of `{u32 1, u32 id, u32 type, value}`
/// or `{u32 2, string name, u32 type, value}`. Types 1 bool, 2 int and 3
/// float are one dword, type 4 is a string: `u32 bytes`, then UTF-16.
/// From the OPENs in the oracle traces and siappdll x64 4.3.26171.3006
/// `0x180049bd0..0x180049c10`. Stops at the first entry it does not
/// understand.
fn parse_hints(blob: &[u8]) -> Vec<(HintKey, Hint)> {
    fn text(r: &mut Reader<'_>) -> Result<String, DecodeError> {
        let n = r.u32()? as usize;
        Ok(tidy3dmouse_spw_proto::codec::from_utf16z(r.bytes(n)?))
    }
    fn entry(r: &mut Reader<'_>) -> Result<(HintKey, Hint), DecodeError> {
        let key = match r.u32()? {
            1 => HintKey::Id(r.u32()?),
            2 => HintKey::Name(text(r)?),
            _ => return Err(DecodeError::Invalid("hint key")),
        };
        let value = match r.u32()? {
            1..=3 => Hint::Number(r.u32()?),
            4 => Hint::Text(text(r)?),
            _ => return Err(DecodeError::Invalid("hint type")),
        };
        Ok((key, value))
    }
    let mut r = Reader::new(blob);
    let mut out = Vec::new();
    while let Ok(h) = entry(&mut r) {
        out.push(h);
    }
    out
}

/// Hint that 3DxTest and every NavLib client send and TDxInput does not; the
/// first group gets V3DCMD events, the second classic ones [inferred].
const HINT_V3DCMD: u32 = 3;

/// Device type a Magellan app is told. The stock server gives 1 for a
/// SpaceMouse Pro (`solidworks-session` trace), not its product ID.
const MAGELLAN_DEVICE_TYPE: u64 = 1;

/// HID frame (X right, Y towards the user, Z down) to SiApp frame (X right,
/// Y up, Z away from the user): Y and Z swap and change sign, for both
/// translation and rotation (s80trans `0x18000d390`).
pub fn siapp_frame(a: Axes) -> [i32; 6] {
    let a = a.map(i32::from);
    [a[0], -a[2], -a[1], a[3], -a[5], -a[4]]
}

/// Classic button bit of a virtual key under the stock default profile, from
/// the `actions-sample` and `tdxinput` traces: Menu is bit 31, the view keys
/// use their V3DK value, other keys send nothing.
fn classic_bit(key: VirtualKey) -> Option<u32> {
    match key.value() {
        1 => Some(31),
        v @ 3..=12 => Some(v),
        _ => None,
    }
}

/// Keys the stock default profile sends as V3DCMDs (`3dxtest-buttons`,
/// `kicad`, `fusion` traces: 1–16). Keys 5–10 are inferred. Esc, Alt, Shift
/// and Ctrl are keystrokes, not events.
fn v3dcmd(key: VirtualKey) -> Option<u32> {
    match key.value() {
        v @ 1..=22 => Some(v),
        _ => None,
    }
}

/// Button names the stock server reports (`tdxinput` trace, buttons 1–15).
fn button_name(button: u32) -> &'static str {
    match button {
        1 => "Menu",
        2 => "Fit",
        3 => "T",
        5 => "R",
        6 => "F",
        9 => "Roll +",
        13 => "1",
        14 => "2",
        15 => "3",
        16 => "4",
        _ => "",
    }
}

fn u32s(values: &[u32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn named(status: i32, name: &str) -> Vec<u8> {
    let mut w = Writer::new();
    w.i32(status).cstr(name, NAME_LEN);
    w.into_bytes()
}

/// The server.
#[derive(Debug)]
pub struct Server {
    message: u32,
    connected: bool,
    /// Kept after unplugging, so open clients still get sensible answers.
    device: Device,
    conns: Vec<Conn>,
    next_handle: u64,
    foreground: u32,
    focused: Option<u64>,
    /// The focus before attached handles are considered.
    base: Option<u64>,
    /// The event a filter has and has not answered yet: (filter, target,
    /// event). 3DxService stalls the device meanwhile (`0x14004b880`).
    filtering: Option<(u64, u64, Event)>,
    /// Events for the focus that wait behind `filtering`.
    pending: VecDeque<(u64, Event)>,
    /// Counter for `Conn::grab_seq`.
    grab_seq: u64,
    /// LED state last written to the device.
    led_on: bool,
    /// Connection whose SiSetLEDs is in effect, and whether it wants light.
    led_owner: Option<u64>,
    led_wanted: bool,
    /// What the user wants, which counts more.
    light: Light,
    /// SiSync LED and LCD backlight intensity, device-wide.
    led_intensity: f32,
    lcd_intensity: f32,
    /// Queries to send: when, and to which handle.
    queries: Vec<(u64, u64)>,
    /// Current deflection, SiApp frame.
    axes: [i32; 6],
    /// Connection that got motion and not yet a zero event.
    moving: Option<u64>,
    next_motion: u64,
    /// Keys whose press went to `focused`.
    held: Vec<VirtualKey>,
    waiting: Option<Waiting>,
    /// Keys whose long or double press is going on.
    extra: Vec<VirtualKey>,
    changed: Changed,
    /// Keyboard keys held down for the user, by device key.
    typed: Vec<(VirtualKey, u16)>,
    menu: Option<OpenMenu>,
    /// The key that was pressed again while its menu was open, until it is
    /// released.
    menu_key: Option<VirtualKey>,
    /// Number of the last menu.
    menus: u32,
    settings: settings::Active,
    /// wParam counter: advances on motion and zero events, server-wide.
    counter: u8,
    quit: bool,
}

impl Server {
    /// `message` is the id of the registered `SpaceWareMessage00`.
    pub fn new(message: u32) -> Self {
        Self {
            message,
            connected: false,
            device: Device::default(),
            conns: Vec::new(),
            // Fits in 31 bits: WOW64 clients keep only the low half.
            next_handle: 0x0001_0000,
            foreground: 0,
            focused: None,
            base: None,
            filtering: None,
            pending: VecDeque::new(),
            grab_seq: 0,
            led_on: true,
            led_owner: None,
            led_wanted: true,
            light: Light::default(),
            led_intensity: 1.0,
            lcd_intensity: 1.0,
            queries: Vec::new(),
            axes: [0; 6],
            moving: None,
            next_motion: 0,
            held: Vec::new(),
            waiting: None,
            extra: Vec::new(),
            changed: Changed::NOTHING,
            typed: Vec::new(),
            menu: None,
            menu_key: None,
            menus: 0,
            settings: settings::Active::default(),
            counter: 0,
            quit: false,
        }
    }

    /// Takes over the user's settings.
    pub fn set_settings(&mut self, settings: Settings, p: &mut impl Platform) {
        self.light = settings.light;
        self.settings.update(settings);
        self.show_led(p);
    }

    /// The deflection as a connection gets it.
    fn deflection(&self, handle: u64) -> Option<[i32; 6]> {
        let c = self.conns.iter().find(|c| c.handle == handle)?;
        let speed = self.changed.apply(self.settings.speed(&c.settings));
        Some(c.filter(speed.apply(self.axes)))
    }

    /// Whether the user gave this keyboard key of the device another meaning
    /// in the application in front.
    fn replaced(&self, key: VirtualKey, p: &mut impl Platform) -> bool {
        match self.conns.iter().find(|c| Some(c.handle) == self.focused) {
            Some(c) => self.settings.replaced(&c.settings, &c.bank, key),
            None => {
                let exe = p.exe_name(self.foreground);
                let bank = p.bank(self.foreground);
                self.settings.unconnected(&exe, bank, key).is_some()
            }
        }
    }

    /// Whether the application in front handles this key of the device
    /// itself. Not while it is connected.
    fn handled(&self, key: VirtualKey, p: &mut impl Platform) -> bool {
        let app = profile::find(&p.exe_name(self.foreground), "");
        self.focused.is_none() && app.is_some_and(|a| a.handles(self.device.pid, key))
    }

    /// Number of open connections.
    pub fn connections(&self) -> usize {
        self.conns.len()
    }

    /// Whether a client asked the server to quit.
    pub fn quit_requested(&self) -> bool {
        self.quit
    }

    fn conn(&mut self, handle: u64) -> Option<&mut Conn> {
        self.conns.iter_mut().find(|c| c.handle == handle)
    }

    // ----- requests -----

    /// Handles one request. `None` means the command has no reply; a client
    /// that waits for one anyway gets [`STATUS_NO_REPLY`].
    pub fn request(
        &mut self,
        cmd: i32,
        payload: &[u8],
        now: u64,
        p: &mut impl Platform,
    ) -> Option<Reply> {
        if cmd == CMD_QUIT {
            self.quit = true;
            return Some(Reply::Data(u32s(&[0])));
        }
        let Some(command) = u32::try_from(cmd).ok().and_then(Command::from_u32) else {
            tracing::warn!(cmd, "unknown command");
            return Some(Reply::Fail(STATUS_UNKNOWN));
        };
        tracing::debug!(?command, len = payload.len(), "request");
        let result = match command {
            Command::Handshake => Ok(Some(HandshakeReply::STOCK.encode())),
            Command::Init => Reader::new(payload)
                .u64()
                .map(|v| Some(u32s(&[if v == 1 { 0 } else { u32::MAX }]))),
            // siappdll keeps the count as its "initialized" marker, so it
            // must not be zero. Devices can arrive later by hot-plug.
            Command::NumDevices => Ok(Some(u32s(&[1]))),
            Command::GetDriverInfo => Ok(Some(driver_info().encode())),
            Command::Open | Command::OpenPort => self.open(command, payload, now, p).map(Some),
            _ => self.conn_request(command, payload, now, p),
        };
        match result {
            Ok(reply) => reply.map(Reply::Data),
            Err(e) => {
                tracing::warn!(?command, len = payload.len(), %e, "bad request");
                Some(Reply::Fail(STATUS_SHORT))
            }
        }
    }

    /// Requests addressed to an open connection.
    fn conn_request(
        &mut self,
        cmd: Command,
        payload: &[u8],
        now: u64,
        p: &mut impl Platform,
    ) -> Result<Option<Vec<u8>>, DecodeError> {
        let (wire, rest) = split_handle(payload, HandleWidth::Eight)?;
        let mut args = Reader::new(rest);
        // Like the stock server, compare the low 32 bits only.
        let known = self.conn(wire & 0xFFFF_FFFF).map(|c| c.handle);
        let status = if known.is_some() { 0 } else { BAD_HANDLE };
        if known.is_none() {
            tracing::warn!(?cmd, wire, "unknown handle");
        }
        Ok(match cmd {
            Command::Close => {
                if let Some(h) = known {
                    self.close(h, now, p);
                }
                None
            }
            Command::Grab => {
                let _exclusive = args.u32()?;
                if let Some(h) = known {
                    self.grab_set(h, GRAB_APP_SOFT, now, p);
                }
                Some(u32s(&[status as u32]))
            }
            Command::Release => {
                if let Some(h) = known {
                    self.grab_remove(h, GRAB_APP_SOFT, now, p);
                }
                None
            }
            Command::GrabSetType | Command::GrabRemoveType => {
                let kind = args.u32()?;
                match known {
                    Some(h) if kind < GRAB_TYPES && cmd == Command::GrabSetType => {
                        self.grab_set(h, kind, now, p)
                    }
                    Some(h) if kind < GRAB_TYPES => self.grab_remove(h, kind, now, p),
                    _ => {}
                }
                None
            }
            Command::GrabFilterResponse => {
                // The SiGetEventData the event came with; not needed here.
                args.bytes(FILTER_HEADER)?;
                let response = args.u32()?;
                let len = args.u32()? as usize;
                let data = args.bytes(len.min(args.remaining().len()))?;
                if let Some(h) = known {
                    self.filter_response(h, response, data, now, p);
                }
                None
            }
            Command::SetLeds => {
                let mask = args.u32()?;
                if known.is_some() {
                    self.led_owner = known;
                    self.led_wanted = mask != 0;
                    self.show_led(p);
                }
                None
            }
            Command::GetDeviceInfo => Some(device_info(status, &self.device).encode()),
            Command::GetDevicePort => Some(
                DevicePortReply {
                    status,
                    port: dev_port(&self.device),
                }
                .encode(),
            ),
            Command::GetDeviceName => Some(named(status, &self.device.name)),
            Command::GetButtonName | Command::GetButtonNameV3dk => {
                Some(named(status, button_name(args.u32()?)))
            }
            Command::GetButtonV3dk => Some(u32s(&[status as u32, args.u32()?])),
            Command::GetDeviceImageFileName => Some(u32s(&[SPW_ERROR as u32])),
            Command::SyncGet => {
                let packet = SyncPacket::decode(rest)?;
                // What the client can take, as s80trans computes it
                // (`0x180006d00`): the request is padded to that size.
                let room = payload.len() - 4;
                let reply = match known {
                    None => SyncReply::Error(BAD_HANDLE),
                    Some(h) => self.sync_get(h, &packet, room),
                };
                Some(reply.encode())
            }
            Command::SyncSet => {
                let packet = SyncPacket::decode(rest)?;
                if let Some(h) = known {
                    self.sync_set(h, &packet, now, p)?;
                }
                None
            }
            Command::Resync => {
                let map = known.and_then(|h| self.conn(h)).map(|c| c.map_num);
                let seq = map.map_or(0, |m| p.resync(m));
                Some(seq.to_le_bytes().to_vec())
            }
            Command::GrabAttachProcessId => {
                let pid = args.u32()?;
                Some(match known {
                    Some(h) => self.attach(h, pid, p),
                    None => attach_reply(BAD_HANDLE, 0, u32::MAX, 0),
                })
            }
            // Accepted and ignored: LCD images (no device with a display to
            // test) and UI modes (Phase 10).
            _ => {
                tracing::debug!(?cmd, "ignored");
                None
            }
        })
    }

    /// The reply to a SiSync get.
    fn sync_get(&mut self, handle: u64, packet: &SyncPacket, room: usize) -> SyncReply {
        let device_wide = match packet.item {
            item::LED_INTENSITY => self.led_intensity,
            item::LCD_BACKLIGHT_INTENSITY => self.lcd_intensity,
            _ => {
                return match self.conn(handle) {
                    Some(c) => c.sync_get(packet, room),
                    None => SyncReply::Error(BAD_HANDLE),
                };
            }
        };
        get_reply(packet, u32s(&[device_wide.to_bits()]), room)
    }

    /// Applies a SiSync set or command.
    fn sync_set(
        &mut self,
        handle: u64,
        packet: &SyncPacket,
        now: u64,
        p: &mut impl Platform,
    ) -> Result<(), DecodeError> {
        let slot = match (packet.opcode, packet.item) {
            (Opcode::Set, item::LED_INTENSITY) => &mut self.led_intensity,
            (Opcode::Set, item::LCD_BACKLIGHT_INTENSITY) => &mut self.lcd_intensity,
            _ => {
                if let Some(c) = self.conn(handle) {
                    c.sync_set(packet)?;
                }
                self.pump_motion(now, p);
                return Ok(());
            }
        };
        let v = f32::from_bits(Reader::new(&packet.args).u32()?);
        if v.is_finite() {
            *slot = v;
        }
        Ok(())
    }

    // ----- Magellan apps -----

    /// Handles what a Magellan app sent to the hidden window (mwmtrans
    /// `0x1800082f0`).
    pub fn magellan(&mut self, message: FromApp, now: u64, p: &mut impl Platform) {
        tracing::debug!(?message, "magellan");
        let packet = match message {
            FromApp::Command(code, lparam) => {
                self.magellan_command(code & 0xFFFF, lparam, now, p);
                return;
            }
            FromApp::Sync(name, wparam, lparam) => app_sync(name, wparam, lparam),
            FromApp::Packet(data) => SyncPacket::decode(&data).ok(),
        };
        let Some(packet) = packet else {
            tracing::warn!("bad Magellan sync message");
            return;
        };
        // SolidWorks sends its first packets before it knows its code; the
        // stock server drops them too.
        let Some(handle) = self.by_hash(packet.hash_code) else {
            tracing::debug!(?packet, "no app with this code");
            return;
        };
        if packet.opcode == Opcode::Get {
            if let SyncReply::Ok(reply) = self.sync_get(handle, &packet, usize::MAX) {
                self.emit(handle, &Event::Sync(reply), p);
            }
        } else if let Err(e) = self.sync_set(handle, &packet, now, p) {
            tracing::warn!(?packet, %e, "bad Magellan packet");
        }
    }

    fn by_hash(&self, hash: u32) -> Option<u64> {
        let same = |c: &&Conn| c.magellan && c.hash & 0xFFFF == hash & 0xFFFF;
        self.conns.iter().rev().find(same).map(|c| c.handle)
    }

    fn magellan_command(&mut self, code: u32, lparam: u64, now: u64, p: &mut impl Platform) {
        match code {
            command::REGISTER_WINDOW => self.magellan_register(lparam, now, p),
            command::SET_ENABLED => {
                let handle = self.by_hash((lparam >> 16) as u32);
                if let Some(c) = handle.and_then(|h| self.conn(h)) {
                    c.enabled = lparam & 0xFFFF != 0;
                    self.refocus(now, p);
                }
            }
            command::GET_DEVICE_TYPE => p.send_magellan(
                lparam,
                ToApp::Post(message::COMMAND, command::DEVICE_TYPE, MAGELLAN_DEVICE_TYPE),
            ),
            command::GET_DEVICE_PORT => p.send_magellan(
                lparam,
                ToApp::Post(
                    message::COMMAND,
                    command::DEVICE_PORT,
                    DEVICE_PORT_LPARAM.into(),
                ),
            ),
            _ => {}
        }
    }

    /// Apps register again each time they are activated; that makes their
    /// window the newest and repeats the query.
    fn magellan_register(&mut self, hwnd: u64, now: u64, p: &mut impl Platform) {
        let known = |c: &Conn| c.magellan && c.hwnd == hwnd;
        let handle = if let Some(i) = self.conns.iter().position(known) {
            let c = self.conns.remove(i);
            let handle = c.handle;
            self.conns.push(c);
            handle
        } else {
            let Some(link) = p.open_magellan(hwnd) else {
                tracing::debug!(hwnd, "not registered");
                return;
            };
            tracing::info!(exe = link.exe, pid = link.pid, hwnd, "Magellan app");
            // SolidWorks gets V3DCMDs, Cube3D button messages (their traces).
            // The stock server decides by application profile.
            let style = if link.exe.eq_ignore_ascii_case("SLDWORKS.EXE") {
                ButtonStyle::V3dCmd
            } else {
                ButtonStyle::Classic
            };
            let hash = server_hash_code(link.exe.as_bytes(), hwnd as u32);
            let profile = profile::find(&link.exe, "");
            self.next_handle += 0x10;
            let handle = self.next_handle;
            self.conns.push(Conn {
                magellan: true,
                profile,
                settings: settings::app_name(&link.exe, ""),
                ..Conn::new(
                    handle,
                    link.map_num,
                    hwnd,
                    0,
                    link.pid,
                    link.exe,
                    hash,
                    style,
                )
            });
            handle
        };
        self.refocus(now, p);
        self.query(self.focused.filter(|&f| f == handle), now);
    }

    // ----- SolidCraft -----

    /// SolidCraft connected to its navigation bridge.
    pub fn bridge_opened(&mut self, link: Link, now: u64, p: &mut impl Platform) {
        tracing::info!(exe = link.exe, pid = link.pid, "SolidCraft connected");
        p.send_bridge(link.map_num, &bridge::greeting(&self.device.name));
        // It is asked for by name, as only SolidCraft speaks this protocol:
        // its file could be called something else.
        let profile = profile::find(bridge::EXE, "");
        self.next_handle += 0x10;
        self.conns.push(Conn {
            bridge: true,
            profile,
            settings: settings::app_name(bridge::EXE, ""),
            ..Conn::new(
                self.next_handle,
                link.map_num,
                0,
                0,
                link.pid,
                link.exe,
                0,
                ButtonStyle::V3dCmd,
            )
        });
        self.refocus(now, p);
    }

    // ----- opening and closing -----

    fn open(
        &mut self,
        cmd: Command,
        payload: &[u8],
        now: u64,
        p: &mut impl Platform,
    ) -> Result<Vec<u8>, DecodeError> {
        let req = OpenRequest::decode(cmd, payload, HandleWidth::Eight)?;
        let Some(link) = p.open_link(req.hwnd) else {
            tracing::warn!(app = req.app_name, hwnd = req.hwnd, "open failed");
            return Ok(match req.target {
                OpenTarget::Device(_) => open_reply(SPW_ERROR, 0, u32::MAX, u32::MAX, 0),
                OpenTarget::Port(port) => OpenPortReply {
                    status: SPW_ERROR,
                    handle: 0,
                    port,
                    map_num: u32::MAX,
                    message: 0,
                }
                .encode(HandleWidth::Eight),
            });
        };
        self.next_handle += 0x10;
        let handle = self.next_handle;
        let hints = parse_hints(&req.hints);
        let style = if hints.contains(&(HintKey::Id(HINT_V3DCMD), Hint::Number(1))) {
            ButtonStyle::V3dCmd
        } else {
            ButtonStyle::Classic
        };
        let map_num = link.map_num;
        tracing::info!(
            app = req.app_name,
            exe = link.exe,
            pid = link.pid,
            map_num,
            ?hints,
            "open"
        );
        let dev_id = match req.target {
            OpenTarget::Device(id) => id,
            OpenTarget::Port(_) => 0,
        };
        let hash = server_hash_code(link.exe.as_bytes(), req.hwnd as u32);
        let profile = profile::find(&link.exe, &req.app_name);
        let settings = settings::app_name(&link.exe, &req.app_name);
        self.conns.push(Conn::new(
            handle,
            map_num,
            req.hwnd,
            dev_id,
            link.pid,
            req.app_name,
            hash,
            style,
        ));
        if let Some(c) = self.conns.last_mut() {
            c.profile = profile;
            c.settings = settings;
        }
        self.refocus(now, p);
        // OPEN re-queries whoever has the focus (`kicad` trace), or the new
        // client if nobody has it. Never before the client can listen.
        self.queries.retain(|q| q.1 != handle);
        self.query(self.focused.or(Some(handle)), now + OPEN_QUERY_DELAY);
        Ok(match req.target {
            OpenTarget::Device(id) => open_reply(0, handle, id, map_num, self.message),
            OpenTarget::Port(_) => OpenPortReply {
                status: 0,
                handle,
                port: dev_port(&self.device),
                map_num,
                message: self.message,
            }
            .encode(HandleWidth::Eight),
        })
    }

    fn close(&mut self, handle: u64, now: u64, p: &mut impl Platform) {
        let Some(i) = self.conns.iter().position(|c| c.handle == handle) else {
            return;
        };
        let c = self.conns.remove(i);
        tracing::info!(app = c.app, map_num = c.map_num, "close");
        self.filter_gone(handle, p);
        self.queries.retain(|q| q.1 != handle);
        for slot in [&mut self.focused, &mut self.moving] {
            if *slot == Some(handle) {
                *slot = None;
            }
        }
        p.close_link(c.map_num);
        if self.led_owner == Some(handle) {
            self.led_owner = None;
            self.led_wanted = true;
            self.show_led(p);
        }
        self.refocus(now, p);
    }

    /// Drops the connections whose client is gone.
    pub fn clients_died(&mut self, maps: &[u32], now: u64, p: &mut impl Platform) {
        let dead: Vec<u64> = self
            .conns
            .iter()
            .filter(|c| maps.contains(&c.map_num))
            .map(|c| c.handle)
            .collect();
        for h in dead {
            self.close(h, now, p);
        }
    }

    // ----- grabs and LEDs -----

    /// SiGrabAttach_ProcessID: a new handle on the grabber's window whose
    /// grabs apply while `pid`'s connections (or, for −1, the grabber) have
    /// the focus (3DxService `0x14007a0a0`, "AddAttachedAppHdls").
    fn attach(&mut self, grabber: u64, pid: u32, p: &mut impl Platform) -> Vec<u8> {
        let Some(g) = self.conns.iter().find(|c| c.handle == grabber) else {
            return attach_reply(BAD_HANDLE, 0, u32::MAX, 0);
        };
        let (hwnd, dev_id, app, hash, style) = (g.hwnd, g.dev_id, g.app.clone(), g.hash, g.style);
        let Some(link) = p.open_link(hwnd) else {
            return attach_reply(SPW_ERROR, 0, u32::MAX, 0);
        };
        self.next_handle += 0x10;
        let handle = self.next_handle;
        let attached = match pid {
            u32::MAX => Attached::Grabber(grabber),
            pid => Attached::Process(pid),
        };
        tracing::info!(grabber, ?attached, map_num = link.map_num, "attach");
        self.conns.push(Conn {
            attached: Some(attached),
            ..Conn::new(
                handle,
                link.map_num,
                hwnd,
                dev_id,
                link.pid,
                app,
                hash,
                style,
            )
        });
        attach_reply(0, handle, link.map_num, self.message)
    }

    /// The connection that grabbed the device last and still has it.
    /// Attached handles only grab through [`Server::refocus`].
    fn grabbed(&self) -> Option<u64> {
        self.conns
            .iter()
            .filter(|c| c.grabs & GRABBING != 0 && c.attached.is_none())
            .max_by_key(|c| c.grab_seq)
            .map(|c| c.handle)
    }

    /// Whether an attached handle applies while `base` has the focus.
    fn applies(&self, c: &Conn) -> bool {
        match c.attached {
            None => true,
            Some(Attached::Grabber(g)) => self.base == Some(g),
            Some(Attached::Process(pid)) => self
                .base
                .and_then(|b| self.conns.iter().find(|c| c.handle == b))
                .is_some_and(|b| b.pid == pid),
        }
    }

    /// Connections that get a copy of the focus's motion and buttons.
    fn listeners(&self) -> Vec<u64> {
        let mask = match self.focused.and_then(|f| self.filter_for(f)) {
            Some(_) => 1 << 6,
            None => LISTENING,
        };
        self.with_grab(mask)
            .into_iter()
            .filter(|&h| Some(h) != self.focused)
            .collect()
    }

    /// Connections that hold one of the grab types in `mask` and apply now.
    fn with_grab(&self, mask: u8) -> Vec<u64> {
        self.conns
            .iter()
            .filter(|c| c.grabs & mask != 0 && self.applies(c))
            .map(|c| c.handle)
            .collect()
    }

    /// The filter that events for `target` pass through: the newest.
    fn filter_for(&self, target: u64) -> Option<u64> {
        self.conns
            .iter()
            .filter(|c| c.grabs & 1 << GRAB_FILTER != 0 && c.handle != target)
            .filter(|c| self.applies(c))
            .max_by_key(|c| c.grab_seq)
            .map(|c| c.handle)
    }

    /// An event for the focus: straight there, or through a filter. While a
    /// filter has an event, the next ones wait; a newer motion event
    /// replaces a waiting one.
    fn deliver(&mut self, target: u64, event: Event, p: &mut impl Platform) {
        let Some(filter) = self.filter_for(target) else {
            self.emit(target, &event, p);
            return;
        };
        if self.filtering.is_some() {
            let motion = |e: &Event| matches!(e, Event::Spw(s) if s.kind == kind::MOTION);
            match self.pending.back_mut() {
                Some(last) if last.0 == target && motion(&last.1) && motion(&event) => {
                    last.1 = event;
                }
                _ => self.pending.push_back((target, event)),
            }
            return;
        }
        self.emit(filter, &event, p);
        self.filtering = Some((filter, target, event));
    }

    /// SiGrabFilterResponse: a nonzero response passes the filter's event on
    /// to the focus, zero drops it; post-filter listeners get it either way
    /// (3DxService `0x14007a730` resumes dispatch with type mask 0xFF or
    /// 0x10).
    fn filter_response(
        &mut self,
        handle: u64,
        response: u32,
        data: &[u8],
        _now: u64,
        p: &mut impl Platform,
    ) {
        let Some((filter, target, _)) = self.filtering.take_if(|h| h.0 == handle) else {
            tracing::debug!(handle, "filter response without a held event");
            return;
        };
        match Event::decode(data) {
            Ok(event) => {
                for l in self.with_grab(1 << GRAB_POST_FILTER_LISTENER) {
                    if l != target && l != filter {
                        self.emit(l, &event, p);
                    }
                }
                if response != 0 {
                    self.emit(target, &event, p);
                }
            }
            Err(e) => tracing::warn!(?e, "bad filter response"),
        }
        self.next_pending(p);
    }

    /// A filter closed or stopped filtering: what it held goes on unchanged.
    fn filter_gone(&mut self, handle: u64, p: &mut impl Platform) {
        if let Some((_, target, event)) = self.filtering.take_if(|h| h.0 == handle) {
            self.emit(target, &event, p);
            self.next_pending(p);
        }
    }

    fn next_pending(&mut self, p: &mut impl Platform) {
        while self.filtering.is_none() {
            let Some((target, event)) = self.pending.pop_front() else {
                return;
            };
            if self.conns.iter().any(|c| c.handle == target) {
                self.deliver(target, event, p);
            }
        }
    }

    fn grab_set(&mut self, handle: u64, kind: u32, now: u64, p: &mut impl Platform) {
        self.grab_seq += 1;
        let seq = self.grab_seq;
        let Some(c) = self.conn(handle) else { return };
        c.grabs |= 1 << kind;
        if GRABBING & 1 << kind == 0 {
            return;
        }
        c.grab_seq = seq;
        self.refocus(now, p);
        self.query(Some(handle), now);
    }

    fn grab_remove(&mut self, handle: u64, kind: u32, now: u64, p: &mut impl Platform) {
        let had = self.focused == Some(handle);
        let Some(c) = self.conn(handle) else { return };
        let was_grabbing = c.grabs & GRABBING != 0;
        c.grabs &= !(1 << kind);
        let (grabbing, stop_heard) = (c.grabs & GRABBING != 0, c.grabs & LISTENING == 0 && c.heard);
        // A listener that stops listening while moving gets its zero.
        if stop_heard {
            c.heard = false;
            self.emit_zero(handle, now, p);
        }
        if kind == GRAB_FILTER {
            self.filter_gone(handle, p);
        }
        if was_grabbing && !grabbing {
            self.refocus(now, p);
            // The stock server sends a zero event and queries again even if
            // the focus stays here (`kicad` trace).
            if had && self.focused == Some(handle) {
                self.zero(Some(handle), now, p);
                self.query(Some(handle), now);
            }
        }
    }

    /// Switches the light if it is not as it should be.
    fn show_led(&mut self, p: &mut impl Platform) {
        let on = match self.light {
            Light::Applications => self.led_wanted,
            Light::On => true,
            Light::Off => false,
        };
        if self.led_on == on {
            return;
        }
        self.led_on = on;
        if let Some(report) = led_report(self.device.pid, on).filter(|_| self.connected) {
            p.write_report(&self.device.path, &report);
        }
    }

    // ----- focus -----

    /// Tells the server which process owns the foreground window.
    pub fn set_foreground(&mut self, pid: u32, now: u64, p: &mut impl Platform) {
        if self.foreground != pid {
            self.foreground = pid;
            self.refocus(now, p);
        }
    }

    /// The process that owns it.
    pub fn foreground(&self) -> u32 {
        self.foreground
    }

    /// Picks the connection that gets events: the one that grabbed the
    /// device (NavLib clients do, also when their UI is in another process,
    /// like the browser bridge), else the newest one of the foreground
    /// process.
    fn refocus(&mut self, now: u64, p: &mut impl Platform) {
        self.base = self.grabbed().or_else(|| {
            self.conns
                .iter()
                .rev()
                .find(|c| c.pid == self.foreground && c.attached.is_none() && c.enabled)
                .map(|c| c.handle)
        });
        // An attached handle with a grab takes over from what it is attached
        // to.
        let target = self
            .conns
            .iter()
            .filter(|c| c.attached.is_some() && c.grabs & GRABBING != 0 && self.applies(c))
            .max_by_key(|c| c.grab_seq)
            .map(|c| c.handle)
            .or(self.base);
        if target == self.focused {
            return;
        }
        // Also without motion (`actions-sample` trace, t=135838).
        self.zero(self.focused, now, p);
        // Too late for a second press, and for what was not decided.
        self.waiting.take_if(|w| w.up);
        for key in std::mem::take(&mut self.held) {
            if self.waiting.take_if(|w| w.key == key).is_none() {
                self.key_up(key, now, p);
            }
        }
        self.focused = target;
        self.query(target, now);
    }

    fn query(&mut self, handle: Option<u64>, at: u64) {
        if let Some(h) = handle
            && !self.queries.iter().any(|q| q.1 == h)
        {
            self.queries.push((at, h));
        }
    }

    // ----- events -----

    fn emit(&mut self, handle: u64, event: &Event, p: &mut impl Platform) {
        let kind = match event {
            Event::Spw(e) => e.kind,
            Event::App { .. } => kind::APP,
            Event::Sync(_) => kind::SYNC,
            Event::Cmd { .. } => kind::CMD,
        };
        if matches!(kind, kind::MOTION | kind::ZERO) {
            self.counter = self.counter.wrapping_add(1);
        }
        let counter = self.counter;
        tracing::trace!(handle, counter, ?event, "event");
        match self.conn(handle) {
            Some(c) if c.magellan => {
                if let Some(message) = to_magellan(event) {
                    p.send_magellan(c.hwnd, message);
                }
            }
            Some(c) if c.bridge => {
                if let Some(line) = bridge::message(event) {
                    p.send_bridge(c.map_num, &line);
                }
            }
            Some(c) => p.send(c.map_num, kind, counter, &event.encode()),
            None => {}
        }
    }

    /// Sends a motion or zero event with its period.
    fn emit_spaceball(&mut self, handle: u64, mut e: SpwEvent, now: u64, p: &mut impl Platform) {
        let Some(c) = self.conn(handle) else { return };
        let dt = now.saturating_sub(c.last_event);
        c.last_event = now;
        e.period = if (1..=MAX_PERIOD).contains(&dt) {
            dt as i32
        } else {
            DEFAULT_PERIOD
        };
        self.send_app(handle, Event::Spw(e), p);
    }

    fn zero(&mut self, handle: Option<u64>, now: u64, p: &mut impl Platform) {
        self.moving = None;
        if let Some(h) = handle {
            self.emit_zero(h, now, p);
        }
    }

    fn emit_zero(&mut self, handle: u64, now: u64, p: &mut impl Platform) {
        let zero = SpwEvent {
            kind: kind::ZERO,
            ..SpwEvent::default()
        };
        self.emit_spaceball(handle, zero, now, p);
    }

    fn pump_motion(&mut self, now: u64, p: &mut impl Platform) {
        for l in self.listeners() {
            self.pump_listener(l, now, p);
        }
        let Some((h, out)) = self.focused.and_then(|h| Some((h, self.deflection(h)?))) else {
            return;
        };
        if out == [0; 6] {
            if self.moving.is_some() {
                self.zero(Some(h), now, p);
            }
        } else if self.moving != Some(h) || now + MOTION_SLACK >= self.next_motion {
            self.moving = Some(h);
            self.next_motion = now + MOTION_INTERVAL;
            self.emit_spaceball(h, SpwEvent::motion(out), now, p);
        }
    }

    /// Motion for a listener, paced like the focus's.
    fn pump_listener(&mut self, handle: u64, now: u64, p: &mut impl Platform) {
        let Some(out) = self.deflection(handle) else {
            return;
        };
        let Some(c) = self.conn(handle) else { return };
        if out == [0; 6] {
            if c.heard {
                c.heard = false;
                self.emit_zero(handle, now, p);
            }
        } else if !c.heard || now + MOTION_SLACK >= c.next_heard {
            c.heard = true;
            c.next_heard = now + MOTION_INTERVAL;
            self.emit_spaceball(handle, SpwEvent::motion(out), now, p);
        }
    }

    /// New axis values from the device, in the HID frame.
    pub fn motion(&mut self, axes: Axes, now: u64, p: &mut impl Platform) {
        self.axes = siapp_frame(axes);
        self.pump_motion(now, p);
    }

    /// A button changed.
    pub fn button(&mut self, key: VirtualKey, pressed: bool, now: u64, p: &mut impl Platform) {
        if pressed && self.handled(key, p) {
            return;
        }
        let keyboard = profile::keyboard_key(key).filter(|_| {
            if pressed {
                !self.replaced(key, p)
            } else {
                !self.held.contains(&key)
            }
        });
        if let Some(k) = keyboard {
            // Like the keyboard's own: held down as long as the device key,
            // whatever window comes to the front meanwhile. Clients get no
            // event (`3dxtest-buttons` trace).
            let down = self.typed.iter().position(|t| t.0 == key);
            match (down, pressed) {
                (None, true) => self.typed.push((key, k)),
                (Some(i), false) => {
                    self.typed.remove(i);
                }
                _ => return,
            }
            p.type_keys(&[(k, pressed)]);
            return;
        }
        if self.menu.as_ref().is_some_and(|m| m.key == key) {
            p.menu(MenuControl::Key(pressed));
            if pressed {
                self.menu_key = Some(key);
                return;
            }
        }
        // The app did not get the press, so it does not get the release.
        if !pressed && self.menu_key.take_if(|k| *k == key).is_some() {
            return;
        }
        match (self.held.iter().position(|&k| k == key), pressed) {
            (None, true) => self.held.push(key),
            (Some(i), false) => {
                self.held.remove(i);
            }
            // Repeated press, or a release of a key that was pressed before
            // the focus moved here.
            _ => return,
        }
        if pressed {
            self.key_down(key, now, p);
        } else {
            self.key_up(key, now, p);
        }
    }

    /// What a long or double press of a key does in the application in front.
    fn extra_action(&self, key: VirtualKey, press: Press, p: &mut impl Platform) -> Option<Action> {
        match self.conns.iter().find(|c| Some(c.handle) == self.focused) {
            Some(c) => self.settings.extra(&c.settings, &c.bank, key, press),
            None => {
                let exe = p.exe_name(self.foreground);
                let bank = p.bank(self.foreground);
                self.settings.extra_unconnected(&exe, bank, key, press)
            }
        }
    }

    /// A key went down: a short press, unless it has to wait for a longer or
    /// a second one.
    fn key_down(&mut self, key: VirtualKey, now: u64, p: &mut impl Platform) {
        if let Some(w) = self.waiting.take() {
            if w.key == key
                && w.up
                && let Some(action) = self.extra_action(key, Press::Double, p)
            {
                return self.extra_down(key, action, p);
            }
            // Another key: the first was a short press.
            self.short(w, now, p);
        }
        let mut has = |press| self.extra_action(key, press, p).is_some();
        if has(Press::Long) || has(Press::Double) {
            let until = now + LONG_PRESS;
            let up = false;
            self.waiting = Some(Waiting { key, up, until });
        } else {
            self.key_event(key, true, now, p);
        }
    }

    fn key_up(&mut self, key: VirtualKey, now: u64, p: &mut impl Platform) {
        if let Some(i) = self.extra.iter().position(|&k| k == key) {
            self.extra.remove(i);
            // The release of a command.
            if let Some(handle) = self.focused {
                let mut conns = self.conns.iter();
                let down = |c: &Conn| c.handle == handle && c.actions.iter().any(|a| a.0 == key);
                if conns.any(down) {
                    self.key_to(handle, key, false, None, p);
                }
            }
        } else if let Some(mut w) = self.waiting.take_if(|w| w.key == key) {
            w.up = true;
            w.until = now + DOUBLE_PRESS;
            if self.extra_action(key, Press::Double, p).is_some() {
                self.waiting = Some(w);
            } else {
                self.short(w, now, p);
            }
        } else {
            self.key_event(key, false, now, p);
        }
    }

    /// It was a short press after all, and may be over already.
    fn short(&mut self, w: Waiting, now: u64, p: &mut impl Platform) {
        self.key_event(w.key, true, now, p);
        if w.up {
            if self.menu.as_ref().is_some_and(|m| m.key == w.key) {
                p.menu(MenuControl::Key(false));
            }
            self.key_event(w.key, false, now, p);
        }
    }

    /// Starts what a long or double press does.
    fn extra_down(&mut self, key: VirtualKey, action: Action, p: &mut impl Platform) {
        self.extra.push(key);
        match self.focused {
            Some(handle) => self.key_to(handle, key, true, Some(action), p),
            None => self.alone(key, action, p),
        }
    }

    /// The time to decide about a waiting key is over.
    fn decide(&mut self, now: u64, p: &mut impl Platform) {
        let Some(w) = self.waiting.take_if(|w| w.until <= now) else {
            return;
        };
        let long = self.extra_action(w.key, Press::Long, p);
        match long.filter(|_| !w.up) {
            Some(action) => self.extra_down(w.key, action, p),
            None => self.short(w, now, p),
        }
    }

    /// Lets go of the keyboard keys held down for the user.
    pub fn release_keyboard(&mut self, p: &mut impl Platform) {
        for (_, k) in std::mem::take(&mut self.typed) {
            p.type_keys(&[(k, false)]);
        }
    }

    /// Sends an event to the client that has the device.
    pub fn event(&mut self, event: &Event, p: &mut impl Platform) {
        if let Some(h) = self.focused {
            self.emit(h, event, p);
        }
    }

    fn key_event(&mut self, key: VirtualKey, pressed: bool, now: u64, p: &mut impl Platform) {
        for l in self.listeners() {
            if key != VirtualKey::Rotate {
                self.key_to(l, key, pressed, None, p);
            }
        }
        let Some(handle) = self.focused else {
            if pressed {
                let exe = p.exe_name(self.foreground);
                let bank = p.bank(self.foreground);
                if let Some(action) = self.settings.unconnected(&exe, bank, key) {
                    self.alone(key, action, p);
                }
            }
            return;
        };
        if key == VirtualKey::Rotate && !self.replaced(key, p) {
            if pressed {
                self.toggle_rotation(handle, now, p);
            }
            return;
        }
        self.key_to(handle, key, pressed, None, p);
    }

    /// Does an action where no application is connected.
    fn alone(&mut self, key: VirtualKey, action: Action, p: &mut impl Platform) {
        match action {
            Action::Menu(menu) => self.open_menu(menu, key, None, p),
            Action::Key(key) => p.give_key(key),
            action => {
                self.ours(action, p);
            }
        }
    }

    /// Does an action that Tidy3DMouse does itself. `false` if it is another.
    fn ours(&mut self, action: Action, p: &mut impl Platform) -> bool {
        match action {
            Action::Keys(keys) => p.type_keys(keys),
            Action::Text(text) => p.type_text(text),
            Action::Launch(target) => p.launch(target),
            Action::Click(click) => p.click(click),
            Action::Motion(motion) => self.changed.change(motion),
            Action::Settings => p.open_settings(),
            Action::Nothing => {}
            Action::Command(_) | Action::Key(_) | Action::Menu(_) => return false,
        }
        true
    }

    /// A key event in the form this connection asked for. A press does
    /// `given` instead of what the key does.
    fn key_to(
        &mut self,
        handle: u64,
        key: VirtualKey,
        pressed: bool,
        given: Option<Action>,
        p: &mut impl Platform,
    ) {
        let focused = self.focused == Some(handle);
        let Some(c) = self.conns.iter_mut().find(|c| c.handle == handle) else {
            return;
        };
        let down = c.actions.iter().position(|d| d.0 == key);
        let action = match (pressed, down) {
            (true, _) => {
                given.or_else(|| self.settings.action(&c.settings, c.profile, &c.bank, key))
            }
            (false, Some(i)) => Some(c.actions.remove(i).1),
            (false, None) => None,
        };
        if let (true, Some(action)) = (pressed, action) {
            c.actions.push((key, action));
        }
        match action {
            // Only for whoever has the device, not for listeners.
            Some(Action::Menu(menu)) => {
                if pressed && focused {
                    self.open_menu(menu, key, Some(handle), p);
                }
            }
            Some(action @ (Action::Command(_) | Action::Key(_))) => {
                self.act(handle, action, pressed, p);
            }
            Some(action) => {
                if pressed && focused {
                    self.ours(action, p);
                }
            }
            None => self.act(handle, Action::Key(key), pressed, p),
        }
    }

    /// Does an action, other than opening a menu, for a connection.
    fn act(&mut self, handle: u64, action: Action, pressed: bool, p: &mut impl Platform) {
        let key = match action {
            Action::Command(id) => {
                let event = Event::App {
                    pressed: pressed.into(),
                    action_id: id.into(),
                };
                self.send_app(handle, event, p);
                return;
            }
            Action::Key(key) => key,
            action => {
                if pressed {
                    self.ours(action, p);
                }
                return;
            }
        };
        let Some(c) = self.conn(handle) else { return };
        let event = match c.style {
            ButtonStyle::V3dCmd => v3dcmd(key).map(|function| Event::Cmd {
                pressed: pressed.into(),
                function,
            }),
            ButtonStyle::Classic => classic_bit(key).map(|bit| {
                let (last, bit) = (c.button_mask, 1 << bit);
                let (down, up) = if pressed { (bit, 0) } else { (0, bit) };
                c.button_mask = last & !up | down;
                Event::Spw(SpwEvent {
                    kind: kind::BUTTON,
                    buttons: [last, c.button_mask, down, up],
                    ..SpwEvent::default()
                })
            }),
        };
        if let Some(e) = event {
            self.send_app(handle, e, p);
        }
    }

    fn open_menu(
        &mut self,
        menu: &'static Menu,
        key: VirtualKey,
        handle: Option<u64>,
        p: &mut impl Platform,
    ) {
        self.menus = self.menus.wrapping_add(1);
        let number = self.menus;
        self.menu = Some(OpenMenu {
            number,
            menu,
            key,
            handle,
        });
        let pid = handle.and_then(|h| Some(self.conn(h)?.pid));
        let pid = pid.unwrap_or(self.foreground);
        p.menu(MenuControl::Open { number, menu, pid });
    }

    /// Menu `number` is gone; `choice` is the chosen item. The command goes
    /// to the connection the menu was opened for, even if the device is
    /// elsewhere by now.
    pub fn menu_closed(&mut self, number: u32, choice: Option<usize>, p: &mut impl Platform) {
        let Some(open) = self.menu.take_if(|m| m.number == number) else {
            return;
        };
        let Some((label, action)) = choice.and_then(|i| open.menu.items.get(i)) else {
            return;
        };
        tracing::debug!(menu = open.menu.title, label, "chosen");
        let action = action.typed();
        if self.ours(action, p) {
            return;
        }
        match (open.handle, action) {
            (Some(h), action) => {
                self.act(h, action, true, p);
                self.act(h, action, false, p);
            }
            (None, Action::Key(key)) => p.give_key(key),
            _ => {}
        }
    }

    /// Motion and buttons for `handle`: through a filter when it is the
    /// focus.
    fn send_app(&mut self, handle: u64, event: Event, p: &mut impl Platform) {
        if self.focused == Some(handle) {
            self.deliver(handle, event, p);
        } else {
            self.emit(handle, &event, p);
        }
    }

    /// The Rotate button: enables translation, toggles rotation and tells
    /// the client both filter states (`kicad` trace, four presses).
    fn toggle_rotation(&mut self, handle: u64, now: u64, p: &mut impl Platform) {
        let Some(c) = self.conn(handle) else { return };
        c.axes_mask = (c.axes_mask ^ ROTATION) | TRANSLATION;
        let (hash_code, rotation) = (c.hash, c.filter_state(2));
        for (filter, value) in [(1, 1), (2, rotation)] {
            let event = Event::Sync(SyncPacket {
                hash_code,
                opcode: Opcode::Set,
                item: item::FILTER,
                args: u32s(&[filter, value]),
            });
            self.emit(handle, &event, p);
        }
        self.pump_motion(now, p);
    }

    /// How the motion differs from the settings now.
    pub fn changed(&self) -> Changed {
        self.changed
    }

    /// The name of the device, if one is connected.
    pub fn device_name(&self) -> Option<&str> {
        self.connected.then_some(&*self.device.name)
    }

    /// A device arrived.
    pub fn device_added(&mut self, device: Device, p: &mut impl Platform) {
        tracing::info!(name = device.name, pid = device.pid, "device connected");
        self.device = device;
        self.connected = true;
        // A newly plugged device shows its LED; repeat what a client set.
        // A user who wants it on gets it in any case.
        self.led_on = self.light != Light::On;
        self.show_led(p);
    }

    /// The device with this path went away: everything returns to rest.
    pub fn device_removed(&mut self, path: &str, now: u64, p: &mut impl Platform) {
        if !self.connected || self.device.path != path {
            return;
        }
        tracing::info!("device disconnected");
        self.connected = false;
        self.motion([0; 6], now, p);
        while let Some(&key) = self.held.first() {
            self.button(key, false, now, p);
        }
        self.release_keyboard(p);
    }

    // ----- time -----

    /// When [`Server::tick`] next has something to do.
    pub fn deadline(&self) -> Option<u64> {
        let motion = self.moving.map(|_| self.next_motion);
        let heard = self.conns.iter().filter(|c| c.heard).map(|c| c.next_heard);
        self.queries
            .iter()
            .map(|q| q.0)
            .chain(motion)
            .chain(heard)
            .chain(self.waiting.map(|w| w.until))
            .min()
    }

    /// Does the work that is due.
    pub fn tick(&mut self, now: u64, p: &mut impl Platform) {
        self.decide(now, p);
        let (due, later): (Vec<_>, Vec<_>) = std::mem::take(&mut self.queries)
            .into_iter()
            .partition(|q| q.0 <= now);
        self.queries = later;
        for (_, handle) in due {
            if let Some(hash_code) = self.conn(handle).map(|c| c.hash) {
                let query = Event::Sync(SyncPacket {
                    hash_code,
                    opcode: Opcode::Command,
                    item: item::QUERY,
                    args: Vec::new(),
                });
                self.emit(handle, &query, p);
            }
        }
        let heard_due = self.conns.iter().any(|c| c.heard && now >= c.next_heard);
        if (self.moving.is_some() && now >= self.next_motion) || heard_due {
            self.pump_motion(now, p);
        }
    }
}

impl Conn {
    #[allow(clippy::too_many_arguments)]
    fn new(
        handle: u64,
        map_num: u32,
        hwnd: u64,
        dev_id: u32,
        pid: u32,
        app: String,
        hash: u32,
        style: ButtonStyle,
    ) -> Self {
        Self {
            handle,
            map_num,
            hwnd,
            dev_id,
            attached: None,
            heard: false,
            next_heard: 0,
            pid,
            app,
            hash,
            magellan: false,
            bridge: false,
            enabled: true,
            style,
            profile: None,
            settings: String::new(),
            actions: Vec::new(),
            button_mask: 0,
            last_event: 0,
            axes_mask: TRANSLATION | ROTATION,
            dominant: false,
            scales: [1.0; 7],
            grabs: 0,
            grab_seq: 0,
            banks: Vec::new(),
            bank: String::new(),
            bank_group: String::new(),
        }
    }

    /// Value of SiSync filter 1 (translation), 2 (rotation) or 3 (dominant).
    fn filter_state(&self, filter: u32) -> u32 {
        u32::from(match filter {
            1 => self.axes_mask & TRANSLATION != 0,
            2 => self.axes_mask & ROTATION != 0,
            _ => self.dominant,
        })
    }

    fn filter(&self, axes: [i32; 6]) -> [i32; 6] {
        let mut out = [0; 6];
        for (i, v) in out.iter_mut().enumerate() {
            if self.axes_mask & (1 << i) != 0 {
                *v = (axes[i] as f32 * self.scales[0] * self.scales[i + 1]).round() as i32;
            }
        }
        if self.dominant {
            let mut top = 0;
            for i in 1..out.len() {
                if out[i].unsigned_abs() > out[top].unsigned_abs() {
                    top = i;
                }
            }
            for (i, v) in out.iter_mut().enumerate() {
                if i != top {
                    *v = 0;
                }
            }
        }
        out
    }

    fn sync_get(&self, packet: &SyncPacket, room: usize) -> SyncReply {
        let args = match packet.item {
            item::VERSION => u32s(&[2, 0]),
            item::NUM_FUNCTIONS => u32s(&[0]),
            item::FILTER => match Reader::new(&packet.args).u32() {
                Ok(filter @ 1..=3) => u32s(&[filter, self.filter_state(filter)]),
                _ => return SyncReply::Error(SPW_ERROR),
            },
            item::AXES_STATE => u32s(&[self.axes_mask]),
            i @ item::SCALE_OVERALL..=item::SCALE_RZ => {
                u32s(&[self.scales[(i - item::SCALE_OVERALL) as usize].to_bits()])
            }
            item::CURRENT_BANK => utf16z(&self.bank),
            item => {
                tracing::warn!(item, "unsupported SiSync get");
                return SyncReply::Error(SPW_ERROR);
            }
        };
        get_reply(packet, args, room)
    }

    /// SiSyncNextButtonBank (+1) and SiSyncPreviousButtonBank (-1), through
    /// the banks the client created. 3DxService also walks the banks of the
    /// application's profile (`0x14006f1e0`); profiles come in Phase 7.
    fn step_bank(&mut self, step: isize) {
        let n = self.banks.len() as isize;
        if n == 0 {
            return;
        }
        let next = match self.banks.iter().position(|b| *b == self.bank) {
            Some(i) => (i as isize + step).rem_euclid(n),
            None if step > 0 => 0,
            None => n - 1,
        };
        self.bank = self.banks[next as usize].clone();
    }

    fn sync_set(&mut self, packet: &SyncPacket) -> Result<(), DecodeError> {
        let mut args = Reader::new(&packet.args);
        match (packet.opcode, packet.item) {
            (Opcode::Set, item::FILTER) => {
                let (filter, on) = (args.u32()?, args.u32()? != 0);
                let bits = match filter {
                    1 => TRANSLATION,
                    2 => ROTATION,
                    _ => 0,
                };
                if on {
                    self.axes_mask |= bits;
                } else {
                    self.axes_mask &= !bits;
                }
                if filter == 3 {
                    self.dominant = on;
                }
            }
            (Opcode::Set, item::AXES_STATE) => {
                self.axes_mask = args.u32()? & (TRANSLATION | ROTATION);
            }
            (Opcode::Set, i @ item::SCALE_OVERALL..=item::SCALE_RZ) => {
                let v = f32::from_bits(args.u32()?);
                if v.is_finite() {
                    self.scales[(i - item::SCALE_OVERALL) as usize] = v;
                }
            }
            (Opcode::Set, item::CURRENT_BANK) => self.bank = name(&packet.args),
            (Opcode::Command, item::CREATE_BUTTON_BANK) => {
                let bank = name(&packet.args);
                if !bank.is_empty() && !self.banks.contains(&bank) {
                    self.banks.push(bank);
                }
            }
            (Opcode::Command, item::DELETE_BUTTON_BANK) => {
                let bank = name(&packet.args);
                self.banks.retain(|b| *b != bank);
                if self.bank == bank {
                    self.bank.clear();
                }
            }
            (Opcode::Command, item::NEXT_BANK) => self.step_bank(1),
            (Opcode::Command, item::PREVIOUS_BANK) => self.step_bank(-1),
            // wchar[128] group, then the bank.
            (Opcode::Set, item::SET_CURRENT_BANK_GROUP) => {
                let group = packet.args.get(..0x100).unwrap_or(&packet.args);
                self.bank_group = name(group);
                self.bank = wstr_at(&packet.args, 0x100).unwrap_or_default();
            }
            // Nothing to do: the query follows OPEN and focus changes, and
            // the sync ID only matters for the Ext files (Phase 6).
            (Opcode::Command, item::QUERY) | (Opcode::Set, item::SYNC_ID) => {}
            _ => tracing::debug!(?packet, "SiSync item not handled yet"),
        }
        Ok(())
    }
}

/// The string argument at the start of a SiSync packet's arguments.
fn name(args: &[u8]) -> String {
    wstr_at(args, 0).unwrap_or_default()
}

/// A get reply: the request with opcode 3 and these arguments, or the size
/// the client must make room for.
fn get_reply(packet: &SyncPacket, args: Vec<u8>, room: usize) -> SyncReply {
    let reply = SyncPacket {
        opcode: Opcode::Set,
        args,
        ..packet.clone()
    };
    match reply.encode().len() {
        size if size > room => SyncReply::TooSmall(size as u32),
        _ => SyncReply::Ok(reply),
    }
}

/// Same version as the stock server (oracle traces), because clients compare
/// it against the features they need.
fn driver_info() -> DriverInfoReply {
    DriverInfoReply {
        status: 0,
        major: 17,
        minor: 9,
        build: 14,
        version: "3DxWinCore Driver".into(),
        date: concat!("Tidy3DMouse ", env!("CARGO_PKG_VERSION")).into(),
    }
}

fn device_info(status: i32, d: &Device) -> DeviceInfoReply {
    let bcd = |b: u32| (b >> 4) * 10 + (b & 0xF);
    let version = u32::from(d.version);
    let (major, minor) = (bcd(version >> 8), bcd(version & 0xFF));
    DeviceInfoReply {
        status,
        dev_type: u32::from(d.pid),
        num_buttons: d.buttons,
        num_degrees: 6,
        can_beep: 0,
        major,
        minor,
        firmware: format!("{major}.{minor}"),
    }
}

fn dev_port(d: &Device) -> DevPort {
    DevPort {
        dev_id: 0,
        dev_type: u32::from(d.pid),
        dev_class: 0,
        dev_name: d.name.clone(),
        port_name: d.path.clone(),
    }
}

/// Reply to [`Command::GrabAttachProcessId`]: like OPEN's without the device
/// id (spec §4).
fn attach_reply(status: i32, handle: u64, map_num: u32, message: u32) -> Vec<u8> {
    let mut w = Writer::new();
    w.i32(status)
        .handle(HandleWidth::Eight, handle)
        .u32(map_num)
        .u32(message);
    w.into_bytes()
}

fn open_reply(status: i32, handle: u64, dev_id: u32, map_num: u32, message: u32) -> Vec<u8> {
    OpenReply {
        status,
        handle,
        dev_id,
        map_num,
        message,
    }
    .encode(HandleWidth::Eight)
}
