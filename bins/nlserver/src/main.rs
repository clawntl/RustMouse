//! The browser bridge (`3DxNLServer.exe` in 3DxWare).
//!
//! - `nlserver`: serves web pages; exits after 10 minutes without one.
//! - `nlserver --stay`: the same, but never exits.
//! - `nlserver --setup`: once, before the first use: makes the bridge's
//!   certificate and has the user's browsers trust it (Windows asks).
//! - `nlserver --remove`: undoes `--setup` (Windows asks).
//! - `nlserver --quit`: ends the bridge that is running, for the installer.
//!
//! Logs to `%LOCALAPPDATA%\RustMouse\logs\nlserver.log`, at `info` unless
//! `RUSTMOUSE_LOG` names another level.

#[cfg(windows)]
use std::process::ExitCode;

#[cfg(windows)]
type Error = Box<dyn std::error::Error + Send + Sync>;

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
    // The bridge must work without a log.
    let Ok(file) = std::fs::create_dir_all(&dir)
        .and_then(|()| std::fs::File::create(dir.join("nlserver.log")))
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
fn remove(folder: &std::path::Path) -> Result<(), Error> {
    use nlserver::cert::Identity;

    if let Ok(old) = Identity::load(folder) {
        nlserver::trust::remove(&old.ca()?)?;
    }
    Ok(Identity::delete(folder)?)
}

#[cfg(windows)]
fn setup(folder: &std::path::Path) -> Result<(), Error> {
    use nlserver::cert::Identity;

    // Leave no old authority behind.
    remove(folder)?;
    let new = Identity::generate(nlserver::server::stock_address())?;
    // First the file: without it, nobody could remove the authority again.
    new.save(folder)?;
    if let Err(e) = nlserver::trust::add(&new.ca()?) {
        Identity::delete(folder)?;
        return Err(e.into());
    }
    Ok(())
}

#[cfg(windows)]
fn serve(folder: &std::path::Path, stay: bool) -> Result<(), Error> {
    use nlserver::server::{Options, Server};

    let identity = nlserver::cert::Identity::load(folder)
        .map_err(|e| format!("no certificate ({e}); run `nlserver --setup` once"))?;
    let mut options = Options::new(identity.server_config()?);
    if stay {
        options.idle_exit = None;
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let quit = nlserver::quit::Quit::new()?;
    runtime.block_on(async {
        let server = Server::bind(options)
            .await
            .map_err(|e| format!("cannot listen; is another bridge running? ({e})"))?;
        // Not before: a second bridge must not truncate the log.
        init_log();
        tracing::info!("listening");
        println!("nlserver: ready");
        tokio::select! {
            done = server.run() => done?,
            () = quit.asked() => tracing::info!("told to quit"),
        }
        Ok(())
    })
}

#[cfg(windows)]
fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let Some(folder) = nlserver::cert::folder() else {
        eprintln!("nlserver: no LOCALAPPDATA");
        return ExitCode::FAILURE;
    };
    let done = match args[..] {
        [] => serve(&folder, false),
        ["--stay"] => serve(&folder, true),
        ["--quit"] => match nlserver::quit::quit(std::time::Duration::from_secs(10)) {
            true => Ok(()),
            false => Err("the bridge does not end".into()),
        },
        ["--setup"] => setup(&folder)
            .inspect(|()| println!("nlserver: set up; restart any browser that is open")),
        ["--remove"] => remove(&folder).inspect(|()| println!("nlserver: removed")),
        _ => Err("usage: nlserver [--stay | --setup | --remove | --quit]".into()),
    };
    match done {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            tracing::error!(%e, "failed");
            eprintln!("nlserver: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("nlserver: Windows only");
}
