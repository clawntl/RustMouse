//! Tidy3DMouse's server for Linux. systemd starts it when a program connects to
//! `/run/spnav.sock`, and it ends when nobody has used it for a while.

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    use std::process::ExitCode;
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        // systemd's journal has the time.
        .without_time()
        .with_ansi(false)
        .init();
    match start() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!("{e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(target_os = "linux")]
fn start() -> Result<(), String> {
    use std::os::unix::net::UnixListener;
    use std::time::Duration;

    use tidy3dmouse_spnavd::linux::{Options, run};

    const HELP: &str = "\
Tidy3DMouse's server for 3D mice. Usually systemd starts it.

--socket <path>   make this socket, instead of using systemd's
--idle <seconds>  end after this time without programs that use it
--settings <file> keep the settings here
--sys <folder>    look for devices here, instead of in /sys/class/hidraw
--dev <folder>    and open them here, instead of in /dev
--version         say which version this is";

    let mut options = Options::default();
    let mut socket = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == "--help" || arg == "--version" {
            let version = concat!("tidy3dmouse-spnavd ", env!("CARGO_PKG_VERSION"));
            println!("{}", if arg == "--help" { HELP } else { version });
            return Ok(());
        }
        let value = args.next().ok_or(format!("{arg}: see --help"))?;
        match &*arg {
            "--socket" => socket = Some(value),
            "--idle" => {
                let seconds = value.parse().map_err(|_| "--idle needs a number")?;
                options.idle = Some(Duration::from_secs(seconds));
            }
            "--settings" => options.files.own = value.into(),
            "--sys" => options.places.class = value.into(),
            "--dev" => options.places.dev = value.into(),
            _ => return Err(format!("{arg}: see --help")),
        }
    }
    let listener = match socket {
        Some(path) => UnixListener::bind(&path).map_err(|e| format!("{path}: {e}"))?,
        None => listenfd::ListenFd::from_env()
            .take_unix_listener(0)
            .map_err(|e| e.to_string())?
            .ok_or("there is no socket from systemd: see --help")?,
    };
    run(listener, options).map_err(|e| e.to_string())
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("This program is for Linux.");
}
