//! Replays requests captured from stock clients (`crates/spw-proto/tests/traces`,
//! see `tools/oracle/s80trace.js`) into our server core and compares its
//! replies and events with what the stock server sent. Only with the profiles
//! of applications for Windows.
#![cfg(windows)]

use std::collections::HashMap;

use rmservice::profile::{self, Action, Click};
use rmservice::server::{Device, FromApp, Link, MenuControl, Platform, Reply, Server, ToApp};
use rmservice::settings::Settings;
use tidy3dmouse_hid::{Axes, VirtualKey};
use tidy3dmouse_spw_proto::command::{DeviceInfoReply, DriverInfoReply, OpenReply, OpenRequest};
use tidy3dmouse_spw_proto::event::{Event, SpwEvent, kind};
use tidy3dmouse_spw_proto::magellan::{self, Motion, command, message};
use tidy3dmouse_spw_proto::sync::{Opcode, SyncPacket, item, wstr_at};
use tidy3dmouse_spw_proto::{Command, HandleWidth};

struct Rec {
    kind: String,
    fields: HashMap<String, String>,
    data: Vec<u8>,
}

impl Rec {
    fn num(&self, k: &str) -> i64 {
        let v = &self.fields[k];
        match v.strip_prefix("0x") {
            Some(h) => i64::from_str_radix(h, 16).unwrap(),
            None => v.parse().unwrap(),
        }
    }
}

