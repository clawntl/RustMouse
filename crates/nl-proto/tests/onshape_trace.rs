//! Golden test: an Onshape session against the stock bridge (3DxNLServer
//! 1.5.25282.21893, 3DxWare 10.9.14, captured 2026-12-09 with
//! `tools/oracle/nltrace.js`) must decode with this crate, every message
//! must re-encode to the same JSON, and every call must be answered the way
//! the protocol says.

use std::collections::HashMap;

use serde_json::{Value, json};
use tidy3dmouse_nl_proto::navlib::{
    self, ClientCall, PropertyOp, ServerCall, controller_instance, controller_topic,
};
use tidy3dmouse_nl_proto::wamp::{Message, PROTOCOL_VERSION, Prefixes, STOCK_SERVER_IDENT};

struct Rec {
    dir: String,
    msg: Value,
}

fn load() -> Vec<Rec> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/traces/onshape.wamp");
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(|l| {
            let v: Value = serde_json::from_str(l).unwrap();
            Rec {
                dir: v["dir"].as_str().unwrap().to_owned(),
                msg: v["msg"].clone(),
            }
        })
        .collect()
}

#[test]
fn trace_onshape() {
    let recs = load();
    let mut prefixes = Prefixes::default();
    let mut client_calls: HashMap<String, ClientCall> = HashMap::new();
    let mut server_calls: HashMap<String, ServerCall> = HashMap::new();
    let mut connexion = None;
    let mut instance = None;
    let mut focus = Vec::new();
    let mut active_commands = Vec::new();
    let mut motion = Vec::new();
    let mut read_errors: HashMap<String, usize> = HashMap::new();
    let mut frames = 0;
    let mut subscribed = false;
    // Server calls sent before the page subscribed: never delivered/answered.
    let mut early = Vec::new();

    for (i, r) in recs.iter().enumerate() {
        let m = Message::from_value(&r.msg).unwrap();
        assert_eq!(m.to_value(), r.msg, "record {i} re-encodes");
        let from_page = r.dir == "in";
        match (from_page, m) {
            (
                false,
                Message::Welcome {
                    protocol_version,
                    server_ident,
                    ..
                },
            ) => {
                assert_eq!(i, 0, "WELCOME comes first");
                assert_eq!(protocol_version, PROTOCOL_VERSION);
                assert_eq!(server_ident, STOCK_SERVER_IDENT);
            }
            (true, Message::Prefix { prefix, uri }) => prefixes.define(&prefix, &uri),
            (
                true,
                Message::Call {
                    call_id,
                    proc_uri,
                    args,
                },
            ) => {
                let c = ClientCall::from_call(&proc_uri, &args).unwrap();
                assert_eq!(
                    c.to_call(),
                    (proc_uri.as_str(), args.clone()) as (&str, Vec<Value>)
                );
                if let ClientCall::Update { target, properties } = &c {
                    assert_eq!(controller_instance(target), instance);
                    if let Some(f) = properties.get("focus") {
                        focus.push(f.as_bool().unwrap());
                    }
                    if properties
                        .get("frame")
                        .is_some_and(|f| f.get("time").is_some())
                    {
                        frames += 1;
                    }
                }
                assert!(
                    client_calls.insert(call_id, c).is_none(),
                    "call ids are unique"
                );
            }
            (false, Message::CallResult { call_id, result }) => {
                // The server's answer to a page call.
                match client_calls.remove(&call_id).expect("answers a page call") {
                    ClientCall::CreateMouse { version } => {
                        assert_eq!(version, "0.6.0");
                        connexion = Some(result["connexion"].as_str().unwrap().to_owned());
                    }
                    ClientCall::CreateController {
                        connexion: c,
                        options,
                    } => {
                        assert_eq!(Some(c), connexion);
                        assert_eq!(options["name"], "Onshape");
                        assert_eq!(options["rowMajorOrder"], false);
                        let n = result["instance"].as_u64().unwrap();
                        // The server may already have called into the page
                        // on this instance's topic (see below).
                        assert_eq!(*instance.get_or_insert(n), n);
                    }
                    ClientCall::Update { .. } => assert_eq!(result, json!({})),
                }
            }
            (true, Message::Subscribe { topic }) => {
                assert_eq!(Some(topic), instance.map(controller_topic));
                subscribed = true;
            }
            (false, Message::Event { topic, event }) => {
                // A server call into the page. The first one (hit.selectionOnly)
                // arrives before the CREATE result that names the instance.
                let n = controller_instance(&topic).unwrap();
                assert_eq!(*instance.get_or_insert(n), n);
                let c = ServerCall::from_event(&event).unwrap();
                assert_eq!(c.to_event(), event);
                match (&c.op, c.property.as_str()) {
                    (PropertyOp::Update(v), "commands.activeCommand") => {
                        active_commands.push(v.as_str().unwrap().to_owned());
                    }
                    (PropertyOp::Update(v), "motion") => motion.push(v.as_bool().unwrap()),
                    _ => {}
                }
                if !subscribed {
                    early.push(c.property);
                    continue;
                }
                assert!(server_calls.insert(c.call_id.clone(), c).is_none());
            }
            (true, Message::CallResult { call_id, result }) => {
                let c = server_calls
                    .remove(&call_id)
                    .expect("answers a server call");
                if matches!(c.op, PropertyOp::Update(_)) {
                    assert_eq!(result, Value::Null, "updates answer null");
                }
            }
            (
                true,
                Message::CallError {
                    call_id,
                    error_uri,
                    desc,
                    details,
                },
            ) => {
                let c = server_calls
                    .remove(&call_id)
                    .expect("rejects a server call");
                assert_eq!(error_uri, c.generic_error_uri());
                assert_eq!(desc, format!("{} unknown property", c.property));
                assert!(details.is_none());
                *read_errors.entry(c.property).or_default() += 1;
            }
            (page, other) => panic!(
                "unexpected {} message {other:?}",
                if page { "page" } else { "server" }
            ),
        }
    }

    // The page's prefixes, as Onshape declares them.
    assert_eq!(
        prefixes.expand("3dx_rpc:create"),
        format!("{}create", navlib::PREFIX_3DX_RPC.1)
    );
    assert_eq!(
        prefixes.expand("3dconnexion:3dmouse"),
        format!("{}3dmouse", navlib::PREFIX_3DCONNEXION.1)
    );
    // Every server call was answered; page calls left open are the last
    // focus updates in flight when the tab closed.
    assert!(server_calls.is_empty(), "{server_calls:?}");
    // The stock server calls into the page before it has subscribed (and
    // before the CREATE result); that call is lost.
    assert_eq!(early, ["hit.selectionOnly"]);
    // Page calls left open: the last three focus updates, still queued when
    // the tab closed (the bridge answered focus changes ~1.3 s late here).
    assert_eq!(client_calls.len(), 3);
    assert!(client_calls.values().all(|c| matches!(
        c,
        ClientCall::Update { properties, .. } if properties.keys().eq(["focus"])
    )));
    assert_eq!(frames, 40, "trace keeps 40 frames");
    // Buttons 1–3 ran Onshape commands; each sets then clears activeCommand.
    assert_eq!(
        active_commands,
        ["newSketch", "", "extrude", "", "cPlane", ""]
    );
    assert_eq!(focus.first(), Some(&true));
    assert_eq!(
        motion.iter().filter(|&&m| m).count(),
        motion.iter().filter(|&&m| !m).count()
    );
    // Properties Onshape does not implement.
    for p in ["view.rotatable", "settings.changed", "model.unitsToMeters"] {
        assert!(read_errors.contains_key(p), "{p}");
    }
}
