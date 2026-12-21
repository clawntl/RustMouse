//! RustMouse server, installed as `3DxService.exe`.
//!
//! - [`server`]: the protocol state machine (sessions, focus, motion,
//!   buttons). No Windows API, no `unsafe`; time and I/O are passed in.
//! - [`device`]: HID reader threads with hot-plug.
//! - [`win`]: kernel objects, windows and the main loop.
//!
//! The wire protocol is described in `docs/spec/spaceware-ipc.md`.

pub mod server;

#[cfg(windows)]
pub mod device;
#[cfg(windows)]
pub mod win;
