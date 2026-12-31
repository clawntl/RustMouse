//! Browser bridge wire protocol: what web apps such as Onshape speak to
//! `3DxNLServer.exe`, the stock bridge the Tidy3DMouse `nlserver` replaces.
//!
//! Layers (full description: `docs/spec/nlproxy.md`):
//! 1. [`discovery`]: `GET https://127.51.68.120:8181/3dconnexion/nlproxy`
//!    returns the WebSocket port.
//! 2. [`wamp`]: WAMP **v1** JSON messages over WSS (subprotocol `wamp`).
//! 3. [`navlib`]: the 3Dconnexion RPC layer on top. The page creates a
//!    controller with `3dx_rpc:create`, pushes state with `3dx_rpc:update`,
//!    and the server calls back into the page (`self:read` / `self:update`
//!    of NavLib properties) through EVENTs on the controller's topic.
//!
//! Provenance: 3DxNLServer 1.5.25282.21893 (x86), SHA-256
//! `a771eb6633c5b271661b7cd1efe80ce8e01b5482bd933ea8aac8d2aabc8b7493`
//! (3DxWare 10.9.14), strings and a capture of Onshape taken with
//! `tools/oracle/nltrace.js` on 2026-12-09.
//!
//! [`property`] holds the NavLib property vocabulary that both the bridge and
//! the C API (`TDxNavLib.dll`) use.
//!
//! Pure data: no sockets, no TLS, no `unsafe`.

#![forbid(unsafe_code)]

pub mod discovery;
pub mod navlib;
pub mod property;
pub mod wamp;

/// Why a message could not be decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeError(pub String);

impl std::fmt::Display for DecodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for DecodeError {}

pub(crate) fn err<T>(msg: impl Into<String>) -> Result<T, DecodeError> {
    Err(DecodeError(msg.into()))
}
