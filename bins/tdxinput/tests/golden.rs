//! Our library against what the stock TDxInput.dll 1.3.26171.3006 gives:
//! its type library (`tests/typelib/`, dumped with `examples/tlbdump.rs`)
//! and the interfaces each object answers (`tests/qi/stock.txt`, from
//! `examples/qiprobe.rs`).
#![cfg(windows)]

use std::path::Path;
use std::process::Command;

use tidy3dmouse_dllexports::built_file;

fn golden(path: &str) -> Vec<String> {
    let file = format!("{}/tests/{path}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(file)
        .unwrap()
        .lines()
        .filter(|l| !l.starts_with('#'))
        .map(str::to_owned)
        .collect()
}

fn same(ours: &[String], stock: &[String]) {
    for (i, (a, b)) in ours.iter().zip(stock).enumerate() {
        assert_eq!(a, b, "line {}", i + 1);
    }
    assert_eq!(ours.len(), stock.len());
}

/// `examples/tlbdump.rs` on `file`. Each dump runs in a process of its
/// own: oleaut32 caches a loaded library by its LIBID for the process, so
/// a second library with the same LIBID would read as the first.
fn dump(file: &Path) -> Vec<String> {
    let out = Command::new(built_file(None, "tlbdump.exe"))
        .arg(file)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{text}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    text.lines().map(str::to_owned).collect()
}

/// Compares type library dumps. The stock ones are from a 64-bit process,
/// and oleaut32 gives sizes and offsets in the reader's pointers. A 32-bit
/// process leaves those out; the 64-bit one compares them, for the
/// libraries of both platforms.
fn same_library(ours: &[String], stock: &[String]) {
    if cfg!(target_pointer_width = "64") {
        return same(ours, stock);
    }
    let sized = |word: &&str| {
        ["align=", "size=", "vtbl="]
            .iter()
            .any(|n| word.starts_with(n))
    };
    let strip = |lines: &[String]| -> Vec<String> {
        let strip = |l: &String| {
            l.split(' ')
                .filter(|w| !sized(w))
                .collect::<Vec<_>>()
                .join(" ")
        };
        lines.iter().map(strip).collect()
    };
    same(&strip(ours), &strip(stock));
}

/// The library `typelib::build` writes (`examples/gentlb.rs`), for both
/// platforms.
#[test]
fn typelib_built() {
    for arch in ["x86_64", "x86"] {
        let file = std::env::temp_dir().join(format!("rmtlb-{}-{arch}.tlb", std::process::id()));
        let status = Command::new(built_file(None, "gentlb.exe"))
            .arg(&file)
            .arg(arch)
            .status()
            .unwrap();
        assert!(status.success());
        let ours = dump(&file);
        let _ = std::fs::remove_file(&file);
        same_library(&ours, &golden(&format!("typelib/{arch}.txt")));
    }
}

/// The library the DLL carries as resource 1.
#[test]
fn typelib_embedded() {
    let dll = built_file(None, "TDxInput.dll");
    let ours = dump(&dll);
    let arch = if cfg!(target_pointer_width = "64") {
        "x86_64"
    } else {
        "x86"
    };
    same_library(&ours, &golden(&format!("typelib/{arch}.txt")));
}

#[test]
fn interfaces() {
    let out = Command::new(built_file(None, "qiprobe.exe"))
        .arg(built_file(None, "TDxInput.dll"))
        .arg(built_file(Some("tidy3dmouse-siappdll"), "siappdll.dll"))
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        out.status.success(),
        "{text}\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let ours: Vec<String> = text.lines().map(str::to_owned).collect();
    same(&ours, &golden("qi/stock.txt"));
}
