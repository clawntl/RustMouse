//! What clients get from the devices, and the answers to their requests.
//!
//! Provenance: behaviour from `src/event.c`, `src/dev.c`, `src/client.c` and
//! `src/proto_unix.c` of spacenavd 476a17b (GPL-3.0). Deliberate differences
//! are listed in `docs/spec/spnav.md`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use tidy3dmouse_hid::descriptor::Layout;
use tidy3dmouse_hid::devices::{VID_3DCONNEXION, VID_LOGITECH, lookup};
use tidy3dmouse_hid::{Axes, VirtualKey, button_to_vkey};
use tidy3dmouse_options::driver::{Driver, Keys, app_name};

use crate::config::{Action, BUTTONS, Config, Files};
use crate::proto::{self, CHANGE_PROTO, Message, TAG, Text, event, mask, request};

/// Number of a client, chosen by the caller.
pub type ClientId = u64;

/// Something for the caller to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Send {
    /// To whom.
    pub to: ClientId,
    /// What, in one piece.
    pub bytes: Vec<u8>,
}

/// Whose program a client is.
#[derive(Debug, Clone, Default)]
pub struct Who {
    /// The number of the user.
    pub user: u32,
    /// The number of its process.
    pub process: u32,
    /// The program's name; "" if it is not known.
    pub program: String,
}

/// Tidy3DMouse's program in the session of a user (`tidy3dmouse-session`), which
/// acts on some keys itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Helper {
    /// The number of its process.
    pub process: u32,
    /// What it acts on.
    pub keys: Keys,
}

/// A device that came.
#[derive(Debug, Clone)]
pub struct Device {
    /// What it calls itself.
    pub name: String,
    /// Its file.
    pub path: String,
    /// USB vendor ID.
    pub vid: u16,
    /// USB product ID.
    pub pid: u16,
    /// Its axes and buttons.
    pub layout: Layout,
}

/// Number and type of the known models (`usbdb` in `dev.c`, `DEV_*` in
/// `proto.h`).
#[rustfmt::skip]
const TYPES: [(u16, u16, i32); 21] = [
    (VID_LOGITECH, 0xC603, 0x200), (VID_LOGITECH, 0xC605, 0x201), (VID_LOGITECH, 0xC606, 0x202),
    (VID_LOGITECH, 0xC621, 0x203), (VID_LOGITECH, 0xC623, 0x204), (VID_LOGITECH, 0xC625, 0x205),
    (VID_LOGITECH, 0xC626, 0x206), (VID_LOGITECH, 0xC627, 0x207), (VID_LOGITECH, 0xC628, 0x208),
    (VID_LOGITECH, 0xC629, 0x209), (VID_LOGITECH, 0xC62B, 0x20A), (VID_LOGITECH, 0xC640, 0x20B),
    (VID_3DCONNEXION, 0xC62E, 0x20C), (VID_3DCONNEXION, 0xC62F, 0x20C),
    (VID_3DCONNEXION, 0xC631, 0x20D), (VID_3DCONNEXION, 0xC632, 0x20D),
    (VID_3DCONNEXION, 0xC633, 0x20E), (VID_3DCONNEXION, 0xC635, 0x20F),
    (VID_3DCONNEXION, 0xC636, 0x210), (VID_3DCONNEXION, 0xC638, 0x20D),
    (VID_3DCONNEXION, 0xC63A, 0x20C),
];

/// Which button bits of the SpaceMouse Pro family are which button
/// (`bnhack_smpro`; the kernel's code is 256 more than the bit): 1 to 4, Menu,
/// Fit, T, R, F, Roll, Lock, Esc, Alt, Shift, Ctrl.
const PRO: [u32; 15] = [12, 13, 14, 15, 0, 1, 2, 4, 5, 8, 26, 22, 23, 24, 25];

/// A device and what it does at the moment.
#[derive(Debug)]
struct Connected {
    id: i32,
    info: Device,
    kind: i32,
    /// Y and Z are the other way round than spacenavd has them.
    turned: bool,
    /// As the device sent them.
    raw: Axes,
    /// As the clients got them.
    motion: [i32; 6],
    /// When that was.
    moved: u64,
    /// Buttons that are down, for the clients, by their number here.
    down: Vec<Down>,
}

/// A button that is down.
#[derive(Debug, Clone, Copy)]
struct Down {
    button: usize,
    /// When to count it as held, if that makes a difference.
    held: Option<u64>,
    /// The number that clients got, if they did.
    sent: Option<i32>,
    key: Option<VirtualKey>,
}

impl Connected {
    /// Axis `i` of the device in spacenavd's order and size: X right, Y up, Z
    /// away from the user.
    fn axis(&self, i: usize) -> i32 {
        const TURNED: [usize; 6] = [0, 2, 1, 3, 5, 4];
        let from = if self.turned { TURNED[i] } else { i };
        let mut value = i32::from(self.raw[from]);
        if let Some((min, max)) = self.info.layout.range.filter(|(a, b)| b > a) {
            let part = (i64::from(value) - i64::from(min)) * 1000;
            value = (part / (i64::from(max) - i64::from(min)) - 500) as i32;
        }
        let same = !self.turned || i == 0 || i == 3;
        if same { value } else { -value }
    }

    fn is_pro(&self) -> bool {
        self.kind == 0x20A || self.kind == 0x20D
    }

    /// The number of a button bit.
    fn button(&self, bit: u32) -> Option<usize> {
        if self.is_pro() {
            return PRO.iter().position(|b| *b == bit);
        }
        Some(bit as usize).filter(|b| *b < BUTTONS)
    }

    /// The key that a button bit is, if that is known.
    fn key(&self, bit: u32) -> Option<VirtualKey> {
        button_to_vkey(lookup(self.info.vid, self.info.pid)?, bit)
    }

    fn buttons(&self) -> i32 {
        match self.info.layout.buttons {
            _ if self.is_pro() => PRO.len() as i32,
            0 => 2,
            n => n.min(BUTTONS as u32) as i32,
        }
    }

