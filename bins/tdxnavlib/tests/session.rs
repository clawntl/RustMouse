//! A whole session of the DLL: the `navprobe` example loads it like an app
//! does and runs a script on our siappdll and rmservice.
#![cfg(windows)]

use std::process::Command;

use tidy3dmouse_dllexports::built_file;

fn run(script: &str) -> Vec<String> {
    let scripts = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/scripts/");
    let out = Command::new(built_file(None, "navprobe.exe"))
        .arg(built_file(None, "TDxNavLib.dll"))
        .arg(built_file(Some("tidy3dmouse-siappdll"), "siappdll.dll"))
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

/// Commands, images and settings go through siappdll's files.
#[test]
fn commands_and_settings() {
    let lines = run("commands.nav");
    let text = lines.join("\n");
    let files: Vec<&String> = lines.iter().filter(|l| l.starts_with("file ")).collect();
    // Twice three files, and none once the instance is closed.
    assert_eq!(files.len(), 6, "{text}");
    assert!(files[0].contains("<ID>MAIN</ID>") && files[0].contains("<AppCmdID>ID_B</AppCmdID>"));
    assert!(files[1].contains("<File>icons.dll</File><Index>3</Index>"));
    let has = |i: usize, name: &str, value: &str| {
        let s = format!("<Setting ID=\"{name}\"><Value>{value}</Value>");
        assert!(files[i].contains(&s), "no {s} in {}", files[i]);
    };
    has(2, "ActionSet", "MAIN");
    has(2, "MotionModel", "Examine");
    has(2, "LockSketchPlane", "true");
    has(2, "LockHorizon", "false");
    has(5, "LockHorizon", "true");
    has(5, "MotionModel", "FreeCamera");
    assert_eq!(
        count(&lines, "set commands.activeCommand cstr:\"ID_A\""),
        1,
        "{text}"
    );
    assert!(count(&lines, "set settings.changed") > 1, "{text}");
    // The free camera moves right; then the cap is switched off.
    let moves: Vec<&String> = lines
        .iter()
        .filter(|l| l.starts_with("set view.affine"))
        .collect();
    assert_eq!(moves.len(), 1, "{text}");
    assert!(moves[0].contains(",0.0622"), "{}", moves[0]);
}
