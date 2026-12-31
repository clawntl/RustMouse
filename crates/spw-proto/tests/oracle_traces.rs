//! Golden tests: records captured from the stock server with
//! `tools/oracle/s80trace.js` (3DxWare 10.9.14, s80trans.dll 3.10.26171.3006,
//! SpaceMouse Pro, 2026-12-09) must decode with this crate, and where we
//! build the same bytes, re-encode to exactly what the stock stack sent.

use tidy3dmouse_spw_proto::command::{
    ANY_DEVICE, DeviceInfoReply, DriverInfoReply, HandshakeReply, OpenReply, OpenRequest,
    SERVER_ONLY, split_handle,
};
use tidy3dmouse_spw_proto::event::{Event, kind};
use tidy3dmouse_spw_proto::ring::{Notification, NotifyKind};
use tidy3dmouse_spw_proto::sync::{Opcode, SyncPacket, SyncReply, item, server_hash_code};
use tidy3dmouse_spw_proto::{Command, HandleWidth, OpenTarget};

#[derive(Debug)]
struct Rec {
    kind: String,
    fields: Vec<(String, String)>,
    data: Vec<u8>,
}

impl Rec {
    fn get(&self, k: &str) -> &str {
        self.fields
            .iter()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.as_str())
            .unwrap_or_else(|| panic!("no field {k} in {self:?}"))
    }

    fn num(&self, k: &str) -> i64 {
        let v = self.get(k);
        match v.strip_prefix("0x") {
            Some(h) => i64::from_str_radix(h, 16).unwrap(),
            None => v.parse().unwrap(),
        }
    }
}

fn unhex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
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
            let mut fields = Vec::new();
            let mut data = Vec::new();
            for f in it {
                let (k, v) = f.split_once('=').unwrap();
                if k == "data" {
                    data = unhex(v);
                } else {
                    fields.push((k.to_owned(), v.to_owned()));
                }
            }
            Rec { kind, fields, data }
        })
        .collect()
}

/// Everything learned from one trace, for app-specific assertions.
#[derive(Default)]
struct Seen {
    opens: Vec<OpenRequest>,
    events: Vec<Event>,
    sync_gets: usize,
    /// Seq of the last notification posted.
    last_seq: Option<u16>,
    /// Zero events whose notification repeated the previous seq.
    reposted_zero: usize,
}

fn check(name: &str, exe: &[u8]) -> Seen {
    check_w(name, exe, HandleWidth::Eight)
}

