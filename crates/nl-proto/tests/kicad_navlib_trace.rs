//! Golden test: KiCad 10.0 against the stock TDxNavLib.dll (0.9.26171.3006,
//! 3DxWare 10.9.14), captured 2026-12-09 with `tools/oracle/navlibtrace.js`.
//! Every property must be in the SDK table with a compatible value type and
//! access, transactions must bracket frames, and errors must be navlib codes.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use tidy3dmouse_nl_proto::property::{ValueType, errc, errc_of, property};

#[derive(Debug)]
struct Rec {
    line: String,
    kind: String,
    f: HashMap<String, String>,
}

fn load() -> Vec<Rec> {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/traces/kicad.navlib");
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(|l| {
            let mut it = l.split(' ');
            let kind = it.next().unwrap().to_owned();
            let f = it
                .filter_map(|kv| kv.split_once('='))
                .map(|(k, v)| (k.to_owned(), v.to_owned()))
                .collect();
            Rec {
                line: l.to_owned(),
                kind,
                f,
            }
        })
        .collect()
}

/// `<type>:<payload>` → wire type, checking the payload shape.
fn value_type(v: &str) -> ValueType {
    let (name, payload) = v.split_once(':').unwrap();
    let ty = match name {
        "voidptr" => ValueType::VoidPtr,
        "bool" => ValueType::Bool,
        "long" => ValueType::Long,
        "float" => ValueType::Float,
        "double" => ValueType::Double,
        "point" => ValueType::Point,
        "vector" => ValueType::Vector,
        "matrix" => ValueType::Matrix,
        "string" => ValueType::String,
        "actionnodeex" => ValueType::ActionNodeExPtr,
        "plane" => ValueType::Plane,
        "box" => ValueType::Box,
        "frustum" => ValueType::Frustum,
        "cstr" => ValueType::Cstr,
        "imagearray" => ValueType::ImageArray,
        other => panic!("type {other}"),
    };
    if let Some(n) = ty.doubles() {
        assert_eq!(payload.split(',').count(), n, "{v}");
    }
    ty
}

fn cstr(v: &str) -> String {
    // cstr:<len>:<hex>; the length counts the NUL.
    let mut it = v.splitn(3, ':');
    assert_eq!(it.next(), Some("cstr"));
    let n: usize = it.next().unwrap().parse().unwrap();
    let hex = it.next().unwrap();
    let b: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect();
    assert_eq!(b.len(), n);
    assert_eq!(b.last(), Some(&0));
    String::from_utf8(b[..n - 1].to_vec()).unwrap()
}

