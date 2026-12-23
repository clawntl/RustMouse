//! There are no Windows programs to read icons from.

use std::path::{Path, PathBuf};

pub fn of_file(_: &Path, _: i32, _: u32) -> Option<Vec<u8>> {
    None
}

pub fn registered(_: &str) -> Option<PathBuf> {
    None
}

pub enum Library {}

impl Library {
    pub fn open(_: &Path) -> Option<Self> {
        None
    }

    pub fn png(&self, _: &str) -> Option<Vec<u8>> {
        match *self {}
    }
}
