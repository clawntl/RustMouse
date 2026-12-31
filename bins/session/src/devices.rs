//! Reads every 3D mouse, for its keys, and for the motion that pages and
//! SolidCraft get. The driver reads the same devices for its programs.

use std::path::PathBuf;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

use rmservice::input::Input;
use rmservice::server::Device;
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use tidy3dmouse_hid::devices::{ButtonMap, Model};
use tidy3dmouse_hid::linux::{Device as Hid, Places, enumerate};
use tidy3dmouse_hid::{Decoder, Event, button_to_vkey};

use crate::service::News;

/// How often to look for new devices.
const SCAN: Duration = Duration::from_secs(2);

struct Open {
    path: PathBuf,
    model: &'static Model,
    hid: Hid,
    decoder: Decoder,
}

impl Open {
    /// Passes on what the device sent. `false` when it, or whoever listens, is
    /// gone.
    fn read(&mut self, news: &Sender<News>) -> bool {
        loop {
            let report = match self.hid.read() {
                Ok(Some(report)) => report,
                Ok(None) => return true,
                Err(_) => return false,
            };
            let Ok(event) = self.decoder.feed(report) else {
                continue;
            };
            if let Event::Motion(axes) = event
                && news.send(Input::Motion(axes).into()).is_err()
            {
                return false;
            }
            for (bit, pressed) in event.button_changes() {
                if let Some(key) = button_to_vkey(self.model, bit) {
                    let _ = news.send(Input::Button(key, pressed).into());
                }
            }
        }
    }
}

/// Reads the devices until nobody listens any more.
pub fn read(places: &Places, news: &Sender<News>) {
    let mut open: Vec<Open> = Vec::new();
    let mut scan_at = Instant::now();
    loop {
        if Instant::now() >= scan_at {
            scan_at = Instant::now() + SCAN;
            for info in enumerate(places).unwrap_or_default() {
                let Some(model) = info.model else { continue };
                if open.iter().any(|o| o.path == info.path) {
                    continue;
                }
                let hid = match Hid::open(&info.path) {
                    Ok(hid) => hid,
                    Err(e) => {
                        tracing::debug!(path = %info.path.display(), %e, "cannot open device");
                        continue;
                    }
                };
                let device = Device {
                    pid: info.pid,
                    version: 0,
                    name: model.name.into(),
                    buttons: match model.buttons {
                        ButtonMap::Unknown => 0,
                        _ => info.layout.buttons,
                    },
                    path: info.path.to_string_lossy().into(),
                };
                if news.send(Input::Added(device).into()).is_err() {
                    return;
                }
                open.push(Open {
                    path: info.path,
                    model,
                    hid,
                    decoder: Decoder::new(),
                });
            }
        }
        let mut polled: Vec<_> = open
            .iter()
            .map(|o| PollFd::new(&o.hid, PollFlags::IN))
            .collect();
        let wait = scan_at.saturating_duration_since(Instant::now());
        let wait = Timespec {
            tv_sec: wait.as_secs() as _,
            tv_nsec: wait.subsec_nanos() as _,
        };
        if poll(&mut polled, Some(&wait)).is_err() {
            continue;
        }
        let ready: Vec<bool> = polled.iter().map(|p| !p.revents().is_empty()).collect();
        drop(polled);
        let mut ready = ready.into_iter();
        open.retain_mut(|o| {
            if !ready.next().unwrap_or(false) || o.read(news) {
                return true;
            }
            let path = o.path.to_string_lossy().into();
            let _ = news.send(Input::Removed(path).into());
            false
        });
    }
}
