//! The socket, the devices, and the loop that serves them.

use std::collections::{HashSet, VecDeque};
use std::io::{self, Read, Write};
use std::os::fd::AsFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rustix::event::{PollFd, PollFlags, Timespec, poll};
use tidy3dmouse_hid::linux::{Device as Hid, Places, enumerate};
use tidy3dmouse_hid::report::led_report;
use tidy3dmouse_hid::{Decoder, Event};

use crate::config::Files;
use crate::proto::event::MOTION;
use crate::server::{ClientId, Device, Server, Who, is_answer};

/// The program in the session of a user.
pub const HELPER: &str = "tidy3dmouse-session";
/// How often to look for new devices, in milliseconds.
const SCAN: u64 = 2000;
/// So many messages wait for a client that does not read, before it is
/// disconnected. Movements only wait one at a time.
const PATIENCE: usize = 4096;

/// How to run.
#[derive(Debug, Clone, Default)]
pub struct Options {
    /// Where the devices are.
    pub places: Places,
    /// Where the settings are.
    pub files: Files,
    /// End after this time without clients; else never.
    pub idle: Option<Duration>,
}

struct Client {
    id: ClientId,
    stream: UnixStream,
    waiting: VecDeque<Vec<u8>>,
    /// Bytes of the first one that are sent.
    sent: usize,
}

fn is_motion(bytes: &[u8]) -> bool {
    !is_answer(bytes) && bytes.starts_with(&MOTION.to_ne_bytes())
}

impl Client {
    fn push(&mut self, bytes: Vec<u8>) {
        // A client that was busy needs to know where the cap is, not where it
        // was. The first one may be half sent.
        let replace = is_motion(&bytes)
            && self.waiting.len() > 1
            && self.waiting.back().is_some_and(|b| is_motion(b));
        if replace {
            self.waiting.pop_back();
        }
        self.waiting.push_back(bytes);
    }

