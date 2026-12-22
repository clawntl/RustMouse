//! The commands of applications, for the settings window to choose from.

use std::path::{Path, PathBuf};

use rustmouse_appext::{DIRECTORY, Element};

use crate::profile::{Action, Profile};

/// A command of an application.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub id: String,
    pub label: String,
    /// The button bank it belongs to, "" if to all.
    pub bank: String,
}

/// The commands of an application that are known here: what it gave when it
/// was last connected, what the profile uses, and for SolidWorks a list.
pub fn known(profile: &Profile) -> Vec<Command> {
    let mut all = sent_file(profile, "commands")
        .and_then(|f| std::fs::read_to_string(f).ok())
        .and_then(|text| sent(&text))
        .unwrap_or_default();
    let mut add = |id: &str, label: &str, bank: &str| {
        let same = |c: &Command| c.id == id && (c.bank == bank || c.bank.is_empty());
        if !all.iter().any(same) {
            all.push(Command {
                id: id.into(),
                label: label.into(),
                bank: bank.into(),
            });
        }
    };
    if profile.title == "SolidWorks" {
        for (id, label) in SOLIDWORKS {
            add(id, label, "");
        }
    }
    for (bank, keys) in profile.banks {
        for (_, action) in *keys {
            match action {
                Action::Command(id) => {
                    if let Some(label) = OTHERS.iter().find(|o| o.0 == *id) {
                        add(id, label.1, bank);
                    }
                }
                Action::Menu(menu) => {
                    for (label, action) in menu.items {
                        if let Action::Command(id) = action {
                            add(id, label, bank);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    all.sort_by_key(|c| c.label.to_lowercase());
    all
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

/// The newest file of a kind (`commands`, `images`) that an application left
/// when it was connected (`docs/spec/spaceware-ipc.md` §8).
pub fn sent_file(profile: &Profile, kind: &str) -> Option<PathBuf> {
    let folder = Path::new(&std::env::var_os("LOCALAPPDATA")?).join(DIRECTORY);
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
            // Pages connect through the bridge.
            let name = if name == "Onshape" {
                "nlserver.exe"
            } else {
                name
            };
            let name = name.to_ascii_lowercase();
            head.contains(&format!("<executablename>{name}<"))
        };
        profile.names.iter().any(|n| exe(n))
    })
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

/// Commands on keys of the profiles that are in no menu.
const OTHERS: [(&str, &str); 14] = [
    ("cPlane", "Plane"),
    ("ID_INSERT", "Insert"),
    ("ID_RENDER_SCENE", "Render Scene"),
    ("ID_TRANSFORM", "Transform"),
    ("ID_PROJECTOR", "Projector"),
    ("APP_61", "Mirror Entities"),
    ("APP_1037995", "Shortcut Bar"),
    ("APP_36", "Note"),
    ("pcbnew.InteractiveRouter.SingleTrack", "Route Single Track"),
    ("common.Interactive.search", "Find"),
    ("common.Control.show3DViewer", "3D Viewer"),
    ("eeschema.InteractiveDrawing.placeSymbol", "Symbol"),
    ("pcbnew.InteractiveDrawing.via", "Via"),
    ("newSketch", "Sketch"),
];

/// SolidWorks sends no list. IDs and names from the `AppCommand_*` actions of
/// 3DxWare 10.9.14's `SolidWorks.xml`; four names changed that were there
/// twice or unclear.
const SOLIDWORKS: [(&str, &str); 101] = [
    ("APP_0", "Open"),
    ("APP_1", "New"),
    ("APP_2", "Save"),
    ("APP_8", "Extruded Boss/Base"),
    ("APP_9", "Fillet"),
    ("APP_10", "Extruded Cut"),
    ("APP_11", "Chamfer"),
    ("APP_13", "Insert Components"),
    ("APP_18", "Linear Pattern"),
    ("APP_20", "Move Component"),
    ("APP_22", "Axis"),
    ("APP_23", "Reference Plane"),
    ("APP_24", "Revolved Boss/Base"),
    ("APP_28", "Projected View"),
    ("APP_33", "Auxiliary View"),
    ("APP_34", "Section View"),
    ("APP_35", "Detail View"),
    ("APP_36", "Note"),
    ("APP_37", "Balloon"),
    ("APP_38", "Smart Dimension"),
    ("APP_39", "Hole Wizard"),
    ("APP_43", "Line"),
    ("APP_44", "Centerpoint Arc"),
    ("APP_45", "Sketch"),
    ("APP_46", "Circle"),
    ("APP_48", "Revolved Cut"),
    ("APP_49", "Centerline"),
    ("APP_51", "Equations"),
    ("APP_58", "Geometric Tolerance"),
    ("APP_59", "Trim Entities"),
    ("APP_61", "Mirror Entities"),
    ("APP_64", "Swept Boss/Base"),
    ("APP_72", "Point"),
    ("APP_73", "Circular Pattern"),
    ("APP_77", "Model View"),
    ("APP_79", "Corner Rectangle"),
    ("APP_82", "Lofted Cut"),
    ("APP_83", "Mirror"),
    ("APP_88", "Bill of Materials"),
    ("APP_90", "Mate"),
    ("APP_92", "Measure"),
    ("APP_95", "Center Mark"),
    ("APP_110", "Break View"),
    ("APP_112", "Surface Finish"),
    ("APP_114", "Datum Feature"),
    ("APP_119", "Edit Component"),
    ("APP_121", "Hole Callout"),
    ("APP_122", "Datum Target"),
    ("APP_131", "Weld Symbol"),
    ("APP_135", "Exploded View"),
    ("APP_154", "Coordinate System"),
    ("APP_161", "Front"),
    ("APP_162", "Back"),
    ("APP_163", "Top"),
    ("APP_164", "Left"),
    ("APP_165", "Right"),
    ("APP_166", "Bottom"),
    ("APP_172", "Linear Sketch Pattern"),
    ("APP_173", "Circular Sketch Pattern"),
    ("APP_305", "Polygon"),
    ("APP_328", "Broken-out Section"),
    ("APP_334", "Wireframe"),
    ("APP_337", "Shaded"),
    ("APP_342", "Options"),
    ("APP_344", "Interference Detection"),
    ("APP_384", "Area Hatch/Fill"),
    ("APP_386", "Instant3D"),
    ("APP_395", "Explode Line Sketch"),
    ("APP_412", "General Table"),
    ("APP_425", "Centerline Annotation"),
    ("APP_427", "Statistics"),
    ("APP_455", "Reference Point"),
    ("APP_502", "Move Entities"),
    ("APP_506", "Shaded With Edges"),
    ("APP_554", "Plane"),
    ("APP_555", "Rebuild"),
    ("APP_556", "Hole Series"),
    ("APP_587", "Redo"),
    ("APP_616", "Belt/Chain"),
    ("APP_619", "Full Screen View"),
    ("APP_620", "Save As"),
    ("APP_656", "Undo"),
    ("APP_1157", "Features Toolbar"),
    ("APP_1638", "Mirror Components"),
    ("APP_1941", "Linear Component Pattern"),
    ("APP_1942", "Circular Component Pattern"),
    ("APP_2142", "New Motion Study"),
    ("APP_2841", "Format Painter"),
    ("APP_2991", "Weld Bead"),
    ("APP_2993", "Linear Note Pattern"),
    ("APP_3031", "Take Snapshot"),
    ("APP_3051", "Intersect"),
    ("APP_3052", "Revision Cloud"),
    ("APP_3095", "Flexible or Rigid"),
    ("APP_3114", "Save/Restore Settings..."),
    ("APP_3126", "Chain Component Pattern"),
    ("APP_3169", "Hide / Show Primary Planes"),
    ("APP_3188", "Instant2D"),
    ("APP_3189", "Shaded Sketch Contours"),
    ("APP_3311", "Force Rebuild All Configurations"),
    ("APP_1037995", "Shortcut Bar"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::PROFILES;

    #[test]
    fn built_in_commands_have_names() {
        for p in &PROFILES {
            let known = known(p);
            for (bank, keys) in p.banks {
                for (key, action) in *keys {
                    if let Action::Command(id) = action {
                        assert!(known.iter().any(|c| c.id == *id), "{bank} {key:?} {id}");
                    }
                }
            }
        }
    }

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
}
