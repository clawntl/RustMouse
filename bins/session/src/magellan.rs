//! Programs that use the older protocol of 3Dconnexion's driver over X11,
//! which libspnav also has for them (`docs/spec/spnav.md` §5).
//!
//! Written after spacenavd's `src/proto_x11.c` (1.3.1, GPL-3.0-or-later,
//! Copyright John Tsiombikas): the names, the window, and the numbers in the
//! messages. The driver treats each program as if it was connected itself.

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use tidy3dmouse_spnavd::client::Client;
use tidy3dmouse_spnavd::proto::event;
use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    AtomEnum, ClientMessageEvent, ConnectionExt as _, CreateWindowAux, EventMask, PropMode, Window,
    WindowClass,
};
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        CommandEvent,
        MagellanCmdType,
        MotionEvent,
        ButtonPressEvent,
        ButtonReleaseEvent,
        WM_CLASS,
        WM_NAME,
        _NET_WM_PID,
    }
}

/// A program registers its window with this.
const REGISTER: u16 = 27695;
/// A program sets the sensitivity with this.
const SENSITIVITY: u16 = 27696;
/// How long to wait for a program's next event before looking whether it is
/// still there.
const LOOK: Duration = Duration::from_millis(250);

type Failure = Box<dyn std::error::Error + Send + Sync>;

struct Shared {
    x: RustConnection,
    atoms: Atoms,
    /// The sensitivity: one for all programs, as in spacenavd.
    sensitivity: Mutex<f32>,
}

/// The programs that are registered. Dropping it takes back the window.
pub struct Magellan {
    shared: Arc<Shared>,
    own: Window,
}

impl Magellan {
    /// Makes the window that programs look for, and serves them.
    pub fn start() -> Result<Self, Failure> {
        let (x, _) = x11rb::connect(None)?;
        let atoms = Atoms::new(&x)?.reply()?;
        let roots: Vec<_> = x.setup().roots.iter().map(|r| r.root).collect();
        let taken = x.get_property(false, roots[0], atoms.CommandEvent, AtomEnum::ANY, 0, 1)?;
        if let Some(window) = taken.reply()?.value32().and_then(|mut v| v.next())
            && x.get_window_attributes(window)?.reply().is_ok()
        {
            return Err("another driver serves these programs".into());
        }
        let own = x.generate_id()?;
        x.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            own,
            roots[0],
            0,
            0,
            10,
            10,
            0,
            WindowClass::INPUT_OUTPUT,
            x11rb::COPY_FROM_PARENT,
            &CreateWindowAux::new(),
        )?
        .check()?;
        let (name, class) = (b"Magellan Window", b"magellan\0magellan_win\0");
        let text = AtomEnum::STRING;
        x.change_property8(PropMode::REPLACE, own, atoms.WM_NAME, text, name)?;
        x.change_property8(PropMode::REPLACE, own, atoms.WM_CLASS, text, class)?;
        for &root in &roots {
            let (name, kind) = (atoms.CommandEvent, atoms.MagellanCmdType);
            x.change_property32(PropMode::REPLACE, root, name, kind, &[own])?;
        }
        x.flush()?;
        let shared = Arc::new(Shared {
            x,
            atoms,
            sensitivity: Mutex::new(1.0),
        });
        let theirs = shared.clone();
        std::thread::Builder::new()
            .name("older programs".into())
            .spawn(move || {
                if let Err(e) = listen(&theirs, &roots) {
                    tracing::warn!(%e, "older programs are not served any more");
                }
            })?;
        Ok(Self { shared, own })
    }
}

impl Drop for Magellan {
    fn drop(&mut self) {
        let x = &self.shared.x;
        for root in x.setup().roots.iter().map(|r| r.root) {
            let _ = x.delete_property(root, self.shared.atoms.CommandEvent);
        }
        let _ = x.destroy_window(self.own);
        let _ = x.sync();
    }
}

fn listen(shared: &Arc<Shared>, roots: &[Window]) -> Result<(), Failure> {
    // Each program has a thread, which ends when the other end of this goes.
    let mut programs: HashMap<Window, Sender<()>> = HashMap::new();
    loop {
        match shared.x.wait_for_event()? {
            Event::ClientMessage(e) if e.type_ == shared.atoms.CommandEvent => {
                let data = e.data.as_data16();
                match data[2] {
                    REGISTER => {
                        let window = u32::from(data[0]) << 16 | u32::from(data[1]);
                        programs.retain(|_, p| p.send(()).is_ok());
                        // libspnav registers the root window at the end.
                        if roots.contains(&window) || programs.contains_key(&window) {
                            continue;
                        }
                        let (keep, end) = channel();
                        let shared = shared.clone();
                        std::thread::spawn(move || {
                            if let Err(e) = serve(&shared, window, &end) {
                                tracing::info!(window, %e, "older program left");
                            }
                        });
                        programs.insert(window, keep);
                    }
                    SENSITIVITY => {
                        let value = f32::from_bits(e.data.as_data32()[0]);
                        if value.is_finite() {
                            let now = shared.sensitivity.lock();
                            *now.unwrap_or_else(PoisonError::into_inner) = value;
                        }
                    }
                    _ => {}
                }
            }
            // A window that is gone.
            Event::Error(e) => {
                if let Some(end) = programs.remove(&e.bad_value) {
                    drop(end);
                }
            }
            _ => {}
        }
    }
}

/// The program that a window belongs to, by its process or its class.
fn program(shared: &Shared, window: Window) -> Option<String> {
    let get = |atom| {
        let ask = shared
            .x
            .get_property(false, window, atom, AtomEnum::ANY, 0, 256);
        ask.ok()?.reply().ok()
    };
    let pid = get(shared.atoms._NET_WM_PID).and_then(|r| r.value32()?.next());
    let by_pid = pid.and_then(crate::service::program);
    by_pid.or_else(|| {
        let class = String::from_utf8(get(shared.atoms.WM_CLASS)?.value).ok()?;
        Some(class.split('\0').next()?.to_owned())
    })
}

/// Passes events of the driver on to a program.
fn serve(shared: &Shared, window: Window, end: &Receiver<()>) -> Result<(), Failure> {
    let name = program(shared, window).unwrap_or_default();
    let mut client = Client::open("Tidy3DMouse for older programs")?;
    if !name.is_empty() {
        client.speak_for(&name)?;
    }
    tracing::info!(name, window, "older program");
    loop {
        // Whether it was told to end; `Ok` is only a question whether it runs.
        if let Err(TryRecvError::Disconnected) = end.try_recv() {
            return Ok(());
        }
        let Some(message) = client.next(LOOK)? else {
            shared.x.get_window_attributes(window)?.reply()?;
            continue;
        };
        let mut data = [0u16; 10];
        let kind = match message {
            [event::MOTION, axes @ .., period] => {
                let sensitivity = shared.sensitivity.lock();
                let factor = *sensitivity.unwrap_or_else(PoisonError::into_inner);
                for (to, axis) in data[2..].iter_mut().zip(axes) {
                    *to = (axis as f32 * factor) as i16 as u16;
                }
                data[8] = period as u16;
                shared.atoms.MotionEvent
            }
            [event::PRESS, button, ..] => {
                data[2] = button as u16;
                shared.atoms.ButtonPressEvent
            }
            [event::RELEASE, button, ..] => {
                data[2] = button as u16;
                shared.atoms.ButtonReleaseEvent
            }
            _ => continue,
        };
        let message = ClientMessageEvent::new(16, window, kind, data);
        shared
            .x
            .send_event(false, window, EventMask::NO_EVENT, message)?
            .check()?;
    }
}
