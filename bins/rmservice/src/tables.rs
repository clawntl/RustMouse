//! Lists of commands that are built in, one file for each application
//! (`commands/*.tsv`, which say where they come from), and the shortcuts that
//! are offered by name.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::profile::{KeyStroke, LINUX};
use crate::shortcut;

/// A line of a list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    /// The button bank it belongs to, "" if to all.
    pub bank: &'static str,
    pub id: &'static str,
    pub label: &'static str,
    /// The name of its icon ([`crate::icons`]), or "".
    pub icon: &'static str,
    /// What to type for it, or "" if the application gets the ID.
    pub keys: &'static str,
}

/// Shortcuts of the desktop, and those most applications have.
pub const EVERYWHERE: &str = if LINUX {
    include_str!("commands/linux.tsv")
} else {
    include_str!("commands/windows.tsv")
};
const KICAD: &str = if LINUX {
    include_str!("commands/kicad-linux.tsv")
} else {
    include_str!("commands/kicad.tsv")
};
const FREECAD: &str = include_str!("commands/freecad.tsv");
const BLENDER: &str = include_str!("commands/blender.tsv");
const ORCASLICER: &str = include_str!("commands/orcaslicer.tsv");
const SOLIDCRAFT: &str = include_str!("commands/solidcraft.tsv");

/// The list of an application, by the title of its profile.
pub fn of(title: &str) -> impl Iterator<Item = Entry> {
    entries(match title {
        "Onshape" => include_str!("commands/onshape.tsv"),
        "SolidWorks" => include_str!("commands/solidworks.tsv"),
        "KiCad" => KICAD,
        "FreeCAD" => FREECAD,
        "Blender" => BLENDER,
        "Fusion" => include_str!("commands/fusion.tsv"),
        "OrcaSlicer" => ORCASLICER,
        "SolidCraft" => SOLIDCRAFT,
        _ => "",
    })
}

/// The lines of a list.
pub fn entries(list: &'static str) -> impl Iterator<Item = Entry> {
    let lines = list.lines().filter(|l| !l.starts_with('#'));
    lines.filter_map(|line| {
        let mut parts = line.split('\t');
        Some(Entry {
            bank: parts.next()?,
            id: parts.next()?,
            label: parts.next()?,
            icon: parts.next().unwrap_or(""),
            keys: parts.next().unwrap_or(""),
        })
    })
}

/// What to type for a command that is a shortcut with a name.
pub fn keys(id: &str) -> Option<&'static [KeyStroke]> {
    static ALL: OnceLock<HashMap<&str, Vec<KeyStroke>>> = OnceLock::new();
    let all = ALL.get_or_init(|| {
        let more: &[&str] = if LINUX {
            &[KICAD, FREECAD, BLENDER]
        } else {
            &[]
        };
        let typed = [EVERYWHERE, ORCASLICER, SOLIDCRAFT]
            .into_iter()
            .chain(more.iter().copied())
            .flat_map(entries);
        typed
            .filter_map(|e| Some((e.id, shortcut::parse(e.keys)?)))
            .collect()
    });
    all.get(id).map(Vec::as_slice)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::drawings;
    use crate::profile::PROFILES;

    #[test]
    fn lists_make_sense() {
        let lists = PROFILES.iter().map(|p| (p.title, of(p.title).collect()));
        let everywhere = ("", entries(EVERYWHERE).collect::<Vec<_>>());
        for (title, list) in lists.chain([everywhere]) {
            assert!(list.len() > 30, "{title}");
            for (i, e) in list.iter().enumerate() {
                assert!(!e.id.is_empty() && !e.label.is_empty(), "{title}: {e:?}");
                let same = |o: &Entry| (o.bank, o.id) == (e.bank, e.id);
                assert!(!list[..i].iter().any(same), "{title}: {e:?} twice");
                assert_eq!(e.keys.is_empty(), keys(e.id).is_none(), "{e:?}");
                match e.icon.split_once(':') {
                    Some(("own", name)) => assert!(drawings::named(name).is_some(), "{e:?}"),
                    Some(("app", _)) => {}
                    _ => assert_eq!(e.icon, "", "{title}: {e:?}"),
                }
                // A bank the profile knows, or none.
                let profile = PROFILES.iter().find(|p| p.title == title);
                let known = |p: &crate::profile::Profile| p.banks.iter().any(|b| b.0 == e.bank);
                assert!(e.bank.is_empty() || profile.is_some_and(known), "{e:?}");
            }
        }
    }
}
