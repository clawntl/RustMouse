//! The commands of applications, for the settings window to choose from.

use std::path::{Path, PathBuf};

use tidy3dmouse_appext::{DIRECTORY, Element};

use crate::profile::{Action, LINUX, PROFILES, Profile};
use crate::tables;

/// A command of an application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub id: String,
    pub label: String,
    /// The button bank it belongs to, "" if to all.
    pub bank: String,
}

impl Command {
    fn from(e: tables::Entry, bank: &str) -> Self {
        Self {
            id: e.id.into(),
            label: e.label.into(),
            bank: bank.into(),
        }
    }
}

/// The commands of an application that are known here: what it gave when it
/// was last connected, and the built-in list.
pub fn known(profile: &Profile) -> Vec<Command> {
    let mut all = sent_file(profile, "commands")
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|text| sent(&text))
        .unwrap_or_default();
    let mut add = |e: tables::Entry, bank: &str| {
        let same = |c: &Command| c.id == e.id && (c.bank == bank || c.bank.is_empty());
        if !all.iter().any(same) {
            all.push(Command::from(e, bank));
        }
    };
    for e in tables::of(profile.title) {
        add(e, e.bank);
    }
    // The profile has some in banks whose list does not.
    for (bank, keys) in profile.banks {
        for (_, action) in *keys {
            let of_menu = match action {
                Action::Menu(menu) => menu.items,
                _ => &[],
            };
            for action in of_menu.iter().map(|i| &i.1).chain([action]) {
                if let Action::Command(id) = action
                    && let Some(e) = tables::of(profile.title).find(|e| e.id == *id)
                {
                    add(e, bank);
                }
            }
        }
    }
    all.sort_by_key(|c| c.label.to_lowercase());
    all
}

/// Shortcuts with a name, for every application.
pub fn everywhere() -> Vec<Command> {
    let all = tables::entries(tables::EVERYWHERE);
    all.map(|e| Command::from(e, "")).collect()
}

/// The commands in the text of a commands file.
fn sent(text: &str) -> Option<Vec<Command>> {
    fn collect(e: &Element, bank: &str, out: &mut Vec<Command>) {
        for c in &e.children {
            if let Some(id) = c.value("AppCmdID") {
                // Onshape's page puts the bank in front of some ids, or of
                // all, and accepts them without.
                let plain = id.strip_prefix(bank).and_then(|i| i.strip_prefix('-'));
                out.push(Command {
                    id: plain.unwrap_or(id).into(),
                    label: c.value("Name").unwrap_or(id).into(),
                    bank: bank.into(),
                });
            } else {
                collect(c, bank, out);
            }
        }
    }
    let document = Element::parse(text)?;
    let mut out = Vec::new();
    for set in &document.get("AppCommands")?.children {
        collect(set, set.value("ID").unwrap_or(""), &mut out);
    }
    Some(out)
}

/// The program that has the bridge for web pages.
pub const SERVER: &str = if LINUX {
    "tidy3dmouse-session"
} else {
    "3DxService.exe"
};

/// The user's folder for what programs keep on this computer.
pub fn data_folder() -> Option<PathBuf> {
    let set = |name| {
        let value = std::env::var_os(name).map(PathBuf::from);
        value.filter(|v| v.is_absolute())
    };
    if cfg!(windows) {
        return set("LOCALAPPDATA");
    }
    set("XDG_DATA_HOME").or_else(|| Some(set("HOME")?.join(".local/share")))
}

/// Where applications leave their files.
pub fn files_folder() -> Option<PathBuf> {
    if LINUX {
        return Some(tidy3dmouse_logs::local_folder()?.join("ext"));
    }
    Some(data_folder()?.join(DIRECTORY))
}

/// The newest file of a kind (`commands`, `images`) that an application left
/// (`docs/spec/spaceware-ipc.md` §8), or else what was kept of it.
pub fn sent_file(profile: &Profile, kind: &str) -> Option<PathBuf> {
    let kept = || kept_file(profile, kind).filter(|f| f.exists());
    left_file(profile, kind).or_else(kept)
}