    fn message(&self, gone: bool) -> Message {
        let (vid, pid) = (self.info.vid.into(), self.info.pid.into());
        let gone = i32::from(gone);
        [event::DEVICE, gone, self.id, self.kind, vid, pid, 0, 0]
    }
}

#[derive(Debug)]
struct Client {
    id: ClientId,
    who: Who,
    /// The program's name in the settings.
    app: String,
    version: i32,
    sensitivity: f32,
    mask: i32,
    name: String,
    /// Bytes of an incomplete request.
    got: Vec<u8>,
    text: Text,
}

/// The server.
#[derive(Debug)]
pub struct Server {
    files: Files,
    config: Config,
    /// What users set in the settings window, once they had a client.
    users: BTreeMap<u32, Driver>,
    /// The helpers of users, and whether they run.
    helpers: BTreeMap<u32, (Helper, bool)>,
    /// Says whether a process of a user is a helper.
    is_helper: fn(u32, u32) -> bool,
    /// The user of the newest client wants no light.
    dark: bool,
    clients: Vec<Client>,
    /// The one used last is the last one.
    devices: Vec<Connected>,
    next_device: i32,
    no_rotation: bool,
    no_translation: bool,
    dominant: bool,
    out: Vec<Send>,
}

fn float(v: i32) -> Option<f32> {
    let v = f32::from_bits(v as u32);
    v.is_finite().then_some(v)
}

fn bits(v: f32) -> i32 {
    v.to_bits() as i32
}

impl Server {
    /// A server without clients and devices, with the settings in `files`.
    pub fn new(files: Files) -> Self {
        Self {
            config: files.load(),
            files,
            users: BTreeMap::new(),
            helpers: BTreeMap::new(),
            is_helper: |_, _| false,
            dark: false,
            clients: Vec::new(),
            devices: Vec::new(),
            next_device: 0,
            no_rotation: false,
            no_translation: false,
            dominant: false,
            out: Vec::new(),
        }
    }

    /// With a way to find out whether a process (the first number) of a user
    /// (the second) is Tidy3DMouse's program in the session.
    pub fn with_helpers(mut self, is_helper: fn(u32, u32) -> bool) -> Self {
        self.is_helper = is_helper;
        self
    }

    /// Looks which helpers run. To be called every few seconds.
    pub fn look(&mut self) {
        for (user, (helper, runs)) in &mut self.helpers {
            *runs = (self.is_helper)(helper.process, *user);
        }
    }

    /// What is to be sent, in this order.
    pub fn take(&mut self) -> Vec<Send> {
        std::mem::take(&mut self.out)
    }

    /// Whether the light of the devices is to be on.
    pub fn light(&self) -> bool {
        let on = self.config.led == 1 || self.config.led == 2 && !self.clients.is_empty();
        on && !self.dark
    }

    /// Whether there are clients.
    pub fn is_used(&self) -> bool {
        !self.clients.is_empty()
    }

    /// A client connected.
    pub fn connect(&mut self, id: ClientId, who: Who) {
        let files = &self.files;
        let load = || files.load_user(who.user);
        self.dark = self.users.entry(who.user).or_insert_with(load).dark;
        let load = || (files.load_helper(who.user), false);
        self.helpers.entry(who.user).or_insert_with(load);
        self.look();
        self.clients.push(Client {
            id,
            app: app_name(&who.program),
            who,
            version: 0,
            sensitivity: 1.0,
            mask: mask::MOTION | mask::BUTTON,
            name: String::new(),
            got: Vec::new(),
            text: Text::default(),
        });
    }

    /// A client went away.
    pub fn disconnect(&mut self, id: ClientId) {
        self.clients.retain(|c| c.id != id);
    }

    /// What a client calls itself.
    pub fn name(&self, id: ClientId) -> Option<&str> {
        let client = self.clients.iter().find(|c| c.id == id)?;
        Some(&client.name).filter(|n| !n.is_empty()).map(|n| &**n)
    }

    /// Bytes came from a client.
    pub fn receive(&mut self, id: ClientId, bytes: &[u8]) {
        let Some(at) = self.clients.iter().position(|c| c.id == id) else {
            return;
        };
        self.clients[at].got.extend(bytes);
        loop {
            let client = &mut self.clients[at];
            if client.version == 0 {
                let Some((word, rest)) = client.got.split_first_chunk::<4>() else {
                    return;
                };
                let word = i32::from_ne_bytes(*word);
                client.got = rest.to_vec();
                if word & !0xFF == CHANGE_PROTO {
                    client.version = (word & 0xFF).min(proto::VERSION);
                    if client.version > 0 {
                        client.mask |= mask::DEVICE;
                    }
                    let answer = CHANGE_PROTO | client.version;
                    self.out.push(Send {
                        to: id,
                        bytes: answer.to_ne_bytes().into(),
                    });
                } else if let Some(v) = float(word) {
                    client.sensitivity = v;
                }
            } else {
                let Some((m, rest)) = client.got.split_first_chunk::<{ proto::SIZE }>() else {
                    return;
                };
                let m = proto::message(m);
                client.got = rest.to_vec();
                self.request(at, m);
            }
        }
    }

    fn answer(&mut self, to: ClientId, mut m: Message, ok: bool) {
        m[7] = if ok { 0 } else { -1 };
        let bytes = proto::bytes(&m);
        self.out.push(Send { to, bytes });
    }

    fn answer_text(&mut self, to: ClientId, kind: i32, text: &str) {
        for m in proto::text(kind, text) {
            let bytes = proto::bytes(&m);
            self.out.push(Send { to, bytes });
        }
    }

