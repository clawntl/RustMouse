//! Starting with Windows, which the owner wants as an exception from "nothing
//! resident" (2026-12-22): most applications never start the server themselves.
//! The user can switch it off (`manual_start` in the settings).
//!
//! Only an installed RustMouse starts with Windows, not one in a build folder.

use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

use windows_registry::{CURRENT_USER, LOCAL_MACHINE};

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "RustMouse";
/// The name that applications look for.
const INSTALLED: &str = "3DxService.exe";

fn own_folder() -> Option<PathBuf> {
    Some(std::env::current_exe().ok()?.parent()?.to_owned())
}

/// Whether this program is the installed RustMouse: where applications look
/// for the server.
pub fn installed() -> bool {
    let home = LOCAL_MACHINE.open(r"SOFTWARE\3Dconnexion\3DxWare");
    let home = home.and_then(|k| k.get_string("Home Directory"));
    home.is_ok_and(|home| own_folder().is_some_and(|own| is_same(&own, &home)))
}

fn is_same(own: &Path, home: &str) -> bool {
    let own = own.to_string_lossy();
    !home.is_empty() && own.eq_ignore_ascii_case(home.trim_end_matches('\\'))
}

fn command(folder: &Path) -> String {
    format!("\"{}\" --stay", folder.join(INSTALLED).display())
}

/// Has the installed server start with Windows for this user, or not.
pub fn set(on: bool) {
    let Some(folder) = own_folder().filter(|_| installed()) else {
        return;
    };
    let command = command(&folder);
    let result = CURRENT_USER.create(RUN).and_then(|key| {
        let there = key.get_string(NAME).ok();
        match (on, there) {
            (true, Some(there)) if there == command => Ok(()),
            (true, _) => key.set_string(NAME, &command),
            (false, Some(_)) => key.remove_value(NAME),
            (false, None) => Ok(()),
        }
    });
    if let Err(e) = result {
        tracing::error!(%e, on, "the start with Windows is not changed");
    }
}

/// The server next to this program, installed or in a build folder.
fn server() -> Option<PathBuf> {
    let folder = own_folder()?;
    let mut names = [INSTALLED, "rmservice.exe"].iter().map(|n| folder.join(n));
    names.find(|f| f.is_file())
}

/// Starts it with these options, without a console window. A second server ends
/// at once.
pub fn run_server(args: &[&str]) -> std::io::Result<Child> {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let server = server().ok_or(std::io::ErrorKind::NotFound)?;
    Command::new(server)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
}

/// Whether web pages can use the device: `ca.crt` is the last file that
/// `nlserver` writes when it is set up.
pub fn web_is_set_up() -> bool {
    let folder = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    folder.is_some_and(|f| f.join(r"RustMouse\web\ca.crt").is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_installed_one() {
        // These tests are not, so nothing they do changes the registry.
        assert!(!installed());
        let own = Path::new(r"C:\Program Files\RustMouse");
        assert!(is_same(own, r"c:\program files\rustmouse\"));
        assert!(!is_same(own, r"C:\Program Files\3Dconnexion\3DxWare\") && !is_same(own, ""));
        let expected = r#""C:\Program Files\RustMouse\3DxService.exe" --stay"#;
        assert_eq!(command(own), expected);
    }
}
