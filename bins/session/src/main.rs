//! Tidy3DMouse's program in the user's session on Linux (see the library).
//!
//! - `--at-sign-in`: ends at once if the user does not want it to start then.
//! - `--quit`: ends the one that runs.
//! - `--set-up-web`: makes the certificate for web pages and has the user's
//!   browsers trust it. The settings window asks the user first.
//! - `--remove-web`: undoes that.
//! - `--sys <folder>`, `--dev <folder>`: where the devices are, for tests.
//!
//! It logs to its standard error, which desktops give to the journal, at
//! `info` unless `TIDY3DMOUSE_LOG` names another level.

#[cfg(target_os = "linux")]
fn main() -> std::process::ExitCode {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("tidy3dmouse-session is only for Linux");
}

#[cfg(target_os = "linux")]
mod linux {
    use std::fs::File;
    use std::io::{self, Read, Seek, Write};
    use std::path::PathBuf;
    use std::process::ExitCode;
    use std::time::Duration;

    use nlserver::host as web;
    use rmservice::input::Input;
    use rmservice::settings::{self, Settings};
    use rustix::fs::{FlockOperation, flock};
    use rustix::process::{Pid, Signal, kill_process};
    use signal_hook::consts::{SIGHUP, SIGINT, SIGTERM};
    use tidy3dmouse_session::service::{Options, Service};
    use tracing_subscriber::filter::LevelFilter;

    /// The file that says who runs. Whoever does has it locked.
    fn open_lock() -> io::Result<File> {
        let folder = std::env::var_os("XDG_RUNTIME_DIR");
        let folder = folder.ok_or_else(|| io::Error::other("no XDG_RUNTIME_DIR"))?;
        File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(PathBuf::from(folder).join("tidy3dmouse-session.pid"))
    }

    fn take(file: &File) -> bool {
        flock(file, FlockOperation::NonBlockingLockExclusive).is_ok()
    }

    /// Ends the one that runs, and waits for that.
    fn quit() -> io::Result<()> {
        let mut file = open_lock()?;
        for _ in 0..100 {
            if take(&file) {
                return Ok(());
            }
            let mut text = String::new();
            file.rewind()?;
            file.read_to_string(&mut text)?;
            if let Some(pid) = text.trim().parse().ok().and_then(Pid::from_raw) {
                kill_process(pid, Signal::TERM)?;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Err(io::Error::other("it does not end"))
    }

    fn done<E: std::fmt::Display>(result: Result<(), E>) -> ExitCode {
        match result {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("tidy3dmouse-session: {e}");
                ExitCode::FAILURE
            }
        }
    }

    pub fn main() -> ExitCode {
        let level = std::env::var("TIDY3DMOUSE_LOG").ok();
        let level = level.and_then(|v| v.parse().ok());
        tracing_subscriber::fmt()
            .with_max_level(level.unwrap_or(LevelFilter::INFO))
            .with_ansi(false)
            .without_time()
            .with_writer(io::stderr)
            .init();
        let mut options = Options::default();
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--at-sign-in" => {
                    let settings = settings::path().map(|p| Settings::load(&p));
                    if settings.is_some_and(|s| s.is_ok_and(|s| s.manual_start)) {
                        return ExitCode::SUCCESS;
                    }
                }
                "--quit" => return done(quit()),
                "--set-up-web" => return done(web::set_up()),
                "--remove-web" => return done(web::remove()),
                "--sys" | "--dev" => {
                    let Some(folder) = args.next() else {
                        return done(Err(format!("{arg} needs a folder")));
                    };
                    let places = options.places.get_or_insert_default();
                    match arg.as_str() {
                        "--sys" => places.class = folder.into(),
                        _ => places.dev = folder.into(),
                    }
                }
                other => {
                    eprintln!("tidy3dmouse-session: unknown option {other}");
                    return ExitCode::FAILURE;
                }
            }
        }
        let mut lock = match open_lock() {
            Ok(file) => file,
            Err(e) => return done(Err(e)),
        };
        if !take(&lock) {
            eprintln!("tidy3dmouse-session: it runs already");
            return ExitCode::from(2);
        }
        let written = lock
            .set_len(0)
            .and_then(|()| write!(lock, "{}", std::process::id()));
        if let Err(e) = written {
            return done(Err(e));
        }

        // One that misses a thread would only look alive.
        let print = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            print(info);
            if !web::is_bridge_thread() {
                std::process::abort();
            }
        }));
        let service = Service::new(options);
        let news = service.sender();
        let signals = signal_hook::iterator::Signals::new([SIGTERM, SIGINT, SIGHUP]);
        match signals {
            Ok(mut signals) => {
                std::thread::spawn(move || {
                    for _ in signals.forever() {
                        let _ = news.send(Input::Quit.into());
                    }
                });
            }
            Err(e) => return done(Err(e)),
        }
        if let Err(e) = web::start() {
            tracing::error!(%e, "no browser bridge");
        }
        service.run();
        ExitCode::SUCCESS
    }
}
