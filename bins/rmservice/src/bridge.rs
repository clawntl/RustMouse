//! SolidCraft's navigation bridge: SolidCraft connects to a port of ours and
//! then leaves the device to us (docs/FINDINGS.md §4.1).
//!
//! Source: `docs/3d-mouse.md`, "Device apps: the navigation bridge", and
//! `apps/solidcraft/src/nav_bridge.rs` of SolidCraft 0.69.1 (Apache-2.0 or
//! MIT, <https://github.com/tangency-labs/solidcraft>). Each message is a JSON
//! object on a line of its own.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tidy3dmouse_hid::VirtualKey;
use tidy3dmouse_spw_proto::event::{Event, kind};

use crate::server::siapp_frame;

/// Where SolidCraft looks unless the user gives it another port.
pub const PORT: u16 = 8765;
/// The name of its profile here.
pub const EXE: &str = "solidcraft.exe";
/// The deflection that counts as full, as in SolidCraft's own reader.
const FULL: f64 = 350.0;
/// The longest line that may come.
const MAX_LINE: u64 = 4096;
/// A client that is slower than this is gone or hangs.
const PATIENCE: Duration = Duration::from_millis(50);
/// A message that takes longer is worth a line in the log.
const SLOW: Duration = Duration::from_millis(10);
/// How long a new client has to say who it is.
const HELLO: Duration = Duration::from_secs(2);
/// Connections get numbers above those of event maps and Magellan windows.
const FIRST: u32 = 1 << 31;

/// What SolidCraft is told first: who we are, the device it should leave to
/// us, and that the cap is at rest. With the last, it stops reading any
/// device itself.
pub fn greeting(device: &str) -> String {
    let hello = json!({"t": "hello", "server": "Tidy3DMouse", "device": device});
    format!("{hello}\n{}\n", json!({"t": "rest"}))
}

/// An event as SolidCraft gets it, `None` if it has no use for it.
pub fn message(event: &Event) -> Option<String> {
    let message = match event {
        Event::Spw(e) if e.kind == kind::MOTION => {
            // It takes the axes as the device has them; the swap undoes itself.
            let raw = siapp_frame(e.motion.map(|v| v.clamp(-32767, 32767) as i16));
            let [tx, ty, tz, rx, ry, rz] = raw.map(|v| (f64::from(v) / FULL).clamp(-1.0, 1.0));
            json!({"t": "motion", "tx": tx, "ty": ty, "tz": tz, "rx": rx, "ry": ry, "rz": rz})
        }
        Event::Spw(e) if e.kind == kind::ZERO => json!({"t": "rest"}),
        Event::Cmd { pressed, function } if *pressed != 0 => {
            json!({"t": "view", "name": view(VirtualKey::from_u32(*function)?)?})
        }
        _ => return None,
    };
    Some(format!("{message}\n"))
}

fn view(key: VirtualKey) -> Option<&'static str> {
    Some(match key {
        VirtualKey::Fit => "fit",
        VirtualKey::Top => "top",
        VirtualKey::Left => "left",
        VirtualKey::Right => "right",
        VirtualKey::Front => "front",
        VirtualKey::Bottom => "bottom",
        VirtualKey::Back => "back",
        VirtualKey::Iso1 => "iso",
        _ => return None,
    })
}

/// Whether this is what SolidCraft says first. Anything else on this computer
/// could connect too, a web page for one.
fn is_hello(line: &str) -> bool {
    let message: Value = serde_json::from_str(line).unwrap_or_default();
    message["t"] == "hello" && message["app"] == "solidcraft"
}

/// News from the listener.
#[derive(Debug, Clone)]
pub enum News {
    /// SolidCraft connected, under this number.
    Opened(u32, Arc<TcpStream>),
    Closed(u32),
}

