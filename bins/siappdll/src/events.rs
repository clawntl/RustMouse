//! Turning window messages into events: `SiGetEvent`, `SiPeekEvent`,
//! `SiIsSpaceWareEvent`.
//!
//! Provenance (siappdll x64 4.3.26171.3006): get `0x180049fe0`, decode
//! `0x180025d70` / peek decode `0x180025ed0`, zero timer `0x18004ab20`,
//! reconnect check `0x18001d630`.
//!
//! Left out: the stock DLL also merges queued touch events (type 0x16);
//! here each is delivered on its own.

use tidy3dmouse_spw_proto::Command;
use tidy3dmouse_spw_proto::event::{DEFAULT_PERIOD, kind};
use tidy3dmouse_spw_proto::ring::{ERR_CORRUPT, Notification, NotifyKind};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::Media::timeGetTime;
use windows_sys::Win32::UI::WindowsAndMessaging::{MSG, PM_REMOVE, PeekMessageW};

use crate::client::{Conn, State, err, lock};
use crate::ipc::code;
use crate::poll;
use crate::types::{Ptr, SiGetEventData, SiSpwEvent};

/// Flag of `SiGetEvent`: do not scale motion by the time since the last
/// event.
const NO_AVERAGE: u32 = 1;
/// Flag the polling window sets to get real events from a polled
/// connection.
pub const FROM_POLL_WINDOW: u32 = 0x100;
/// `PM_QS_POSTMESSAGE | PM_NOYIELD`.
const POSTED_ONLY: u32 = 0x98_0002;
/// Motion is taken to have stopped after this long without an event.
const STALE_MS: u32 = 2000;

/// Types 2, 0x12 and 0x15 all carry motion.
pub fn is_motion(k: u32) -> bool {
    matches!(k, kind::MOTION | kind::MOTION_HID | 0x15)
}

impl SiSpwEvent {
    fn from_record(b: &[u8]) -> Self {
        let mut d = [0i32; 12];
        for (d, b) in d.iter_mut().zip(b.chunks_exact(4)) {
            *d = i32::from_le_bytes([b[0], b[1], b[2], b[3]]);
        }
        Self {
            kind: d[0] as u32,
            buttons: [d[1] as u32, d[2] as u32, d[3] as u32, d[4] as u32],
            motion: [d[5], d[6], d[7], d[8], d[9], d[10]],
            period: d[11],
        }
    }

    fn zero() -> Self {
        Self {
            kind: kind::ZERO,
            period: DEFAULT_PERIOD,
            ..Self::default()
        }
    }
}

/// What a message turned out to be.
enum Decoded {
    /// A ring record, or just the type of an inline event.
    Event(Vec<u8>),
    /// Belongs to the connection but carries nothing for the app.
    Skip,
    /// The server is gone.
    Lost,
}

impl State {
    /// The connection a message is for.
    pub fn owner(&self, m: &SiGetEventData) -> Option<&Conn> {
        let n = Notification::from_params(m.wparam, m.lparam);
        let (msg, map_num) = (m.msg, u32::from(n.map_num));
        self.conns
            .iter()
            .find(|c| c.message == msg && c.events.as_ref().is_some_and(|e| e.map_num == map_num))
    }

    fn lost(&mut self) -> Decoded {
        self.server_lost();
        Decoded::Lost
    }

    fn decode(&mut self, id: usize, m: &SiGetEventData, peek: bool) -> Decoded {
        let i = match self.find(id) {
            Ok(i) => i,
            // Closed by a message handler in the meantime.
            Err(err::BAD_HANDLE | err::UNINITIALIZED) => return Decoded::Skip,
            Err(_) => return self.lost(),
        };
        let Some(ring) = &self.conns[i].events else {
            return Decoded::Skip;
        };
        match Notification::from_params(m.wparam, m.lparam).meaning() {
            NotifyKind::Ring(seq) => match ring.read(seq, peek) {
                Ok(mut record) => {
                    let k = record.first_chunk().map_or(0, |k| u32::from_le_bytes(*k));
                    if is_motion(k) || matches!(k, kind::COMBO | kind::ZERO) {
                        if let Some(p) = record.get_mut(0x2C..0x30) {
                            p.copy_from_slice(&DEFAULT_PERIOD.to_le_bytes());
                        }
                    }
                    Decoded::Event(record)
                }
                Err(ERR_CORRUPT) if !peek => {
                    // Makes the server empty the ring. Notifications for
                    // records dropped that way find nothing and are skipped.
                    let _ = self.call(id, Command::Resync, &[], 2);
                    Decoded::Skip
                }
                Err(code::SERVER_GONE) => self.lost(),
                Err(_) => Decoded::Skip,
            },
            _ if peek => Decoded::Skip,
            NotifyKind::Shutdown => self.lost(),
            NotifyKind::Inline(k) => Decoded::Event(u32::from(k).to_le_bytes().to_vec()),
            NotifyKind::Reconnect => Decoded::Event(kind::RECONNECT.to_le_bytes().to_vec()),
            NotifyKind::ResyncAck | NotifyKind::Other(_) => Decoded::Skip,
        }
    }
}

