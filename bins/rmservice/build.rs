//! Gives the program its icon, which the tray and the Task Manager show. The
//! drawing is `packaging/tidy3dmouse.svg`.

fn main() {
    const ICON: &str = "../../packaging/tidy3dmouse.ico";
    println!("cargo:rerun-if-changed={ICON}");
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        let done = winresource::WindowsResource::new().set_icon(ICON).compile();
        if let Err(e) = done {
            // Checks work without the tools of Windows' SDK; releases need them.
            let release = std::env::var("PROFILE").is_ok_and(|p| p == "release");
            assert!(!release, "the program has no icon: {e}");
            println!("cargo:warning=the program has no icon: {e}");
        }
    }
}
