//! Tidy3DMouse's server for Linux, in place of spacenavd.
//!
//! - [`proto`]: the messages on the socket.
//! - [`config`]: the settings, in spacenavd's format.
//! - [`server`]: devices and clients. No I/O; time is passed in.
//! - `client` (Linux only): the other end, for the settings window.
//! - `linux` (Linux only): the socket, the devices and the loop.
//!
//! Described in `docs/spec/spnav.md`.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

#[cfg(target_os = "linux")]
pub mod client;
pub mod config;
#[cfg(target_os = "linux")]
pub mod linux;
pub mod proto;
pub mod server;