/// [`check`] for a client of the given bitness (x86 clients send 4-byte
/// handles).
fn check_w(name: &str, exe: &[u8], w: HandleWidth) -> Seen {
    let recs = load(name);
    let mut seen = Seen::default();
    let mut i = 0;
    while i < recs.len() {
        let r = &recs[i];
        match r.kind.as_str() {
            "req" => {
                let id = r.num("cmd") as u32;
                assert_eq!(r.num("len") as usize, r.data.len(), "{name}: {r:?}");
                let Some(cmd) = Command::from_u32(id) else {
                    assert!(SERVER_ONLY.contains(&id), "{name}: unknown cmd {id:#x}");
                    i += 1;
                    continue;
                };
                assert_eq!(cmd.wants_reply(), r.num("wants") == 1, "{name}: {cmd:?}");
                let reply = if cmd.wants_reply() {
                    let rep = &recs[i + 1];
                    assert_eq!(rep.kind, "rep", "{name}: {cmd:?} has no reply");
                    assert_eq!(rep.num("status"), 1, "{name}: {cmd:?} failed");
                    i += 1;
                    Some(rep.data.as_slice())
                } else {
                    None
                };
                check_request(name, cmd, &r.data, reply, &mut seen, w);
            }
            "evt" => {
                assert_eq!(r.num("len") as usize, r.data.len());
                let ev = Event::decode(&r.data).unwrap();
                let ty = u32::from_le_bytes(r.data[..4].try_into().unwrap());
                assert_eq!(i64::from(ty), r.num("kind"));
                assert_eq!(ev.encode(), r.data, "{name}: re-encode {ev:?}");
                if let Event::Sync(p) = &ev {
                    if p.item == item::QUERY {
                        // The query goes to one of the open connections (a
                        // NavLib client can hold several, one per view).
                        if !seen.opens.is_empty() {
                            assert!(
                                seen.opens
                                    .iter()
                                    .any(|o| p.hash_code == server_hash_code(exe, o.hwnd as u32)),
                                "{name}: hashCode {} matches no open connection",
                                p.hash_code
                            );
                        }
                    }
                }
                // The notification posted for this record.
                let post = &recs[i + 1];
                assert_eq!(post.kind, "post", "{name}: event without post");
                assert_eq!(post.num("ok"), 1);
                let n = Notification::from_params(
                    post.num("wparam") as usize,
                    post.num("lparam") as isize,
                );
                assert_eq!(i64::from(n.map_num), r.num("map"));
                if i64::from(n.seq) != r.num("seq") & 0xFFFF {
                    // Repeated zero events while the client lags (seen only
                    // with the bridge slowed by the recorder): the server
                    // re-posts the previous notification's seq.
                    assert_eq!(ty, kind::ZERO, "{name}: seq mismatch at record {i}");
                    assert_eq!(Some(n.seq), seen.last_seq, "{name}: re-posted seq");
                    seen.reposted_zero += 1;
                }
                seen.last_seq = Some(n.seq);
                assert_eq!(n.meaning(), NotifyKind::Ring(n.seq));
                assert_eq!(u32::from(n.kind), ty, "lParam high word is the event type");
                seen.events.push(ev);
                i += 1;
            }
            "post" => panic!("{name}: post without event at record {i}"),
            "rep" => panic!("{name}: unexpected reply at record {i}"),
            other => panic!("{name}: unknown record {other}"),
        }
        i += 1;
    }
    seen
}

fn check_request(
    name: &str,
    cmd: Command,
    data: &[u8],
    reply: Option<&[u8]>,
    seen: &mut Seen,
    w: HandleWidth,
) {
    match cmd {
        Command::Handshake => {
            assert!(data.is_empty());
            assert_eq!(reply.unwrap(), HandshakeReply::STOCK.encode());
        }
        Command::Init => {
            assert_eq!(data, 1u64.to_le_bytes());
            assert_eq!(reply.unwrap(), [0, 0, 0, 0]);
        }
        Command::NumDevices => assert_eq!(reply.unwrap(), 1u32.to_le_bytes()),
        Command::GetDriverInfo => {
            let r = reply.unwrap();
            assert_eq!(r.len(), DriverInfoReply::SIZE);
            let d = DriverInfoReply::decode(r).unwrap();
            assert_eq!((d.status, d.major, d.minor, d.build), (0, 17, 9, 14));
            assert_eq!(d.version, "3DxWinCore Driver");
        }
        Command::GetDeviceInfo => {
            let r = reply.unwrap();
            assert_eq!(r.len(), DeviceInfoReply::SIZE);
            let d = DeviceInfoReply::decode(r).unwrap();
            assert_eq!(d.dev_type, 0xC62B, "{name}");
            assert_eq!((d.num_buttons, d.num_degrees), (15, 6));
            assert_eq!(d.firmware, "4.37");
        }
        Command::GetDeviceName => {
            let r = reply.unwrap();
            assert_eq!(r.len(), 132);
            assert_eq!(&r[..4], [0, 0, 0, 0]);
            // The stock server leaves uninitialised bytes after the NUL.
            assert!(r[4..].starts_with(b"SpaceMouse Pro\0"));
        }
        Command::Open => {
            let req = OpenRequest::decode(cmd, data, w).unwrap();
            assert_eq!(req.encode(w), data, "{name}: OPEN re-encode");
            assert_eq!(req.target, OpenTarget::Device(ANY_DEVICE));
            let rep = OpenReply::decode(reply.unwrap(), w).unwrap();
            assert_eq!(rep.status, 0);
            assert_eq!(rep.dev_id, ANY_DEVICE);
            assert_eq!(rep.encode(w), reply.unwrap());
            seen.opens.push(req);
        }
        Command::SyncGet => {
            let (_, body) = split_handle(data, w).unwrap();
            let p = SyncPacket::decode(body).unwrap();
            assert_eq!(p.opcode, Opcode::Get);
            // siappdll pads get requests up to its reply-buffer size.
            let n = p.encode().len();
            assert_eq!(p.encode(), body[..n]);
            assert!(body[n..].iter().all(|&b| b == 0));
            match SyncReply::decode(reply.unwrap()).unwrap() {
                SyncReply::Ok(r) => {
                    assert_eq!(r.item, p.item);
                    // The stock server echoes opcode 3, not 2.
                    assert_eq!(r.opcode, Opcode::Set);
                    assert_eq!(SyncReply::Ok(r).encode(), reply.unwrap());
                }
                other => panic!("{name}: sync get failed: {other:?}"),
            }
            seen.sync_gets += 1;
        }
        Command::SyncSet => {
            let (_, body) = split_handle(data, w).unwrap();
            let p = SyncPacket::decode(body).unwrap();
            assert_eq!(p.encode(), body);
        }
        Command::Close => assert_eq!(data.len(), 8),
        _ => {}
    }
}