/// The files are there only while the application is connected.
fn left_file(profile: &Profile, kind: &str) -> Option<PathBuf> {
    let folder = files_folder()?;
    let end = format!(".{kind}.xml");
    let mut files: Vec<_> = std::fs::read_dir(folder)
        .ok()?
        .flatten()
        .filter(|f| f.file_name().to_string_lossy().ends_with(&end))
        .collect();
    files.sort_by_key(|f| std::cmp::Reverse(f.metadata().and_then(|m| m.modified()).ok()));
    files.into_iter().map(|f| f.path()).find(|path| {
        let head = head(path).unwrap_or_default().to_ascii_lowercase();
        let exe = |name: &str| {
            // Pages connect through the bridge, in the installed server.
            let name = if name == "Onshape" { SERVER } else { name };
            let name = name.to_ascii_lowercase();
            head.contains(&format!("<executablename>{name}<"))
        };
        profile.names.iter().any(|n| exe(n))
    })
}

fn kept_file(profile: &Profile, kind: &str) -> Option<PathBuf> {
    let folder = tidy3dmouse_logs::local_folder()?.join("sent");
    Some(folder.join(format!("{}.{kind}.xml", profile.title)))
}

/// Keeps copies of what applications left, so that their commands and icons
/// can be chosen while they do not run.
pub fn keep() {
    for profile in PROFILES {
        for kind in ["commands", "images"] {
            let Some((from, to)) = left_file(profile, kind).zip(kept_file(profile, kind)) else {
                continue;
            };
            let time = |f: &Path| f.metadata().and_then(|m| m.modified()).ok();
            // The copy has the time of its original.
            if time(&from) <= time(&to) {
                continue;
            }
            if let Err(e) = copy(&from, &to) {
                tracing::warn!(%e, from = %from.display(), "not kept");
            }
        }
    }
}

/// Nobody sees half a copy, and half a file is not copied.
fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to.parent().unwrap_or(to))?;
    let new = to.with_extension("new");
    std::fs::copy(from, &new)?;
    if Element::parse(&std::fs::read_to_string(&new)?).is_none() {
        return std::fs::remove_file(&new);
    }
    std::fs::rename(&new, to)
}

/// The start of a file, where it says what it is.
fn head(path: &Path) -> std::io::Result<String> {
    use std::io::Read;

    let mut head = Vec::new();
    std::fs::File::open(path)?
        .take(600)
        .read_to_end(&mut head)?;
    Ok(String::from_utf8_lossy(&head).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_an_application_sent() {
        let text = r#"<?xml version="1.0"?><AppCommandsExt><AppInfo/><AppCommands>
            <ActionSet><ID>Sketch</ID><Name>Sketch</Name><Category><ID>c</ID><Name>Commands</Name>
            <ButtonAction><AppCmdID>Sketch-LINE</AppCmdID><Name>Line</Name></ButtonAction>
            <ButtonAction><AppCmdID>TRIM</AppCmdID><Name>Trim</Name></ButtonAction>
            </Category></ActionSet></AppCommands></AppCommandsExt>"#;
        let found: Vec<_> = sent(text)
            .unwrap()
            .into_iter()
            .map(|c| (c.id, c.label, c.bank))
            .collect();
        let line = |id: &str, label: &str| (id.into(), label.into(), "Sketch".into());
        assert_eq!(found, [line("LINE", "Line"), line("TRIM", "Trim")]);
    }

    /// Whatever the keys and menus of a profile do can be chosen, too.
    #[test]
    fn profiles_use_known_commands() {
        for profile in PROFILES {
            let known = known(profile);
            for (bank, keys) in profile.banks {
                for (_, action) in *keys {
                    let items = match action {
                        Action::Menu(menu) => menu.items,
                        _ => &[],
                    };
                    for action in items.iter().map(|i| &i.1).chain([action]) {
                        let Action::Command(id) = action else {
                            continue;
                        };
                        let here = |c: &Command| c.bank == *bank || c.bank.is_empty();
                        let everywhere = tables::keys(id).is_some();
                        let found = known.iter().any(|c| c.id == *id && here(c));
                        assert!(found || everywhere, "{} {bank}: {id}", profile.title);
                    }
                }
            }
        }
    }
}
