//! `%LOCALAPPDATA%\RustMouse\logs\solidworks.log`: how the add-in started.
//! No names of documents.

use std::fs::{File, create_dir_all};
use std::path::Path;
use std::sync::{Mutex, Once};

/// Starts the log; the add-in works without one.
pub fn start() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let Some(base) = std::env::var_os("LOCALAPPDATA") else {
            return;
        };
        let folder = Path::new(&base).join("RustMouse").join("logs");
        let Ok(file) =
            create_dir_all(&folder).and_then(|()| File::create(folder.join("solidworks.log")))
        else {
            return;
        };
        let _ = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(Mutex::new(file))
            .try_init();
    });
}