fn load(name: &str) -> Vec<Rec> {
    let path = format!(
        "{}/../../crates/spw-proto/tests/traces/{name}.trace",
        env!("CARGO_MANIFEST_DIR")
    );
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(|l| {
            let mut it = l.split(' ');
            let kind = it.next().unwrap().to_owned();
            let mut fields: HashMap<String, String> = it
                .map(|f| f.split_once('=').unwrap())
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect();
            let hex = fields.remove("data").unwrap_or_default();
            let data = (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                .collect();
            Rec { kind, fields, data }
        })
        .collect()
}

/// Records what the server sends.
struct Fake {
    exe: &'static str,
    next_map: u32,
    sent: Vec<(u32, u8, Vec<u8>)>,
    closed: Vec<u32>,
    reports: Vec<Vec<u8>>,
    magellan: Vec<(u64, ToApp)>,
    typed: Vec<(u16, bool)>,
    menus: Vec<MenuControl>,
    settings_opened: u32,
    done: Vec<String>,
    bridge: Vec<String>,
}

const PID: u32 = 4242;
/// The server's own Magellan window, in tests that do not replay a trace.
const HIDDEN: u64 = 0x77;

impl Fake {
    fn new(exe: &'static str) -> Self {
        Self {
            exe,
            next_map: 0,
            sent: Vec::new(),
            closed: Vec::new(),
            reports: Vec::new(),
            magellan: Vec::new(),
            typed: Vec::new(),
            menus: Vec::new(),
            settings_opened: 0,
            done: Vec::new(),
            bridge: Vec::new(),
        }
    }

    fn events(&mut self) -> Vec<(u32, Event)> {
        self.sent
            .drain(..)
            .map(|(m, _, d)| (m, Event::decode(&d).unwrap()))
            .collect()
    }
}

impl Platform for Fake {
    fn open_link(&mut self, hwnd: u64) -> Option<Link> {
        if hwnd == 0 {
            return None;
        }
        self.next_map += 1;
        Some(Link {
            map_num: self.next_map - 1,
            pid: PID,
            exe: self.exe.to_owned(),
        })
    }
    fn close_link(&mut self, map_num: u32) {
        self.closed.push(map_num);
    }
    fn send(&mut self, map_num: u32, _kind: u32, counter: u8, data: &[u8]) {
        self.sent.push((map_num, counter, data.to_vec()));
    }
    fn resync(&mut self, _map_num: u32) -> u16 {
        7
    }
    fn write_report(&mut self, _path: &str, report: &[u8]) {
        self.reports.push(report.to_vec());
    }
    fn open_magellan(&mut self, hwnd: u64) -> Option<Link> {
        (hwnd != HIDDEN).then(|| self.open_link(hwnd))?
    }
    fn send_magellan(&mut self, hwnd: u64, message: ToApp) {
        self.magellan.push((hwnd, message));
    }
    fn send_bridge(&mut self, _map_num: u32, lines: &str) {
        self.bridge.extend(lines.lines().map(str::to_owned));
    }
    fn type_keys(&mut self, keys: &[(u16, bool)]) {
        self.typed.extend(keys);
    }
    fn type_text(&mut self, text: &str) {
        self.done.push(format!("text {text}"));
    }
    fn click(&mut self, click: Click) {
        self.done.push(format!("click {click:?}"));
    }
    fn launch(&mut self, target: &str) {
        self.done.push(format!("open {target}"));
    }
    fn open_settings(&mut self) {
        self.settings_opened += 1;
    }
    fn menu(&mut self, control: MenuControl) {
        self.menus.push(control);
    }
    fn exe_name(&mut self, _pid: u32) -> String {
        self.exe.into()
    }
}

fn spacemouse_pro() -> Device {
    Device {
        pid: 0xC62B,
        version: 0x0437,
        name: "SpaceMouse Pro".into(),
        buttons: 15,
        path: "test".into(),
    }
}

fn server() -> Server {
    let mut s = Server::new(0xC185);
    s.device_added(spacemouse_pro(), &mut Fake::new("a.exe"));
    s
}

/// Bytes that carry meaning: the stock server leaves junk after the NUL of
/// fixed-size strings.
fn normalize(cmd: Command, reply: &[u8]) -> Vec<u8> {
    match cmd {
        Command::GetDeviceInfo => DeviceInfoReply::decode(reply).unwrap().encode(),
        Command::GetDriverInfo => {
            let mut d = DriverInfoReply::decode(reply).unwrap();
            d.date.clear(); // differs on purpose
            d.encode()
        }
        Command::GetDeviceName | Command::GetButtonName => {
            let n = reply[4..].iter().position(|&c| c == 0).unwrap();
            reply[..4 + n].to_vec()
        }
        _ => reply.to_vec(),
    }
}

/// Undoes `siapp_frame`.
fn hid_frame(m: [i32; 6]) -> Axes {
    [m[0], -m[2], -m[1], m[3], -m[5], -m[4]].map(|v| v as i16)
}

/// Replays one trace. Returns how many replies were compared.
fn replay(name: &str, exe: &'static str) -> usize {
    let mut s = server();
    let mut p = Fake::new(exe);
    s.set_foreground(PID, 0, &mut p);
    let recs = load(name);
    let mut handles: HashMap<u64, u64> = HashMap::new();
    let mut compared = 0;
    for (i, r) in recs.iter().enumerate() {
        if r.kind == "evt" {
            // The Rotate button shows up as a pair of filter events; press it
            // here too, because it changes what later gets return.
            if let Ok(Event::Sync(packet)) = Event::decode(&r.data)
                && packet.opcode == Opcode::Set
                && packet.args[..8] == [1, 0, 0, 0, 1, 0, 0, 0]
            {
                let now = r.num("t") as u64;
                s.button(VirtualKey::Rotate, true, now, &mut p);
                s.button(VirtualKey::Rotate, false, now, &mut p);
            }
        }
        if r.kind != "req" {
            continue;
        }
        let cmd = r.num("cmd") as i32;
        let command = Command::from_u32(cmd as u32).unwrap();
        let mut payload = r.data.clone();
        if command.has_handle() {
            // WOW64 clients send only the low half back.
            let stock = u64::from_le_bytes(payload[..8].try_into().unwrap()) & 0xFFFF_FFFF;
            // CLOSE is followed by late requests on the dead handle.
            let ours = handles.get(&stock).copied().unwrap_or(1);
            payload[..8].copy_from_slice(&ours.to_le_bytes());
        }
        let reply = s.request(cmd, &payload, r.num("t") as u64, &mut p);
        if r.num("wants") == 0 {
            assert_eq!(reply, None, "{name} record {i}: {command:?}");
            continue;
        }
        let Some(Reply::Data(ours)) = reply else {
            panic!("{name} record {i}: {command:?} got {reply:?}");
        };
        let stock = recs[i..].iter().find(|r| r.kind == "rep").unwrap();
        assert_eq!(stock.num("status"), 1);
        compared += 1;
        if command == Command::Open {
            let w = HandleWidth::Eight;
            let (a, b) = (
                OpenReply::decode(&ours, w).unwrap(),
                OpenReply::decode(&stock.data, w).unwrap(),
            );
            assert_eq!((a.status, a.dev_id), (b.status, b.dev_id));
            assert_eq!(ours.len(), stock.data.len());
            handles.insert(b.handle & 0xFFFF_FFFF, a.handle);
            continue;
        }
        assert_eq!(
            normalize(command, &ours),
            normalize(command, &stock.data),
            "{name} record {i}: {command:?} {:02x?}",
            r.data
        );
    }
    compared
}

#[test]
fn replies_match_stock() {
    // Every request that has a reply is compared.
    for (name, exe, replies) in [
        ("3dxtest-motion", "3DxTest.exe", 5),
        ("viewer", "3DxViewer10.exe", 21),
        ("actions-sample", "actions_settings_sample.exe", 20),
        ("fusion", "Fusion360.exe", 44),
        ("kicad", "pcbnew.exe", 103),
        ("nlserver-onshape", "3dxnlserver.exe", 40),
        ("tdxinput", "tdxclient.exe", 42),
    ] {
        assert_eq!(replay(name, exe), replies, "{name}");
    }
}

/// Feeds the device input behind a stock trace and compares every event.
fn replay_events(name: &str, exe: &'static str) {
    let mut s = server();
    let mut p = Fake::new(exe);
    s.set_foreground(PID, 0, &mut p);
    let recs = load(name);
    // `3dxtest-buttons` starts after the OPEN; it is the same client as
    // `3dxtest-motion`, with another window and so another hash.
    let is_open = |r: &&Rec| r.kind == "req" && r.num("cmd") == Command::Open as i64;
    let has_open = recs.iter().any(|r| is_open(&r));
    let other = load("3dxtest-motion");
    let open = recs.iter().chain(&other).find(is_open).unwrap();
    s.request(Command::Open as i32, &open.data, 0, &mut p);
    s.tick(100, &mut p);
    if !has_open {
        p.sent.clear();
    }
    let mut expect_query = has_open;
    let mut checked = 0;
    let mut rotate_at = 0;
    let mut was_moving = false;
    for r in recs.iter().filter(|r| r.kind == "evt") {
        let now = r.num("t") as u64;
        let mut stock = Event::decode(&r.data).unwrap();
        // The stock server still sends the samples it had queued when Rotate
        // was pressed; ours apply the filter at once.
        if matches!(stock, Event::Spw(_)) && now < rotate_at + 100 {
            continue;
        }
        let moving = std::mem::replace(
            &mut was_moving,
            matches!(stock, Event::Spw(e) if e.kind == kind::MOTION),
        );
        match &mut stock {
            Event::Spw(e) if e.kind == kind::MOTION => s.motion(hid_frame(e.motion), now, &mut p),
            Event::Spw(e) if e.kind == kind::ZERO => {
                e.buttons = [0; 4]; // leftover junk in the stock event
                if moving {
                    s.motion([0; 6], now, &mut p);
                } else {
                    // Sent because the app lost the focus.
                    s.set_foreground(0, now, &mut p);
                }
            }
            Event::Spw(e) => {
                let bit = (e.buttons[2] | e.buttons[3]).trailing_zeros();
                let key = VirtualKey::from_u32(if bit == 31 { 1 } else { bit }).unwrap();
                s.button(key, e.buttons[2] != 0, now, &mut p);
            }
            Event::Cmd { pressed, function } => {
                let key = VirtualKey::from_u32(*function).unwrap();
                s.button(key, *pressed != 0, now, &mut p);
            }
            Event::Sync(q) if q.opcode == Opcode::Set => {
                // Second half of a Rotate press: already checked with the first.
                if q.args[0] == 2 {
                    continue;
                }
                rotate_at = now;
                s.button(VirtualKey::Rotate, true, now, &mut p);
                s.button(VirtualKey::Rotate, false, now, &mut p);
            }
            Event::Sync(q) => {
                assert_eq!(q.item, item::QUERY);
                if !std::mem::take(&mut expect_query) {
                    s.set_foreground(0, now, &mut p);
                    p.sent.clear();
                    s.set_foreground(PID, now, &mut p);
                    s.tick(now, &mut p);
                }
            }
            // An action of the installed profile (`profiles_match_stock`).
            Event::App { .. } => continue,
        }
        let mut ours = p.events();
        assert!(
            !ours.is_empty(),
            "{name} t={now}: nothing sent for {stock:?}"
        );
        let (_, mut first) = ours.remove(0);
        if let (Event::Spw(a), Event::Spw(b)) = (&mut first, &mut stock) {
            // Trace times are rounded, and bit 0 of the stock period is a
            // watermark (spec §6.3).
            if matches!(a.kind, kind::MOTION | kind::ZERO) {
                let diff = (a.period - b.period).abs();
                assert!(diff <= 3 || b.period == 16, "{a:?} {b:?}");
                a.period = b.period;
            }
        }
        if let (Event::Sync(a), Event::Sync(b), false) = (&mut first, &stock, has_open) {
            a.hash_code = b.hash_code;
        }
        assert_eq!(first, stock, "{name} t={now}");
        checked += 1;
    }
    assert!(checked > 5, "{name}: {checked}");
}

#[test]
fn events_match_stock() {
    replay_events("3dxtest-motion", "3DxTest.exe");
    replay_events("3dxtest-buttons", "3DxTest.exe");
    replay_events("actions-sample", "actions_settings_sample.exe");
}

// ----- behaviour the traces do not cover -----

fn open(s: &mut Server, p: &mut Fake, now: u64) -> u64 {
    let trace = load("3dxtest-motion");
    let r = trace
        .iter()
        .find(|r| r.kind == "req" && r.num("cmd") == Command::Open as i64)
        .unwrap();
    let Some(Reply::Data(d)) = s.request(Command::Open as i32, &r.data, now, p) else {
        panic!("open failed");
    };
    OpenReply::decode(&d, HandleWidth::Eight).unwrap().handle
}

fn call(s: &mut Server, p: &mut Fake, cmd: Command, h: u64, args: &[u32], now: u64) {
    let payload = tidy3dmouse_spw_proto::command::handle_args(HandleWidth::Eight, h, args);
    s.request(cmd as i32, &payload, now, p);
}

fn kinds(p: &mut Fake) -> Vec<(u32, u32)> {
    p.events()
        .into_iter()
        .map(|(m, e)| {
            let k = match e {
                Event::Spw(e) => e.kind,
                Event::App { .. } => kind::APP,
                Event::Sync(_) => kind::SYNC,
                Event::Cmd { .. } => kind::CMD,
            };
            (m, k)
        })
        .collect()
}

#[test]
fn grab_beats_foreground() {
    let (mut s, mut p) = (server(), Fake::new("a.exe"));
    let h = open(&mut s, &mut p, 1000);
    s.tick(1100, &mut p);
    assert_eq!(kinds(&mut p), [(0, kind::SYNC)]);
    // Neither in the foreground nor grabbed: no events.
    s.motion([10, 0, 0, 0, 0, 0], 1200, &mut p);
    assert_eq!(kinds(&mut p), []);
    call(&mut s, &mut p, Command::Grab, h, &[1], 1300);
    s.motion([20, 0, 0, 0, 0, 0], 1310, &mut p);
    s.tick(1310, &mut p);
    assert_eq!(kinds(&mut p), [(0, kind::MOTION), (0, kind::SYNC)]);
    // Release ends the motion; without focus nothing else follows.
    call(&mut s, &mut p, Command::Release, h, &[], 1320);
    s.motion([30, 0, 0, 0, 0, 0], 1330, &mut p);
    s.tick(1400, &mut p);
    assert_eq!(kinds(&mut p), [(0, kind::ZERO)]);
}

#[test]
fn grab_types() {
    let (mut s, mut p) = (server(), Fake::new("a.exe"));
    let a = open(&mut s, &mut p, 1000);
    let b = open(&mut s, &mut p, 1001);
    s.tick(1100, &mut p);
    p.sent.clear();
    // A listener (6) does not take the device: it only gets a copy.
    call(&mut s, &mut p, Command::GrabSetType, a, &[6], 1200);
    s.motion([10, 0, 0, 0, 0, 0], 1210, &mut p);
    assert_eq!(kinds(&mut p), [(0, kind::MOTION)]);
    call(&mut s, &mut p, Command::GrabRemoveType, a, &[6], 1215);
    assert_eq!(kinds(&mut p), [(0, kind::ZERO)]);
    // Hard (7) does; then the newer grab of `b` wins until it ends.
    call(&mut s, &mut p, Command::GrabSetType, a, &[7], 1220);
    s.motion([15, 0, 0, 0, 0, 0], 1230, &mut p);
    assert!(kinds(&mut p).contains(&(0, kind::MOTION)));
    call(&mut s, &mut p, Command::Grab, b, &[1], 1300);
    s.tick(1300, &mut p);
    s.motion([20, 0, 0, 0, 0, 0], 1310, &mut p);
    assert!(kinds(&mut p).contains(&(1, kind::MOTION)));
    call(&mut s, &mut p, Command::Release, b, &[], 1400);
    s.motion([30, 0, 0, 0, 0, 0], 1410, &mut p);
    assert!(kinds(&mut p).contains(&(0, kind::MOTION)));
    // Removing a type the client does not have changes nothing; removing
    // Hard releases.
    call(&mut s, &mut p, Command::GrabRemoveType, a, &[2], 1500);
    s.motion([40, 0, 0, 0, 0, 0], 1520, &mut p);
    assert!(kinds(&mut p).contains(&(0, kind::MOTION)));
    call(&mut s, &mut p, Command::GrabRemoveType, a, &[7], 1600);
    s.motion([50, 0, 0, 0, 0, 0], 1620, &mut p);
    assert_eq!(kinds(&mut p), [(0, kind::ZERO)]);
    // Out-of-range types are ignored.
    call(&mut s, &mut p, Command::GrabSetType, a, &[8], 1700);
    s.motion([60, 0, 0, 0, 0, 0], 1720, &mut p);
    assert_eq!(kinds(&mut p), []);
}

#[test]
fn listeners_get_copies() {
    let (mut s, mut p) = (server(), Fake::new("a.exe"));
    s.set_foreground(PID, 0, &mut p);
    let a = open(&mut s, &mut p, 1000);
    let _b = open(&mut s, &mut p, 1001);
    s.tick(1100, &mut p);
    p.sent.clear();
    // `b` has the focus (newest of the foreground process); `a` listens.
    call(&mut s, &mut p, Command::GrabSetType, a, &[6], 1200);
    s.motion([10, 0, 0, 0, 0, 0], 1210, &mut p);
    s.button(VirtualKey::Fit, true, 1211, &mut p);
    let k = kinds(&mut p);
    assert!(k.contains(&(0, kind::MOTION)) && k.contains(&(1, kind::MOTION)));
    assert!(k.contains(&(0, kind::CMD)) && k.contains(&(1, kind::CMD)));
    // Rest reaches both; a listener that stops while moving gets its zero.
    s.motion([0; 6], 1220, &mut p);
    assert!(kinds(&mut p).contains(&(0, kind::ZERO)));
    s.motion([10, 0, 0, 0, 0, 0], 1300, &mut p);
    p.sent.clear();
    call(&mut s, &mut p, Command::GrabRemoveType, a, &[6], 1310);
    assert_eq!(kinds(&mut p), [(0, kind::ZERO)]);
}

/// SiGrabFilterResponse from `h`: an empty header, `response`, `event`.
fn respond(s: &mut Server, p: &mut Fake, h: u64, response: u32, event: &SpwEvent, now: u64) {
    let data = event.encode();
    let mut payload = tidy3dmouse_spw_proto::command::handle_args(HandleWidth::Eight, h, &[]);
    payload.extend_from_slice(&[0; 20]);
    payload.extend_from_slice(&response.to_le_bytes());
    payload.extend_from_slice(&(data.len() as u32).to_le_bytes());
    payload.extend_from_slice(&data);
    s.request(Command::GrabFilterResponse as i32, &payload, now, p);
}

/// Motion events as (map, tx).
fn motions(p: &mut Fake) -> Vec<(u32, i32)> {
    p.events()
        .into_iter()
        .filter_map(|(m, e)| match e {
            Event::Spw(e) if e.kind == kind::MOTION => Some((m, e.motion[0])),
            _ => None,
        })
        .collect()
}

#[test]
fn filters_hold_events() {
    let (mut s, mut p) = (server(), Fake::new("a.exe"));
    s.set_foreground(PID, 0, &mut p);
    let f = open(&mut s, &mut p, 1000);
    let _app = open(&mut s, &mut p, 1001);
    s.tick(1100, &mut p);
    call(&mut s, &mut p, Command::GrabSetType, f, &[5], 1200);
    p.sent.clear();
    // The filter (map 0) gets the event; the app (map 1) waits.
    s.motion([10, 0, 0, 0, 0, 0], 1210, &mut p);
    assert_eq!(motions(&mut p), [(0, 10)]);
    // Newer motion waits too, and replaces the motion waiting before it.
    s.motion([20, 0, 0, 0, 0, 0], 1300, &mut p);
    s.motion([30, 0, 0, 0, 0, 0], 1400, &mut p);
    assert_eq!(motions(&mut p), []);
    // Passed on, changed: the app gets the filter's version, and the filter
    // the next one.
    respond(
        &mut s,
        &mut p,
        f,
        1,
        &SpwEvent::motion([11, 0, 0, 0, 0, 0]),
        1410,
    );
    assert_eq!(motions(&mut p), [(1, 11), (0, 30)]);
    // Dropped: the app gets nothing.
    respond(
        &mut s,
        &mut p,
        f,
        0,
        &SpwEvent::motion([31, 0, 0, 0, 0, 0]),
        1420,
    );
    assert_eq!(motions(&mut p), []);
    // A response nobody waits for is ignored.
    respond(
        &mut s,
        &mut p,
        f,
        1,
        &SpwEvent::motion([99, 0, 0, 0, 0, 0]),
        1430,
    );
    assert_eq!(motions(&mut p), []);
    // A filter that stops filtering lets its held event through unchanged.
    s.motion([40, 0, 0, 0, 0, 0], 1500, &mut p);
    assert_eq!(motions(&mut p), [(0, 40)]);
    call(&mut s, &mut p, Command::GrabRemoveType, f, &[5], 1510);
    assert_eq!(motions(&mut p), [(1, 40)]);
    s.motion([50, 0, 0, 0, 0, 0], 1600, &mut p);
    assert_eq!(motions(&mut p), [(1, 50)]);
}

#[test]
fn attach() {
    let (mut s, mut p) = (server(), Fake::new("a.exe"));
    s.set_foreground(PID, 0, &mut p);
    let a = open(&mut s, &mut p, 1000);
    s.tick(1100, &mut p);
    let payload = tidy3dmouse_spw_proto::command::handle_args(HandleWidth::Eight, a, &[PID]);
    let Some(Reply::Data(d)) =
        s.request(Command::GrabAttachProcessId as i32, &payload, 1200, &mut p)
    else {
        panic!("no reply");
    };
    // status, handle, mapNum, message
    assert_eq!(d.len(), 0x14);
    let handle = u64::from_le_bytes(d[4..12].try_into().unwrap());
    assert_eq!((d[0], d[12]), (0, 1));
    p.sent.clear();
    // Without a grab the attached handle gets nothing.
    s.motion([10, 0, 0, 0, 0, 0], 1210, &mut p);
    assert!(kinds(&mut p).iter().all(|k| k.0 == 0));
    // With one it takes over while the process is in front...
    call(&mut s, &mut p, Command::GrabSetType, handle, &[3], 1300);
    s.motion([20, 0, 0, 0, 0, 0], 1310, &mut p);
    assert!(kinds(&mut p).contains(&(1, kind::MOTION)));
    // ...and not when another process is.
    s.set_foreground(1, 1400, &mut p);
    p.sent.clear();
    s.motion([30, 0, 0, 0, 0, 0], 1410, &mut p);
    assert_eq!(kinds(&mut p), []);
    // An unknown grabber is refused.
    let payload = tidy3dmouse_spw_proto::command::handle_args(HandleWidth::Eight, 9, &[PID]);
    let Some(Reply::Data(d)) =
        s.request(Command::GrabAttachProcessId as i32, &payload, 1500, &mut p)
    else {
        panic!("no reply");
    };
    assert_eq!(d[..4], [2, 0, 0, 0]);
}

#[test]
fn leds() {
    let (mut s, mut p) = (server(), Fake::new("a.exe"));
    let a = open(&mut s, &mut p, 1000);
    // On already: nothing to write. Off, on again, and back on when the
    // client that turned it off goes away.
    call(&mut s, &mut p, Command::SetLeds, a, &[1], 1100);
    assert!(p.reports.is_empty());
    call(&mut s, &mut p, Command::SetLeds, a, &[0], 1200);
    call(&mut s, &mut p, Command::SetLeds, a, &[0], 1210);
    call(&mut s, &mut p, Command::SetLeds, a, &[0x80], 1300);
    call(&mut s, &mut p, Command::SetLeds, a, &[0], 1400);
    call(&mut s, &mut p, Command::Close, a, &[], 1500);
    assert_eq!(p.reports, [[4, 0], [4, 1], [4, 0], [4, 1]]);
    // Off while unplugged; written again when the device comes back.
    let b = open(&mut s, &mut p, 2000);
    s.device_removed("test", 2010, &mut p);
    call(&mut s, &mut p, Command::SetLeds, b, &[0], 2100);
    assert_eq!(p.reports.len(), 4);
    s.device_added(spacemouse_pro(), &mut p);
    assert_eq!(p.reports[4..], [[4, 0]]);
}

/// The user's choice counts more than the applications'.
#[test]
fn the_light_as_the_user_wants() {
    let (mut s, mut p) = (server(), Fake::new("a.exe"));
    let light = |to: &str| serde_json::from_str(&format!(r#"{{"light":"{to}"}}"#)).unwrap();
    let a = open(&mut s, &mut p, 1000);
    s.set_settings(light("off"), &mut p);
    call(&mut s, &mut p, Command::SetLeds, a, &[1], 1100);
    assert_eq!(p.reports, [[4, 0]]);
    s.set_settings(light("on"), &mut p);
    call(&mut s, &mut p, Command::SetLeds, a, &[0], 1200);
    assert_eq!(p.reports[1..], [[4, 1]]);
    // What the application wanted last counts again.
    s.set_settings(Default::default(), &mut p);
    assert_eq!(p.reports[2..], [[4, 0]]);
    s.set_settings(light("off"), &mut p);
    s.device_removed("test", 1300, &mut p);
    s.device_added(spacemouse_pro(), &mut p);
    assert_eq!(p.reports[3..], [[4, 0]]);
}

#[test]
fn focus_loss_ends_motion_and_buttons() {
    let (mut s, mut p) = (server(), Fake::new("a.exe"));
    s.set_foreground(PID, 0, &mut p);
    open(&mut s, &mut p, 1000);
    s.tick(1100, &mut p);
    s.motion([10, 0, 0, 0, 0, 0], 1200, &mut p);
    s.button(VirtualKey::Fit, true, 1201, &mut p);
    p.sent.clear();
    s.set_foreground(1, 1210, &mut p);
    let events = p.events();
    assert_eq!(events.len(), 2);
    assert!(matches!(&events[0].1, Event::Spw(e) if e.kind == kind::ZERO));
    assert_eq!(
        events[1].1,
        Event::Cmd {
            pressed: 0,
            function: 2
        }
    );
    // The late release does not reach anybody.
    s.button(VirtualKey::Fit, false, 1220, &mut p);
    assert_eq!(kinds(&mut p), []);
}

#[test]
fn motion_is_paced() {
    let (mut s, mut p) = (server(), Fake::new("a.exe"));
    s.set_foreground(PID, 0, &mut p);
    open(&mut s, &mut p, 1000);
    s.tick(1100, &mut p);
    p.sent.clear();
    // Reports every 4 ms for 160 ms.
    for i in 0..40 {
        s.motion([i as i16 + 1, 0, 0, 0, 0, 0], 2000 + i * 4, &mut p);
    }
    assert_eq!(p.sent.len(), 10);
    // The device is silent but still deflected: the timer repeats.
    let due = s.deadline().unwrap();
    s.tick(due, &mut p);
    assert_eq!(p.sent.len(), 11);
    // Unplugged: back to rest.
    s.device_removed("test", due + 1, &mut p);
    assert_eq!(kinds(&mut p).last(), Some(&(0, kind::ZERO)));
    assert_eq!(s.deadline(), None);
}

#[test]
fn dead_client_is_dropped() {
    let (mut s, mut p) = (server(), Fake::new("a.exe"));
    let h = open(&mut s, &mut p, 1000);
    call(&mut s, &mut p, Command::Grab, h, &[1], 1001);
    s.clients_died(&[0], 1100, &mut p);
    assert_eq!((s.connections(), p.closed.as_slice()), (0, &[0][..]));
    p.sent.clear();
    s.motion([10, 0, 0, 0, 0, 0], 1200, &mut p);
    s.tick(1300, &mut p);
    assert_eq!(kinds(&mut p), []);
}

#[test]
fn bad_requests() {
    let (mut s, mut p) = (server(), Fake::new("a.exe"));
    assert_eq!(s.request(0x6D, &[], 0, &mut p), Some(Reply::Fail(-0xE)));
    assert_eq!(s.request(-1, &[], 0, &mut p), Some(Reply::Fail(-0xE)));
    let grab = Command::Grab as i32;
    assert_eq!(s.request(grab, &[1, 2], 0, &mut p), Some(Reply::Fail(-0xD)));
    // Unknown handle: status 2 in the payload.
    let mut payload = vec![9, 0, 0, 0, 0, 0, 0, 0];
    payload.extend([1, 0, 0, 0]);
    assert_eq!(
        s.request(grab, &payload, 0, &mut p),
        Some(Reply::Data(vec![2, 0, 0, 0]))
    );
    // Every command survives every truncation of a real OPEN payload.
    let trace = load("kicad");
    let open = trace
        .iter()
        .find(|r| r.kind == "req" && r.num("cmd") == Command::Open as i64)
        .unwrap();
    for &c in Command::ALL {
        for n in 0..open.data.len() {
            s.request(c as i32, &open.data[..n], 0, &mut p);
        }
    }
    // A window that does not exist.
    let mut req = OpenRequest::decode(Command::Open, &open.data, HandleWidth::Eight).unwrap();
    req.hwnd = 0;
    let bytes = req.encode(HandleWidth::Eight);
    let Some(Reply::Data(d)) = s.request(Command::Open as i32, &bytes, 0, &mut p) else {
        panic!()
    };
    assert_ne!(OpenReply::decode(&d, HandleWidth::Eight).unwrap().status, 0);
}

// ----- profiles -----

/// The key that sends command `id` in `app` while `bank` is active, by
/// itself or from its menu.
fn command_key(app: &str, bank: &str, id: &str) -> VirtualKey {
    let profile = profile::find(app, "").unwrap();
    let command = Action::Command(id.to_owned().leak());
    let sends = |k: &VirtualKey| match profile.action(bank, *k) {
        // The Menu key is not in the traces.
        Some(Action::Menu(m)) if *k != VirtualKey::Menu => m.items.iter().any(|i| i.1 == command),
        action => action == Some(command),
    };
    let key = VirtualKey::ALL.into_iter().find(sends);
    key.unwrap_or_else(|| panic!("{app} {bank}: no key for {id}"))
}

/// Commands the stock server sent for keys, in the banks the apps had set.
#[test]
fn profiles_match_stock() {
    for (name, app, keys) in [
        // Stock has a radial menu on key 2 here, with extrude in it.
        ("nlserver-onshape", "Onshape", &[1, 2, 4][..]),
        ("kicad", "kicad.exe", &[1, 2, 3, 4]),
        ("fusion", "Fusion360.exe", &[1, 2, 3, 4]),
    ] {
        let (mut bank, mut found) = (String::new(), Vec::new());
        for r in load(name) {
            if r.kind == "req" && r.num("cmd") == Command::SyncSet as i64 {
                let q = SyncPacket::decode(&r.data[8..]).unwrap();
                if (q.opcode, q.item) == (Opcode::Set, item::CURRENT_BANK) {
                    bank = wstr_at(&q.args, 0).unwrap();
                }
            } else if r.kind == "evt"
                && let Ok(Event::App {
                    pressed: 1,
                    action_id,
                }) = Event::decode(&r.data)
            {
                let key = command_key(app, &bank, &action_id);
                found.push(key.value() - VirtualKey::K1.value() + 1);
            }
        }
        assert_eq!(found, keys, "{name}");
    }
}

#[test]
fn keys_become_commands() {
    let (mut s, mut p) = (server(), Fake::new("SLDWORKS.exe"));
    s.set_foreground(PID, 0, &mut p);
    let register = FromApp::Command(command::REGISTER_WINDOW, 0x100);
    s.magellan(register, 1000, &mut p);
    let set_bank = |s: &mut Server, p: &mut Fake, bank: &str| {
        let q = SyncPacket {
            hash_code: tidy3dmouse_spw_proto::sync::server_hash_code(b"SLDWORKS.exe", 0x100),
            opcode: Opcode::Set,
            item: item::CURRENT_BANK,
            args: tidy3dmouse_spw_proto::codec::utf16z(bank),
        };
        s.magellan(FromApp::Packet(q.encode()), 1000, p);
    };
    set_bank(&mut s, &mut p, "swDocPART");
    p.magellan.clear();
    s.button(VirtualKey::K1, true, 1100, &mut p);
    // The command may change the bank; the release still names it.
    set_bank(&mut s, &mut p, "swDocDRAWING");
    s.button(VirtualKey::K1, false, 1200, &mut p);
    let sent: Vec<_> = p.magellan.drain(..).map(|m| m.1).collect();
    let action = |data: &[u8]| ToApp::CopyData(magellan::COPYDATA_APP_ACTION, data.to_vec());
    let pressed = action(b"\x01\0\0\0APP_45\0");
    let released = action(b"\0\0\0\0APP_45\0");
    assert_eq!(sent, [pressed, released]);
}

#[test]
fn keyboard_keys() {
    let (mut s, mut p) = (server(), Fake::new("orca-slicer.exe"));
    // Held while another window comes to the front, like a real one.
    s.button(VirtualKey::Shift, true, 1000, &mut p);
    s.button(VirtualKey::Shift, true, 1001, &mut p);
    s.set_foreground(PID, 1100, &mut p);
    s.button(VirtualKey::Shift, false, 1200, &mut p);
    s.button(VirtualKey::Shift, false, 1201, &mut p);
    assert_eq!(std::mem::take(&mut p.typed), [(0xA0, true), (0xA0, false)]);
    // Let go when the server stops.
    s.button(VirtualKey::Ctrl, true, 1300, &mut p);
    s.release_keyboard(&mut p);
    s.release_keyboard(&mut p);
    assert_eq!(std::mem::take(&mut p.typed), [(0xA2, true), (0xA2, false)]);
    // An app without a connection gets its shortcuts.
    s.button(VirtualKey::K1, true, 1400, &mut p);
    s.button(VirtualKey::K1, false, 1410, &mut p);
    assert_eq!(p.typed, [(0x4D, true), (0x4D, false)]);
}

#[test]
fn keys_of_an_app_that_reads_the_device() {
    use VirtualKey::{Ctrl, Esc, K1, K4, Menu, Shift};
    let press = |s: &mut Server, p: &mut Fake, key| {
        s.button(key, true, 1000, p);
        s.button(key, false, 1010, p);
    };
    let (mut s, mut p) = (server(), Fake::new("solidcraft.exe"));
    // SolidCraft does these itself on a SpaceMouse Pro.
    for key in [Esc, Shift, Ctrl, Menu, VirtualKey::Fit] {
        press(&mut s, &mut p, key);
    }
    assert_eq!((p.typed.len(), p.menus.len()), (0, 0));
    press(&mut s, &mut p, K4);
    assert_eq!(std::mem::take(&mut p.typed), [(0x53, true), (0x53, false)]);
    press(&mut s, &mut p, K1);
    assert!(matches!(p.menus[0], MenuControl::Open { .. }));
    // Not on a device it does not know.
    let mut s = Server::new(0xC185);
    let other = Device {
        pid: 0xC631,
        ..spacemouse_pro()
    };
    s.device_added(other, &mut p);
    press(&mut s, &mut p, Shift);
    assert_eq!(p.typed, [(0xA0, true), (0xA0, false)]);
}

#[test]
fn solidcraft_leaves_the_device_to_us() {
    use VirtualKey::{Esc, Fit, Menu, Rotate};
    let (mut s, mut p) = (server(), Fake::new("solidcraft.exe"));
    let link = Link {
        map_num: 1 << 31,
        pid: PID,
        exe: "solidcraft.exe".into(),
    };
    s.bridge_opened(link, 1000, &mut p);
    let hello = r#"{"device":"SpaceMouse Pro","server":"Tidy3DMouse","t":"hello"}"#;
    assert_eq!(std::mem::take(&mut p.bridge), [hello, r#"{"t":"rest"}"#]);
    // Nothing while another window is in front.
    s.motion([350, 0, 0, 0, 0, 0], 1100, &mut p);
    s.motion([0; 6], 1110, &mut p);
    assert_eq!(p.bridge.len(), 0);
    s.set_foreground(PID, 1200, &mut p);
    p.bridge.clear();
    // The device's own axes, at the user's speed for it.
    let mut settings = Settings::default();
    let speed = rmservice::settings::Speed {
        overall: 0.5,
        ..Default::default()
    };
    settings.apps.entry("SolidCraft".into()).or_default().speed = Some(speed);
    s.set_settings(settings, &mut p);
    let mut last = |s: &mut Server, axes, now| -> serde_json::Value {
        s.motion(axes, now, &mut p);
        serde_json::from_str(&p.bridge.pop().unwrap()).unwrap()
    };
    let moved = last(&mut s, [350, 0, -350, 0, 70, 0], 1300);
    assert_eq!(moved["t"], "motion");
    let axes = ["tx", "ty", "tz", "rx", "ry", "rz"].map(|a| moved[a].as_f64().unwrap());
    assert_eq!(axes, [0.5, 0.0, -0.5, 0.0, 0.1, 0.0]);
    assert_eq!(last(&mut s, [0; 6], 1400)["t"], "rest");
    // Without turning.
    s.button(Rotate, true, 1500, &mut p);
    s.button(Rotate, false, 1510, &mut p);
    p.bridge.clear();
    s.motion([0, 0, 0, 350, 0, 0], 1600, &mut p);
    s.motion([0; 6], 1700, &mut p);
    assert!(
        p.bridge.iter().all(|l| !l.contains("motion")),
        "{:?}",
        p.bridge
    );
    // All keys are ours now.
    p.bridge.clear();
    for key in [Fit, Esc, Menu] {
        s.button(key, true, 1800, &mut p);
        s.button(key, false, 1810, &mut p);
    }
    assert_eq!(p.bridge, [r#"{"name":"fit","t":"view"}"#]);
    assert_eq!(p.typed, [(0x1B, true), (0x1B, false)]);
    assert!(matches!(p.menus[0], MenuControl::Open { .. }));
    // Until it goes.
    s.clients_died(&[1 << 31], 1900, &mut p);
    assert_eq!((s.connections(), p.closed), (0, vec![1 << 31]));
}

#[test]
fn radial_menus() {
    let (mut s, mut p) = (server(), Fake::new("SLDWORKS.exe"));
    s.set_foreground(PID, 0, &mut p);
    let register = FromApp::Command(command::REGISTER_WINDOW, 0x100);
    s.magellan(register, 1000, &mut p);
    p.magellan.clear();
    s.button(VirtualKey::Menu, true, 1100, &mut p);
    let first = number_of_last_open(&p);
    // The key works the menu while it is open.
    s.button(VirtualKey::Menu, false, 1150, &mut p);
    s.button(VirtualKey::Menu, true, 1200, &mut p);
    s.button(VirtualKey::Menu, false, 1250, &mut p);
    assert_eq!(
        p.menus[1..],
        [
            MenuControl::Key(false),
            MenuControl::Key(true),
            MenuControl::Key(false)
        ]
    );
    // The app gets no button, only the chosen command, though another
    // window has the device by then.
    assert_eq!(p.magellan, []);
    s.set_foreground(0, 1300, &mut p);
    p.magellan.clear();
    s.menu_closed(first, Some(2), &mut p);
    let action = |data: &[u8]| {
        let data = data.to_vec();
        (0x100, ToApp::CopyData(magellan::COPYDATA_APP_ACTION, data))
    };
    let open = [action(b"\x01\0\0\0APP_0\0"), action(b"\0\0\0\0APP_0\0")];
    assert_eq!(p.magellan, open);
    // It is closed now, so nothing more comes of it.
    s.menu_closed(first, Some(2), &mut p);
    assert_eq!(p.magellan.len(), 2);

    // Without a connection: the general menu, which types.
    p.exe = "notepad.exe";
    s.button(VirtualKey::Menu, true, 1400, &mut p);
    s.button(VirtualKey::Menu, false, 1410, &mut p);
    s.menu_closed(number_of_last_open(&p), Some(0), &mut p);
    let copy = [(0xA2, true), (0x43, true), (0x43, false), (0xA2, false)];
    assert_eq!(p.typed, copy);
    // The press that chooses closes the menu before the key is released: a
    // connected app sees neither.
    s.set_foreground(PID, 1420, &mut p);
    p.magellan.clear();
    s.button(VirtualKey::Menu, true, 1430, &mut p);
    s.button(VirtualKey::Menu, false, 1440, &mut p);
    s.button(VirtualKey::Menu, true, 1450, &mut p);
    s.menu_closed(number_of_last_open(&p), None, &mut p);
    s.button(VirtualKey::Menu, false, 1460, &mut p);
    assert_eq!(p.magellan, []);
    s.set_foreground(0, 1470, &mut p);
    // No choice.
    s.button(VirtualKey::Menu, true, 1500, &mut p);
    s.button(VirtualKey::Menu, false, 1510, &mut p);
    s.menu_closed(number_of_last_open(&p), None, &mut p);
    assert_eq!(p.typed.len(), 4);
}

#[test]
fn user_settings() {
    let (mut s, mut p) = (server(), Fake::new("SLDWORKS.exe"));
    s.set_foreground(PID, 0, &mut p);
    s.magellan(
        FromApp::Command(command::REGISTER_WINDOW, 0x100),
        1000,
        &mut p,
    );
    let settings = r#"{"apps": {
        "SolidWorks": {
            "speed": {"overall": 2, "off": [false, false, false, true, true, true]},
            "buttons": {"": {
                "K1": {"command": "APP_9"}, "Fit": "nothing", "Esc": {"keys": "Ctrl+Z"},
                "Rotate": "settings"
            }}
        },
        "notepad.exe": {"buttons": {"": {"Esc": "nothing"}}}
    }}"#;
    s.set_settings(serde_json::from_str(settings).unwrap(), &mut p);
    p.magellan.clear();
    s.motion([10, 0, 0, 50, 0, 0], 1100, &mut p);
    let moved = p.magellan.clone();
    // The same as twice the movement without the turn.
    s.set_settings(Default::default(), &mut p);
    s.motion([0; 6], 1200, &mut p);
    p.magellan.clear();
    s.motion([20, 0, 0, 0, 0, 0], 1300, &mut p);
    assert_eq!(moved, p.magellan);
    s.motion([0; 6], 1400, &mut p);
    s.set_settings(serde_json::from_str(settings).unwrap(), &mut p);
    p.magellan.clear();

    let press = |s: &mut Server, p: &mut Fake, key| {
        s.button(key, true, 1500, p);
        s.button(key, false, 1510, p);
    };
    press(&mut s, &mut p, VirtualKey::Fit);
    assert_eq!(p.magellan, []);
    press(&mut s, &mut p, VirtualKey::K1);
    assert_eq!(p.magellan.len(), 2);
    press(&mut s, &mut p, VirtualKey::Rotate);
    assert_eq!((p.settings_opened, p.magellan.len()), (1, 2));
    // Another shortcut instead of the Esc key itself.
    press(&mut s, &mut p, VirtualKey::Esc);
    let undo = [(0xA2, true), (0x5A, true), (0x5A, false), (0xA2, false)];
    assert_eq!(p.typed, undo);
    p.exe = "notepad.exe";
    s.set_foreground(0, 1600, &mut p);
    p.typed.clear();
    press(&mut s, &mut p, VirtualKey::Esc);
    assert_eq!(p.typed, []);
    // Other applications keep it.
    p.exe = "other.exe";
    press(&mut s, &mut p, VirtualKey::Esc);
    assert_eq!(p.typed, [(0x1B, true), (0x1B, false)]);
}

/// Lets the time pass from one millisecond to another, like the server's loop.
fn wait(s: &mut Server, p: &mut Fake, from: u64, to: u64) {
    let mut now = from;
    while let Some(due) = s.deadline().filter(|&d| d <= to) {
        now = due.max(now);
        s.tick(now, p);
    }
}

#[test]
fn long_and_double_presses() {
    let (mut s, mut p) = (server(), Fake::new("SLDWORKS.exe"));
    s.set_foreground(PID, 0, &mut p);
    let register = FromApp::Command(command::REGISTER_WINDOW, 0x100);
    s.magellan(register, 1000, &mut p);
    let settings = r#"{"apps": {
        "SolidWorks": {
            "buttons": {"": {"K1": {"command": "APP_1"}, "K2": {"command": "APP_2"}}},
            "long": {"": {"K1": {"command": "APP_10"}, "K3": {"text": "hi"}}},
            "double": {"": {"K1": {"open": "https://kicad.org"}, "K2": {"click": "double"}}}
        },
        "": {"long": {"": {"K1": {"keys": "Ctrl+Z"}}}}
    }}"#;
    s.set_settings(serde_json::from_str(settings).unwrap(), &mut p);
    p.magellan.clear();
    // What was sent since: the numbers of commands, minus for a release.
    let sent = |p: &mut Fake| -> Vec<i32> {
        let action =
            |m: &(u64, ToApp)| matches!(m.1, ToApp::CopyData(magellan::COPYDATA_APP_ACTION, _));
        let command = |m: (u64, ToApp)| match m.1 {
            ToApp::CopyData(_, data) => {
                let id = std::str::from_utf8(&data[8..data.len() - 1]).unwrap();
                let id: i32 = id.parse().unwrap();
                if data[0] == 1 { id } else { -id }
            }
            other => panic!("{other:?}"),
        };
        p.magellan.drain(..).filter(action).map(command).collect()
    };
    let k = [VirtualKey::K1, VirtualKey::K2, VirtualKey::K3];

    // Short: after the time for a second press.
    s.button(k[0], true, 2000, &mut p);
    s.button(k[0], false, 2100, &mut p);
    wait(&mut s, &mut p, 2100, 2300);
    assert!(sent(&mut p).is_empty());
    wait(&mut s, &mut p, 2300, 2500);
    assert_eq!(sent(&mut p), [1, -1]);
    // Long: while it is held, until it is released.
    s.button(k[0], true, 3000, &mut p);
    wait(&mut s, &mut p, 3000, 3500);
    assert_eq!(sent(&mut p), [10]);
    s.button(k[0], false, 4000, &mut p);
    assert_eq!(sent(&mut p), [-10]);
    // Double.
    s.button(k[0], true, 5000, &mut p);
    s.button(k[0], false, 5100, &mut p);
    s.button(k[0], true, 5200, &mut p);
    s.button(k[0], false, 5300, &mut p);
    wait(&mut s, &mut p, 5300, 6000);
    assert!(sent(&mut p).is_empty());
    assert_eq!(std::mem::take(&mut p.done), ["open https://kicad.org"]);
    // Held without a long press: the short one, held.
    s.button(k[1], true, 7000, &mut p);
    wait(&mut s, &mut p, 7000, 7600);
    assert_eq!(sent(&mut p), [2]);
    s.button(k[1], false, 7700, &mut p);
    assert_eq!(sent(&mut p), [-2]);
    // Another key does not wait.
    s.button(k[0], true, 8000, &mut p);
    s.button(k[0], false, 8050, &mut p);
    s.button(k[1], true, 8100, &mut p);
    assert_eq!(sent(&mut p), [1, -1]);
    s.button(k[1], false, 8150, &mut p);
    s.button(k[1], true, 8200, &mut p);
    s.button(k[1], false, 8250, &mut p);
    assert_eq!(std::mem::take(&mut p.done), ["click Double"]);
    // Without a double press the short one is there at the release. In the
    // bank "" key 3 opens a file.
    s.button(k[2], true, 9000, &mut p);
    s.button(k[2], false, 9100, &mut p);
    assert_eq!(sent(&mut p), [0, 0]);
    s.button(k[2], true, 9200, &mut p);
    wait(&mut s, &mut p, 9200, 9700);
    s.button(k[2], false, 9800, &mut p);
    assert_eq!(std::mem::take(&mut p.done), ["text hi"]);
    assert!(sent(&mut p).is_empty());

    // Another window meanwhile: nothing happens in either.
    s.button(k[0], true, 10_000, &mut p);
    p.exe = "notepad.exe";
    s.set_foreground(0, 10_100, &mut p);
    p.magellan.clear();
    s.button(k[0], false, 10_200, &mut p);
    wait(&mut s, &mut p, 10_200, 11_000);
    assert_eq!((sent(&mut p), p.typed.len()), (vec![], 0));
    // An application without a page.
    s.button(k[0], true, 12_000, &mut p);
    wait(&mut s, &mut p, 12_000, 12_500);
    assert_eq!(p.typed.len(), 4);
    s.button(k[0], false, 12_600, &mut p);
    assert_eq!(p.typed.len(), 4);
}

#[test]
fn motion_changed_for_now() {
    let (mut s, mut p) = (server(), Fake::new("SLDWORKS.exe"));
    s.set_foreground(PID, 0, &mut p);
    let register = FromApp::Command(command::REGISTER_WINDOW, 0x100);
    s.magellan(register, 1000, &mut p);
    let settings = r#"{"apps": {"SolidWorks": {"buttons": {"": {
        "K1": {"motion": "turn"}, "K2": {"motion": "faster"}
    }}}}}"#;
    s.set_settings(serde_json::from_str(settings).unwrap(), &mut p);
    let mut now = 2000;
    let mut moved = |s: &mut Server, p: &mut Fake, axes| {
        p.magellan.clear();
        s.motion(axes, now, p);
        let sent = p.magellan.clone();
        s.motion([0; 6], now + 500, p);
        now += 1000;
        sent
    };
    let press = |s: &mut Server, p: &mut Fake, key| {
        s.button(key, true, 1500, p);
        s.button(key, false, 1510, p);
    };
    let before = moved(&mut s, &mut p, [100, 0, 0, 50, 0, 0]);
    let straight = moved(&mut s, &mut p, [100, 0, 0, 0, 0, 0]);
    let faster = moved(&mut s, &mut p, [126, 0, 0, 0, 0, 0]);
    press(&mut s, &mut p, VirtualKey::K1);
    assert_eq!(moved(&mut s, &mut p, [100, 0, 0, 50, 0, 0]), straight);
    press(&mut s, &mut p, VirtualKey::K2);
    assert_eq!(moved(&mut s, &mut p, [100, 0, 0, 50, 0, 0]), faster);
    press(&mut s, &mut p, VirtualKey::K1);
    assert_ne!(moved(&mut s, &mut p, [100, 0, 0, 50, 0, 0]), before);
}