#[test]
fn trace_3dxtest_motion() {
    let s = check("3dxtest-motion", b"3DxTest.exe");
    assert_eq!(s.opens.len(), 1);
    assert_eq!(s.opens[0].app_name, "3DxTest");
    let motion = s
        .events
        .iter()
        .filter(|e| matches!(e, Event::Spw(m) if m.kind == kind::MOTION))
        .count();
    assert!(motion >= 150);
    assert!(
        s.events
            .iter()
            .any(|e| matches!(e, Event::Spw(z) if z.kind == kind::ZERO))
    );
}

#[test]
fn trace_3dxtest_buttons() {
    let s = check("3dxtest-buttons", b"3DxTest.exe");
    // Press/release pairs in the order the owner pressed them:
    // Menu, Fit, T, R, F, Roll, 1, 2, 3, 4 (Alt/Shift/Ctrl send nothing).
    let pressed: Vec<u32> = s
        .events
        .iter()
        .filter_map(|e| match e {
            Event::Cmd {
                pressed: 1,
                function,
            } => Some(*function),
            _ => None,
        })
        .collect();
    assert_eq!(pressed, [1, 2, 3, 5, 6, 9, 13, 14, 15, 16]);
}

#[test]
fn trace_actions_sample() {
    let s = check("actions-sample", b"actions_settings_sample.exe");
    assert_eq!(s.opens[0].app_name, "Action Interface");
    assert!(s.sync_gets > 0);
    // No V3DCMD hints in its OPEN: buttons arrive as classic button events.
    assert!(s.opens[0].hints.is_empty());
    assert!(
        s.events
            .iter()
            .any(|e| matches!(e, Event::Spw(b) if b.kind == kind::BUTTON))
    );
}

