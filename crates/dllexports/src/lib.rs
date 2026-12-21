//! Exports of the drop-in DLLs under their stock names and ordinals.
//!
//! The export list of a DLL is its `exports.txt`: one `ordinal name kind`
//! line per export, where `kind` is the number of argument bytes the x86
//! `__stdcall` function pops, `cdecl`, or `data`. The lists were taken from
//! the stock x64 and x86 DLLs (names and ordinals from the export tables,
//! argument bytes from each function's `RET n`).
//!
//! The build script of a DLL calls [`link`]; its tests read the built DLL
//! back with [`read_pe`] and compare.

#![forbid(unsafe_code)]

use std::path::Path;

/// What an export is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `__stdcall` on x86, popping this many bytes.
    Stdcall(u32),
    /// `__cdecl` on x86.
    Cdecl,
    /// A variable.
    Data,
}

/// One export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Export {
    /// Stock ordinal.
    pub ordinal: u32,
    /// Stock name, undecorated on both architectures.
    pub name: String,
    /// Calling convention or data.
    pub kind: Kind,
}

/// Parses an `exports.txt`.
///
/// # Panics
/// On a malformed line; the file is part of the source.
pub fn parse(list: &str) -> Vec<Export> {
    list.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let [ordinal, name, kind] = f[..] else {
                panic!("exports.txt: {l}");
            };
            Export {
                ordinal: ordinal.parse().expect("ordinal"),
                name: name.to_owned(),
                kind: match kind {
                    "cdecl" => Kind::Cdecl,
                    "data" => Kind::Data,
                    n => Kind::Stdcall(n.parse().expect("argument bytes")),
                },
            }
        })
        .collect()
}

/// Build script entry point: gives the cdylib's exports their stock
/// ordinals. rustc already exports the `no_mangle` symbols by name.
///
/// # Panics
/// Outside a build script, or if `exports.txt` is missing.
pub fn link() {
    let var = |k: &str| std::env::var(k).unwrap_or_default();
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=exports.txt");
    if var("CARGO_CFG_TARGET_OS") != "windows" {
        return;
    }
    let list = std::fs::read_to_string(Path::new(&var("CARGO_MANIFEST_DIR")).join("exports.txt"))
        .expect("exports.txt");
    let list = parse(&list);
    if var("CARGO_CFG_TARGET_ENV") == "msvc" {
        // Undecorated even for x86 `__stdcall`: the linker finds the
        // decorated symbol, and merges the entry with rustc's own export of
        // the name. Naming the symbol would export it twice.
        for e in list {
            let data = if e.kind == Kind::Data { ",DATA" } else { "" };
            println!(
                "cargo:rustc-cdylib-link-arg=/EXPORT:{},@{}{data}",
                e.name, e.ordinal
            );
        }
    } else {
        // GNU ld takes a second .def file as an input.
        let mut def = String::from("EXPORTS\n");
        for e in list {
            let data = if e.kind == Kind::Data { " DATA" } else { "" };
            def += &format!("  {} @{}{data}\n", e.name, e.ordinal);
        }
        let path = Path::new(&var("OUT_DIR")).join("exports.def");
        std::fs::write(&path, def).expect("write .def");
        println!("cargo:rustc-cdylib-link-arg={}", path.display());
    }
}

/// The exports of the DLL built along with the calling test, by file name.
///
/// # Panics
/// If Cargo put the DLL in none of the known places.
pub fn read_built(file: &str) -> Vec<(u32, String)> {
    let image = std::fs::read(built_file(None, file)).expect("read DLL");
    read_pe(&image).expect("export table")
}

/// The newest DLL or example of that file name built along with the calling
/// test, by its own package or by one it depends on.
///
/// # Panics
/// If Cargo put the file in none of the known places.
pub fn built_file(package: Option<&str>, file: &str) -> std::path::PathBuf {
    let exe = std::env::current_exe().expect("test path");
    // `target/<profile>/deps/` and `examples/`, or in newer Cargo versions a
    // directory `target/<profile>/build/<package>/<hash>/out/` per target.
    let mut places = vec![exe.with_file_name(file)];
    places.extend(
        exe.ancestors()
            .nth(2)
            .map(|p| p.join("examples").join(file)),
    );
    if let Some(own) = exe.ancestors().nth(3) {
        let package = package.map_or(own.to_owned(), |p| own.with_file_name(p));
        let units = std::fs::read_dir(package).into_iter().flatten().flatten();
        places.extend(units.map(|u| u.path().join("out").join(file)));
    }
    let modified = |p: &std::path::PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    places
        .into_iter()
        .filter(|p| p.is_file())
        .max_by_key(modified)
        .unwrap_or_else(|| panic!("{file} is not built"))
}

/// Reads `(ordinal, name)` of every named export of a PE file.
/// `None` if it is not a well-formed PE with an export table.
pub fn read_pe(b: &[u8]) -> Option<Vec<(u32, String)>> {
    let u16_at = |o: usize| {
        b.get(o..o + 2)
            .map(|s| u16::from_le_bytes([s[0], s[1]]) as usize)
    };
    let u32_at = |o: usize| {
        b.get(o..o + 4)
            .map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]) as usize)
    };
    let pe = u32_at(0x3C)?;
    let (sections, optional_size) = (u16_at(pe + 6)?, u16_at(pe + 20)?);
    let optional = pe + 24;
    let directories = optional + if u16_at(optional)? == 0x20B { 112 } else { 96 };
    let to_offset = |rva: usize| {
        (0..sections).find_map(|i| {
            let s = optional + optional_size + 40 * i;
            let (va, raw_size, raw) = (u32_at(s + 12)?, u32_at(s + 16)?, u32_at(s + 20)?);
            (va..va + raw_size).contains(&rva).then(|| rva - va + raw)
        })
    };
    let table = to_offset(u32_at(directories)?)?;
    let (base, count) = (u32_at(table + 16)?, u32_at(table + 24)?);
    let (names, ordinals) = (
        to_offset(u32_at(table + 32)?)?,
        to_offset(u32_at(table + 36)?)?,
    );
    let mut out = (0..count)
        .map(|i| {
            let name = b.get(to_offset(u32_at(names + 4 * i)?)?..)?;
            let name = &name[..name.iter().position(|&c| c == 0)?];
            let ordinal = base + u16_at(ordinals + 2 * i)?;
            Some((
                u32::try_from(ordinal).ok()?,
                String::from_utf8_lossy(name).into_owned(),
            ))
        })
        .collect::<Option<Vec<_>>>()?;
    out.sort();
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses() {
        let l = parse("# comment\n1 A 8\n\n25 B data\n119 C cdecl\n");
        assert_eq!(l.len(), 3);
        assert_eq!(l[0].kind, Kind::Stdcall(8));
        assert_eq!((l[1].ordinal, l[1].kind), (25, Kind::Data));
        assert_eq!((l[2].name.as_str(), l[2].kind), ("C", Kind::Cdecl));
    }

    #[test]
    fn not_a_pe() {
        assert_eq!(read_pe(b"MZ"), None);
    }
}