/// Waits for SolidCraft; stops on drop.
pub struct Listener {
    port: u16,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Listener {
    pub fn start<F>(port: u16, news: F) -> std::io::Result<Self>
    where
        F: Fn(News) + Clone + Send + 'static,
    {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        let port = listener.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = thread::spawn(move || {
            let mut number = FIRST;
            for stream in listener.incoming() {
                if flag.load(Ordering::Relaxed) {
                    break;
                }
                let Ok(stream) = stream else {
                    // Not again at once: it could go on failing.
                    thread::sleep(PATIENCE);
                    continue;
                };
                number = number.wrapping_add(1).max(FIRST);
                let (number, news) = (number, news.clone());
                thread::spawn(move || serve(number, stream, &news));
            }
        });
        Ok(Self {
            port,
            stop,
            thread: Some(thread),
        })
    }

    /// The port it listens on.
    pub fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // Wakes the thread.
        let woken = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port));
        if let (Ok(_), Some(t)) = (woken, self.thread.take()) {
            let _ = t.join();
        }
    }
}

/// Follows a connection until its end.
fn serve(number: u32, stream: TcpStream, news: &impl Fn(News)) {
    let set_up = stream
        .set_nodelay(true)
        .and(stream.set_write_timeout(Some(PATIENCE)))
        .and(stream.set_read_timeout(Some(HELLO)));
    if set_up.is_err() {
        return;
    }
    let stream = Arc::new(stream);
    let mut first = String::new();
    let read = BufReader::new((&*stream).take(MAX_LINE)).read_line(&mut first);
    if read.is_err() || !is_hello(&first) {
        tracing::debug!("not SolidCraft");
        return;
    }
    if stream.set_read_timeout(None).is_err() {
        return;
    }
    news(News::Opened(number, stream.clone()));
    // It says nothing more that we need.
    let mut rest = [0; 256];
    while matches!((&*stream).read(&mut rest), Ok(n) if n > 0) {}
    news(News::Closed(number));
}

/// Sends a message. A client that does not take it is cut off, and its thread
/// tells the server.
pub fn send(mut stream: &TcpStream, message: &str) {
    let start = Instant::now();
    let sent = stream.write_all(message.as_bytes());
    let ms = start.elapsed().as_millis() as u64;
    if let Err(e) = sent {
        tracing::warn!(%e, ms, "SolidCraft does not listen");
        let _ = stream.shutdown(Shutdown::Both);
    } else if start.elapsed() >= SLOW {
        tracing::warn!(ms, "SolidCraft is slow to listen");
    }
}

#[cfg(test)]
mod tests {
    use tidy3dmouse_spw_proto::event::SpwEvent;

    use super::*;

    #[test]
    fn messages() {
        let parsed = |e: &Event| -> Value { serde_json::from_str(&message(e).unwrap()).unwrap() };
        // Right, towards the user, down; in the frame of the device.
        let out = siapp_frame([350, 175, -35, 0, 700, -350]);
        let motion = parsed(&Event::Spw(SpwEvent::motion(out)));
        let expected = json!({"t": "motion", "tx": 1.0, "ty": 0.5, "tz": -0.1,
            "rx": 0.0, "ry": 1.0, "rz": -1.0});
        assert_eq!(motion, expected);
        let key = |pressed, key: VirtualKey| Event::Cmd {
            pressed,
            function: key.value(),
        };
        assert_eq!(parsed(&key(1, VirtualKey::Iso1))["name"], "iso");
        assert_eq!(message(&key(0, VirtualKey::Fit)), None);
        assert_eq!(message(&key(1, VirtualKey::K1)), None);
        assert!(greeting("SpaceMouse \"Pro\"").lines().count() == 2);
    }

    #[test]
    fn only_solidcraft() {
        assert!(is_hello(
            "{\"t\":\"hello\",\"app\":\"solidcraft\",\"version\":\"0.69.1\"}\n"
        ));
        for other in ["", "GET / HTTP/1.1\r\n", "{}", "[]", r#"{"t":"hello"}"#] {
            assert!(!is_hello(other), "{other}");
        }
    }
}
