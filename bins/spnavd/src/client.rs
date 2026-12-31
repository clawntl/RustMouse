//! A client of the server, for the settings window.

use std::io::{self, Read, Write};
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

use tidy3dmouse_options::driver::{Driver, Keys};

use crate::proto::{self, CHANGE_PROTO, Message, SIZE, TAG, Text, request};

/// How long an answer may take. systemd starts the server first.
const PATIENCE: Duration = Duration::from_secs(3);

/// A connection to the server.
#[derive(Debug)]
pub struct Client {
    stream: UnixStream,
    /// Bytes of an incomplete message.
    got: Vec<u8>,
}

fn late() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "the driver does not answer")
}

fn refused() -> io::Error {
    io::Error::other("the driver that runs is not Tidy3DMouse's, or an older one")
}

impl std::os::fd::AsFd for Client {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.stream.as_fd()
    }
}

impl Client {
    /// Connects to the server of this computer, or the one that
    /// `SPNAV_SOCKET` names, as libspnav does.
    pub fn open(name: &str) -> io::Result<Self> {
        let path = std::env::var_os("SPNAV_SOCKET").unwrap_or("/run/spnav.sock".into());
        Self::over(UnixStream::connect(path)?, name)
    }

    /// Uses a connection that is there.
    pub fn over(stream: UnixStream, name: &str) -> io::Result<Self> {
        stream.set_write_timeout(Some(PATIENCE))?;
        let mut client = Self {
            stream,
            got: Vec::new(),
        };
        let version = CHANGE_PROTO | proto::VERSION;
        client.stream.write_all(&version.to_ne_bytes())?;
        let answer = client.take::<4>(PATIENCE)?.ok_or_else(late)?;
        if i32::from_ne_bytes(answer) != version {
            return Err(refused());
        }
        client.say(request::SET_NAME, name)?;
        Ok(client)
    }

    fn say(&mut self, kind: i32, text: &str) -> io::Result<()> {
        let all = proto::text(TAG | kind, text);
        let all: Vec<u8> = all.iter().flat_map(proto::bytes).collect();
        self.stream.write_all(&all)
    }

    /// The next `N` bytes, if they come in time.
    fn take<const N: usize>(&mut self, wait: Duration) -> io::Result<Option<[u8; N]>> {
        let end = Instant::now() + wait;
        loop {
            if let Some((first, rest)) = self.got.split_first_chunk::<N>() {
                let first = *first;
                self.got = rest.to_vec();
                return Ok(Some(first));
            }
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(None);
            }
            self.stream.set_read_timeout(Some(left))?;
            let mut buf = [0; 1024];
            match self.stream.read(&mut buf) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => self.got.extend(&buf[..n]),
                Err(e) => match e.kind() {
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut => return Ok(None),
                    io::ErrorKind::Interrupted => {}
                    _ => return Err(e),
                },
            }
        }
    }

    /// The next event or answer, if one comes in time.
    pub fn next(&mut self, wait: Duration) -> io::Result<Option<Message>> {
        let bytes = self.take::<SIZE>(wait)?;
        Ok(bytes.map(|b| proto::message(&b)))
    }

    /// The next answer to a request. Events before it are left out.
    fn answer(&mut self, kind: i32) -> io::Result<Message> {
        let end = Instant::now() + PATIENCE;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            match self.next(left)? {
                None => return Err(late()),
                Some(m) if m[0] != TAG | kind => {}
                Some(m) if m[7] < 0 => return Err(refused()),
                Some(m) => return Ok(m),
            }
        }
    }

    /// Sends this user's settings.
    pub fn settings(&mut self, settings: &Driver) -> io::Result<()> {
        let text = serde_json::to_string(settings)?;
        if text.len() > proto::LONGEST {
            return Err(io::Error::other("there are too many applications"));
        }
        self.say(request::USER_SETTINGS, &text)?;
        self.answer(request::USER_SETTINGS).map(drop)
    }

    /// Says which keys this program, the one in the session, acts on itself.
    pub fn keys(&mut self, keys: &Keys) -> io::Result<()> {
        self.say(request::KEYS, &serde_json::to_string(keys)?)?;
        self.answer(request::KEYS).map(drop)
    }

    /// One of these keys goes down or up for the applications after all.
    pub fn press(&mut self, key: u32, down: bool) -> io::Result<()> {
        let m = [TAG | request::PRESS, key as i32, down.into(), 0, 0, 0, 0, 0];
        self.stream.write_all(&proto::bytes(&m))?;
        self.answer(request::PRESS).map(drop)
    }

    /// Wants no events: only that somebody uses the device.
    pub fn quiet(&mut self) -> io::Result<()> {
        let m = [TAG | request::SET_MASK, 0, 0, 0, 0, 0, 0, 0];
        self.stream.write_all(&proto::bytes(&m))?;
        self.answer(request::SET_MASK).map(drop)
    }

    /// Speaks for this program from now on, and gets what it should.
    pub fn speak_for(&mut self, program: &str) -> io::Result<()> {
        self.say(request::PROGRAM, program)?;
        self.answer(request::PROGRAM).map(drop)
    }

    /// This user's programs that are connected, ours included.
    pub fn programs(&mut self) -> io::Result<Vec<String>> {
        let mut m = [0; 8];
        m[0] = TAG | request::PROGRAMS;
        self.stream.write_all(&proto::bytes(&m))?;
        let mut text = Text::default();
        loop {
            let m = self.answer(request::PROGRAMS)?;
            if let Some(names) = text.add(&m) {
                return Ok(names.lines().map(Into::into).collect());
            }
        }
    }
}
