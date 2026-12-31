//! What a page and the bridge say to each other over one WebSocket
//! (`docs/spec/nlproxy.md` §3).

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};

use TDxNavLib::{Navigation, find_property};
use serde_json::{Map, Value as Json, json};
use tidy3dmouse_nl_proto::DecodeError;
use tidy3dmouse_nl_proto::navlib::{
    ClientCall, PREFIX_3DCONNEXION, PREFIX_3DX_RPC, controller_instance,
};
use tidy3dmouse_nl_proto::wamp::{Message, PROTOCOL_VERSION, Prefixes, STOCK_SERVER_IDENT};

use crate::convert;
use crate::page::{App, Link, Page, random, random_id};

/// Error URIs of the stock bridge (strings in 3dxnlserver.exe). Which one it
/// uses when is not known.
mod uri {
    pub const NO_SUCH_PROCEDURE: &str = "wamp.error.no_such_procedure";
    pub const INVALID_ARGUMENT: &str = "wamp.error.invalid_argument";
    pub const RUNTIME_ERROR: &str = "wamp.error.runtime_error";
    pub const UNKNOWN_CONNEXION: &str = "com.3dconnexion.wamp.error.unknown_connexion";
}

/// Controllers a page may have at a time.
const CONTROLLERS: usize = 16;
/// Calls a page may be ahead of the bridge.
const CALLS: usize = 4096;

/// Work for the thread that has the navigation instances: they wait for the
/// page's answers, which the thread that reads the socket brings.
enum Job {
    Create {
        call_id: String,
        instance: u64,
        name: String,
        page: Arc<Page>,
    },
    Update {
        call_id: String,
        instance: u64,
        properties: Map<String, Json>,
    },
}

/// The page's side of the session. Ends the session when dropped.
pub struct Session {
    link: Arc<Link>,
    jobs: SyncSender<Job>,
    prefixes: Prefixes,
    /// The id of the page's `3dmouse`.
    connexion: Option<String>,
    pages: HashMap<u64, Arc<Page>>,
}

impl Session {
    /// Greets the page. `alive` is dropped when the session has cleaned up.
    pub fn new(link: Arc<Link>, alive: impl Send + 'static) -> std::io::Result<Self> {
        let (jobs, work) = sync_channel(CALLS);
        let worker = Worker {
            link: link.clone(),
            controllers: HashMap::new(),
        };
        std::thread::Builder::new()
            .name("page".into())
            .spawn(move || {
                worker.run(&work);
                drop(alive);
            })?;
        link.send(&Message::Welcome {
            session_id: random_id(),
            protocol_version: PROTOCOL_VERSION,
            server_ident: STOCK_SERVER_IDENT.to_owned(),
        });
        Ok(Self {
            link,
            jobs,
            prefixes: Prefixes::default(),
            connexion: None,
            pages: HashMap::new(),
        })
    }

    /// The short form of a URI, however the page wrote it.
    fn short(&self, name: &str) -> String {
        let full = self.prefixes.expand(name);
        // The longer one first: one is the start of the other.
        for (prefix, uri) in [PREFIX_3DX_RPC, PREFIX_3DCONNEXION] {
            if let Some(rest) = full.strip_prefix(uri) {
                return format!("{prefix}:{rest}");
            }
        }
        full
    }

    /// A message from the page.
    pub fn message(&mut self, text: &str) -> Result<(), DecodeError> {
        match Message::parse(text)? {
            Message::Prefix { prefix, uri } => self.prefixes.define(&prefix, &uri),
            Message::Call {
                call_id,
                proc_uri,
                mut args,
            } => {
                if let Some(Json::String(target)) = args.first_mut() {
                    *target = self.short(target);
                }
                match ClientCall::from_call(&self.short(&proc_uri), &args) {
                    Ok(call) => self.call(call_id, call),
                    Err(e) => self.fail(call_id, uri::NO_SUCH_PROCEDURE, &e.to_string()),
                }
            }
            Message::CallResult { call_id, result } => self.link.answered(&call_id, Some(result)),
            Message::CallError {
                call_id,
                error_uri,
                desc,
                ..
            } => {
                tracing::trace!(error_uri, desc, "refused by the page");
                self.link.answered(&call_id, None);
            }
            Message::Subscribe { topic } => self.subscribe(&topic, true),
            Message::Unsubscribe { topic } => self.subscribe(&topic, false),
            // Nothing pages may publish, and nothing servers say.
            Message::Publish { .. } | Message::Welcome { .. } | Message::Event { .. } => {}
        }
        Ok(())
    }

    fn subscribe(&self, topic: &str, on: bool) {
        let instance = controller_instance(&self.short(topic));
        if let Some(page) = instance.and_then(|i| self.pages.get(&i)) {
            page.subscribe(on);
        }
    }

    fn fail(&self, call_id: String, error_uri: &str, desc: &str) {
        tracing::debug!(error_uri, desc, "call refused");
        self.link.send(&Message::CallError {
            call_id,
            error_uri: error_uri.to_owned(),
            desc: desc.to_owned(),
            details: None,
        });
    }

