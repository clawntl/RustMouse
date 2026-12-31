//! Drop-in `TDxNavLib.dll`: the Navigation Library's C API over
//! `tidy3dmouse-navlib`.
//!
//! Exported names, ordinals and calling conventions are the stock DLL's
//! (`exports.txt`; all `__cdecl`). Provenance for behaviour is TDxNavLib x64
//! 0.9.26171.3006 (SHA-256 `5f8361f7…5c40`), 3DxWare 10.9.14, observed with
//! `examples/navprobe.rs`. `docs/spec/navlib.md` describes the API.
//!
//! On other systems there is no C API, as there is no program that would use
//! it: only [`Navigation`], for the browser bridge, over a [`device::Hub`].

// The output file name must match the stock DLL, so the crate name is not
// snake case, and neither are the exports.
#![allow(non_snake_case)]

mod config;
#[cfg(not(windows))]
pub mod device;
#[cfg(windows)]
mod exports;
#[cfg(windows)]
mod ffi;
mod instance;
mod navigation;
mod siapp;
#[cfg_attr(not(windows), path = "thread.rs")]
mod window;

#[cfg(windows)]
pub use exports::*;
#[cfg(windows)]
pub use ffi::{CAccessor, CValue, CreateOptions};
pub use instance::Client;
pub use navigation::{Navigation, find_property};
#[cfg(windows)]
pub use tidy3dmouse_capi::Ptr;

/// Properties that only the library sets.
fn library_only(name: &str) -> bool {
    matches!(
        name,
        "events.keyPress"
            | "events.keyRelease"
            | "transaction"
            | "pivot.visible"
            | "device.present"
            | "settings"
    )
}
