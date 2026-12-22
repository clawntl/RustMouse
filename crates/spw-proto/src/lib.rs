//! SpaceWare IPC wire protocol: shared-memory layout, commands, events.
//!
//! This is the private protocol between `siappdll.dll` and the 3DxWare
//! server (`UdTrans\s80trans.dll` inside `3DxService.exe`). The full
//! description, with provenance for every value, is `docs/spec/spaceware-ipc.md`.
//!
//! Provenance: decoded from siappdll x64 4.3.26171.3006
//! (SHA-256 `f15edf12…d362`), siappdll x86 4.3.26171.3006 (`5028c91f…3c5b`)
//! and s80trans.dll 3.10.26171.3006 (`056e9d6e…3f72`), 3DxWare 10.9.14.
//!
//! The crate is pure data: no Windows API, no `unsafe`. The server and the
//! client DLLs map the shared memory themselves and use these codecs on the
//! bytes.

#![forbid(unsafe_code)]

pub mod codec;
pub mod command;
pub mod event;
pub mod magellan;
pub mod magellan_rpc;
pub mod names;
pub mod ring;
pub mod sync;

pub use codec::{DecodeError, HandleWidth, Reader, Writer};
pub use command::{Command, DevPort, OpenTarget};
