//! Links the stock export names and ordinals, and the type library as
//! resource `TYPELIB 1`, built by `src/typelib.rs` (no MIDL).

#[cfg(windows)]
#[allow(unused_imports)]
#[path = "src/typelib.rs"]
mod typelib;

fn main() {
    tidy3dmouse_dllexports::link();
    println!("cargo:rerun-if-changed=src/typelib.rs");
    #[cfg(windows)]
    embed_typelib();
}

/// A `.res` file holding `data` as resource `TYPELIB 1`, language neutral.
fn res(data: &[u8]) -> Vec<u8> {
    fn wstr(out: &mut Vec<u8>, s: &str) {
        for c in s.encode_utf16().chain([0]) {
            out.extend_from_slice(&c.to_le_bytes());
        }
    }
    let mut out = Vec::new();
    // The empty entry every .res file starts with.
    out.extend_from_slice(&[
        0, 0, 0, 0, 0x20, 0, 0, 0, 0xFF, 0xFF, 0, 0, 0xFF, 0xFF, 0, 0,
    ]);
    out.extend_from_slice(&[0; 16]);
    let mut header = Vec::new();
    wstr(&mut header, "TYPELIB");
    header.extend_from_slice(&[0xFF, 0xFF, 1, 0]);
    while (header.len() + 8) % 4 != 0 {
        header.push(0);
    }
    header.extend_from_slice(&0u32.to_le_bytes()); // DataVersion
    header.extend_from_slice(&0x1030u16.to_le_bytes()); // MemoryFlags
    header.extend_from_slice(&0u16.to_le_bytes()); // LanguageId
    header.extend_from_slice(&0u32.to_le_bytes()); // Version
    header.extend_from_slice(&0u32.to_le_bytes()); // Characteristics
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&((header.len() + 8) as u32).to_le_bytes());
    out.extend_from_slice(&header);
    out.extend_from_slice(data);
    while out.len() % 4 != 0 {
        out.push(0);
    }
    out
}

#[cfg(windows)]
fn embed_typelib() {
    use std::path::Path;
    use std::process::Command;

    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

    let var = |k: &str| std::env::var(k).unwrap_or_default();
    if var("CARGO_CFG_TARGET_OS") != "windows" {
        return;
    }
    let out = Path::new(&var("OUT_DIR")).to_path_buf();
    let tlb = out.join("TDxInput.tlb");
    // SAFETY: once, on this thread, before any COM use.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    typelib::build(typelib::syskind(&var("CARGO_CFG_TARGET_ARCH")), &tlb, true)
        .expect("build the type library");
    let res_path = out.join("typelib.res");
    std::fs::write(&res_path, res(&std::fs::read(&tlb).expect("read .tlb"))).expect("write .res");
    if var("CARGO_CFG_TARGET_ENV") == "msvc" {
        // link.exe takes a .res file as an input and converts it itself.
        println!("cargo:rustc-cdylib-link-arg={}", res_path.display());
        return;
    }
    // GNU ld wants an object: windres converts.
    let obj = out.join("typelib.o");
    let target = if var("CARGO_CFG_TARGET_ARCH") == "x86" {
        "pe-i386"
    } else {
        "pe-x86-64"
    };
    let windres = std::env::var("WINDRES").unwrap_or_else(|_| "windres".into());
    let ok = Command::new(&windres)
        .args([
            "--input-format=res",
            "--output-format=coff",
            "--target",
            target,
            "-i",
        ])
        .arg(&res_path)
        .arg("-o")
        .arg(&obj)
        .status()
        .is_ok_and(|s| s.success());
    if ok {
        println!("cargo:rustc-cdylib-link-arg={}", obj.display());
    } else {
        println!(
            "cargo:warning=no {windres}: TDxInput.dll has no TYPELIB resource and builds its type library at run time"
        );
    }
}
