//! The device where there is no `siappdll.dll`: whoever has it, the program
//! in the user's session, says here how to reach it.

use std::sync::{Arc, OnceLock};

pub use tidy3dmouse_siapp::{Action, Event, Image, ImageSource};

/// Gets the events of a connection. It returns at once.
pub type Events = Arc<dyn Fn(Event) + Send + Sync>;

/// Makes connections.
pub trait Hub: Send + Sync {
    /// Opens a connection for the app `name`. Dropping it closes it.
    fn open(&self, name: &str, events: Events) -> Option<Box<dyn Device>>;
}

/// A connection: what `siappdll` does on Windows, under the same names.
/// Nothing here may wait for whoever handles events.
pub trait Device: Send + Sync {
    /// Takes the device for this connection, or gives it back.
    fn grab(&self, on: bool);
    /// Publishes the app's commands: a list of sets.
    fn publish_actions(&self, sets: &[Action]);
    /// Publishes their icons.
    fn publish_images(&self, images: &[Image]);
    /// Makes a set of commands the current one.
    fn activate_set(&self, set: &str);
    /// Changes a setting. [`Event::Settings`] follows.
    fn set_value(&self, name: &str, value: &str);
    /// A setting, if it was ever set.
    fn value(&self, name: &str) -> Option<String>;
}

static HUB: OnceLock<Box<dyn Hub>> = OnceLock::new();

/// Sets who has the device, once.
pub fn set_hub(hub: Box<dyn Hub>) {
    let _ = HUB.set(hub);
}

pub(crate) fn open(name: &str, events: Events) -> Option<Box<dyn Device>> {
    HUB.get()?.open(name, events)
}
