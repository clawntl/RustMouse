//! What comes in from the devices, menus and bridges.

use tidy3dmouse_hid::{Axes, VirtualKey};

use crate::server::Device;

/// Input from the device layer to the server loop.
#[derive(Debug, Clone)]
pub enum Input {
    /// A device arrived.
    Added(Device),
    /// The device with this path went away.
    Removed(String),
    /// New axis values, HID frame.
    Motion(Axes),
    /// A key changed.
    Button(VirtualKey, bool),
    /// The radial menu with this number closed, with the chosen item.
    Menu(u32, Option<usize>),
    /// SolidCraft connected or went away.
    Bridge(crate::bridge::News),
    /// An event for the client that has the device, made by an action.
    Event(tidy3dmouse_spw_proto::event::Event),
    /// The user has chosen Quit.
    Quit,
}
