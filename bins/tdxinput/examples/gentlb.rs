//! Writes our TDxInput type library to a file: `gentlb <out.tlb> [x86|x86_64]`.
//! The input for tlbimp, and for comparing with the stock one (`tlbdump`).

#[cfg(not(windows))]
fn main() {
    eprintln!("gentlb: Windows only");
}

#[cfg(windows)]
fn main() -> windows::core::Result<()> {
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
    let mut args = std::env::args().skip(1);
    let out = args.next().expect("usage: gentlb <out.tlb> [arch]");
    let arch = args.next().unwrap_or_else(|| "x86_64".into());
    // SAFETY: called once on this thread before any COM use.
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    TDxInput::typelib::build(TDxInput::typelib::syskind(&arch), out.as_ref(), true)?;
    Ok(())
}
