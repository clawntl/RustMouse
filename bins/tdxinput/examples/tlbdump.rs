//! Prints a type library in a stable text form, one line per fact, so two
//! libraries can be compared with `diff`.
//!
//! Usage: `tlbdump <file>`: a .tlb, or a DLL with the library as resource 1.
//! Loading uses `REGKIND_NONE`, so nothing is registered and no code of the
//! file runs.

#[cfg(not(windows))]
fn main() {
    eprintln!("tlbdump: Windows only");
}

#[cfg(windows)]
fn main() -> windows_core::Result<()> {
    let path = std::env::args().nth(1).expect("usage: tlbdump <file>");
    for line in TDxInput::tlbdump::dump(&path)? {
        println!("{line}");
    }
    Ok(())
}
