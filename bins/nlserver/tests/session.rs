//! A web page's whole session ([`page`]) on our bridge, siappdll and rmservice,
//! all in this process.
#![cfg(windows)]

mod page;

use std::path::PathBuf;
use std::sync::mpsc::channel;

use rmservice::win::{InputSender, Service};
use tidy3dmouse_dllexports::built_file;

/// rmservice in this process, under a name prefix, with a fake device; and
/// our siappdll, loaded so that the bridge finds it.
fn device_server(prefix: &str) -> InputSender {
    let options = rmservice::win::Options {
        prefix: prefix.to_owned(),
        stock_message: true,
        idle_exit: None,
        hid: false,
        foreground: None,
        settings: None,
        bridge: None,
        rpc: None,
    };
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        let service = Service::new(options).unwrap();
        tx.send(service.sender()).unwrap();
        service.run().unwrap();
    });
    let input = rx.recv().unwrap();
    input.send(page::device());
    let dll = built_file(Some("tidy3dmouse-siappdll"), "siappdll.dll");
    let dll = tidy3dmouse_capi::wide(dll.to_str().unwrap());
    // SAFETY: a NUL-terminated path of our own DLL.
    let dll = unsafe { windows_sys::Win32::System::LibraryLoader::LoadLibraryW(dll.as_ptr()) };
    assert!(!dll.is_null());
    input
}

#[test]
fn onshape_session() {
    let folder: PathBuf = std::env::temp_dir().join(format!("rmnl-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    // SAFETY: the only test here, and no other thread runs yet.
    unsafe {
        std::env::set_var(
            "TIDY3DMOUSE_PREFIX",
            format!("rmnl-{}-", std::process::id()),
        );
        // The settings of the real Onshape stay out of it.
        std::env::set_var("APPDATA", &folder);
    }
    let prefix = std::env::var("TIDY3DMOUSE_PREFIX").unwrap();
    let input = device_server(&prefix);
    page::session(&folder, &|i| {
        input.send(i);
    });
    std::fs::remove_dir_all(&folder).unwrap();
}
