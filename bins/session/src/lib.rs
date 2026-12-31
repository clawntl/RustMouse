//! Tidy3DMouse's program in the user's session on Linux.
//!
//! The driver (`tidy3dmouse-spnavd`) is a service of the system, which must not
//! see the user's windows or type on the keyboard. This program does what
//! belongs to the user, with the same server as on Windows
//! (`rmservice::server`):
//!
//! - [`front`]: which application is in front.
//! - [`typing`]: keys, text and clicks for it.
//! - [`service`]: what the device's keys do, the radial menus, SolidCraft's
//!   connection, and what the driver is told.
//! - [`pages`]: the device for web pages (`nlserver`).
//! - [`magellan`]: programs that use the older protocol over X11.
//! - [`tray`]: the icon in the panel.
//! - [`devices`]: reads the devices.
//!
//! It starts when the user signs in, unless the settings say no, and Quit
//! ends it. `docs/spec/spnav.md` §4 describes how it works with the driver.

#![cfg(target_os = "linux")]

pub mod devices;
pub mod front;
pub mod magellan;
pub mod pages;
pub mod service;
pub mod tray;
pub mod typing;
