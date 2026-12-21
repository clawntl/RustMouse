//! A whole session of the DLL: the `navprobe` example loads it like an app
//! does and runs a script on our siappdll and rmservice.
#![cfg(windows)]

use std::process::Command;

use rustmouse_dllexports::built_file;

fn run(script: &str) -> Vec<String> {
    let scripts = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/scripts/");
    let out = Command::new(built_file(None, "navprobe.exe"))
        .arg(built_file(None, "TDxNavLib.dll"))
        .arg(built_file(Some("rustmouse-siappdll"), "siappdll.dll"))
        .arg(format!("{scripts}{script}"))
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let errors = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{text}\n{errors}");
    text.lines().map(str::to_owned).collect()
}

fn count(lines: &[String], start: &str) -> usize {
    lines.iter().filter(|l| l.starts_with(start)).count()
}

#[test]
fn app_timed_frames() {
    let lines = run("ortho.nav");
    let at = |l: &str| {
        lines
            .iter()
            .position(|x| x == l)
            .unwrap_or_else(|| panic!("no {l} in\n{}", lines.join("\n")))
    };
    assert!(at("set motion bool:1") < at("set motion bool:0"));
    assert_eq!(count(&lines, "set view.affine"), 5);
    // 100 counts to the right for 1/120 s in a view 40 wide.
    let first = lines.iter().find(|l| l.starts_with("set view.affine"));
    assert!(first.unwrap().contains(",-0.13333"), "{first:?}");
    assert!(lines.iter().all(|l| !l.starts_with("= ") || l == "= 0x0"));
}

/// The library's own timer, on the app's thread and on its own.
#[test]
fn own_frames() {
    for script in ["timer.nav", "threaded.nav"] {
        let lines = run(script);
        let text = lines.join("\n");
        assert!(count(&lines, "set view.affine") > 5, "{script}\n{text}");
        assert_eq!(count(&lines, "set motion bool:1"), 1, "{script}\n{text}");
        assert_eq!(count(&lines, "set motion bool:0"), 1, "{script}\n{text}");
    }
}
