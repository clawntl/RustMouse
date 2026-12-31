//! The thread that runs an instance, where there are no windows: events of
//! the device and frames reach the instance through it.

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

use tidy3dmouse_siapp::Event;

use crate::instance::{self, Instance};

/// Time between the frames the library times itself, as on Windows
/// (`window.rs`).
const FRAME: Duration = Duration::from_millis(5);

/// An instance's thread. It ends when this is gone.
pub struct Window(Sender<Option<Event>>);

impl Window {
    /// Starts the thread. There is no other way without windows, so nobody
    /// is asked.
    pub fn new(instance: &Arc<Instance>, _own_thread: bool) -> Option<Self> {
        let id = instance.id;
        let (tx, rx) = channel::<Option<Event>>();
        let work = move || {
            let mut next = Instant::now();
            loop {
                let Some(i) = instance::get(id.into()) else {
                    return;
                };
                let running = i.ticking.load(Ordering::Acquire);
                if running && Instant::now() >= next {
                    // From the start of the frame, unless the app is slower.
                    next = Instant::now() + FRAME;
                    i.tick();
                }
                drop(i);
                let news = if running {
                    rx.recv_timeout(next.saturating_duration_since(Instant::now()))
                } else {
                    rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
                };
                match news {
                    Ok(Some(event)) => {
                        if let Some(i) = instance::get(id.into()) {
                            i.event(event);
                        }
                    }
                    Ok(None) | Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            }
        };
        let thread = std::thread::Builder::new().name("NavLib".into());
        thread.spawn(work).ok()?;
        Some(Self(tx))
    }

    /// Where the events of the device go in.
    pub fn target(&self) -> Sender<Option<Event>> {
        self.0.clone()
    }

    /// Has it look whether frames are due.
    pub fn wake(&self) {
        let _ = self.0.send(None);
    }
}