#[test]
fn trace_viewer() {
    let s = check("viewer", b"3DxViewer10.exe");
    assert_eq!(s.opens[0].app_name, "3DxViewer10");
    let ids: Vec<&str> = s
        .events
        .iter()
        .filter_map(|e| match e {
            Event::App {
                pressed: 1,
                action_id,
            } => Some(action_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        ids,
        [
            "ID_MENU_OPEN",
            "ID_MENU_CLOSE",
            "ID_MENU_OPTIONS",
            "ID_MENU_SCREENSHOT"
        ]
    );
}

fn pressed_functions(s: &Seen) -> Vec<u32> {
    s.events
        .iter()
        .filter_map(|e| match e {
            Event::Cmd {
                pressed: 1,
                function,
            } => Some(*function),
            _ => None,
        })
        .collect()
}

fn pressed_actions(s: &Seen) -> Vec<&str> {
    s.events
        .iter()
        .filter_map(|e| match e {
            Event::App {
                pressed: 1,
                action_id,
            } => Some(action_id.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn trace_fusion() {
    // Fusion (Autodesk webdeploy build, NuBase10.dll) over SpaceWare.
    let s = check("fusion", b"Fusion360.exe");
    assert_eq!(s.opens.len(), 1);
    assert_eq!(s.opens[0].app_name, "Fusion 360");
    // Fit, T, R, F, Roll as V3DCMDs; keys 1–4 as Fusion command IDs.
    assert_eq!(pressed_functions(&s), [2, 3, 5, 6, 9]);
    assert_eq!(
        pressed_actions(&s),
        [
            "Extrude",
            "Revolve",
            "FusionHoleCommand",
            "PatternRectangular"
        ]
    );
}

#[test]
fn trace_nlserver_onshape() {
    // The x86 browser bridge serving Onshape: one SpaceWare connection per
    // web page, named after the page's controller ("Onshape").
    // x86 process: under WOW64 its siappdll still sends 8-byte H (spec §3).
    let s = check_w("nlserver-onshape", b"3dxnlserver.exe", HandleWidth::Eight);
    assert_eq!(s.opens.len(), 1);
    assert_eq!(s.opens[0].app_name, "Onshape");
    // Fit, T, R, F, Roll as V3DCMDs; keys 1–3 as Onshape command IDs, which
    // the bridge forwards to the page as commands.activeCommand.
    // (V3DCMD 5 was pressed three times in this session.)
    assert_eq!(pressed_functions(&s), [2, 3, 5, 5, 5, 6, 9]);
    assert_eq!(pressed_actions(&s), ["newSketch", "extrude", "cPlane"]);
    // One burst of zero events re-posted the previous notification's seq.
    assert_eq!(s.reposted_zero, 21);
}

#[test]
fn trace_kicad() {
    // KiCad 10 uses NavLib; the stock TDxNavLib opens one SpaceWare
    // connection per navigation instance, named by NlCreate's appname.
    let s = check("kicad", b"pcbnew.exe");
    let names: Vec<_> = s.opens.iter().map(|o| o.app_name.as_str()).collect();
    assert_eq!(names, ["KiCAD PCB", "KiCAD 3D", "KiCAD 3D"]);
    assert_eq!(
        pressed_actions(&s),
        [
            "pcbnew.InteractiveRouter.SingleTrack",
            "pcbnew.InteractiveDrawing.via",
            "common.Interactive.search",
            "common.Control.show3DViewer",
        ]
    );
    // Fit, T, R, F and Roll as V3DCMDs, in both the PCB editor and the
    // 3D viewer (Roll three times).
    let mut f = pressed_functions(&s);
    f.sort_unstable();
    f.dedup();
    assert_eq!(f, [2, 3, 5, 6, 9]);
}

#[test]
fn trace_tdxinput() {
    // The stock TDxInput COM server, driven by bins/tdxinput/examples/
    // tdxclient.rs. Creating Device opens an unnamed connection; Connect
    // after LoadPreferences(name) opens one named after the preferences. It was
    // recorded when Tidy3DMouse was called RustMouse.
    let s = check("tdxinput", b"tdxclient.exe");
    let names: Vec<_> = s.opens.iter().map(|o| o.app_name.as_str()).collect();
    assert_eq!(names, ["", "RustMouse TDxInput client"]);
    // No V3DCMD hints: buttons arrive as classic button events. Pressed
    // bits, in the order pressed: Menu (31), R (5), T (3), Roll (9), F (6).
    let pressed: Vec<u32> = s
        .events
        .iter()
        .filter_map(|e| match e {
            Event::Spw(b) if b.kind == kind::BUTTON && b.buttons[2] != 0 => {
                Some(b.buttons[2].trailing_zeros())
            }
            _ => None,
        })
        .collect();
    assert_eq!(pressed, [31, 5, 3, 9, 6]);
    assert!(pressed_functions(&s).is_empty());
}