    fn request(&mut self, at: usize, mut m: Message) {
        let client = &mut self.clients[at];
        let to = client.id;
        let kind = m[0] & 0xFFFF;
        let ok = match kind {
            request::SET_NAME => {
                // Texts that are set get no answer.
                if let Some(name) = client.text.add(&m) {
                    client.name = name;
                }
                return;
            }
            request::SET_SENS => float(m[1]).map(|v| client.sensitivity = v).is_some(),
            request::GET_SENS => {
                m[1] = bits(client.sensitivity);
                true
            }
            request::SET_MASK => {
                client.mask = m[1];
                true
            }
            request::GET_MASK => {
                m[1] = client.mask;
                true
            }
            0x2000..=0x2FFF => {
                let Some(d) = self.devices.last() else {
                    return self.answer(to, m, false);
                };
                match kind {
                    request::DEVICE_NAME => {
                        let name = d.info.name.clone();
                        return self.answer_text(to, m[0], &name);
                    }
                    request::DEVICE_PATH => {
                        let path = d.info.path.clone();
                        return self.answer_text(to, m[0], &path);
                    }
                    request::DEVICE_AXES => m[1] = 6,
                    request::DEVICE_BUTTONS => m[1] = d.buttons(),
                    request::DEVICE_USB_ID => {
                        m[1] = d.info.vid.into();
                        m[2] = d.info.pid.into();
                    }
                    request::DEVICE_TYPE => m[1] = d.kind,
                    _ => return self.answer(to, m, false),
                }
                true
            }
            request::SERIAL | request::SOCKET => {
                if let Some(text) = client.text.add(&m) {
                    // The settings file has one word for each.
                    let text = text.split_whitespace().next().unwrap_or_default().into();
                    if kind == request::SERIAL {
                        self.config.serial = text;
                    } else {
                        self.config.socket = text;
                    }
                }
                return;
            }
            // The numbers behind them ask.
            0x3017 | 0x301B => {
                let text = if kind == 0x3017 {
                    self.config.serial.clone()
                } else {
                    self.config.socket.clone()
                };
                return self.answer_text(to, m[0], &text);
            }
            request::SAVE => {
                let saved = self.files.save(&self.config);
                saved.is_ok()
            }
            request::RESTORE => {
                self.config = self.files.load();
                true
            }
            request::RESET => {
                self.config = Config::default();
                true
            }
            request::USER_SETTINGS => {
                let Some(text) = client.text.add(&m) else {
                    return;
                };
                let user = client.who.user;
                m = [m[0], 0, 0, 0, 0, 0, 0, 0];
                self.user_settings(user, &text)
            }
            request::PROGRAMS => {
                let user = client.who.user;
                let of_user = self.clients.iter().filter(|c| c.who.user == user);
                let mut names: Vec<_> = of_user.map(|c| &*c.who.program).collect();
                names.sort_unstable();
                names.dedup();
                names.retain(|n| !n.is_empty());
                let names = names.join("\n");
                return self.answer_text(to, m[0], &names);
            }
            request::KEYS => {
                let Some(text) = client.text.add(&m) else {
                    return;
                };
                let (user, process) = (client.who.user, client.who.process);
                m = [m[0], 0, 0, 0, 0, 0, 0, 0];
                self.set_helper(user, process, &text)
            }
            request::PRESS => {
                let user = client.who.user;
                self.press_key(user, m[1], m[2] != 0).is_some()
            }
            request::PROGRAM => {
                let Some(name) = client.text.add(&m) else {
                    return;
                };
                client.app = app_name(&name);
                client.who.program = name;
                m = [m[0], 0, 0, 0, 0, 0, 0, 0];
                true
            }
            0x3000..=0x3FFD => self.setting(kind & !1, kind & 1 == 1, &mut m).is_some(),
            _ => false,
        };
        self.answer(to, m, ok);
    }

    /// Takes over what a user set. `false` if it makes no sense or cannot be
    /// kept.
    fn user_settings(&mut self, user: u32, text: &str) -> bool {
        let Ok(settings) = serde_json::from_str::<Driver>(text) else {
            return false;
        };
        let saved = self.files.save_user(user, &settings);
        if let Err(e) = &saved {
            tracing::warn!(user, %e, "settings are not saved");
        }
        self.dark = settings.dark;
        self.users.insert(user, settings);
        saved.is_ok()
    }

    /// A program acts on these keys itself from now on. `false` if it is not a
    /// helper.
    fn set_helper(&mut self, user: u32, process: u32, text: &str) -> bool {
        let Ok(keys) = serde_json::from_str::<Keys>(text) else {
            return false;
        };
        if !(self.is_helper)(process, user) {
            return false;
        }
        let helper = Helper { process, keys };
        // The next server, after this one was idle, has to know it.
        if let Err(e) = self.files.save_helper(user, &helper) {
            tracing::warn!(user, %e, "keys are not saved");
        }
        self.helpers.insert(user, (helper, true));
        true
    }

    /// Whether a helper acts on this key instead of a client.
    fn is_taken(&self, client: &Client, key: Option<VirtualKey>) -> bool {
        let helper = self.helpers.get(&client.who.user).filter(|h| h.1);
        let both = helper.zip(key);
        both.is_some_and(|(h, k)| h.0.keys.has(&client.app, k.value()))
    }

    /// A helper leaves a key to the clients of its user after all. `None` if
    /// no device has it.
    fn press_key(&mut self, user: u32, key: i32, down: bool) -> Option<()> {
        let key = VirtualKey::from_u32(key.try_into().ok()?)?;
        let button = |d: &Connected| {
            let bit = (0..32).find(|b| d.key(*b) == Some(key))?;
            d.button(bit)
        };
        let button = self.devices.iter().rev().find_map(button)?;
        let bytes = proto::bytes(&press(self.config.button_map[button], down));
        let mine = |c: &&Client| c.who.user == user && c.mask & mask::BUTTON != 0;
        for c in self.clients.iter().filter(mine) {
            let (to, bytes) = (c.id, bytes.clone());
            self.out.push(Send { to, bytes });
        }
        Some(())
    }

