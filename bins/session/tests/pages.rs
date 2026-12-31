//! A web page's whole session on the bridge and on this program's server, all
//! in this process.
#![cfg(target_os = "linux")]

#[path = "../../nlserver/tests/page/mod.rs"]
mod page;

use tidy3dmouse_session::service::{Options, Service};

#[test]
fn onshape_session() {
    let folder = std::env::temp_dir().join(format!("rmpages-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    // SAFETY: the only test here, and no other thread runs yet.
    unsafe {
        // The user's own files stay out of it.
        for name in ["XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_RUNTIME_DIR"] {
            std::env::set_var(name, &folder);
        }
    }
    let service = Service::new(Options {
        places: None,
        settings: None,
        bridge: None,
        desktop: false,
        driver: false,
    });
    let input = service.sender();
    std::thread::spawn(move || service.run());
    let send = |i: rmservice::input::Input| input.send(i.into()).unwrap();
    send(page::device());
    page::session(&folder, &send);
    std::fs::remove_dir_all(&folder).unwrap();
}
