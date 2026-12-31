//! `%LOCALAPPDATA%\Tidy3DMouse\logs\solidworks.log`: how the add-in started.
//! No names of documents. Earlier ones stay next to it for two weeks.

use std::sync::{Mutex, Once};

/// Starts the log; the add-in works without one.
pub fn start() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let Some(Ok(file)) =
            tidy3dmouse_logs::folder().map(|f| tidy3dmouse_logs::start(&f, "solidworks"))
        else {
            return;
        };
        let _ = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_writer(Mutex::new(file))
            .try_init();
    });
}
