//! Removes 3DxWare completely, before Tidy3DMouse is installed: first with
//! 3Dconnexion's own uninstallers, then what those leave behind.
//!
//! - Without options it lists what it finds, and changes nothing.
//! - `--remove` removes it. `--settings` with it also deletes the settings of
//!   all users.
//!
//! The exit code is 0 if everything is gone, 3 if the rest goes when Windows
//! starts the next time, 1 if something stayed, and 2 for a wrong option or
//! without an administrator's rights. Tidy3DMouse's installer (`remover` in
//! `tidy.toml`) relies on that. What it did is in
//! `tidy3dmouse-remove-3dxware.log` in the folder for temporary files.
//!
//! What 3DxWare installs was read from an installed 10.9.14 (build 26171), see
//! docs/FINDINGS.md §7.1.

#[cfg(windows)]
mod remove;
#[cfg(windows)]
mod scan;
#[cfg(windows)]
mod sys;

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use std::process::ExitCode;

    let (mut remove, mut settings) = (false, false);
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--remove" => remove = true,
            "--settings" => settings = true,
            other => {
                eprintln!("remove3dx: unknown option {other}");
                return ExitCode::from(2);
            }
        }
    }
    if !remove {
        for item in scan::all() {
            let kept = if item.is_settings() {
                " (settings)"
            } else {
                ""
            };
            println!("{item}{kept}");
        }
        return ExitCode::SUCCESS;
    }
    if !sys::is_admin() {
        eprintln!("remove3dx: needs an administrator's rights");
        return ExitCode::from(2);
    }
    ExitCode::from(remove::all(settings))
}

#[cfg(not(windows))]
fn main() {
    eprintln!("remove3dx runs on Windows only");
}
