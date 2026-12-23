//! RustMouse server, installed as `3DxService.exe`.
//!
//! - [`server`]: the protocol state machine (sessions, focus, motion,
//!   buttons). No Windows API, no `unsafe`; time and I/O are passed in.
//! - [`commands`]: the commands of applications, for the settings window.
//! - [`device`]: HID reader threads with hot-plug.
//! - [`icons`]: icons for the radial menus, from the applications.
//! - [`input`]: what comes in from devices, menus and bridges.
//! - [`magellan`]: the hidden window for Magellan apps.
//! - [`profile`]: what the keys do in each application.
//! - [`rpc`]: the RPC endpoint CATIA finds that window with.
//! - [`settings`]: the user's changes to that, and speeds.
//! - [`bridge`]: SolidCraft's connection.
//! - [`shortcut`]: keyboard shortcuts as text.
//! - [`startup`]: starting with Windows.
//! - [`tray`]: the icon next to the clock.
//! - [`win`]: kernel objects, windows and the main loop.
//!
//! The wire protocols are described in `docs/spec/spaceware-ipc.md` and
//! `docs/spec/magellan.md`.

pub mod bridge;
pub mod commands;
#[cfg(windows)]
pub mod device;
pub mod drawings;
pub mod icons;
pub mod input;
#[cfg(windows)]
pub mod magellan;
pub mod profile;
#[cfg(windows)]
pub mod rpc;
pub mod server;
pub mod settings;
pub mod shortcut;
#[cfg(windows)]
pub mod startup;
pub mod tables;
#[cfg(windows)]
pub mod tray;
#[cfg(windows)]
pub mod win;
