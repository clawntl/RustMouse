//! Which application is in front.
//!
//! X11 tells every program. Wayland does not, so KDE's window manager is asked
//! with a script, its documented way ([`kwin`]), and others with the protocol
//! that panels use ([`toplevel`]: Sway, Hyprland, COSMIC, niri and others).
//! GNOME on Wayland tells nobody: only its windows of X11 are known there.

mod kwin;
mod toplevel;
mod x11;

use std::sync::mpsc::Sender;

use crate::service::News;

/// The window in front.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Front {
    /// Its process, if that is known.
    pub pid: Option<u32>,
    /// What its application calls itself: its class, or the ID of its menu
    /// entry (`org.kicad.kicad`).
    pub class: String,
    pub title: String,
}

type Failure = Box<dyn std::error::Error + Send + Sync>;
/// One of the ways to know, and what it is called.
type Way = (&'static str, fn(&Sender<News>) -> Result<(), Failure>);

/// Tells about the window in front, now and whenever it changes, until nobody
/// listens. Returns only if there is no way to know.
pub fn watch(wayland: bool, news: &Sender<News>) {
    let ways: &[Way] = if wayland {
        &[
            ("KDE", kwin::watch),
            ("Wayland", toplevel::watch),
            ("XWayland", x11::watch),
        ]
    } else {
        &[("X11", x11::watch)]
    };
    for (name, way) in ways {
        match way(news) {
            Ok(()) => return,
            Err(e) => tracing::info!(name, %e, "does not tell which window is in front"),
        }
    }
    tracing::warn!("the window in front is not known, so every application has the same keys");
}

/// Keeps what was told last.
struct Teller<'a> {
    news: &'a Sender<News>,
    last: Option<Front>,
}

impl<'a> Teller<'a> {
    fn new(news: &'a Sender<News>) -> Self {
        Self { news, last: None }
    }

    /// `false` if nobody listens any more.
    fn tell(&mut self, front: Front) -> bool {
        if self.last.as_ref() == Some(&front) {
            return true;
        }
        self.last = Some(front.clone());
        self.news.send(News::Front(front)).is_ok()
    }
}