fn number_of_last_open(p: &Fake) -> u32 {
    let open = |m: &MenuControl| match m {
        MenuControl::Open { number, .. } => Some(*number),
        MenuControl::Key(_) => None,
    };
    p.menus.iter().rev().find_map(open).unwrap()
}

// ----- Magellan apps -----

/// Replays what a stock Magellan app sent, plus the device input behind what
/// it got (`tools/oracle/mwmtrace.js`), and compares every message our
/// server sends. Returns how many were compared.
fn replay_magellan(name: &str, exe: &'static str) -> usize {
    let mut s = server();
    let mut p = Fake::new(exe);
    s.set_foreground(PID, 0, &mut p);
    let recs = load(name);
    let ids: HashMap<i64, &str> = [
        ("command", message::COMMAND),
        ("motion", message::MOTION),
        ("press", message::BUTTON_PRESS),
        ("release", message::BUTTON_RELEASE),
        ("sync_cmd", message::SYNC_COMMAND),
        ("sync_get", message::SYNC_GET),
        ("sync_set", message::SYNC_SET),
    ]
    .into_iter()
    .map(|(k, name)| (recs[0].num(k), name))
    .collect();
    let is_out = |r: &&Rec| r.kind == "out";
    let hwnd = recs.iter().find(is_out).unwrap().num("hwnd") as u64;
    // One trace starts with the app already running.
    let registers = recs
        .iter()
        .any(|r| r.kind == "in" && r.num("wparam") == i64::from(command::REGISTER_WINDOW));
    if !registers {
        s.magellan(FromApp::Command(command::REGISTER_WINDOW, hwnd), 0, &mut p);
        s.tick(0, &mut p);
        p.magellan.clear();
    }
    let (mut compared, mut moving) = (0, false);
    let (mut clock, mut last_motion) = (0, 0);
    let mut bank = String::new();
    // Messages ours sent that the trace has not shown yet.
    let mut early: Vec<ToApp> = Vec::new();
    for r in &recs[1..] {
        // The traces start their clock at 0; the server's never does.
        clock = clock.max(r.num("t") as u64 + 1000);
        let msg = ids.get(&r.num("msg")).copied();
        if msg == Some(message::MOTION) {
            // Some were captured in bursts, with the same time; the server
            // keeps them 16 ms apart.
            clock = clock.max(last_motion + 16);
            last_motion = clock;
        }
        let now = clock;
        let (w, l) = (r.num("wparam") as u32, r.num("lparam") as u64);
        if moving && (r.kind == "in" || msg != Some(message::MOTION)) {
            // The traces leave out later motion, and so its end.
            moving = false;
            s.motion([0; 6], now, &mut p);
            p.magellan.retain(|m| !matches!(m.1, ToApp::Motion(_)));
        }
        if r.kind == "in" {
            let m = match msg {
                None => {
                    let q = SyncPacket::decode(&r.data).unwrap();
                    if q.item == item::CURRENT_BANK {
                        bank = wstr_at(&q.args, 0).unwrap();
                    }
                    FromApp::Packet(r.data.clone())
                }
                Some(message::COMMAND) => FromApp::Command(w, l),
                Some(m) => FromApp::Sync(m, w, l as u32),
            };
            s.magellan(m, now, &mut p);
            continue;
        }
        let stock = match msg {
            None => {
                let tag = r.num("copy_data") as u64;
                let pressed = r.data[0] != 0;
                if tag == magellan::COPYDATA_APP_ACTION {
                    let id = std::str::from_utf8(&r.data[4..r.data.len() - 1]).unwrap();
                    s.button(command_key(exe, &bank, id), pressed, now, &mut p);
                } else {
                    let key = VirtualKey::from_u32(u32::from(r.data[4])).unwrap();
                    s.button(key, pressed, now, &mut p);
                }
                ToApp::CopyData(tag, r.data.clone())
            }
            Some(message::MOTION) => {
                let m = Motion::decode(w, l as u32);
                let (t, r) = (m.translation, m.rotation);
                let sample = [t[0], t[1], -t[2], r[0], r[1], -r[2]];
                // SolidWorks also got one when it registered.
                if m.is_zero() && !std::mem::replace(&mut moving, !m.is_zero()) {
                    continue;
                }
                moving = !m.is_zero();
                s.motion(hid_frame(sample), now, &mut p);
                ToApp::Motion(sample)
            }
            Some(name) => {
                let (pressed, key) = (name == message::BUTTON_PRESS, w);
                let key = VirtualKey::from_u32(if key == 31 { 1 } else { key });
                if matches!(name, message::BUTTON_PRESS | message::BUTTON_RELEASE) {
                    s.button(key.unwrap(), pressed, now, &mut p);
                }
                ToApp::Post(name, w, l)
            }
        };
        early.extend(p.magellan.drain(..).map(|(h, m)| {
            assert_eq!(h, hwnd);
            m
        }));
        if !early.contains(&stock) {
            match msg {
                // Pressing Rotate sends both filter states.
                Some(message::SYNC_SET) => {
                    s.button(VirtualKey::Rotate, true, now, &mut p);
                    s.button(VirtualKey::Rotate, false, now, &mut p);
                }
                // The app came to the front.
                Some(message::SYNC_COMMAND) => {
                    s.tick(now, &mut p);
                    if p.magellan.is_empty() {
                        s.set_foreground(0, now, &mut p);
                        s.set_foreground(PID, now, &mut p);
                        s.tick(now, &mut p);
                        p.magellan.retain(|m| !matches!(m.1, ToApp::Motion(_)));
                    }
                }
                _ => {}
            }
            early.extend(p.magellan.drain(..).map(|m| m.1));
        }
        assert!(
            !early.is_empty(),
            "{name} t={}: nothing sent for {stock:?}",
            r.num("t")
        );
        let ours = early.remove(0);
        assert_eq!(ours, stock, "{name} t={}", r.num("t"));
        compared += 1;
    }
    assert!(early.is_empty(), "{name}: {early:?}");
    compared
}

