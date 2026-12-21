//! Drop-in `siappdll.dll`: the SiApp client API over the SpaceWare IPC.
//!
//! Exported names, ordinals and x86 calling conventions are the stock DLL's
//! (`exports.txt`). Provenance for behaviour is siappdll x64 4.3.26171.3006
//! (SHA-256 `f15edf12…d362`), 3DxWare 10.9.14; addresses in the comments
//! refer to it. `docs/spec/siappdll.md` describes the client side.
//!
//! The `SiAppCmd*` / `SiAppCfg*` functions, `SiMessageBox` and `GetFactory`
//! are Phase 6 and report "unsupported" until then.

#![cfg(windows)]
// The exports keep their stock names.
#![allow(non_snake_case, non_upper_case_globals)]

mod client;
mod events;
mod exports;
mod hints;
mod ipc;
mod poll;
mod registry;
mod sync;
mod types;

use rustmouse_capi::wide;

pub use exports::*;
pub use sync::exports::*;
pub use types::{Handler, Handlers, OpenData, Ptr, SiGetEventData, SiSpwEvent};

/// Makes the DLL talk to a server under a kernel object prefix of its own
/// (`rmservice::win::Options::prefix`). For tests; not exported.
#[doc(hidden)]
pub fn set_prefix(prefix: &str) {
    client::lock().prefix = prefix.to_owned();
}
