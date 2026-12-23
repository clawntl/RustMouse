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

/// Where an application is installed: its program, with its folders around it.
pub fn installed(title: &str) -> Option<PathBuf> {
    let profile = crate::profile::PROFILES.iter().find(|p| p.title == title)?;
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut folders: Vec<PathBuf> = std::env::split_paths(&path).collect();
    folders.extend(["/usr/bin", "/usr/local/bin"].map(PathBuf::from));
    if title == "KiCad" {
        folders.push("/var/lib/flatpak/app/org.kicad.KiCad/current/active/files/bin".into());
    }
    let programs = folders
        .iter()
        .flat_map(|f| profile.names.iter().map(move |n| f.join(n)));
    let found = programs.into_iter().find(|p| p.is_file())?;
    // Its other files are where a link points to.
    Some(found.canonicalize().unwrap_or(found))
}
