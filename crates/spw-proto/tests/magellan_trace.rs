//! Golden test for the legacy Magellan window-message transport: a capture
//! of `Cube3D.exe` against the stock server taken with
//! `tools/oracle/mwmtrace.js` (mwmtrans.dll 2.8.26171.3006, 3DxWare 10.9.14,
//! SpaceMouse Pro, 2026-12-09) must decode with `magellan`, and every
//! message we know how to build must re-encode to exactly what was sent.

use std::collections::HashMap;

use rustmouse_spw_proto::magellan::{
    DEVICE_PORT_LPARAM, Motion, ServerSync, app_sync, button_press_lparam, command, message,
    server_sync, split_sync_wparam,
};
use rustmouse_spw_proto::sync::{Opcode, item, server_hash_code};

struct Rec {
    kind: String,
    fields: HashMap<String, String>,
}

impl Rec {
    fn num(&self, k: &str) -> u64 {
        let v = &self.fields[k];
        u64::from_str_radix(v.trim_start_matches("0x"), 16).unwrap()
    }
}

fn load() -> Vec<Rec> {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/traces/cube3d-magellan.trace"
    );
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(|l| {
            let mut it = l.split(' ');
            let kind = it.next().unwrap().to_owned();
            let fields = it
                .map(|f| {
                    let (k, v) = f.split_once('=').unwrap();
                    (k.to_owned(), v.to_owned())
                })
                .collect();
            Rec { kind, fields }
        })
        .collect()
}

#[test]
fn trace_cube3d() {
    let recs = load();
    let ids = &recs[0];
    assert_eq!(ids.kind, "msgs");
    let name_of: HashMap<u64, &str> = [
        ("command", message::COMMAND),
        ("motion", message::MOTION),
        ("press", message::BUTTON_PRESS),
        ("release", message::BUTTON_RELEASE),
        ("sync_cmd", message::SYNC_COMMAND),
        ("sync_get", message::SYNC_GET),
        ("sync_set", message::SYNC_SET),
        ("v3dcmd", message::V3DCMD),
    ]
    .into_iter()
    .map(|(k, n)| (ids.num(k), n))
    .collect();
    let hidden = ids.num("hidden");

    let mut app_hwnd = None;
    let mut motions = 0;
    let mut rest = 0;
    let mut buttons = Vec::new();
    let mut filters = Vec::new();
    let mut port_replies = 0;
    for r in &recs[1..] {
        let msg = name_of[&r.num("msg")];
        let (w, l) = (r.num("wparam") as u32, r.num("lparam"));
        match (r.kind.as_str(), msg) {
            ("in", message::COMMAND) => {
                // These three carry the app's window in lParam; the
                // first thing Cube3D does is ask for the device port.
                let carries_hwnd = [
                    command::REGISTER_WINDOW,
                    command::GET_DEVICE_TYPE,
                    command::GET_DEVICE_PORT,
                ];
                if carries_hwnd.contains(&w) && l != hidden {
                    app_hwnd = Some(l);
                }
            }
            ("out", _) => {
                assert_eq!(r.fields["api"], "post");
                assert_eq!(r.num("ok"), 1);
                assert_eq!(
                    Some(r.num("hwnd")),
                    app_hwnd,
                    "posted to the registered window"
                );
                match msg {
                    message::MOTION => {
                        let m = Motion::decode(w, l as u32);
                        assert_eq!(l >> 32, 0);
                        assert_eq!(m.encode(), (w, l as u32));
                        motions += 1;
                        rest += usize::from(m.is_zero());
                    }
                    message::BUTTON_PRESS => {
                        assert_eq!(l, u64::from(button_press_lparam(w)));
                        buttons.push(w);
                    }
                    message::BUTTON_RELEASE => {
                        assert_eq!(l, 0);
                        assert_eq!(buttons.last(), Some(&w), "release follows its press");
                    }
                    message::COMMAND => {
                        assert_eq!(w, command::DEVICE_PORT);
                        assert_eq!(l, u64::from(DEVICE_PORT_LPARAM));
                        port_replies += 1;
                    }
                    message::SYNC_COMMAND | message::SYNC_SET => {
                        // hashCode = sum(toupper("CUBE3D.EXE")) + hwnd, low word
                        let hwnd = app_hwnd.unwrap() as u32;
                        let (hash, _) = split_sync_wparam(w);
                        assert_eq!(hash, server_hash_code(b"Cube3D.exe", hwnd));
                        // The packet the app would build from this message
                        // must come back out as the same message.
                        let p = app_sync(msg, w, l as u32).unwrap();
                        assert_eq!(server_sync(&p), ServerSync::Post(msg, w, l));
                        match p.opcode {
                            Opcode::Command => assert_eq!(p.item, item::QUERY),
                            Opcode::Set => {
                                assert_eq!(p.item, item::FILTER);
                                let a = |i: usize| {
                                    u32::from_le_bytes(p.args[i * 4..i * 4 + 4].try_into().unwrap())
                                };
                                filters.push((a(0), a(1)));
                            }
                            Opcode::Get => panic!("server never posts a get"),
                        }
                    }
                    other => panic!("unexpected post {other}"),
                }
            }
            ("in", other) => panic!("unexpected app message {other}"),
            (k, _) => panic!("unexpected record {k}"),
        }
    }
    assert_eq!(motions, 300);
    assert!(rest > 0, "rest samples are all-zero motion posts");
    assert_eq!(buttons, [31, 3, 5, 6, 9]);
    assert_eq!(port_replies, 2);
    // (filter, value): translations on, rotations off, then both on.
    assert_eq!(filters, [(1, 1), (2, 0), (1, 1), (2, 1)]);
}