    /// Sends what is possible without waiting.
    fn flush(&mut self) -> io::Result<()> {
        while let Some(first) = self.waiting.front() {
            match self.stream.write(&first[self.sent..]) {
                Ok(n) if self.sent + n < first.len() => self.sent += n,
                Ok(_) => {
                    self.sent = 0;
                    self.waiting.pop_front();
                }
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        if self.waiting.len() > PATIENCE {
            return Err(io::Error::other("the client does not read"));
        }
        Ok(())
    }
}

/// Whose program is at the other end, as the kernel says.
fn who(stream: &UnixStream) -> Who {
    let Ok(peer) = rustix::net::sockopt::socket_peercred(stream) else {
        return Who::default();
    };
    let folder = format!("/proc/{}", peer.pid.as_raw_nonzero());
    Who {
        user: peer.uid.as_raw(),
        process: peer.pid.as_raw_nonzero().get() as u32,
        program: program(Path::new(&folder)).unwrap_or_default(),
    }
}

/// The name of a program by its folder in `/proc`. Its file (`exe`) is only for
/// the user itself to know.
pub fn program(folder: &Path) -> Option<String> {
    /// The kernel keeps no more of a name.
    const KEPT: usize = 15;
    let read = |name| std::fs::read(folder.join(name)).ok();
    let name = String::from_utf8_lossy(&read("comm")?)
        .trim_end()
        .to_owned();
    if name.len() < KEPT {
        return Some(name);
    }
    let line = read("cmdline").unwrap_or_default();
    let first = line.split(|b| *b == 0).next().unwrap_or_default();
    let first = String::from_utf8_lossy(first);
    let long = first.rsplit('/').next().filter(|f| f.starts_with(&name));
    Some(long.map_or(name.clone(), Into::into))
}

/// Whether a process is the program in the session of its user.
fn is_helper(process: u32, user: u32) -> bool {
    use std::os::unix::fs::MetadataExt;

    let folder = PathBuf::from(format!("/proc/{process}"));
    let own = std::fs::metadata(&folder).is_ok_and(|m| m.uid() == user);
    own && program(&folder).is_some_and(|p| p == HELPER)
}

struct Open {
    id: i32,
    path: PathBuf,
    pid: u16,
    hid: Hid,
    decoder: Decoder,
    light: Option<bool>,
}

impl Open {
    /// Switches the light, if it is not like that already.
    fn light(&mut self, on: bool) {
        if self.light == Some(on) {
            return;
        }
        self.light = Some(on);
        if let Some(report) = led_report(self.pid, on)
            && let Err(e) = self.hid.write(&report)
        {
            tracing::debug!(%e, "cannot switch the light");
        }
    }

    /// Tells the server what the device sent. An error means it is gone.
    fn read(&mut self, server: &mut Server, now: u64) -> io::Result<()> {
        while let Some(report) = self.hid.read()? {
            match self.decoder.feed(report) {
                Ok(Event::Motion(axes)) => server.axes(self.id, axes, now),
                Ok(event) => {
                    for (bit, pressed) in event.button_changes() {
                        server.button(self.id, bit, pressed, now);
                    }
                }
                Err(skip) => tracing::trace!(?skip, "report skipped"),
            }
        }
        Ok(())
    }
}

/// Serves the clients of `listener`, until there have been none for a while,
/// or a signal says to end.
pub fn run(listener: UnixListener, options: Options) -> io::Result<()> {
    listener.set_nonblocking(true)?;
    let (signals, sender) = UnixStream::pair()?;
    for signal in [signal_hook::consts::SIGTERM, signal_hook::consts::SIGINT] {
        signal_hook::low_level::pipe::register(signal, sender.try_clone()?)?;
    }
    let start = Instant::now();
    let now = || start.elapsed().as_millis() as u64;
    let mut server = Server::new(options.files).with_helpers(is_helper);
    let mut clients: Vec<Client> = Vec::new();
    let mut next_client: ClientId = 0;
    let mut devices: Vec<Open> = Vec::new();
    let mut refused = HashSet::new();
    let mut scan_at = 0;
    let mut unused = 0;
    loop {
        if now() >= scan_at {
            server.look();
            scan(
                &options.places,
                &mut devices,
                &mut refused,
                &mut server,
                now(),
            );
            scan_at = now() + SCAN;
        }
        server.tick(now());
        for message in server.take() {
            if let Some(c) = clients.iter_mut().find(|c| c.id == message.to) {
                c.push(message.bytes);
                // At once: only what the socket has no room for may be replaced.
                // An error comes again below.
                let _ = c.flush();
            }
        }
        clients.retain_mut(|c| {
            let result = c.flush();
            if let Err(e) = &result {
                tracing::info!(client = c.id, %e, "client lost");
                server.disconnect(c.id);
            }
            result.is_ok()
        });
        devices.iter_mut().for_each(|d| d.light(server.light()));

        let mut until = scan_at.min(server.deadline().unwrap_or(u64::MAX));
        if server.is_used() {
            unused = now();
        } else if let Some(idle) = options.idle {
            let end = unused + idle.as_millis() as u64;
            if now() >= end {
                tracing::info!("not used any more");
                break;
            }
            until = until.min(end);
        }

        let mut polled = vec![
            PollFd::new(&signals, PollFlags::IN),
            PollFd::new(&listener, PollFlags::IN),
        ];
        polled.extend(devices.iter().map(|d| PollFd::new(&d.hid, PollFlags::IN)));
        polled.extend(clients.iter().map(|c| {
            let write = !c.waiting.is_empty();
            let out = if write {
                PollFlags::OUT
            } else {
                PollFlags::empty()
            };
            PollFd::from_borrowed_fd(c.stream.as_fd(), PollFlags::IN | out)
        }));
        let wait = until.saturating_sub(now());
        let wait = Timespec {
            tv_sec: (wait / 1000) as _,
            tv_nsec: (wait % 1000 * 1_000_000) as _,
        };
        match poll(&mut polled, Some(&wait)) {
            Ok(_) => {}
            Err(rustix::io::Errno::INTR) => continue,
            Err(e) => return Err(e.into()),
        }
        let ready: Vec<bool> = polled.iter().map(|p| !p.revents().is_empty()).collect();
        drop(polled);
        if ready[0] {
            tracing::info!("asked to end");
            break;
        }
        let (of_devices, of_clients) = ready[2..].split_at(devices.len());

        let mut at = of_devices.iter();
        devices.retain_mut(|d| {
            if !at.next().is_some_and(|r| *r) {
                return true;
            }
            let result = d.read(&mut server, now());
            if let Err(e) = &result {
                tracing::info!(path = %d.path.display(), %e, "device gone");
                server.remove(d.id, now());
            }
            result.is_ok()
        });
        let mut at = of_clients.iter();
        clients.retain_mut(|c| {
            if !at.next().is_some_and(|r| *r) {
                return true;
            }
            let mut buf = [0; 1024];
            let stays = match c.stream.read(&mut buf) {
                Ok(0) => false,
                Ok(n) => {
                    server.receive(c.id, &buf[..n]);
                    true
                }
                Err(e) => matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ),
            };
            if !stays {
                let name = server.name(c.id).unwrap_or("(no name)");
                tracing::info!(client = c.id, name, "client left");
                server.disconnect(c.id);
            }
            stays
        });
        if ready[1] {
            match listener.accept() {
                Ok((stream, _)) => {
                    stream.set_nonblocking(true)?;
                    next_client += 1;
                    let who = who(&stream);
                    tracing::info!(
                        client = next_client,
                        program = who.program,
                        "client connected"
                    );
                    server.connect(next_client, who);
                    clients.push(Client {
                        id: next_client,
                        stream,
                        waiting: VecDeque::new(),
                        sent: 0,
                    });
                }
                Err(e) => tracing::debug!(%e, "client did not connect"),
            }
        }
    }
    devices.iter_mut().for_each(|d| d.light(false));
    Ok(())
}

/// Opens the devices that are new.
fn scan(
    places: &Places,
    devices: &mut Vec<Open>,
    refused: &mut HashSet<PathBuf>,
    server: &mut Server,
    now: u64,
) {
    let found = match enumerate(places) {
        Ok(found) => found,
        Err(e) => {
            tracing::warn!(%e, "cannot look for devices");
            return;
        }
    };
    refused.retain(|path| found.iter().any(|d| d.path == *path));
    for info in found {
        if devices.iter().any(|d| d.path == info.path) {
            continue;
        }
        let hid = match Hid::open(&info.path) {
            Ok(hid) => hid,
            Err(e) => {
                // It is tried again, but not told again.
                if refused.insert(info.path.clone()) {
                    tracing::warn!(path = %info.path.display(), %e, "cannot open device");
                }
                continue;
            }
        };
        tracing::info!(path = %info.path.display(), name = info.name, "device");
        let device = Device {
            path: info.path.to_string_lossy().into(),
            name: info.name,
            vid: info.vid,
            pid: info.pid,
            layout: info.layout,
        };
        devices.push(Open {
            id: server.add(device, now),
            path: info.path,
            pid: info.pid,
            hid,
            decoder: Decoder::new(),
            light: None,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_programs() {
        let folder = std::env::temp_dir().join(format!("tidy3dmouse-proc-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let name = |comm: &str, line: &str| {
            std::fs::write(folder.join("comm"), comm).unwrap();
            std::fs::write(folder.join("cmdline"), line).unwrap();
            program(&folder)
        };
        assert_eq!(name("kicad\n", "/usr/bin/x\0").as_deref(), Some("kicad"));
        let long = "/usr/bin/tidy3dmouse-settings\0--page\0";
        let got = name("tidy3dmouse-set\n", long);
        assert_eq!(got.as_deref(), Some("tidy3dmouse-settings"));
        let got = name("freecad-python3\n", "python3\0/usr/bin/freecad\0");
        assert_eq!(got.as_deref(), Some("freecad-python3"));
        std::fs::remove_dir_all(&folder).unwrap();
        assert_eq!(program(&folder), None);
        // This one.
        let (one, _other) = UnixStream::pair().unwrap();
        assert!(!who(&one).program.is_empty());
    }

    #[test]
    fn a_client_that_does_not_read() {
        let (stream, mut other) = UnixStream::pair().unwrap();
        stream.set_nonblocking(true).unwrap();
        let mut client = Client {
            id: 1,
            stream,
            waiting: VecDeque::new(),
            sent: 0,
        };
        // Far more than fits into the socket.
        let mut motion = |x: i32| {
            let mut m = [0; 8];
            m[1] = x;
            client.push(crate::proto::bytes(&m));
            client.flush().unwrap();
            client.waiting.len()
        };
        let waiting = (1..=100_000).map(&mut motion).max().unwrap();
        assert!((1..=2).contains(&waiting), "{waiting}");
        // It gets the last one in the end.
        let mut buf = [0; 32];
        let mut last = 0;
        while last != 100_000 {
            other.read_exact(&mut buf).unwrap();
            let x = crate::proto::message(&buf)[1];
            assert!(x > last);
            last = x;
            client.flush().unwrap();
        }
    }
}
