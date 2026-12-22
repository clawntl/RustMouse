//! RustMouse server, installed as `3DxService.exe`.
//!
//! It serves applications, web pages (`nlserver`), and shows an icon next to
//! the clock. Once installed it starts with Windows, unless the user has
//! switched that off: then the first client starts it, and it ends when idle.
//!
//! - `--stay`: never ends when idle.
//! - `--quit`: ends the running server, for the installer.
//! - `--set-up-web`: makes the certificate for web pages and has the user's
//!   browsers trust it. Windows asks.
//! - `--remove-web`: undoes that.
//! - `--remove`: the same, and it no longer starts with Windows, for the
//!   uninstaller.
//!
//! Logs to `%LOCALAPPDATA%\RustMouse\logs\rmservice.log`, at `info` unless
//! `RUSTMOUSE_LOG` names another level (`off`, `error`, `warn`, `info`,
//! `debug`, `trace`).

// Without a console window when it starts with Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
fn init_log() {
    use tracing_subscriber::filter::LevelFilter;

    let level = std::env::var("RUSTMOUSE_LOG")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(LevelFilter::INFO);
    let Some(base) = std::env::var_os("LOCALAPPDATA") else {
        return;
    };
    let dir = std::path::Path::new(&base).join("RustMouse").join("logs");
    // The server must work without a log.
    let Ok(file) = std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::File::create(dir.join("rmservice.log")))
    else {
        return;
    };
    tracing_subscriber::fmt()
        .with_max_level(level)
        .with_ansi(false)
        .with_writer(std::sync::Mutex::new(file))
        .init();
}

/// The browser bridge, which only the 64-bit server has.
#[cfg(all(windows, target_arch = "x86_64"))]
use nlserver::host as web;

#[cfg(all(windows, not(target_arch = "x86_64")))]
mod web {
    pub fn start() -> std::io::Result<()> {
        Ok(())
    }
    pub fn set_up() -> Result<(), &'static str> {
        Err("only the 64-bit server serves web pages")
    }
    pub fn remove() -> Result<(), &'static str> {
        Ok(())
    }
    pub fn is_bridge_thread() -> bool {
        false
    }
}

/// The exit code for something done at once.
#[cfg(windows)]
fn done<E: std::fmt::Display>(result: Result<(), E>) -> std::process::ExitCode {
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("rmservice: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(windows)]
fn main() -> std::process::ExitCode {
    use rmservice::win::{Error, Options, Service};
    use std::process::ExitCode;
    use std::time::Duration;

    let mut options = Options {
        rpc: Some(rustmouse_spw_proto::magellan_rpc::ENDPOINT.into()),
        settings: rmservice::settings::path(),
        bridge: Some(rmservice::bridge::PORT),
        ..Options::default()
    };
    for arg in std::env::args().skip(1) {
        match arg.as_str() {
            "--stay" => options.idle_exit = None,
            "--set-up-web" => return done(web::set_up()),
            "--remove-web" => return done(web::remove()),
            "--remove" => {
                rmservice::startup::set(false);
                return done(web::remove());
            }
            "--quit" => {
                return match rmservice::win::quit(&options.prefix, Duration::from_secs(10)) {
                    true => ExitCode::SUCCESS,
                    false => ExitCode::FAILURE,
                };
            }
            other => {
                eprintln!("rmservice: unknown option {other}");
                return ExitCode::FAILURE;
            }
        }
    }
    // Before the log is opened: a second instance must not truncate it.
    let mut service = match Service::new(options) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("rmservice: {e}");
            return match e {
                Error::AlreadyRunning => ExitCode::from(2),
                Error::Os(..) => ExitCode::FAILURE,
            };
        }
    };
    init_log();
    // A server missing one of its threads would only look alive. Clients
    // start a new one if it goes.
    let print = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        tracing::error!("{info}");
        print(info);
        // The bridge ends alone, and starts again.
        if !web::is_bridge_thread() {
            std::process::abort();
        }
    }));
    service.show_tray();
    if let Err(e) = web::start() {
        tracing::error!(%e, "no browser bridge");
    }
    match service.run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!(%e, "server failed");
            eprintln!("rmservice: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("rmservice runs on Windows only");
}
