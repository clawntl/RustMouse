//! Device layer: HID enumeration, per-PID report decoding, hot-plug, LEDs/LCD
//!
//! - [`devices`]: known VID/PID table.
//! - [`report`]: platform-independent input-report decoder.
//! - [`vkeys`]: 3Dconnexion virtual keys and button-bit mapping.
//! - [`descriptor`]: what a report descriptor says about a device.
//! - `win` (Windows only): enumeration and shared-mode overlapped reads.
//! - `linux` (Linux only): the same through hidraw.
//!
//! Not yet implemented: hot-plug notification, LCD output formats,
//! wireless-receiver specific reports.

#![warn(missing_docs)]

pub mod descriptor;
pub mod devices;
#[cfg(target_os = "linux")]
pub mod linux;
pub mod report;
pub mod vkeys;
#[cfg(windows)]
pub mod win;

pub use devices::{Model, lookup};
pub use report::{Axes, Decoder, Event, Skip};
pub use vkeys::{VirtualKey, button_to_vkey};
