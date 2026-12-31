//! The device for web pages: what `siappdll` does on Windows for the browser
//! bridge. The connections are ordinary ones of [`rmservice::server`], only
//! that their requests come over a channel.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Mutex, PoisonError};

use TDxNavLib::device::{Action, Device, Event, Events, Hub, Image, ImageSource};
use rmservice::commands::{SERVER, files_folder};
use rmservice::server::{Platform, Reply, Server};
use tidy3dmouse_appext::{self as ext, AppInfo, Commands, Images, Kind, Node, NodeKind};
use tidy3dmouse_spw_proto::HandleWidth;
use tidy3dmouse_spw_proto::command::{Command, OpenReply, OpenRequest, OpenTarget};
use tidy3dmouse_spw_proto::sync::{Opcode, SyncPacket, item};

use crate::service::News;

/// The hints that NavLib opens its connections with: 3 asks for commands
/// (`V3DCMD`), what the others mean is unknown. Each is a number, its ID, its
/// type (bool) and its value.
const HINTS: [u32; 12] = [1, 3, 1, 1, 1, 9, 1, 1, 1, 0xA, 1, 1];

/// What a page's connection asks for.
pub enum Ask {
    Open { name: String, events: Events },
    Grab(bool),
    Set(String),
    Close,
}

/// Makes the connections of pages.
pub struct Pages {
    news: Sender<News>,
    next: AtomicU32,
}

impl Pages {
    pub fn new(news: Sender<News>) -> Self {
        Self {
            news,
            next: AtomicU32::new(1),
        }
    }
}

struct Page {
    id: u32,
    news: Sender<News>,
    events: Events,
    settings: Mutex<HashMap<String, String>>,
}

impl Hub for Pages {
    fn open(&self, name: &str, events: Events) -> Option<Box<dyn Device>> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let page = Page {
            id,
            news: self.news.clone(),
            events: events.clone(),
            settings: Mutex::default(),
        };
        let name = name.to_owned();
        let sent = page.news.send(News::Page(id, Ask::Open { name, events }));
        sent.is_ok().then(|| Box::new(page) as Box<dyn Device>)
    }
}

/// The folder and the name of one of the files for the settings window and the
/// menus.
fn file(id: u32, kind: Kind) -> Option<(AppInfo, PathBuf)> {
    let info = AppInfo {
        executable: SERVER.into(),
        sync_id: id,
        transport: "S80".into(),
        process_id: std::process::id(),
    };
    let path = files_folder()?.join(info.file_name(kind));
    Some((info, path))
}

/// Removes what an earlier run left.
pub fn clean() {
    let files = files_folder().and_then(|f| std::fs::read_dir(f).ok());
    for f in files.into_iter().flatten().flatten() {
        let _ = std::fs::remove_file(f.path());
    }
}

fn node(a: &Action) -> Node {
    Node {
        kind: match a.kind {
            0 => NodeKind::Set,
            1 => NodeKind::Category,
            _ => NodeKind::Action,
        },
        id: Some(a.id.clone()),
        label: Some(a.label.clone()),
        description: a.description.clone(),
        children: a.children.iter().map(node).collect(),
    }
}

impl Page {
    fn publish(&self, kind: Kind, document: impl FnOnce(&AppInfo) -> ext::Element) {
        let Some((info, path)) = file(self.id, kind) else {
            return;
        };
        let write = || {
            std::fs::create_dir_all(path.parent().unwrap_or(&path))?;
            std::fs::write(&path, document(&info).to_file())
        };
        if let Err(e) = write() {
            tracing::warn!(%e, path = %path.display(), "not written");
        }
    }

    fn ask(&self, ask: Ask) {
        let _ = self.news.send(News::Page(self.id, ask));
    }

