//! A page as the app of a navigation instance: its properties are read and
//! set by calls over the WebSocket.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use TDxNavLib::{Client, find_property};
use serde_json::Value as Json;
use tidy3dmouse_navlib::Value;
use tidy3dmouse_nl_proto::navlib::{PropertyOp, ServerCall};
use tidy3dmouse_nl_proto::property::Access;
use tidy3dmouse_nl_proto::wamp::Message;
use tokio::sync::mpsc;

use crate::convert;

/// How long a page may take to answer. Pages answer within a millisecond
/// or two unless they are busy; meanwhile their view stands still.
const PATIENCE: Duration = Duration::from_secs(1);
/// Messages a page may leave unread before it counts as gone.
pub const BACKLOG: usize = 8192;
/// Messages kept for a page that has not subscribed yet.
const HELD: usize = 64;

/// Locks a mutex, whatever happened to its last owner.
fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// 16 random alphanumerics, as the stock bridge makes its ids.
pub fn random_id() -> String {
    const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    random::<16>()
        .iter()
        .map(|&b| char::from(LETTERS[usize::from(b) % LETTERS.len()]))
        .collect()
}

/// Random bytes.
pub fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    crate::cert::provider()
        .secure_random
        .fill(&mut bytes)
        .expect("the system's random numbers");
    bytes
}

/// The way to a page, shared by its controllers.
pub struct Link {
    out: mpsc::Sender<String>,
    closed: AtomicBool,
    /// Reads waiting for their answers.
    calls: Mutex<HashMap<String, SyncSender<Option<Json>>>>,
}

impl Link {
    pub fn new(out: mpsc::Sender<String>) -> Self {
        Self {
            out,
            closed: AtomicBool::new(false),
            calls: Mutex::default(),
        }
    }

    pub fn send(&self, message: &Message) {
        if self.is_closed() {
            return;
        }
        if self.out.try_send(message.to_text()).is_err() {
            tracing::warn!("the page does not take its messages");
            self.close();
        }
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Ends all waiting; nothing is sent any more.
    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        lock(&self.calls).clear();
    }

    /// The page answered a call; `None` if with an error. Answers to
    /// updates are not waited for.
    pub fn answered(&self, call_id: &str, value: Option<Json>) {
        if let Some(waiting) = lock(&self.calls).remove(call_id) {
            let _ = waiting.try_send(value);
        }
    }
}

#[derive(Default)]
struct Topic {
    subscribed: bool,
    /// Sent when the page subscribes. (The stock bridge sends them at
    /// once, and the page never sees them: spec §3.1.)
    held: Vec<Message>,
}

/// One controller of a page.
pub struct Page {
    link: Arc<Link>,
    instance: u64,
    row_major: bool,
    topic: Mutex<Topic>,
}

impl Page {
    pub fn new(link: Arc<Link>, instance: u64, row_major: bool) -> Self {
        Self {
            link,
            instance,
            row_major,
            topic: Mutex::default(),
        }
    }

    pub fn row_major(&self) -> bool {
        self.row_major
    }

    /// The page listens to the controller's topic from now on, or no more.
    pub fn subscribe(&self, on: bool) {
        let mut topic = lock(&self.topic);
        topic.subscribed = on;
        if on {
            for m in std::mem::take(&mut topic.held) {
                self.link.send(&m);
            }
        }
    }

    fn call(&self, call_id: &str, property: &str, op: PropertyOp) {
        let message = ServerCall {
            call_id: call_id.to_owned(),
            op,
            property: property.to_owned(),
        }
        .to_message(self.instance);
        let mut topic = lock(&self.topic);
        if topic.subscribed {
            self.link.send(&message);
        } else if topic.held.len() < HELD {
            topic.held.push(message);
        }
    }

    fn ask(&self, name: &str) -> Option<Json> {
        // Nobody would answer.
        if self.link.is_closed() || !lock(&self.topic).subscribed {
            return None;
        }
        let id = random_id();
        let (tx, rx) = sync_channel(1);
        lock(&self.link.calls).insert(id.clone(), tx);
        // `close` may have come in between.
        if self.link.is_closed() {
            lock(&self.link.calls).remove(&id);
            return None;
        }
        self.call(&id, name, PropertyOp::Read);
        let answer = rx.recv_timeout(PATIENCE);
        if answer.is_err() {
            lock(&self.link.calls).remove(&id);
            if !self.link.is_closed() {
                tracing::warn!(name, "the page did not answer");
            }
        }
        answer.ok().flatten()
    }
}

/// What a navigation instance keeps of its page.
pub struct App(pub Arc<Page>);

impl Client for App {
    fn readable(&self, name: &str) -> bool {
        // The page writes its `frame` properties; it cannot be asked.
        !name.starts_with("frame.")
            && find_property(name)
                .is_some_and(|p| matches!(p.access, Access::Read | Access::ReadWrite))
    }

    /// The bridge cannot know what a page will refuse. Onshape refuses
    /// `view.target`, and the stock bridge writes it all the same.
    fn writable(&self, _: &str) -> bool {
        true
    }

    fn read(&self, name: &str) -> Option<Value> {
        let ty = find_property(name)?.ty;
        convert::from_json(ty, &self.0.ask(name)?, self.0.row_major)
    }

    fn write(&self, name: &str, value: &Value) {
        let value = convert::to_json(value, self.0.row_major);
        self.0.call(&random_id(), name, PropertyOp::Update(value));
    }
}
