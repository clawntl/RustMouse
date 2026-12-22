//! What the keys do in each application.
//!
//! Every key not listed here goes to the application as a button event.
//!
//! Provenance: 3DxWare 10.9.14 application profiles `Onshape.xml`,
//! `SolidWorks.xml`, `KiCad PCB.xml`, `KiCad Eeschema.xml`, `KiCad 3D.xml`
//! and `OrcaSlicer.xml` (`3DxWinCore\Cfg`), and `KB_*` in `Base.xml`. Fusion
//! is from the `fusion` trace. Where the stock profile opens a radial menu
//! on key 2 or 3, there is one of that menu's commands until RustMouse has
//! radial menus (Phase 10); those are marked "menu".

use rustmouse_hid::VirtualKey;

/// Commands of keys 1 to 4; empty for none.
type Commands = [&'static str; 4];

/// The key commands of one application.
#[derive(Debug, PartialEq, Eq)]
pub struct Profile {
    /// Executables, or names the application gives when it connects.
    names: &'static [&'static str],
    /// Commands by button bank (the application's action set). The bank ""
    /// is for all others.
    banks: &'static [(&'static str, Commands)],
}

static PROFILES: [Profile; 4] = [
    Profile {
        names: &["Onshape"],
        banks: &[
            // 2 and 3: menu.
            ("Part Studio", ["newSketch", "extrude", "fillet", "cPlane"]),
            ("Sketch", ["DIMENSION", "LINESEGMENT", "TRIM", "extrude"]),
            (
                "Assembly",
                ["insertPartOrAssembly", "mate_FASTENED", "", "mateConnector"],
            ),
            (
                "Render Studio",
                [
                    "ID_INSERT",
                    "ID_RENDER_SCENE",
                    "ID_TRANSFORM",
                    "ID_PROJECTOR",
                ],
            ),
        ],
    },
    Profile {
        names: &["SLDWORKS.EXE"],
        banks: &[
            // Sketch, Extruded Boss/Base and Fillet (menu), Mirror Entities.
            ("swDocPART", ["APP_45", "APP_8", "APP_9", "APP_61"]),
            // Full Screen View, Mate, Edit Component, Shortcut Bar.
            (
                "swDocASSEMBLY",
                ["APP_619", "APP_90", "APP_119", "APP_1037995"],
            ),
            // Full Screen View, Section View and Smart Dimension (menu), Note.
            ("swDocDRAWING", ["APP_619", "APP_34", "APP_38", "APP_36"]),
            // Full Screen View, New, Open, Save As.
            ("", ["APP_619", "APP_1", "APP_0", "APP_620"]),
        ],
    },
    Profile {
        names: &["kicad.exe", "pcbnew.exe", "eeschema.exe"],
        banks: &[
            (
                "PCB_DRAW_PANEL_GAL",
                [
                    "pcbnew.InteractiveRouter.SingleTrack",
                    "pcbnew.InteractiveDrawing.via",
                    "common.Interactive.search",
                    "common.Control.show3DViewer",
                ],
            ),
            (
                "EDA_3D_CANVAS",
                [
                    "3DViewer.Control.showAxis",
                    "common.Control.zoomRedraw",
                    "3DViewer.Control.flipView",
                    "3DViewer.Control.toggleOrtho",
                ],
            ),
            (
                "SCHEMATIC_EDITOR",
                [
                    "common.Control.updateSchematicFromPCB",
                    // 2 and 3: menu.
                    "eeschema.InteractiveDrawingLineWireBus.drawWires",
                    "eeschema.InteractiveDrawing.placePowerSymbol",
                    "eeschema.InteractiveDrawing.placeSymbol",
                ],
            ),
        ],
    },
    Profile {
        names: &["Fusion360.exe", "Fusion.exe"],
        banks: &[(
            "",
            [
                "Extrude",
                "Revolve",
                "FusionHoleCommand",
                "PatternRectangular",
            ],
        )],
    },
];

/// The profile of an application, by executable or connection name.
pub fn find(exe: &str, app: &str) -> Option<&'static Profile> {
    let is = |n: &&'static str| n.eq_ignore_ascii_case(exe) || n.eq_ignore_ascii_case(app);
    PROFILES.iter().find(|p| p.names.iter().any(&is))
}

impl Profile {
    /// The application's own command on `key` while `bank` is active.
    pub fn command(&self, bank: &str, key: VirtualKey) -> Option<&'static str> {
        let i = key.value().checked_sub(VirtualKey::K1.value())? as usize;
        let named = |name| self.banks.iter().find(|b| b.0 == name);
        let commands = named(bank).or_else(|| named(""))?;
        commands.1.get(i).copied().filter(|c| !c.is_empty())
    }
}

/// A keyboard key by Windows virtual-key code, and whether it goes down.
pub type KeyStroke = (u16, bool);

const LEFT_CTRL: u16 = 0xA2;

/// The keyboard key that `key` is, in every application (`KB_*`).
pub fn keyboard_key(key: VirtualKey) -> Option<u16> {
    Some(match key {
        VirtualKey::Esc => 0x1B,
        VirtualKey::Alt => 0xA4,
        VirtualKey::Shift => 0xA0,
        VirtualKey::Ctrl => LEFT_CTRL,
        _ => return None,
    })
}

/// Keystrokes for applications that read the device themselves and know
/// nothing of its keys.
pub fn keystrokes(exe: &str, key: VirtualKey) -> Option<Vec<KeyStroke>> {
    if !exe.eq_ignore_ascii_case("orca-slicer.exe") {
        return None;
    }
    let tap = |c: char| vec![(c as u16, true), (c as u16, false)];
    let with_ctrl = |c: char| {
        let mut v = tap(c);
        v.insert(0, (LEFT_CTRL, true));
        v.push((LEFT_CTRL, false));
        v
    };
    // The stock profile goes to the default view before the others.
    let view = |c: char| [with_ctrl('0'), with_ctrl(c)].concat();
    Some(match key {
        VirtualKey::K1 => tap('M'), // move
        VirtualKey::K2 => tap('S'), // scale
        VirtualKey::K3 => tap('R'), // rotate
        VirtualKey::K4 => tap('F'), // lay on face
        VirtualKey::Fit => with_ctrl('0'),
        VirtualKey::Top => view('1'),
        VirtualKey::Front => view('3'),
        VirtualKey::Right => view('6'),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands() {
        let p = find("nlserver.exe", "Onshape").unwrap();
        assert_eq!(p.command("Part Studio", VirtualKey::K1), Some("newSketch"));
        assert_eq!(p.command("Sketch", VirtualKey::K4), Some("extrude"));
        assert_eq!(p.command("Assembly", VirtualKey::K3), None);
        assert_eq!(p.command("Part Studio", VirtualKey::K5), None);
        assert_eq!(p.command("Part Studio", VirtualKey::Fit), None);
        assert_eq!(p.command("Something new", VirtualKey::K1), None);
        // SolidWorks has commands for when no document is open.
        let p = find("sldworks.exe", "sldworks.exe").unwrap();
        assert_eq!(p.command("Default", VirtualKey::K2), Some("APP_1"));
        assert_eq!(find("other.exe", ""), None);
    }

    #[test]
    fn every_keystroke_is_released() {
        for key in VirtualKey::ALL {
            let mut down = Vec::new();
            for (k, pressed) in keystrokes("orca-slicer.exe", key).unwrap_or_default() {
                if pressed {
                    down.push(k);
                } else {
                    down.retain(|&d| d != k);
                }
            }
            assert!(down.is_empty(), "{key:?}");
            assert_eq!(keystrokes("other.exe", key), None);
        }
    }
}
