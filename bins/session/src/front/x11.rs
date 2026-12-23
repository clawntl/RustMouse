//! The window in front, by the properties that window managers keep (EWMH).

use std::sync::mpsc::Sender;

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    AtomEnum, ChangeWindowAttributesAux, ConnectionExt as _, EventMask, Window,
};
use x11rb::rust_connection::RustConnection;

use super::{Failure, Front, Teller};
use crate::service::News;

x11rb::atom_manager! {
    Atoms: AtomsCookie {
        _NET_ACTIVE_WINDOW,
        _NET_WM_NAME,
        _NET_WM_PID,
    }
}

fn number(x: &RustConnection, window: Window, atom: u32) -> Option<u32> {
    let get = x.get_property(false, window, atom, AtomEnum::ANY, 0, 1);
    let value = get.ok()?.reply().ok()?.value32()?.next();
    value.filter(|v| *v != 0)
}

fn text(x: &RustConnection, window: Window, atom: u32) -> Option<String> {
    let get = x.get_property(false, window, atom, AtomEnum::ANY, 0, 1024);
    let value = get.ok()?.reply().ok()?.value;
    Some(String::from_utf8_lossy(&value).into_owned()).filter(|v| !v.is_empty())
}

fn describe(x: &RustConnection, atoms: &Atoms, window: Window) -> Front {
    // `instance\0class\0`
    let class = text(x, window, AtomEnum::WM_CLASS.into()).unwrap_or_default();
    let title = text(x, window, atoms._NET_WM_NAME);
    Front {
        pid: number(x, window, atoms._NET_WM_PID),
        class: class.split('\0').nth(1).unwrap_or_default().into(),
        title: title
            .or_else(|| text(x, window, AtomEnum::WM_NAME.into()))
            .unwrap_or_default(),
    }
}

pub fn watch(news: &Sender<News>) -> Result<(), Failure> {
    let (x, screen) = x11rb::connect(None)?;
    let root = x.setup().roots[screen].root;
    let atoms = Atoms::new(&x)?.reply()?;
    let changes = ChangeWindowAttributesAux::new().event_mask(EventMask::PROPERTY_CHANGE);
    x.change_window_attributes(root, &changes)?.check()?;
    let mut teller = Teller::new(news);
    let mut window = None;
    loop {
        let now = number(&x, root, atoms._NET_ACTIVE_WINDOW);
        if now != window {
            window = now;
            if let Some(w) = window {
                // For its title. It may be gone already.
                let _ = x.change_window_attributes(w, &changes)?.check();
            }
        }
        let front = window.map(|w| describe(&x, &atoms, w));
        if !teller.tell(front.unwrap_or_default()) {
            return Ok(());
        }
        // Until something of interest changes.
        loop {
            if let Event::PropertyNotify(e) = x.wait_for_event()? {
                let title = [atoms._NET_WM_NAME, AtomEnum::WM_NAME.into()];
                let front = Some(e.window) == window && title.contains(&e.atom);
                if front || e.window == root && e.atom == atoms._NET_ACTIVE_WINDOW {
                    break;
                }
            }
        }
    }
}
