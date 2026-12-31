//! Browser bridge: lets web 3D apps such as Onshape use the device.
//!
//! Replaces `3DxNLServer.exe` 1.5.25282.21893 (SHA-256 `a771eb66…7493`,
//! 3DxWare 10.9.14); the protocol is in `docs/spec/nlproxy.md`. A page finds
//! the bridge over HTTPS ([`server`]), opens a WebSocket and creates a
//! controller ([`session`]). Behind each controller is a navigation instance
//! of our TDxNavLib, whose app is the page ([`page`]). Tidy3DMouse's server runs
//! the bridge on a thread of its own ([`host`]).

pub mod cert;
mod convert;
pub mod host;
mod page;
pub mod server;
mod session;
#[cfg_attr(not(windows), path = "trust/linux.rs")]
pub mod trust;
