//! Tidy3DMouse's add-in for SolidWorks: the 3D mouse moves its views, drawings
//! and parts, and its keys run commands (docs/spec/solidworks.md).
//!
//! It is an in-process COM class that SolidWorks finds through its registry
//! key for add-ins. The device comes through siappdll (`tidy3dmouse-siapp`), and
//! SolidWorks is used through its automation interface.
// The file name is SolidWorks' way of naming things, not Rust's.
#![allow(non_snake_case)]
#![warn(missing_docs)]

pub mod math;

#[cfg(windows)]
#[doc(hidden)]
pub mod addin;
#[cfg(windows)]
#[doc(hidden)]
pub mod com;
#[cfg(windows)]
mod commands;
#[cfg(windows)]
mod log;
#[cfg(windows)]
mod marker;
#[cfg(windows)]
mod model;
#[cfg(windows)]
mod object;
#[cfg(windows)]
#[doc(hidden)]
pub use object::{Object, from_numbers, from_objects, numbers};
