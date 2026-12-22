//! The library for Rust programs: what the C exports do, without C. The
//! browser bridge (`bins/nlserver`) uses it, as the stock bridge uses
//! `TDxNavLib.dll`.

use std::sync::Arc;

use rustmouse_navlib::Value;
use rustmouse_nl_proto::property::Property;
use rustmouse_siapp::{Action, Image};

use crate::ffi;
use crate::instance::{self, Client, Instance, Setup};

/// Looks up a property the library knows.
pub fn find_property(name: &str) -> Option<&'static Property> {
    ffi::find(name.as_bytes())
}

/// A navigation instance. Dropping it ends it.
pub struct Navigation(Arc<Instance>);

impl Navigation {
    /// Creates an instance for a view of the app `name`. Its calls to
    /// `client` come from a thread of the library's own, or from inside
    /// [`Self::write`].
    pub fn create(name: &str, client: Box<dyn Client>) -> Option<Self> {
        let handle = Instance::create(Setup {
            name: name.to_owned(),
            client,
            multithreaded: true,
            row_major: false,
            nonqueued: false,
        })?;
        instance::get(handle).map(Self)
    }

    /// Tells the library a property's value. False for properties it does
    /// not know or takes from nobody.
    pub fn write(&self, name: &str, value: Value) -> bool {
        match find_property(name) {
            Some(p) if !crate::library_only(p.name) => {
                self.0.written(p, value);
                true
            }
            _ => false,
        }
    }

    /// `commands.tree`: the commands the user can put on buttons.
    pub fn publish_actions(&self, sets: &[Action]) {
        self.0.publish_sets(sets);
    }

    /// `images`: the commands' icons.
    pub fn publish_images(&self, images: &[Image]) {
        self.0.publish_icons(images);
    }
}

impl Drop for Navigation {
    fn drop(&mut self) {
        self.0.close();
    }
}
