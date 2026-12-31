//! What the window hears about the device while it is open.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

use tidy3dmouse_hid::VirtualKey;

use crate::system::{devices, devices_with_keys, movements};

/// The name of a file as a title: `blender` becomes `Blender`.
pub fn title(stem: &str) -> String {
    let mut letters = stem.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters).collect()
}

/// Tells about [`devices`] when they change, until nobody listens. `known` are
/// those from before.
pub fn watch_devices(
    ctx: eframe::egui::Context,
    mut known: Vec<&'static str>,
) -> Receiver<Vec<&'static str>> {
    let (tell, hear) = channel();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let now = devices();
            if now != known {
                known = now.clone();
                if tell.send(now).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        }
    });
    hear
}

/// What the device does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum News {
    /// Whether the server answers.
    Server(bool),
    /// The cap: three ways of moving, three of turning.
    Motion([i32; 6]),
    /// It is back in the middle.
    Rest,
    /// A key goes down or up.
    Key(VirtualKey, bool),
}

/// Listens to the device until it is dropped.
pub struct Listening {
    hear: Receiver<News>,
    stop: Arc<AtomicBool>,
}

impl Listening {
    /// What has happened since the last time.
    pub fn news(&self) -> impl Iterator<Item = News> + '_ {
        self.hear.try_iter()
    }
}

impl Drop for Listening {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Passes on news to the window.
#[derive(Clone)]
pub struct Teller {
    tell: Sender<News>,
    stop: Arc<AtomicBool>,
    ctx: eframe::egui::Context,
}

impl Teller {
    /// Tells the window something.
    pub fn say(&self, news: News) {
        if self.tell.send(news).is_ok() {
            self.ctx.request_repaint();
        }
    }

    /// Nobody listens any more.
    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

/// Listens to the movements that the server sends us, and to the keys of the
/// connected devices.
pub fn listen(ctx: eframe::egui::Context) -> Listening {
    let (tell, hear) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let teller = Teller {
        tell,
        stop: stop.clone(),
        ctx,
    };
    let keys = teller.clone();
    std::thread::spawn(move || movements(&teller));
    std::thread::spawn(move || devices_with_keys(&keys));
    Listening { hear, stop }
}