#[test]
fn magellan_matches_stock() {
    let n = replay_magellan("cube3d-magellan", "Cube3D.exe");
    assert!(n > 300, "{n}");
    let n = replay_magellan("solidworks-session", "SLDWORKS.exe");
    assert!(n > 300, "{n}");
    let n = replay_magellan("solidworks-buttons", "SLDWORKS.exe");
    assert!(n > 20, "{n}");
}

#[test]
fn magellan_connections() {
    let (mut s, mut p) = (server(), Fake::new("app.exe"));
    let register = |hwnd| FromApp::Command(command::REGISTER_WINDOW, hwnd);
    s.set_foreground(PID, 0, &mut p);
    // Cube3D registers the server's own window when it closes.
    s.magellan(register(HIDDEN), 1000, &mut p);
    assert_eq!(s.connections(), 0);
    s.magellan(register(0x100), 1000, &mut p);
    s.magellan(register(0x200), 1000, &mut p);
    assert_eq!(s.connections(), 2);
    p.magellan.clear();
    // The window that registered last gets the events.
    s.motion([10, 0, 0, 0, 0, 0], 1100, &mut p);
    assert_eq!(p.magellan.last().unwrap().0, 0x200);
    s.magellan(register(0x100), 1200, &mut p);
    assert_eq!(s.connections(), 2);
    p.magellan.clear();
    s.motion([20, 0, 0, 0, 0, 0], 1300, &mut p);
    let motion = ToApp::Motion([20, 0, 0, 0, 0, 0]);
    assert_eq!(p.magellan, [(0x100, motion)]);
    // Turned off, it gets nothing; the other window takes over.
    let hash = tidy3dmouse_spw_proto::sync::server_hash_code(b"app.exe", 0x100);
    let off = FromApp::Command(command::SET_ENABLED, u64::from(hash) << 16);
    s.magellan(off, 1400, &mut p);
    p.magellan.clear();
    s.motion([30, 0, 0, 0, 0, 0], 1500, &mut p);
    assert_eq!(p.magellan.last().unwrap().0, 0x200);
    // Junk is ignored.
    s.magellan(FromApp::Packet(vec![1, 2, 3]), 1600, &mut p);
    // The windows go away.
    s.clients_died(&[0, 1], 1700, &mut p);
    assert_eq!(s.connections(), 0);
}