impl Conn {
    fn stopped(&mut self) {
        self.moving = false;
        self.last_poll = 0;
        self.last_motion = 0;
    }

    /// Scales `ev` to the time since the last call. With `repeat` (nothing
    /// new was queued), returns `true` if motion has gone stale.
    fn age(&mut self, ev: &mut SiSpwEvent, repeat: bool, average: bool, now: u32) -> bool {
        if !average && !repeat {
            return false;
        }
        if repeat && self.last_motion != 0 && now.wrapping_sub(self.last_motion) > STALE_MS {
            return true;
        }
        let dt = if self.last_poll == 0 {
            ev.period
        } else {
            now.wrapping_sub(self.last_poll) as i32
        };
        self.last_poll = now;
        if !repeat {
            self.last_motion = now;
        }
        if average {
            ev.period = dt;
            let scale = f64::from(dt) / f64::from(DEFAULT_PERIOD);
            ev.motion = ev.motion.map(|v| (f64::from(v) * scale) as i32);
        }
        false
    }
}

fn now() -> u32 {
    // SAFETY: no preconditions.
    unsafe { timeGetTime() }
}

/// The first queued notification of the connection, left in the queue
/// unless `remove`. The state must not be locked: this can dispatch sent
/// messages.
fn queued(id: usize, remove: bool) -> Option<SiGetEventData> {
    let (hwnd, message) = {
        let s = lock();
        let c = s.conns.iter().find(|c| c.id == id)?;
        (c.notify, c.message)
    };
    let look = |flags: u32| {
        let mut msg = MSG::default();
        // SAFETY: `msg` is a valid out pointer; a stale window handle just
        // makes the call fail.
        let found = unsafe {
            PeekMessageW(
                &mut msg,
                hwnd as HWND,
                message,
                message,
                POSTED_ONLY | flags,
            )
        };
        // A pending WM_QUIT is returned whatever the filter says.
        (found != 0 && msg.message == message).then_some(SiGetEventData {
            msg: message,
            wparam: msg.wParam,
            lparam: msg.lParam,
        })
    };
    let m = look(0)?;
    if lock().owner(&m).map(|c| c.id) != Some(id) {
        return None;
    }
    if remove { look(PM_REMOVE) } else { Some(m) }
}

/// Handles a server's announcement of itself. `true` if the message was one.
fn reconnect(m: &SiGetEventData) -> bool {
    let mut s = lock();
    let msg = m.msg;
    let n = Notification::from_params(m.wparam, m.lparam);
    if n.meaning() != NotifyKind::Reconnect || s.conns.first().is_none_or(|c| c.message != msg) {
        return false;
    }
    s.server_announced();
    true
}

/// The message to look at: the app's, or the next queued one.
fn message(id: usize, data: Ptr<SiGetEventData>, remove: bool) -> Result<SiGetEventData, i32> {
    match data.get() {
        Some(m) => match lock().owner(&m) {
            None => Err(err::NOT_EVENT),
            Some(c) if c.id != id => Err(err::SKIP_EVENT),
            Some(_) => Ok(m),
        },
        None => queued(id, remove).ok_or(err::NOT_EVENT),
    }
}

/// Nothing queued: repeats the last motion scaled to the time passed, or
/// ends it.
fn repeat(id: usize, average: bool, out: Ptr<SiSpwEvent>, peek: bool) -> i32 {
    let mut s = lock();
    let i = match s.find(id) {
        Ok(i) => i,
        Err(e) => return e,
    };
    let c = &mut s.conns[i];
    if !c.moving {
        return err::NOT_EVENT;
    }
    let mut ev = c.last;
    if c.age(&mut ev, true, average, now()) {
        ev = SiSpwEvent::zero();
        if !peek {
            c.stopped();
        }
    }
    out.set(ev);
    err::IS_EVENT
}

