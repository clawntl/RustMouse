//! Golden tests for the legacy Magellan window-message transport: captures
//! of stock clients against the stock server taken with
//! `tools/oracle/mwmtrace.js` (mwmtrans.dll 2.8.26171.3006, 3DxWare 10.9.14,
//! SpaceMouse Pro, 2026-12-09) must decode with `magellan`, and every
//! message we know how to build must re-encode to exactly what was sent.

use std::collections::HashMap;

use tidy3dmouse_spw_proto::magellan::{
    COPYDATA_APP_ACTION, COPYDATA_TAG, COPYDATA_V3DCMD, DEVICE_PORT_LPARAM, Motion, ServerSync,
    WM_COPYDATA, app_sync, button_press_lparam, command, message, server_sync, split_sync_wparam,
};
use tidy3dmouse_spw_proto::sync::{Opcode, SyncPacket, item, server_hash_code, wstr_at};

struct Rec {
    kind: String,
    fields: HashMap<String, String>,
}

impl Rec {
    fn num(&self, k: &str) -> u64 {
        let v = &self.fields[k];
        u64::from_str_radix(v.trim_start_matches("0x"), 16).unwrap()
    }

    fn data(&self) -> Vec<u8> {
        let s = &self.fields["data"];
        (0..s.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
            .collect()
    }
}

fn load(name: &str) -> Vec<Rec> {
    let path = format!("{}/tests/traces/{name}.trace", env!("CARGO_MANIFEST_DIR"));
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

fn u32_at(b: &[u8], off: usize) -> u32 {
    u32::from_le_bytes(b[off..off + 4].try_into().unwrap())
}

fn sync_arg(p: &SyncPacket, i: usize) -> u32 {
    u32_at(&p.args, i * 4)
}

/// Everything learned from one trace, for app-specific assertions.
#[derive(Default)]
struct Seen {
    motions: usize,
    rest: usize,
    buttons: Vec<u32>,
    /// (filter, value) from the server's SyncSetEvent FILTER posts.
    filters: Vec<(u32, u32)>,
    /// Functions of pressed V3DCMDs (WM_COPYDATA 0x11).
    v3dcmds: Vec<u32>,
    /// IDs of pressed app actions (WM_COPYDATA 10).
    actions: Vec<String>,
    /// SiSync packets the app sent as WM_COPYDATA 0x6C3F.
    app_packets: Vec<SyncPacket>,
    sync_gets: usize,
    device_type: Option<u64>,
    port_replies: usize,
}

/// Validate every record of a trace; `exe` is the client's file name, for
/// the hashCode.
fn check(name: &str, exe: &[u8]) -> Seen {
    let recs = load(name);
    let ids = &recs[0];
    assert_eq!(ids.kind, "msgs");
    // Ids differ per session and need not be consecutive: map them by name.
    let mut name_of: HashMap<u64, &str> = [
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
    name_of.insert(u64::from(WM_COPYDATA), "WM_COPYDATA");
    let hidden = ids.num("hidden");

    let mut s = Seen::default();
    let mut app_hwnd: Option<u64> = None;
    let mut pending_get: Option<SyncPacket> = None;
    for r in &recs[1..] {
        let msg = name_of[&r.num("msg")];
        let (w, l) = (r.num("wparam"), r.num("lparam"));
        match r.kind.as_str() {
            "in" => match msg {
                message::COMMAND => {
                    // These carry the app's window in lParam.
                    let carries_hwnd = [
                        command::REGISTER_WINDOW,
                        command::GET_DEVICE_TYPE,
                        command::GET_DEVICE_PORT,
                    ];
                    if carries_hwnd.contains(&(w as u32)) && l != hidden {
                        app_hwnd = Some(l);
                    }
                }
                "WM_COPYDATA" => {
                    // wParam is the sender's window; the payload a whole packet.
                    assert_eq!(r.num("copy_data"), COPYDATA_TAG);
                    app_hwnd.get_or_insert(w);
                    let data = r.data();
                    let p = SyncPacket::decode(&data).unwrap();
                    assert_eq!(u32_at(&data, 0) as usize, data.len(), "cbData = size");
                    assert_eq!(p.args.len() + 16, data.len());
                    s.app_packets.push(p);
                }
                message::SYNC_GET => {
                    assert!(pending_get.is_none(), "one get in flight");
                    let p = app_sync(msg, w as u32, l as u32).unwrap();
                    assert_eq!(p.opcode, Opcode::Get);
                    pending_get = Some(p);
                    s.sync_gets += 1;
                }
                other => panic!("unexpected app message {other}"),
            },
            "out" => {
                assert_eq!(r.num("ok"), 1);
                let to = r.num("hwnd");
                assert_eq!(*app_hwnd.get_or_insert(to), to, "sent to the app's window");
                if msg == "WM_COPYDATA" {
                    assert_eq!(r.fields["api"], "send");
                    assert_eq!(w, hidden, "wParam is the server window");
                    let data = r.data();
                    let pressed = u32_at(&data, 0);
                    assert!(pressed <= 1);
                    match r.num("copy_data") {
                        COPYDATA_V3DCMD => {
                            assert_eq!(data.len(), 0x88);
                            assert!(data[8..].iter().all(|&b| b == 0));
                            if pressed == 1 {
                                s.v3dcmds.push(u32_at(&data, 4));
                            }
                        }
                        COPYDATA_APP_ACTION => {
                            let id = &data[4..data.len() - 1];
                            assert_eq!(data.last(), Some(&0));
                            assert!(id.is_ascii() && !id.contains(&0));
                            if pressed == 1 {
                                s.actions.push(String::from_utf8(id.to_vec()).unwrap());
                            }
                        }
                        other => panic!("unexpected WM_COPYDATA dwData {other:#x}"),
                    }
                    continue;
                }
                assert_eq!(r.fields["api"], "post");
                let (w, l32) = (w as u32, l as u32);
                assert_eq!(l >> 32, 0);
                match msg {
                    message::MOTION => {
                        let m = Motion::decode(w, l32);
                        assert_eq!(m.encode(), (w, l32));
                        s.motions += 1;
                        s.rest += usize::from(m.is_zero());
                    }
                    message::BUTTON_PRESS => {
                        assert_eq!(l32, button_press_lparam(w));
                        s.buttons.push(w);
                    }
                    message::BUTTON_RELEASE => {
                        assert_eq!(l32, 0);
                        assert_eq!(s.buttons.last(), Some(&w), "release follows its press");
                    }
                    message::COMMAND => match w {
                        command::DEVICE_PORT => {
                            assert_eq!(l32, DEVICE_PORT_LPARAM);
                            s.port_replies += 1;
                        }
                        command::DEVICE_TYPE => s.device_type = Some(l),
                        other => panic!("unexpected server command {other:#x}"),
                    },
                    message::SYNC_COMMAND | message::SYNC_SET => {
                        // hashCode = sum(toupper(exe file name)) + hwnd, low word
                        let (hash, _) = split_sync_wparam(w);
                        assert_eq!(hash, server_hash_code(exe, app_hwnd.unwrap() as u32));
                        // The packet the app would build from this message
                        // must come back out as the same message.
                        let p = app_sync(msg, w, l32).unwrap();
                        assert_eq!(server_sync(&p), ServerSync::Post(msg, w, l));
                        match p.opcode {
                            Opcode::Command => assert_eq!(p.item, item::QUERY),
                            Opcode::Set => {
                                assert_eq!(p.item, item::FILTER);
                                let fv = (sync_arg(&p, 0), sync_arg(&p, 1));
                                // A reply answers the get in flight; anything
                                // else is a change the server pushed.
                                if let Some(get) = pending_get.take() {
                                    assert_eq!(get.item, p.item);
                                    assert_eq!(sync_arg(&get, 0), fv.0);
                                }
                                s.filters.push(fv);
                            }
                            Opcode::Get => panic!("server never posts a get"),
                        }
                    }
                    other => panic!("unexpected post {other}"),
                }
            }
            k => panic!("unexpected record {k}"),
        }
    }
    assert!(pending_get.is_none(), "every get was answered");
    s
}

#[test]
fn trace_cube3d() {
    let s = check("cube3d-magellan", b"Cube3D.exe");
    assert_eq!(s.motions, 300);
    assert!(s.rest > 0, "rest samples are all-zero motion posts");
    assert_eq!(s.buttons, [31, 3, 5, 6, 9]);
    assert_eq!(s.port_replies, 2);
    // (filter, value): translations on, rotations off, then both on.
    assert_eq!(s.filters, [(1, 1), (2, 0), (1, 1), (2, 1)]);
    assert!(s.v3dcmds.is_empty() && s.actions.is_empty());
}

/// Sync packets SolidWorks sends as WM_COPYDATA: (item, text).
fn bank_and_info(s: &Seen) -> Vec<(u32, String)> {
    s.app_packets
        .iter()
        .map(|p| {
            assert_eq!(p.opcode, Opcode::Set);
            let raw = p.encode();
            let text = match p.item {
                item::CURRENT_BANK => wstr_at(&raw, 16),
                // INFO_LINE: i32 line (-1), then the text
                item::INFO_LINE => {
                    assert_eq!(sync_arg(p, 0), u32::MAX);
                    wstr_at(&raw, 20)
                }
                other => panic!("unexpected item {other:#x}"),
            };
            (p.item, text.unwrap())
        })
        .collect()
}

#[test]
fn trace_solidworks_session() {
    // SOLIDWORKS 3DEXPERIENCE R2027x with the 3Dconnexion add-in 3.8.0.21825.
    let s = check("solidworks-session", b"SLDWORKS.exe");
    assert_eq!(s.device_type, Some(1));
    assert_eq!(s.motions, 300);
    assert!(s.rest > 0);
    // On each query: get FILTER 1, 2, 3; replies (filter, value).
    assert_eq!(s.sync_gets, 9);
    assert_eq!(&s.filters[..3], [(1, 1), (2, 1), (3, 0)]);
    let texts = bank_and_info(&s);
    assert_eq!(texts[0], (item::CURRENT_BANK, "Default".into()));
    assert_eq!(texts[1], (item::INFO_LINE, "No Document".into()));
    assert!(texts.contains(&(item::CURRENT_BANK, "swDocASSEMBLY".into())));
    assert!(texts.contains(&(item::INFO_LINE, "Assembly".into())));
    // Before the first query the app does not know its hashCode yet.
    assert_eq!(s.app_packets[0].hash_code, 0);
}

#[test]
fn trace_solidworks_buttons() {
    let s = check("solidworks-buttons", b"SLDWORKS.exe");
    // No Magellan button messages: Fit, T, R, F, Roll arrive as V3DCMDs and
    // keys 1–4 as the add-in's action IDs, both by WM_COPYDATA.
    assert!(s.buttons.is_empty());
    assert_eq!(s.v3dcmds, [2, 3, 5, 6, 9]);
    assert_eq!(
        &s.actions[..4],
        ["APP_619", "APP_90", "APP_119", "APP_1037995"]
    );
    assert_eq!(s.sync_gets, 9);
}