    fn call(&mut self, call_id: String, call: ClientCall) {
        let job = match call {
            ClientCall::CreateMouse { version } => {
                tracing::debug!(version, "3dmouse");
                let id = self.connexion.get_or_insert_with(random_id);
                let result = json!({ "connexion": id });
                self.link.send(&Message::CallResult { call_id, result });
                return;
            }
            ClientCall::CreateController { connexion, options } => {
                if self.connexion.as_ref() != Some(&connexion) {
                    return self.fail(call_id, uri::UNKNOWN_CONNEXION, "unknown connexion");
                }
                if self.pages.len() >= CONTROLLERS {
                    return self.fail(call_id, uri::RUNTIME_ERROR, "too many controllers");
                }
                let instance = loop {
                    // Within JavaScript's and the C API's range.
                    let id = u64::from(u32::from_ne_bytes(random()) >> 1);
                    if id != 0 && !self.pages.contains_key(&id) {
                        break id;
                    }
                };
                let row_major = options.get("rowMajorOrder").and_then(Json::as_bool);
                let page = Page::new(self.link.clone(), instance, row_major.unwrap_or(false));
                let page = Arc::new(page);
                self.pages.insert(instance, page.clone());
                let name = options.get("name").and_then(Json::as_str);
                let name = name.filter(|n| !n.is_empty()).unwrap_or("WebApp");
                Job::Create {
                    call_id,
                    instance,
                    name: name.chars().take(100).collect(),
                    page,
                }
            }
            ClientCall::Update { target, properties } => {
                match controller_instance(&target).filter(|i| self.pages.contains_key(i)) {
                    Some(instance) => Job::Update {
                        call_id,
                        instance,
                        properties,
                    },
                    None => return self.fail(call_id, uri::INVALID_ARGUMENT, "no such controller"),
                }
            }
        };
        if self.jobs.try_send(job).is_err() {
            tracing::warn!("the page calls faster than it answers");
            self.link.close();
        }
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.link.close();
    }
}

struct Worker {
    link: Arc<Link>,
    controllers: HashMap<u64, (Navigation, Arc<Page>)>,
}

impl Worker {
    fn run(mut self, work: &Receiver<Job>) {
        while let Ok(job) = work.recv() {
            if self.link.is_closed() {
                break;
            }
            self.job(job);
        }
    }

    fn job(&mut self, job: Job) {
        let answer = match job {
            Job::Create {
                call_id,
                instance,
                name,
                page,
            } => {
                tracing::info!(name, instance, "controller");
                match Navigation::create(&name, Box::new(App(page.clone()))) {
                    Some(n) => {
                        self.controllers.insert(instance, (n, page));
                        Message::CallResult {
                            call_id,
                            result: json!({ "instance": instance }),
                        }
                    }
                    None => Message::CallError {
                        call_id,
                        error_uri: uri::RUNTIME_ERROR.to_owned(),
                        desc: "no navigation instance".to_owned(),
                        details: None,
                    },
                }
            }
            Job::Update {
                call_id,
                instance,
                properties,
            } => {
                if let Some((navigation, page)) = self.controllers.get(&instance) {
                    for (name, value) in flatten(properties) {
                        update(navigation, &name, &value, page.row_major());
                    }
                }
                Message::CallResult {
                    call_id,
                    result: json!({}),
                }
            }
        };
        self.link.send(&answer);
    }
}

/// `{"frame": {"time": 1}}` as `frame.time` = 1.
fn flatten(properties: Map<String, Json>) -> Vec<(String, Json)> {
    let mut list = Vec::new();
    for (name, value) in properties {
        match value {
            Json::Object(inner) if find_property(&name).is_none() => {
                let inner = inner.into_iter().map(|(n, v)| (format!("{name}.{n}"), v));
                list.extend(inner);
            }
            value => list.push((name, value)),
        }
    }
    list
}

fn update(navigation: &Navigation, name: &str, value: &Json, row_major: bool) {
    match name {
        "commands.tree" => navigation.publish_actions(&convert::actions(value)),
        "images" => navigation.publish_images(&convert::images(value)),
        _ => {
            let known = find_property(name)
                .and_then(|p| convert::from_json(p.ty, value, row_major))
                .is_some_and(|v| navigation.write(name, v));
            if !known {
                tracing::debug!(name, %value, "property ignored");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_properties() {
        let Json::Object(o) = json!({"focus": true, "frame": {"timingSource": 1},
            "commands": {"activeSet": "a", "tree": {"nodes": []}}, "images": []})
        else {
            unreachable!()
        };
        let names: Vec<_> = flatten(o).into_iter().map(|(n, _)| n).collect();
        let expected = [
            "commands.activeSet",
            "commands.tree",
            "focus",
            "frame.timingSource",
            "images",
        ];
        assert_eq!(names, expected);
    }
}