    /// Sets a setting from the request, or puts it into it (`get`). `None` if
    /// that is not possible.
    fn setting(&mut self, kind: i32, get: bool, m: &mut Message) -> Option<()> {
        let c = &mut self.config;
        let nth = usize::try_from(m[1]).ok();
        match kind {
            request::SENS if get => m[1] = bits(c.sensitivity),
            request::SENS => c.sensitivity = float(m[1])?,
            request::SENS_AXIS if get => m[1..7].copy_from_slice(&c.axes.map(bits)),
            request::SENS_AXIS => {
                let mut axes = [0.0; 6];
                for (axis, v) in axes.iter_mut().zip(&m[1..]) {
                    *axis = float(*v)?;
                }
                c.axes = axes;
            }
            request::DEAD_ZONE => {
                let zone = c.dead_zone.get_mut(nth?)?;
                if get { m[2] = *zone } else { *zone = m[2] }
            }
            request::INVERT if get => m[1..7].copy_from_slice(&c.invert.map(i32::from)),
            request::INVERT => c.invert = std::array::from_fn(|i| m[1 + i] != 0),
            request::AXIS_MAP => {
                let axis = c.axis_map.get_mut(nth?)?;
                if get {
                    m[2] = *axis;
                } else {
                    *axis = Some(m[2]).filter(|v| (-1..6).contains(v))?;
                }
            }
            request::BUTTON_MAP => {
                let button = c.button_map.get_mut(nth?)?;
                if get {
                    m[2] = *button;
                } else {
                    *button = Some(m[2]).filter(|v| (0..BUTTONS as i32).contains(v))?;
                }
            }
            request::BUTTON_ACTION => {
                let action = c.actions.get_mut(nth?)?;
                if get {
                    m[2] = *action as i32;
                } else {
                    *action = Action::ALL.get(usize::try_from(m[2]).ok()?)?.0;
                }
            }
            request::SWAP_YZ if get => m[1] = c.swap_yz.into(),
            request::SWAP_YZ => c.swap_yz = m[1] != 0,
            request::LED if get => m[1] = c.led,
            request::LED => c.led = Some(m[1]).filter(|v| (0..3).contains(v))?,
            request::GRAB if get => m[1] = c.grab.into(),
            request::GRAB => c.grab = m[1] != 0,
            request::REPEAT if get => m[1] = c.repeat,
            request::REPEAT => c.repeat = m[1],
            // Keys are not pressed yet, as in a spacenavd without X11.
            _ => return None,
        }
        Some(())
    }

    /// Sends an event to every client that wants it.
    fn broadcast(&mut self, wanted: i32, m: Message) {
        for c in self.clients.iter().filter(|c| c.mask & wanted != 0) {
            let mut m = m;
            if m[0] == event::MOTION {
                if let Some(user) = self.users.get(&c.who.user) {
                    let axes = std::array::from_fn(|i| m[1 + i]);
                    m[1..7].copy_from_slice(&user.speed(&c.app).apply(axes));
                }
                for v in &mut m[1..7] {
                    *v = (*v as f32 * c.sensitivity) as i32;
                }
            }
            let bytes = proto::bytes(&m);
            self.out.push(Send { to: c.id, bytes });
        }
    }

    /// A device came. Gives the number to call it by.
    pub fn add(&mut self, info: Device, now: u64) -> i32 {
        let id = self.next_device;
        self.next_device += 1;
        let known = TYPES.iter().find(|t| (t.0, t.1) == (info.vid, info.pid));
        let kind = known.map_or(0, |t| t.2);
        let device = Connected {
            id,
            kind,
            // Its table says no for these three.
            turned: info.vid == VID_3DCONNEXION
                || known.is_some() && ![0x200, 0x202, 0x20B].contains(&kind),
            raw: [0; 6],
            motion: [0; 6],
            moved: now,
            down: Vec::new(),
            info,
        };
        let m = device.message(false);
        self.devices.push(device);
        self.broadcast(mask::DEVICE, m);
        id
    }

    /// A device went away. Whatever it was doing ends.
    pub fn remove(&mut self, id: i32, now: u64) {
        let Some(at) = self.devices.iter().position(|d| d.id == id) else {
            return;
        };
        let mut device = self.devices.remove(at);
        if device.motion != [0; 6] {
            device.motion = [0; 6];
            self.moved(&mut device, now);
        }
        for (number, key) in device.down.iter().filter_map(|d| Some((d.sent?, d.key))) {
            self.press(number, key, false);
        }
        self.broadcast(mask::DEVICE, device.message(true));
    }

    /// Sends the movement of a device.
    fn moved(&mut self, device: &mut Connected, now: u64) {
        let mut m = [event::MOTION; 8];
        m[1..7].copy_from_slice(&device.motion);
        m[7] = now.saturating_sub(device.moved).min(i32::MAX as u64) as i32;
        device.moved = now;
        self.broadcast(mask::MOTION, m);
    }

    /// Sends a button to the clients, but not to those for which a helper acts
    /// on it.
    fn press(&mut self, number: i32, key: Option<VirtualKey>, down: bool) {
        let bytes = proto::bytes(&press(number, down));
        let wants = |c: &&Client| c.mask & mask::BUTTON != 0 && !self.is_taken(c, key);
        let to: Vec<_> = self.clients.iter().filter(wants).map(|c| c.id).collect();
        let send = |to| Send {
            to,
            bytes: bytes.clone(),
        };
        self.out.extend(to.into_iter().map(send));
    }

    /// Takes a device out, to work with it and the rest at the same time. It
    /// goes back in as the one that was used last.
    fn with(&mut self, id: i32, work: impl FnOnce(&mut Self, &mut Connected)) {
        if let Some(at) = self.devices.iter().position(|d| d.id == id) {
            let mut device = self.devices.remove(at);
            work(self, &mut device);
            self.devices.push(device);
        }
    }