    fn settings(&self) -> std::sync::MutexGuard<'_, HashMap<String, String>> {
        self.settings.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Device for Page {
    fn grab(&self, on: bool) {
        self.ask(Ask::Grab(on));
    }

    fn publish_actions(&self, sets: &[Action]) {
        let mut commands = Commands::default();
        commands.merge(&sets.iter().map(node).collect::<Vec<_>>());
        self.publish(Kind::Commands, |info| commands.document(info));
    }

    fn publish_images(&self, images: &[Image]) {
        let image = |i: &Image| {
            let source = match &i.source {
                ImageSource::Data { bytes, index } => ext::ImageSource::Data {
                    data: bytes.clone(),
                    index: *index,
                },
                // A page has no files.
                _ => return None,
            };
            let id = i.id.clone();
            Some(ext::Image { id, source })
        };
        let mut all = Images::default();
        all.merge(images.iter().filter_map(image).collect());
        self.publish(Kind::Images, |info| all.document(info));
    }

    fn activate_set(&self, set: &str) {
        self.ask(Ask::Set(set.into()));
    }

    fn set_value(&self, name: &str, value: &str) {
        let old = self.settings().insert(name.into(), value.into());
        if old.as_deref() != Some(value) {
            (self.events)(Event::Settings);
        }
    }

    fn value(&self, name: &str) -> Option<String> {
        self.settings().get(name).cloned()
    }
}

impl Drop for Page {
    fn drop(&mut self) {
        self.ask(Ask::Close);
        for kind in [Kind::Commands, Kind::Images] {
            if let Some((_, path)) = file(self.id, kind) {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

/// The connections as the main loop has them.
#[derive(Default)]
pub struct Connections {
    /// The server's handles, by number.
    handles: HashMap<u32, u64>,
    /// Where the events go.
    events: HashMap<u32, Events>,
}

impl Connections {
    /// Passes an event of the server on. `None` if the number is no page's.
    pub fn send(&self, number: u32, data: &[u8]) -> Option<()> {
        let events = self.events.get(&number)?;
        let words = data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|w| u32::from_le_bytes(*w));
        let mut words: Vec<u32> = words.collect();
        // Every event is as long as the longest there.
        words.resize(words.len().max(0x40), 0);
        if let Some(event) = tidy3dmouse_siapp::decode(&words) {
            events(event);
        }
        Some(())
    }

    pub fn has(&self, number: u32) -> bool {
        self.events.contains_key(&number)
    }

    pub fn remove(&mut self, number: u32) {
        self.events.remove(&number);
        self.handles.remove(&number);
    }

    /// Prepares a connection, so that [`Platform::open_link`] knows it.
    pub fn prepare(&mut self, number: u32, events: Events) {
        self.events.insert(number, events);
    }
}

/// The request that opens a connection. Its window is the number.
fn open_request(number: u32, name: &str) -> OpenRequest {
    OpenRequest {
        app_name: name.into(),
        target: OpenTarget::Device(u32::MAX),
        client_ptr: number.into(),
        open_flags: 1,
        hwnd: number.into(),
        trans_ctl: 0,
        lib_flag: 0,
        hints_header: [0; 16],
        hints: HINTS.iter().flat_map(|h| h.to_le_bytes()).collect(),
    }
}

/// Does what a page asks for. `connections` finds them in the platform.
pub fn serve<P: Platform>(
    number: u32,
    ask: Ask,
    server: &mut Server,
    now: u64,
    p: &mut P,
    connections: fn(&mut P) -> &mut Connections,
) {
    let wide = HandleWidth::Eight;
    if let Ask::Open { name, events } = ask {
        connections(p).prepare(number, events);
        let request = open_request(number, &name).encode(wide);
        let reply = server.request(Command::Open as i32, &request, now, p);
        let opened = match reply {
            Some(Reply::Data(d)) => OpenReply::decode(&d, wide).ok(),
            _ => None,
        };
        match opened.filter(|o| o.status == 0) {
            Some(o) => {
                connections(p).handles.insert(number, o.handle);
            }
            None => connections(p).remove(number),
        }
        return;
    }
    let Some(handle) = connections(p).handles.get(&number).copied() else {
        return;
    };
    let (command, rest) = match ask {
        Ask::Open { .. } => return,
        Ask::Grab(true) => (Command::Grab, 1u32.to_le_bytes().to_vec()),
        Ask::Grab(false) => (Command::Release, Vec::new()),
        Ask::Close => (Command::Close, Vec::new()),
        Ask::Set(set) => {
            let packet = SyncPacket {
                hash_code: 0,
                opcode: Opcode::Set,
                item: item::CURRENT_BANK,
                args: set
                    .encode_utf16()
                    .chain([0])
                    .flat_map(u16::to_le_bytes)
                    .collect(),
            };
            (Command::SyncSet, packet.encode())
        }
    };
    let payload = [handle.to_le_bytes().to_vec(), rest].concat();
    server.request(command as i32, &payload, now, p);
}
