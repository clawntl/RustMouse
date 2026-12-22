//! RustMouse server, installed as `3DxService.exe`.
//!
//! Started on demand by the first client and exits when idle. Options, for
//! development: `--stay` (never exit when idle). The installer uses `--quit`,
//! which ends the running server.
//!
//! Logs to `%LOCALAPPDATA%\RustMouse\logs\rmservice.log`, at `info` unless
//! `RUSTMOUSE_LOG` names another level (`off`, `error`, `warn`, `info`,
//! `debug`, `trace`).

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
    let service = match Service::new(options) {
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
        std::process::abort();
    }));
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