    /// The movement that clients get for where the cap of a device is.
    fn motion(&self, device: &Connected) -> [i32; 6] {
        let c = &self.config;
        let mut out = [0i32; 6];
        for i in 0..6 {
            const SWAPPED: [usize; 6] = [0, 2, 1, 3, 5, 4];
            let value = device.axis(i);
            let Ok(axis) = usize::try_from(c.axis_map[i]) else {
                continue;
            };
            let axis = if c.swap_yz { SWAPPED[axis] } else { axis };
            let off = if axis < 3 {
                self.no_translation
            } else {
                self.no_rotation
            };
            if off || value.saturating_abs() < c.dead_zone[i] {
                continue;
            }
            let value = (value as f32 * c.sensitivity * c.axes[axis]) as i32;
            let value = if c.invert[axis] {
                value.saturating_neg()
            } else {
                value
            };
            out[axis] = out[axis].saturating_add(value);
        }
        if self.dominant {
            let top = (0..6).rev().max_by_key(|&i| out[i].unsigned_abs());
            for (i, v) in out.iter_mut().enumerate() {
                if Some(i) != top {
                    *v = 0;
                }
            }
        }
        out
    }

    /// The cap of a device is at `axes` now.
    pub fn axes(&mut self, id: i32, axes: Axes, now: u64) {
        self.with(id, |s, d| {
            // The kernel's input devices only tell what changed.
            if d.raw == axes {
                return;
            }
            let before: [i32; 6] = std::array::from_fn(|i| d.axis(i));
            d.raw = axes;
            for (i, old) in before.into_iter().enumerate() {
                let value = d.axis(i);
                if value != old {
                    let m = [event::RAW_AXIS, i as i32, value, 0, 0, 0, 0, 0];
                    s.broadcast(mask::RAW_AXIS, m);
                }
            }
            d.motion = s.motion(d);
            s.moved(d, now);
        });
    }

    /// A button of a device, by its bit in the report, was pressed or
    /// released.
    pub fn button(&mut self, id: i32, bit: u32, pressed: bool, now: u64) {
        self.with(id, |s, d| {
            let Some(button) = d.button(bit) else {
                return;
            };
            let m = [
                event::RAW_BUTTON,
                button as i32,
                pressed.into(),
                0,
                0,
                0,
                0,
                0,
            ];
            s.broadcast(mask::RAW_BUTTON, m);
            let hold = s.config.hold_map[button] >= 0;
            if pressed {
                let action = s.config.actions[button] != Action::None;
                let held = hold.then_some(now + s.config.hold_time.unsigned_abs() as u64);
                let number = s.config.button_map[button];
                let sent = (!hold && !action).then_some(number);
                let key = d.key(bit);
                if let Some(number) = sent {
                    s.press(number, key, true);
                }
                d.down.push(Down {
                    button,
                    held,
                    sent,
                    key,
                });
                return;
            }
            let Some(at) = d.down.iter().position(|x| x.button == button) else {
                return;
            };
            let down = d.down.remove(at);
            if let Some(number) = down.sent {
                // Also if it was given another number in between.
                s.press(number, down.key, false);
            } else if down.held.is_some() {
                s.click(button, down.key, false);
            } else if !hold {
                s.act(s.config.actions[button]);
            }
        });
    }

    /// A button that can be held, once it is known whether it was.
    fn click(&mut self, button: usize, key: Option<VirtualKey>, held: bool) {
        let c = &self.config;
        if c.actions[button] != Action::None {
            return self.act(c.actions[button]);
        }
        let map = if held { &c.hold_map } else { &c.button_map };
        let number = map[button];
        self.press(number, key, true);
        self.press(number, key, false);
    }

    fn act(&mut self, action: Action) {
        let sensitivity = &mut self.config.sensitivity;
        match action {
            Action::None => return,
            Action::SensitivityUp => *sensitivity *= 1.1,
            Action::SensitivityDown => *sensitivity *= 0.9,
            Action::SensitivityReset => *sensitivity = 1.0,
            Action::DisableRotation => {
                self.no_rotation = !self.no_rotation;
                self.no_translation &= !self.no_rotation;
                return;
            }
            Action::DisableTranslation => {
                self.no_translation = !self.no_translation;
                self.no_rotation &= !self.no_translation;
                return;
            }
            Action::DominantAxis => {
                self.dominant = !self.dominant;
                return;
            }
        }
        let value = bits(*sensitivity);
        let m = [event::CONFIG, request::SENS + 1, value, 0, 0, 0, 0, 0];
        self.broadcast(mask::CONFIG, m);
    }

    /// When [`Self::tick`] has something to do next.
    pub fn deadline(&self) -> Option<u64> {
        let held = self.devices.iter().flat_map(|d| &d.down);
        let held = held.filter_map(|d| d.held);
        held.chain(self.repeats().map(|(_, at)| at)).min()
    }

    /// The devices whose movement is to be sent again, and when.
    fn repeats(&self) -> impl Iterator<Item = (i32, u64)> + '_ {
        let after = u64::try_from(self.config.repeat).ok();
        let moving = self.devices.iter().filter(|d| d.motion != [0; 6]);
        // Not faster than the devices themselves.
        moving.filter_map(move |d| Some((d.id, d.moved + after?.max(4))))
    }

    /// Does what is due.
    pub fn tick(&mut self, now: u64) {
        let mut clicks = Vec::new();
        for d in &mut self.devices {
            // Until it is released there is nothing more to do for it.
            for down in &mut d.down {
                if down.held.is_some_and(|at| at <= now) {
                    down.held = None;
                    clicks.push((down.button, down.key));
                }
            }
        }
        for (button, key) in clicks {
            self.click(button, key, true);
        }
        let due: Vec<_> = self.repeats().filter(|(_, at)| *at <= now).collect();
        for (id, _) in due {
            self.with(id, |s, d| s.moved(d, now));
        }
    }
}

fn press(number: i32, down: bool) -> Message {
    let kind = if down { event::PRESS } else { event::RELEASE };
    [kind, number, down.into(), 0, 0, 0, 0, 0]
}

