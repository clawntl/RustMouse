//! A whole session of the DLL: `examples/tdxclient.rs --private` loads it
//! like an app does, on our siappdll and a server in its own process with
//! a fake SpaceMouse Pro, and plays a script. The expected values follow
//! the stock library's (`tests/traces/stock.tdxclient`,
//! docs/spec/tdxinput.md).
#![cfg(windows)]

use std::process::Command;

use tidy3dmouse_dllexports::built_file;

fn run() -> Vec<String> {
    let out = Command::new(built_file(None, "tdxclient.exe"))
        .arg("--private")
        .arg(built_file(None, "TDxInput.dll"))
        .arg(built_file(Some("tidy3dmouse-siappdll"), "siappdll.dll"))
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    assert!(
        out.status.success(),
        "{text}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    // Times vary; repeats of one motion event depend on the timing.
    let mut lines: Vec<String> = text
        .lines()
        .map(|l| match l.strip_prefix("event t=") {
            Some(rest) => format!("event {}", rest.split_once(' ').map_or("", |r| r.1)),
            None => l.to_owned(),
        })
        // The sign of a zero gets lost in 32-bit builds.
        .map(|l| l.replace("=-0 ", "=0 "))
        .collect();
    lines.dedup();
    lines
}

#[test]
fn session() {
    let lines = run();
    let text = lines.join("\n");
    let expect = [
        "info revision=1.3.26171",
        "device type=50731 connected=0",
        "loadpreferences ok=true",
        // Reserved = the handle's low bits; it varies.
        "connect ok=true connected=1 type=50731",
        "keyboard keys=15 programmable=15",
        r#"key n=1 name="Menu" label="Menu""#,
        r#"key n=4 name="" label="""#,
        r#"key n=15 name="3" label="3""#,
        "sensor initial tx=0 ty=0 tz=0 tlen=0 rx=0 ry=0 rz=0 angle=0 period=16.67",
        // Z is negated.
        "inject motion [0, 0, -76, 0, 0, 0]",
        "event sensor tx=0 ty=0 tz=76 tlen=76 rx=0 ry=0 rz=0 angle=0 period=16",
        "inject motion [5, 0, 0, 0, 0, -1]",
        "event sensor tx=5 ty=0 tz=0 tlen=5 rx=0 ry=0 rz=1 angle=1 period=16",
        // One zero event for two zero inputs.
        "inject motion [0, 0, 0, 0, 0, 0]",
        "event sensor tx=0 ty=0 tz=0 tlen=0 rx=0 ry=0 rz=0 angle=0 period=16",
        "inject motion [0, 0, 0, 0, 0, 0]",
        "inject motion [0, 0, 0, 40, 30, 0]",
        // The axis is a unit vector, the angle its length.
        "event sensor tx=0 ty=0 tz=0 tlen=0 rx=0.8 ry=0.6 rz=0 angle=50 period=16",
        "event sensor tx=0 ty=0 tz=0 tlen=0 rx=0 ry=0 rz=0 angle=0 period=16",
        "inject key 3 true",
        "event keydown code=3",
        "inject key 3 false",
        "event keyup code=3",
        // Menu is classic bit 31, which the stock library also reports as
        // key 32.
        "inject key 1 true",
        "event keydown code=31",
        "event keydown code=32",
        "inject key 1 false",
        "event keyup code=31",
        "event keyup code=32",
        // An app command before WriteActions is not reported.
        "node id=act.one label=Action one",
        "writeactions ok=true",
        "image ok=true type=1 file=C:\\none.png index=2",
        "writeimages ok=true",
        "inject app act.one",
        "event action args=1,act.one",
        "event action args=0,act.one",
        "disconnect ok=true connected=0",
    ];
    let mut at = 0;
    for line in expect {
        let found = lines[at..].iter().position(|l| l == line);
        let found = found.unwrap_or_else(|| panic!("no {line:?} after line {at} in\n{text}"));
        at += found + 1;
    }
    assert!(text.contains("event devicechange reserved="), "{text}");
    // Nothing between WriteActions' set-up and the command it reports.
    let before = lines.iter().position(|l| l.starts_with("node ")).unwrap();
    assert!(
        lines[..before]
            .iter()
            .all(|l| !l.starts_with("event action")),
        "{text}"
    );
}