/// `SiGetEvent` and `SiPeekEvent`. Returns the code for the caller and
/// `SpwErrorVal`.
pub fn get(
    id: usize,
    flags: u32,
    data: Ptr<SiGetEventData>,
    out: Ptr<SiSpwEvent>,
    peek: bool,
) -> i32 {
    if data.get().is_some_and(|m| reconnect(&m)) {
        return err::SKIP_EVENT;
    }
    let mode = {
        let s = lock();
        match s.find(id) {
            Ok(i) => s.conns[i].params.mode,
            Err(e) => return e,
        }
    };
    if mode == 2 && flags & FROM_POLL_WINDOW == 0 {
        return poll::event(out);
    }
    let average = flags & NO_AVERAGE == 0;
    let m = match message(id, data, !peek) {
        Ok(m) => m,
        Err(err::NOT_EVENT) if data.is_null() => return repeat(id, average, out, peek),
        Err(e) => return e,
    };
    let decoded = lock().decode(id, &m, peek);
    let record = match decoded {
        Decoded::Event(r) => r,
        Decoded::Skip => return err::SKIP_EVENT,
        Decoded::Lost => return err::NO_DRIVER,
    };
    out.cast::<u8>().set_all(&record);
    let mut ev = SiSpwEvent::from_record(&record);

    if is_motion(ev.kind) {
        with_conn(id, |c| {
            c.last = ev;
            c.moving = true;
            if peek {
                c.age(&mut ev, false, average, now());
            }
        });
        if !peek {
            merge(id, &mut ev, average);
        }
        out.set(ev);
        return err::IS_EVENT;
    }
    match ev.kind {
        kind::ZERO => with_conn(id, Conn::stopped),
        kind::COMBO => {
            with_conn(id, |c| {
                c.last = SiSpwEvent {
                    kind: kind::MOTION,
                    buttons: [0; 4],
                    ..ev
                };
                c.moving = true;
                c.age(&mut ev, false, average, now());
            });
            out.set(ev);
        }
        // The server's sync packet; it carries the hash code to use.
        kind::SYNC => {
            with_conn(id, |c| c.hash = ev.buttons[1]);
            if !peek {
                lock().sync_event(id, record.get(4..).unwrap_or_default());
            }
        }
        _ => {}
    }
    err::IS_EVENT
}

fn with_conn(id: usize, f: impl FnOnce(&mut Conn)) {
    if let Some(c) = lock().conns.iter_mut().find(|c| c.id == id) {
        f(c);
    }
}

/// Merges all queued motion events into one: their average rate, over the
/// average period with averaging or 16 ms without.
fn merge(id: usize, ev: &mut SiSpwEvent, average: bool) {
    let weight = |e: &SiSpwEvent| if average { e.period } else { 1 };
    let w = weight(ev);
    ev.motion = ev.motion.map(|v| v.wrapping_mul(w));
    let (mut total, mut count) = (ev.period, 1);
    while let Some(m) = queued(id, false) {
        // Goes on over motion and records that are gone, up to anything
        // else, which stays queued for the next call.
        let ring = Notification::from_params(m.wparam, m.lparam).kind < 0xF0;
        let next = lock().decode(id, &m, true);
        let more = match next {
            Decoded::Event(r) => is_motion(SiSpwEvent::from_record(&r).kind),
            Decoded::Skip => ring,
            Decoded::Lost => false,
        };
        if !more {
            break;
        }
        let Some(m) = queued(id, true) else { break };
        let next = lock().decode(id, &m, false);
        let Decoded::Event(r) = next else { continue };
        let next = SiSpwEvent::from_record(&r);
        with_conn(id, |c| c.last = next);
        let w = weight(&next);
        for (sum, v) in ev.motion.iter_mut().zip(next.motion) {
            *sum = sum.wrapping_add(v.wrapping_mul(w));
        }
        total += next.period;
        count += 1;
    }
    // Every period was set to 16; a short record could still leave 0.
    let total = total.max(1);
    if average {
        ev.motion = ev.motion.map(|v| v / total);
        ev.period = total / count;
    } else {
        ev.motion = ev.motion.map(|v| v.wrapping_shl(4) / total);
        ev.period = DEFAULT_PERIOD;
    }
}