/// Whether this is an answer to a request, and not an event.
pub fn is_answer(bytes: &[u8]) -> bool {
    let kind = bytes.first_chunk::<4>().map(|b| i32::from_ne_bytes(*b));
    kind.is_some_and(|k| k & !0xFFFF == TAG)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEW: i32 = CHANGE_PROTO | 1;

    fn files(name: &str) -> Files {
        let folder = std::env::temp_dir();
        let own = format!("tidy3dmouse-{}-{name}", std::process::id());
        Files {
            system: folder.join("tidy3dmouse-no-such-file"),
            own: folder.join(own),
        }
    }

    fn pro(range: Option<(i32, i32)>) -> Device {
        Device {
            name: "3Dconnexion SpaceMouse Pro".into(),
            path: "/dev/hidraw0".into(),
            vid: 0x046D,
            pid: 0xC62B,
            layout: Layout { range, buttons: 32 },
        }
    }

    /// A server with a SpaceMouse Pro (0) and a client (1) of this version.
    fn server(name: &str, version: i32) -> Server {
        let mut s = Server::new(files(name));
        s.add(pro(None), 0);
        s.connect(1, Who::default());
        if version > 0 {
            s.receive(1, &NEW.to_ne_bytes());
            assert_eq!(s.take()[0].bytes, NEW.to_ne_bytes());
        }
        s
    }

    fn sent(s: &mut Server) -> Vec<Message> {
        let one = |s: Send| proto::message(s.bytes[..].try_into().unwrap());
        s.take().into_iter().map(one).collect()
    }

    fn ask(s: &mut Server, kind: i32, values: &[i32]) -> Message {
        let mut m = [0; 8];
        m[0] = TAG | kind;
        m[1..1 + values.len()].copy_from_slice(values);
        s.receive(1, &proto::bytes(&m));
        let mut answers = sent(s);
        assert_eq!(answers.len(), 1, "{kind:#x}");
        assert_eq!(answers[0][0], m[0]);
        answers.remove(0)
    }

    #[test]
    fn axes_as_spacenavd_has_them() {
        let mut s = server("axes", 0);
        s.axes(0, [10, 20, 30, 40, 50, 60], 100);
        s.axes(0, [10, 20, 30, 40, 50, 60], 108);
        s.axes(0, [0; 6], 116);
        let expect = [
            [0, 10, -30, -20, 40, -60, -50, 100],
            [0, 0, 0, 0, 0, 0, 0, 16],
        ];
        assert_eq!(sent(&mut s), expect);
    }

    #[test]
    fn absolute_axes_are_made_larger() {
        let mut s = server("range", 0);
        s.remove(0, 0);
        s.add(pro(Some((-350, 350))), 0);
        s.axes(1, [350, -350, 175, 0, 0, 0], 0);
        assert_eq!(sent(&mut s)[0][1..4], [500, -250, 500]);
    }

    #[test]
    fn buttons_of_the_pro() {
        let mut s = server("buttons", 0);
        for (bit, number) in [(12, 0), (0, 4), (26, 10), (25, 14)] {
            s.button(0, bit, true, 0);
            s.button(0, bit, false, 0);
            let got = sent(&mut s);
            assert_eq!(got[0][..3], [1, number, 1]);
            assert_eq!(got[1][..3], [2, number, 0]);
        }
        // One that it does not have.
        s.button(0, 3, true, 0);
        assert!(sent(&mut s).is_empty());
    }

    #[test]
    fn first_version_has_only_a_speed() {
        let mut s = server("speed", 0);
        s.receive(1, &0.5f32.to_ne_bytes()[..3]);
        s.receive(1, &0.5f32.to_ne_bytes()[3..]);
        s.receive(1, &f32::INFINITY.to_ne_bytes());
        s.axes(0, [101, 0, 0, 0, 0, 0], 0);
        s.remove(0, 0);
        let got = sent(&mut s);
        assert_eq!(got[0][1], 50);
        // It stops when the device goes, and nobody is told of that.
        assert_eq!(got[1][..7], [0; 7]);
        assert_eq!(got.len(), 2);
    }

    #[test]
    fn a_newer_version_than_there_is() {
        let mut s = server("version", 0);
        s.receive(1, &(CHANGE_PROTO | 9).to_ne_bytes());
        assert_eq!(s.take()[0].bytes, NEW.to_ne_bytes());
    }

    #[test]
    fn questions_about_the_device() {
        let mut s = server("device", 1);
        assert_eq!(ask(&mut s, request::DEVICE_AXES, &[])[1], 6);
        assert_eq!(ask(&mut s, request::DEVICE_BUTTONS, &[])[1], 15);
        assert_eq!(ask(&mut s, request::DEVICE_TYPE, &[])[1], 0x20A);
        let id = ask(&mut s, request::DEVICE_USB_ID, &[]);
        assert_eq!(id[1..3], [0x046D, 0xC62B]);
        let mut m = [0; 8];
        m[0] = TAG | request::DEVICE_NAME;
        s.receive(1, &proto::bytes(&m));
        let mut name = Text::default();
        let got: Vec<_> = sent(&mut s).iter().filter_map(|m| name.add(m)).collect();
        assert_eq!(got, ["3Dconnexion SpaceMouse Pro"]);
        s.remove(0, 0);
        assert_eq!(sent(&mut s)[0][..4], [event::DEVICE, 1, 0, 0x20A]);
        assert_eq!(ask(&mut s, request::DEVICE_AXES, &[])[7], -1);
    }

    #[test]
    fn settings() {
        let mut s = server("settings", 1);
        for (kind, values) in [
            (request::SENS, vec![bits(2.0)]),
            (
                request::SENS_AXIS,
                [1.0, 2.0, 3.0, 4.0, 5.0, 6.0].map(bits).into(),
            ),
            (request::DEAD_ZONE, vec![3, 9]),
            (request::INVERT, vec![1, 0, 0, 0, 0, 1]),
            (request::AXIS_MAP, vec![2, -1]),
            (request::BUTTON_MAP, vec![5, 6]),
            (request::BUTTON_ACTION, vec![7, 6]),
            (request::SWAP_YZ, vec![1]),
            (request::LED, vec![2]),
            (request::GRAB, vec![0]),
            (request::REPEAT, vec![20]),
            (request::SET_SENS, vec![bits(0.5)]),
            (request::SET_MASK, vec![0x3F]),
        ] {
            assert_eq!(ask(&mut s, kind, &values)[7], 0, "{kind:#x}");
            let got = ask(&mut s, kind + 1, &values[..1]);
            assert_eq!(got[1..=values.len()], values, "{kind:#x}");
            assert_eq!(got[7], 0);
        }
        for (kind, values) in [
            (request::SENS, vec![bits(f32::NAN)]),
            (request::SENS_AXIS, vec![0, 0, bits(f32::INFINITY)]),
            (request::DEAD_ZONE, vec![-1, 0]),
            (request::AXIS_MAP, vec![0, 6]),
            (request::BUTTON_MAP, vec![0, 64]),
            (request::BUTTON_ACTION, vec![0, 7]),
            (request::LED, vec![3]),
            (request::KEY_MAP, vec![0, 65]),
            (0x1234, vec![]),
            (0x5000, vec![]),
        ] {
            assert_eq!(ask(&mut s, kind, &values)[7], -1, "{kind:#x}");
        }
        // Saved, forgotten and back again.
        let before = s.config.clone();
        assert_eq!(ask(&mut s, request::SAVE, &[])[7], 0);
        ask(&mut s, request::RESET, &[]);
        assert_eq!(s.config, Config::default());
        ask(&mut s, request::RESTORE, &[]);
        std::fs::remove_file(&s.files.own).unwrap();
        // The file has no word for an axis that does nothing.
        assert_eq!(s.config.axis_map[2], 2);
        s.config.axis_map[2] = -1;
        assert_eq!(s.config, before);
    }

    #[test]
    fn names_get_no_answer() {
        let mut s = server("name", 1);
        for m in proto::text(TAG | request::SET_NAME, "a program with quite a long name") {
            s.receive(1, &proto::bytes(&m));
        }
        assert!(s.take().is_empty());
        assert_eq!(s.name(1), Some("a program with quite a long name"));
    }

    #[test]
    fn events_that_are_wanted() {
        let mut s = server("mask", 1);
        ask(
            &mut s,
            request::SET_MASK,
            &[mask::RAW_AXIS | mask::RAW_BUTTON],
        );
        s.axes(0, [0, 5, 0, 0, 0, 0], 0);
        s.button(0, 12, true, 0);
        let expect = [[event::RAW_AXIS, 2, -5], [event::RAW_BUTTON, 0, 1]];
        let got = sent(&mut s);
        assert_eq!(got.len(), 2);
        assert!(got.iter().zip(expect).all(|(g, e)| g[..3] == e));
    }

    #[test]
    fn speeds_and_directions() {
        let mut s = server("motion", 0);
        s.config = Config::parse(
            "sensitivity = 2\nsensitivity-rotation = 3\ninvert-trans = x\n\
             dead-zone1 = 50\nswap-yz = on\naxismap3 = 5",
        );
        s.axes(0, [10, 60, 40, 7, 0, 0], 0);
        // Up (40) is in its dead zone; Y and Z change places.
        let got = sent(&mut s)[0];
        assert_eq!(got[1..7], [-20, -120, 0, 0, 42, 0]);
    }

    #[test]
    fn what_buttons_do_here() {
        let mut s = server("actions", 1);
        s.config = Config::parse(
            "bnact0 = dominant-axis\nbnact1 = disable-rotation\nbnact2 = sensitivity-up",
        );
        ask(
            &mut s,
            request::SET_MASK,
            &[mask::MOTION | mask::BUTTON | mask::CONFIG],
        );
        let click = |s: &mut Server, bit| {
            s.button(0, bit, true, 0);
            s.button(0, bit, false, 0);
            sent(s)
        };
        assert!(click(&mut s, 12).is_empty());
        s.axes(0, [10, 0, 0, 30, 0, 0], 0);
        assert_eq!(sent(&mut s)[0][1..7], [0, 0, 0, 30, 0, 0]);
        assert!(click(&mut s, 13).is_empty());
        s.axes(0, [10, 0, 0, 31, 0, 0], 0);
        assert_eq!(sent(&mut s)[0][1..7], [10, 0, 0, 0, 0, 0]);
        let got = click(&mut s, 14);
        assert_eq!(got[0][..3], [event::CONFIG, request::SENS + 1, bits(1.1)]);
    }

    #[test]
    fn held_buttons() {
        let mut s = server("held", 0);
        s.config = Config::parse("bnhold0 = 20");
        s.button(0, 12, true, 1000);
        assert_eq!(s.deadline(), Some(1350));
        s.button(0, 12, false, 1100);
        assert_eq!(
            sent(&mut s).iter().map(|m| m[1]).collect::<Vec<_>>(),
            [0, 0]
        );
        s.button(0, 12, true, 2000);
        s.tick(2349);
        assert!(sent(&mut s).is_empty());
        s.tick(2350);
        assert_eq!(
            sent(&mut s).iter().map(|m| m[1]).collect::<Vec<_>>(),
            [20, 20]
        );
        s.button(0, 12, false, 3000);
        assert!(sent(&mut s).is_empty());
        assert_eq!(s.deadline(), None);
    }

    #[test]
    fn repeated_movements() {
        let mut s = server("repeat", 0);
        s.config.repeat = 50;
        s.axes(0, [10, 0, 0, 0, 0, 0], 100);
        assert_eq!(s.deadline(), Some(150));
        s.tick(150);
        s.axes(0, [0; 6], 160);
        assert_eq!(s.deadline(), None);
        let got: Vec<_> = sent(&mut s).iter().map(|m| (m[1], m[7])).collect();
        assert_eq!(got, [(10, 100), (10, 50), (0, 10)]);
    }

    #[test]
    fn a_button_is_down_when_the_device_goes() {
        let mut s = server("gone", 0);
        s.button(0, 12, true, 0);
        s.remove(0, 0);
        assert_eq!(sent(&mut s)[1][..2], [event::RELEASE, 0]);
        assert_eq!(s.deadline(), None);
    }

    #[test]
    fn light() {
        let mut s = Server::new(files("light"));
        assert!(s.light());
        s.config.led = 2;
        assert!(!s.light());
        s.connect(1, Who::default());
        assert!(s.light() && s.is_used());
        s.disconnect(1);
        assert!(!s.light() && !s.is_used());
    }

    /// A client of version 1 that belongs to a user's program.
    fn join(s: &mut Server, id: ClientId, user: u32, program: &str) {
        let program = program.into();
        s.connect(
            id,
            Who {
                user,
                program,
                ..Who::default()
            },
        );
        s.receive(id, &NEW.to_ne_bytes());
    }

    fn send_settings(s: &mut Server, id: ClientId, text: &str) -> Vec<Message> {
        s.take();
        for m in proto::text(TAG | request::USER_SETTINGS, text) {
            s.receive(id, &proto::bytes(&m));
        }
        sent(s)
    }

    #[test]
    fn each_user_and_application_has_its_speed() {
        let folder = std::env::temp_dir().join(format!("tidy3dmouse-{}-users", std::process::id()));
        let own = folder.join("spnavrc");
        let files = Files { own, ..files("") };
        let mut s = Server::new(files.clone());
        s.add(pro(None), 0);
        join(&mut s, 1, 1000, "tidy3dmouse-settings");
        join(&mut s, 2, 1000, "pcbnew");
        join(&mut s, 3, 1001, "pcbnew");
        let text = r#"{"speed": {"overall": 0.5}, "dark": true,
            "apps": {"KiCad": {"overall": 2, "reversed": [true, false, false, false, false, false]}}}"#;
        let answer = send_settings(&mut s, 1, text);
        assert_eq!(
            answer,
            [[TAG | request::USER_SETTINGS, 0, 0, 0, 0, 0, 0, 0]]
        );
        assert!(!s.light());
        s.axes(0, [100, 0, 0, 0, 0, 0], 0);
        let got: Vec<_> = sent(&mut s).iter().map(|m| m[1]).collect();
        assert_eq!(got, [50, -200, 100]);
        // Nonsense changes nothing.
        assert_eq!(send_settings(&mut s, 1, "{")[0][7], -1);

        // It is still there after a start, and each user has their own.
        let mut s = Server::new(files);
        s.add(pro(None), 0);
        join(&mut s, 1, 1000, "KiCad");
        assert!(!s.light());
        join(&mut s, 2, 1001, "KiCad");
        assert!(s.light());
        s.take();
        s.axes(0, [100, 0, 0, 0, 0, 0], 0);
        let got: Vec<_> = sent(&mut s).iter().map(|m| m[1]).collect();
        assert_eq!(got, [-200, 100]);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn keys_of_a_helper() {
        let files = files("helper");
        let new =
            || Server::new(files.clone()).with_helpers(|process, user| process == 7 && user == 1);
        let mut s = new();
        s.add(pro(None), 0);
        join(&mut s, 1, 1, "blender");
        join(&mut s, 2, 1, "other");
        join(&mut s, 3, 2, "blender");
        s.take();
        let ask = |s: &mut Server, id, process, kind, text: &str| {
            let at = s.clients.iter().position(|c| c.id == id).unwrap();
            s.clients[at].who.process = process;
            for m in proto::text(TAG | kind, text) {
                s.receive(id, &proto::bytes(&m));
            }
            s.take()
                .into_iter()
                .map(|m| proto::message(m.bytes[..].try_into().unwrap())[7])
                .next()
        };
        // Key 1 is 13, Fit 2.
        let keys = r#"{"apps": {"Blender": [13]}, "others": [13, 2]}"#;
        assert_eq!(ask(&mut s, 2, 8, request::KEYS, keys), Some(-1));
        assert!(s.helpers.values().all(|h| !h.1));
        assert_eq!(ask(&mut s, 2, 7, request::KEYS, keys), Some(0));
        assert!(s.helpers.values().any(|h| h.1));
        let click = |s: &mut Server, bit| -> Vec<ClientId> {
            s.button(0, bit, true, 0);
            s.button(0, bit, false, 0);
            s.take().iter().map(|m| m.to).collect()
        };
        assert_eq!(click(&mut s, 12), [3, 3]);
        assert_eq!(click(&mut s, 1), [1, 3, 1, 3]);
        // Another name, for a program that this one speaks for.
        assert_eq!(ask(&mut s, 2, 7, request::PROGRAM, "blender"), Some(0));
        assert_eq!(click(&mut s, 1), [1, 2, 3, 1, 2, 3]);
        // The helper has no use for it.
        s.receive(
            2,
            &proto::bytes(&[TAG | request::PRESS, 13, 1, 0, 0, 0, 0, 0]),
        );
        let got: Vec<_> = s.take().iter().map(|m| (m.to, m.bytes[4])).collect();
        assert_eq!(got[..2], [(1, 0), (2, 0)]);
        assert_eq!(got.len(), 3);
        // The next server knows it as well.
        let mut s = new();
        s.add(pro(None), 0);
        join(&mut s, 1, 1, "blender");
        s.take();
        assert!(click(&mut s, 12).is_empty());
        // Until the helper ends.
        s.is_helper = |_, _| false;
        s.look();
        assert_eq!(click(&mut s, 12), [1, 1]);
        std::fs::remove_file(files.own.with_file_name("user-1.helper.json")).unwrap();
    }

    #[test]
    fn programs_of_the_same_user() {
        let mut s = server("programs", 1);
        for (id, user, program) in [(2, 0, "pcbnew"), (3, 0, "blender"), (4, 7, "other")] {
            join(&mut s, id, user, program);
        }
        join(&mut s, 5, 0, "blender");
        s.take();
        let mut m = [0; 8];
        m[0] = TAG | request::PROGRAMS;
        s.receive(1, &proto::bytes(&m));
        let mut names = Text::default();
        let got: Vec<_> = sent(&mut s).iter().filter_map(|m| names.add(m)).collect();
        assert_eq!(got, ["blender\npcbnew"]);
    }
}
