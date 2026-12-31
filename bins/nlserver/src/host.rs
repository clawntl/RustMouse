//! Runs the bridge inside Tidy3DMouse's server, and sets it up.
//!
//! It serves pages once the user has set it up, which makes its certificate.
//! Whatever goes wrong in it stays in it: applications do not notice.

use std::fs;
use std::path::Path;
use std::thread::{self, JoinHandle};
use std::time::{Duration, SystemTime};

use crate::cert::{self, Identity};
use crate::server::{Options, Server, stock_address};
use crate::trust;

type Error = Box<dyn std::error::Error + Send + Sync>;

/// How often it looks whether the user has set it up, or again.
const LOOK: Duration = Duration::from_secs(2);
/// Before the next try after an error, such as another bridge on the ports.
const AGAIN: Duration = Duration::from_secs(30);

/// The names of the threads of the bridge. A panic in one of them ends a page
/// or the bridge, which starts again, and is no reason to end the server.
const THREADS: [&str; 4] = ["web bridge", "page", "NavLib", "NavLib timer"];

/// Whether this thread belongs to the bridge.
pub fn is_bridge_thread() -> bool {
    thread::current()
        .name()
        .is_some_and(|n| THREADS.contains(&n))
}

/// Starts the bridge. It ends with the process.
pub fn start() -> std::io::Result<()> {
    let Some(folder) = cert::folder() else {
        return Ok(());
    };
    let work = move || {
        let mut told = String::new();
        loop {
            let folder = folder.clone();
            // A new thread each time, so that a panic ends only that.
            let bridge = thread::Builder::new()
                .name(THREADS[0].into())
                .spawn(move || serve(&folder));
            let result = bridge.map(JoinHandle::join);
            let problem = match result {
                Ok(Ok(Ok(()))) => {
                    told.clear();
                    continue;
                }
                Ok(Ok(Err(e))) => e.to_string(),
                Ok(Err(_)) => "it panicked".into(),
                Err(e) => e.to_string(),
            };
            // Not every half minute the same.
            if problem != told {
                tracing::error!(problem, "the browser bridge does not run");
                told = problem;
            }
            thread::sleep(AGAIN);
        }
    };
    thread::Builder::new()
        .name("web bridge starter".into())
        .spawn(work)?;
    Ok(())
}

/// When the bridge was set up.
fn set_up_at(folder: &Path) -> Option<SystemTime> {
    fs::metadata(folder.join(cert::CA)).ok()?.modified().ok()
}

/// Waits until the bridge is set up, and serves pages until that changes.
fn serve(folder: &Path) -> Result<(), Error> {
    let at = loop {
        if let Some(at) = set_up_at(folder) {
            break at;
        }
        thread::sleep(LOOK);
    };
    let mut options = Options::new(Identity::load(folder)?.server_config()?);
    options.idle_exit = None;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    runtime.block_on(async {
        let server = Server::bind(options).await?;
        tracing::info!("the browser bridge listens");
        let changed = async {
            while set_up_at(folder) == Some(at) {
                tokio::time::sleep(LOOK).await;
            }
        };
        tokio::select! {
            done = server.run() => done?,
            () = changed => tracing::info!("the browser bridge was set up again or removed"),
        }
        Ok(())
    })
}

/// Makes the bridge's certificate and has the user's browsers trust it.
/// Windows asks the user; elsewhere the user must have agreed before.
pub fn set_up() -> Result<(), Error> {
    let folder = cert::folder().ok_or("no folder for its files")?;
    // Leave no old authority behind.
    remove()?;
    let new = Identity::generate(stock_address())?;
    // First the file: without it, nobody could remove the authority again.
    new.save(&folder)?;
    if let Err(e) = trust::add(&new.ca()?) {
        Identity::delete(&folder)?;
        return Err(e.into());
    }
    Ok(())
}

/// Undoes [`set_up`]. Windows asks the user, if there is something to undo.
pub fn remove() -> Result<(), Error> {
    let folder = cert::folder().ok_or("no folder for its files")?;
    if let Ok(old) = Identity::load(&folder) {
        trust::remove(&old.ca()?)?;
    }
    Ok(Identity::delete(&folder)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_ends_when_the_certificate_goes() {
        let folder = std::env::temp_dir().join(format!("tidy3dmouse-host-{}", std::process::id()));
        assert_eq!(set_up_at(&folder), None);
        Identity::generate(stock_address())
            .unwrap()
            .save(&folder)
            .unwrap();
        assert!(set_up_at(&folder).is_some());
        Identity::delete(&folder).unwrap();
        assert_eq!(set_up_at(&folder), None);
        fs::remove_dir(&folder).unwrap();
        assert!(!is_bridge_thread());
        let bridge = thread::Builder::new().name("page".into());
        assert!(bridge.spawn(is_bridge_thread).unwrap().join().unwrap());
    }
}