#[test]
fn trace_kicad() {
    let recs = load();
    let mut apps = Vec::new();
    let mut open = BTreeSet::new();
    let mut active_sets = Vec::new();
    let mut active_commands: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut errors: BTreeMap<(String, &str), u32> = BTreeMap::new();
    let mut last_txn: HashMap<String, i64> = HashMap::new();
    let mut in_txn: HashMap<String, bool> = HashMap::new();
    let mut client_writes = BTreeSet::new();

    for r in &recs {
        let prop = r.f.get("prop").map(String::as_str);
        let decl = prop.map(|p| property(p).unwrap_or_else(|| panic!("unknown property {p}")));
        if let (Some(d), Some(v)) = (decl, r.f.get("value")) {
            let ty = value_type(v);
            // Failed gets leave the caller's (uninitialised) value; only
            // check successful ones.
            if r.f.get("ret").is_none_or(|x| x == "0" || x == "pending") {
                assert!(ty.compatible_with(d.ty), "{} carries {v}", d.name);
            }
        }
        match r.kind.as_str() {
            "start" | "note" => {}
            "create" => {
                assert_eq!(r.f["ret"], "0");
                assert!(open.insert(r.f["nh"].clone()));
                let app = r.line.split_once("app=\"").unwrap().1;
                apps.push(app.split_once('"').unwrap().0.to_owned());
                // nlCreateOptions_t {size=12, bMultiThreaded=false, options=none}:
                // column-major matrices.
                let o = &r.f["options"];
                assert_eq!(&o[..10], "0c00000000");
                assert_eq!(&o[16..], "00000000");
                // Every accessor names a known property. KiCad's C++ wrapper
                // also registers setters for read-only properties (e.g.
                // view.frustum); stock never calls them, which the
                // get/set checks below verify.
                for a in r.f["accessors"].split(',') {
                    let (name, _) = a.split_once(':').unwrap();
                    assert!(property(name).is_some(), "accessor {name}");
                }
            }
            "close" => {
                assert_eq!(r.f["ret"], "0");
                assert!(open.remove(&r.f["nh"]));
            }
            "write" | "read" => {
                assert!(open.contains(&r.f["nh"]));
                assert_eq!(r.f["ret"], "0");
                let p = prop.unwrap();
                client_writes.insert(p.to_owned());
                if p == "commands.activeSet" {
                    active_sets.push(cstr(&r.f["value"]));
                }
            }
            "get" => {
                let d = decl.unwrap();
                assert!(d.access.navlib_reads(), "navlib read {}", d.name);
                let ret: i32 = r.f["ret"].parse().unwrap();
                if ret != 0 {
                    let e = errc_of(ret).expect("navlib result code");
                    errors.insert((d.name.to_owned(), "get"), e);
                }
            }
            "set" => {
                let d = decl.unwrap();
                assert!(d.access.navlib_writes(), "navlib write {}", d.name);
                let param = &r.f["param"];
                let v = &r.f["value"];
                match d.name {
                    "transaction" => {
                        // n > 0 opens frame n (n counts up per instance), 0 closes it.
                        let n: i64 = v.strip_prefix("long:").unwrap().parse().unwrap();
                        let open_now = in_txn.entry(param.clone()).or_default();
                        if n == 0 {
                            assert!(*open_now, "close without open");
                        } else {
                            assert!(!*open_now, "nested transaction");
                            let last = last_txn.entry(param.clone()).or_default();
                            assert!(n > *last, "transaction ids increase");
                            *last = n;
                        }
                        *open_now = n != 0;
                    }
                    "commands.activeCommand" => {
                        active_commands
                            .entry(param.clone())
                            .or_default()
                            .push(cstr(v));
                    }
                    _ => {}
                }
            }
            "setret" => {
                let d = decl.unwrap();
                let e = errc_of(r.f["ret"].parse().unwrap()).expect("navlib result code");
                errors.insert((d.name.to_owned(), "set"), e);
            }
            other => panic!("record kind {other}"),
        }
    }

    assert!(open.is_empty(), "every instance closed");
    assert_eq!(apps, ["KiCAD PCB", "KiCAD 3D", "KiCAD 3D"]);
    assert_eq!(
        active_sets,
        ["PCB_DRAW_PANEL_GAL", "EDA_3D_CANVAS", "EDA_3D_CANVAS"]
    );
    // Keys 1–4 in the PCB editor: KiCad command ids, each followed by "".
    // Key 4 opened the 3D viewer; its "" came after the viewer took focus.
    let pcb: Vec<_> = active_commands
        .values()
        .next()
        .unwrap()
        .iter()
        .map(String::as_str)
        .collect();
    assert_eq!(
        pcb,
        [
            "pcbnew.InteractiveRouter.SingleTrack",
            "",
            "pcbnew.InteractiveDrawing.via",
            "",
            "common.Interactive.search",
            "",
            "common.Control.show3DViewer",
            "",
        ]
    );
    // What the client pushes with NlWriteValue.
    assert_eq!(
        client_writes.iter().map(String::as_str).collect::<Vec<_>>(),
        [
            "commands.activeSet",
            "commands.tree",
            "focus",
            "frame.timingSource",
            "images"
        ]
    );
    // How KiCad's accessors refuse.
    let e = |p: &str, op| errors.get(&(p.to_owned(), op)).copied();
    assert_eq!(e("view.target", "get"), Some(errc::NO_DATA_AVAILABLE));
    assert_eq!(e("hit.lookat", "get"), Some(errc::NO_DATA_AVAILABLE));
    assert_eq!(e("view.extents", "set"), Some(errc::ERROR));
    assert!(matches!(
        e("hit.selectionOnly", "set"),
        Some(errc::INVALID_OPERATION | errc::FUNCTION_NOT_SUPPORTED)
    ));
}
