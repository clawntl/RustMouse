//! What the keys do in each application, and the radial menus.
//!
//! A key not listed here goes to the application as a button event.
//!
//! Provenance: 3DxWare 10.9.14 application profiles `Onshape.xml`,
//! `SolidWorks.xml`, `KiCad PCB.xml`, `KiCad Eeschema.xml`, `KiCad 3D.xml`
//! and `OrcaSlicer.xml` (`3DxWinCore\Cfg`), and `KB_*` in `Base.xml`: the
//! commands on keys 1 to 4 and the contents of the menus. Fusion's keys are
//! from the `fusion` trace. The Menu key opens what stock has on the
//! SpaceMouse Enterprise's first menu key (`V3DK_MENU_1`); stock opens its
//! settings there.

use serde::{Deserialize, Serialize};
use tidy3dmouse_hid::VirtualKey;

use crate::tables;

pub mod linux;

/// Whether the applications of Linux count, and not those of Windows.
pub const LINUX: bool = cfg!(not(windows));

/// A keyboard key by Windows virtual-key code, and whether it goes down.
pub type KeyStroke = (u16, bool);

/// What a key or a menu item does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// One of the application's own commands, by its ID.
    Command(&'static str),
    /// The same as this device key.
    Key(VirtualKey),
    /// Typed on the keyboard.
    Keys(&'static [KeyStroke]),
    /// Text that is typed.
    Text(&'static str),
    /// Opens a program, a file, a folder or a web page.
    Launch(&'static str),
    /// Clicks with the mouse.
    Click(Click),
    /// Changes how the cap moves things, for now.
    Motion(Motion),
    /// Opens a radial menu.
    Menu(&'static Menu),
    /// Opens the settings window.
    Settings,
    Nothing,
}

/// A click with the mouse, where the pointer is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Click {
    Left,
    Double,
    Right,
    Middle,
}

/// A change to the motion that lasts until it is taken back or the server
/// ends. It does not touch the settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Motion {
    /// Turning, on and off.
    Turn,
    /// Moving, on and off.
    Move,
    /// Only the strongest direction, on and off.
    Dominant,
    Faster,
    Slower,
}

impl Action {
    /// Commands that are shortcuts with a name, as those shortcuts.
    pub fn typed(self) -> Self {
        match self {
            Action::Command(id) => tables::keys(id).map_or(self, Action::Keys),
            _ => self,
        }
    }
}

/// A radial menu. The first item is at the top, the others follow clockwise.
#[derive(Debug, PartialEq, Eq)]
pub struct Menu {
    pub title: &'static str,
    pub items: &'static [(&'static str, Action)],
    /// Names of icons ([`crate::icons`]) to show instead of the actions' own.
    pub icons: &'static [Option<&'static str>],
}

pub type Keys = &'static [(VirtualKey, Action)];

/// The keys of one application.
#[derive(Debug, PartialEq, Eq)]
pub struct Profile {
    /// The application's name for people.
    pub title: &'static str,
    /// Executables, or names the application gives when it connects.
    pub names: &'static [&'static str],
    /// Keys by button bank (the application's action set). The bank "" is
    /// for what the others do not have.
    pub banks: &'static [(&'static str, Keys)],
    /// It reads the device itself, so its motion is not ours to change.
    pub reads_device: bool,
    /// Keys of the device that it handles itself while it is not connected, by
    /// the product ID of the device. Doing something too would do it twice.
    pub handles: &'static [(u16, &'static [VirtualKey])],
}

const CTRL: u16 = 0xA2;
const ESC: u16 = 0x1B;

const fn cmd(id: &'static str) -> Action {
    Action::Command(id)
}

/// Keys pressed and released while Ctrl is held.
macro_rules! ctrl {
    ($($k:expr),+) => {
        Action::Keys(&[$((CTRL, true), ($k as u16, true), ($k as u16, false), (CTRL, false)),+])
    };
}

const CANCEL: (&str, Action) = ("Esc", cmd("windows.cancel"));

static VIEWS: Menu = Menu {
    title: "Views",
    icons: &[],
    items: &[
        ("Top", Action::Key(VirtualKey::Top)),
        ("Front", Action::Key(VirtualKey::Front)),
        ("Right", Action::Key(VirtualKey::Right)),
        ("Isometric", Action::Key(VirtualKey::Iso1)),
        ("Bottom", Action::Key(VirtualKey::Bottom)),
        ("Isometric 2", Action::Key(VirtualKey::Iso2)),
        ("Left", Action::Key(VirtualKey::Left)),
        ("Back", Action::Key(VirtualKey::Back)),
    ],
};

/// For applications without a profile.
static EDIT: Menu = Menu {
    title: "Edit",
    icons: &[],
    items: &[
        ("Copy", cmd("windows.copy")),
        ("Paste", cmd("windows.paste")),
        ("Redo", cmd("windows.redo")),
        ("Save", cmd("windows.save")),
        ("Select All", cmd("windows.select_all")),
        ("Settings", Action::Settings),
        ("Find", cmd("windows.find")),
        ("Undo", cmd("windows.undo")),
        ("Cut", cmd("windows.cut")),
    ],
};

static ONSHAPE_PART: Menu = Menu {
    title: "Part Studio",
    icons: &[],
    items: &[
        ("Sketch", cmd("newSketch")),
        ("Extrude", cmd("extrude")),
        ("Revolve", cmd("revolve")),
        ("Sweep", cmd("sweep")),
        ("Fillet", cmd("fillet")),
        ("Chamfer", cmd("chamfer")),
        CANCEL,
        ("Mirror", cmd("mirror")),
    ],
};
static ONSHAPE_PART_CREATE: Menu = Menu {
    title: "Create",
    icons: &[],
    items: &[
        ("Extrude", cmd("extrude")),
        ("Revolve", cmd("revolve")),
        ("Sweep", cmd("sweep")),
        ("Loft", cmd("loft")),
        ("Thicken", cmd("thicken")),
        ("Sheet Metal", cmd("sheetMetalStart")),
        ("Flange", cmd("sheetMetalFlange")),
        ("Hem", cmd("sheetMetalHem")),
    ],
};
static ONSHAPE_PART_TOOLS: Menu = Menu {
    title: "Part Tools",
    icons: &[],
    items: &[
        ("Hole", cmd("hole")),
        ("Fillet", cmd("fillet")),
        ("Chamfer", cmd("chamfer")),
        ("Shell", cmd("shell")),
        ("Face Blend", cmd("faceBlend")),
        ("Linear Pattern", cmd("linearPattern")),
        ("Circular Pattern", cmd("circularPattern")),
        ("Mirror", cmd("mirror")),
    ],
};
static ONSHAPE_SKETCH: Menu = Menu {
    title: "Sketch",
    icons: &[],
    items: &[
        ("Dimension", cmd("DIMENSION")),
        ("Line", cmd("LINESEGMENT")),
        ("Point", cmd("POINT")),
        ("Fillet", cmd("FILLET")),
        ("Extrude", cmd("extrude")),
        ("Revolve", cmd("revolve")),
        CANCEL,
        ("Mirror", cmd("SKETCHMIRROR")),
    ],
};
static ONSHAPE_SKETCH_CREATE: Menu = Menu {
    title: "Draw",
    icons: &[],
    items: &[
        ("Line", cmd("LINESEGMENT")),
        ("Spline", cmd("SPLINE")),
        ("Polygon", cmd("CIRCUMSCRIBED_POLYGON")),
        ("Circle", cmd("CIRCLE_CENTER_RADIUS")),
        ("Arc", cmd("CENTER_ARC")),
        ("Rectangle", cmd("RECTANGLE_TWO_CORNERS")),
        ("Text", cmd("TEXT_RECTANGLE_TWO_CORNERS")),
        ("Point", cmd("POINT")),
    ],
};
static ONSHAPE_SKETCH_TOOLS: Menu = Menu {
    title: "Sketch Tools",
    icons: &[],
    items: &[
        ("Trim", cmd("TRIM")),
        ("Extend", cmd("EXTEND")),
        ("Offset", cmd("OFFSET")),
        ("Slot", cmd("SLOT")),
        ("Transform", cmd("TRANSFORM")),
        ("Linear Pattern", cmd("SKETCHLPATTERN")),
        ("Circular Pattern", cmd("SKETCHCPATTERN")),
        ("Mirror", cmd("SKETCHMIRROR")),
    ],
};
static ONSHAPE_ASSEMBLY: Menu = Menu {
    title: "Assembly",
    icons: &[],
    items: &[
        ("Insert", cmd("insertPartOrAssembly")),
        ("Mate Connector", cmd("mateConnector")),
        ("Fastened Mate", cmd("mate_FASTENED")),
        ("Parallel Mate", cmd("mate_PARALLEL")),
        ("Gear Relation", cmd("mateRelation_GEAR")),
        ("Force", cmd("load_FORCE")),
        CANCEL,
        ("Moment", cmd("load_MOMENT")),
    ],
};
static ONSHAPE_MATES: Menu = Menu {
    title: "Mates",
    icons: &[],
    items: &[
        ("Fastened", cmd("mate_FASTENED")),
        ("Revolute", cmd("mate_REVOLUTE")),
        ("Slider", cmd("mate_SLIDER")),
        ("Planar", cmd("mate_PLANAR")),
        ("Cylindrical", cmd("mate_CYLINDRICAL")),
        ("Pin Slot", cmd("mate_PIN_SLOT")),
        ("Ball", cmd("mate_BALL")),
        ("Parallel", cmd("mate_PARALLEL")),
    ],
};
static ONSHAPE_ASSEMBLY_TOOLS: Menu = Menu {
    title: "Assembly Tools",
    icons: &[],
    items: &[
        ("Tangent Mate", cmd("geometryMate_TANGENT")),
        ("Replace Instance", cmd("replaceAssemblyPart")),
        ("Linear Pattern", cmd("assemblyLinearPattern")),
        ("Circular Pattern", cmd("assemblyCircularPattern")),
        ("Gear", cmd("mateRelation_GEAR")),
        ("Rack and Pinion", cmd("mateRelation_RACK_AND_PINION")),
        ("Screw", cmd("mateRelation_SCREW")),
        ("Linear Relation", cmd("mateRelation_LINEAR")),
    ],
};

static SOLIDWORKS_FILE: Menu = Menu {
    title: "SolidWorks",
    icons: &[],
    items: &[
        ("Full Screen", cmd("APP_619")),
        ("New", cmd("APP_1")),
        ("Open", cmd("APP_0")),
        ("Save As", cmd("APP_620")),
    ],
};
static SOLIDWORKS_PART: Menu = Menu {
    title: "Part",
    icons: &[],
    items: &[
        ("Sketch", cmd("APP_45")),
        ("Smart Dimension", cmd("APP_38")),
        ("Redo", cmd("APP_587")),
        ("Line", cmd("APP_43")),
        ("Corner Rectangle", cmd("APP_79")),
        ("Extruded Boss", cmd("APP_8")),
        ("Undo", cmd("APP_656")),
        ("Extruded Cut", cmd("APP_10")),
    ],
};
static SOLIDWORKS_SKETCH: Menu = Menu {
    title: "Sketch Tools",
    icons: &[],
    items: &[
        ("Line", cmd("APP_43")),
        ("Centerline", cmd("APP_49")),
        ("Plane", cmd("APP_554")),
        ("Point", cmd("APP_72")),
        ("Circle", cmd("APP_46")),
        ("Corner Rectangle", cmd("APP_79")),
        ("Centerpoint Arc", cmd("APP_44")),
        ("Polygon", cmd("APP_305")),
    ],
};
static SOLIDWORKS_FEATURES: Menu = Menu {
    title: "Features",
    icons: &[],
    items: &[
        ("Extruded Boss", cmd("APP_8")),
        ("Revolved Boss", cmd("APP_24")),
        ("Extruded Cut", cmd("APP_10")),
        ("Hole Wizard", cmd("APP_39")),
        ("Fillet", cmd("APP_9")),
        ("Chamfer", cmd("APP_11")),
        ("Mirror", cmd("APP_83")),
        ("Linear Pattern", cmd("APP_18")),
    ],
};
static SOLIDWORKS_ASSEMBLY: Menu = Menu {
    title: "Assembly",
    icons: &[],
    items: &[
        ("Insert Components", cmd("APP_13")),
        ("Mate", cmd("APP_90")),
        ("Linear Component Pattern", cmd("APP_1941")),
        ("Circular Component Pattern", cmd("APP_1942")),
        ("Move Component", cmd("APP_20")),
        ("New Motion Study", cmd("APP_2142")),
        ("Mirror Components", cmd("APP_1638")),
        ("Edit Component", cmd("APP_119")),
    ],
};
static SOLIDWORKS_DRAWING: Menu = Menu {
    title: "Drawing",
    icons: &[],
    items: &[
        ("Model View", cmd("APP_77")),
        ("Projected View", cmd("APP_28")),
        ("Auxiliary View", cmd("APP_33")),
        ("Section View", cmd("APP_34")),
        ("Detail View", cmd("APP_35")),
        ("Broken-out Section", cmd("APP_328")),
        ("Undo", cmd("APP_656")),
        ("Break View", cmd("APP_110")),
    ],
};
static SOLIDWORKS_ANNOTATE: Menu = Menu {
    title: "Annotations",
    icons: &[],
    items: &[
        ("Smart Dimension", cmd("APP_38")),
        ("Balloon", cmd("APP_37")),
        ("Surface Finish", cmd("APP_112")),
        ("Weld Symbol", cmd("APP_131")),
        ("Hole Callout", cmd("APP_121")),
        ("Geometric Tolerance", cmd("APP_58")),
        ("Center Mark", cmd("APP_95")),
        ("Centerline", cmd("APP_425")),
    ],
};

static KICAD_PCB: Menu = Menu {
    title: "PCB",
    icons: &[],
    items: &[
        ("Footprint", cmd("pcbnew.EditorControl.placeFootprint")),
        ("Pad", cmd("pcbnew.PadTool.placePad")),
        ("Via", cmd("pcbnew.InteractiveDrawing.via")),
        ("Rule Area", cmd("pcbnew.InteractiveDrawing.ruleArea")),
        (
            "Aligned Dimension",
            cmd("pcbnew.InteractiveDrawing.alignedDimension"),
        ),
        ("Filled Zone", cmd("pcbnew.InteractiveDrawing.zone")),
        CANCEL,
        ("Text", cmd("pcbnew.InteractiveDrawing.text")),
    ],
};
static KICAD_3D: Menu = Menu {
    title: "3D Viewer",
    icons: &[],
    items: &[
        ("Preferences", cmd("common.SuiteControl.openPreferences")),
        ("Hotkeys", cmd("common.SuiteControl.listHotKeys")),
        ("Help", cmd("common.SuiteControl.help")),
        ("Flip Board", cmd("3DViewer.Control.flipView")),
        ("Navigator", cmd("3DViewer.Control.showNavigator")),
        ("Refresh", cmd("common.Control.zoomRedraw")),
        CANCEL,
        ("Orthographic", cmd("3DViewer.Control.toggleOrtho")),
    ],
};
static KICAD_SCHEMATIC: Menu = Menu {
    title: "Schematic",
    icons: &[],
    items: &[
        ("Symbol", cmd("eeschema.InteractiveDrawing.placeSymbol")),
        ("Pin", cmd("eeschema.SymbolDrawing.placeSymbolPin")),
        ("Update PCB", cmd("common.Control.updatePcbFromSchematic")),
        ("PCB Editor", cmd("eeschema.EditorControl.showPcbNew")),
        (
            "Update Schematic",
            cmd("common.Control.updateSchematicFromPCB"),
        ),
        ("New Symbol", cmd("eeschema.SymbolLibraryControl.newSymbol")),
        CANCEL,
        ("Sheet", cmd("eeschema.InteractiveDrawing.drawSheet")),
    ],
};
static KICAD_DRAW: Menu = Menu {
    title: "Draw",
    icons: &[],
    items: &[
        (
            "Wire",
            cmd("eeschema.InteractiveDrawingLineWireBus.drawWires"),
        ),
        (
            "Bus",
            cmd("eeschema.InteractiveDrawingLineWireBus.drawBuses"),
        ),
        (
            "Bus Entry",
            cmd("eeschema.InteractiveDrawing.placeBusWireEntry"),
        ),
        ("Junction", cmd("eeschema.InteractiveDrawing.placeJunction")),
        ("Circle", cmd("eeschema.InteractiveDrawing.drawCircle")),
        (
            "Rectangle",
            cmd("eeschema.InteractiveDrawing.drawRectangle"),
        ),
        ("Power", cmd("eeschema.InteractiveDrawing.placePowerSymbol")),
        (
            "Text",
            cmd("eeschema.InteractiveDrawing.placeSchematicText"),
        ),
    ],
};
static KICAD_SYMBOL: Menu = Menu {
    title: "Symbol Editor",
    icons: &[],
    items: &[
        ("Lines", cmd("eeschema.SymbolDrawing.drawSymbolLines")),
        ("Arc", cmd("eeschema.InteractiveDrawing.drawArc")),
        (
            "Move Anchor",
            cmd("eeschema.SymbolDrawing.placeSymbolAnchor"),
        ),
        ("Delete", cmd("common.Interactive.deleteTool")),
        ("Circle", cmd("eeschema.InteractiveDrawing.drawCircle")),
        (
            "Rectangle",
            cmd("eeschema.InteractiveDrawing.drawRectangle"),
        ),
        ("Pin", cmd("eeschema.SymbolDrawing.placeSymbolPin")),
        ("Text", cmd("eeschema.SymbolDrawing.placeSymbolText")),
    ],
};

// Stock has the four commands of the keys here. The others are buttons of
// Fusion's toolbar too.
static FUSION: Menu = Menu {
    title: "Fusion",
    icons: &[],
    items: &[
        ("Sketch", cmd("SketchCreate")),
        ("Extrude", cmd("Extrude")),
        ("Revolve", cmd("Revolve")),
        ("Hole", cmd("FusionHoleCommand")),
        ("Fillet", cmd("FusionFilletEdgesCommand")),
        ("Rectangular Pattern", cmd("PatternRectangular")),
        CANCEL,
        ("Press Pull", cmd("FusionPressPullCommand")),
    ],
};

static ORCA: Menu = Menu {
    title: "OrcaSlicer",
    icons: &[],
    items: &[
        ("Scale", cmd("orca.gizmo_scale")),
        ("Rotate", cmd("orca.gizmo_rotate")),
        ("Redo", cmd("orca.redo")),
        ("Lay on Face", cmd("orca.gizmo_flatten")),
        ("Slice Plate", cmd("orca.slice_plate")),
        ("Support Painting", cmd("orca.gizmo_fdm_supports")),
        ("Undo", cmd("orca.undo")),
        ("Move", cmd("orca.gizmo_move")),
    ],
};

static SOLIDCRAFT_MODEL: Menu = Menu {
    title: "SolidCraft",
    icons: &[],
    items: &[
        ("Extrude", cmd("solidcraft.extrude")),
        ("Press Pull", cmd("solidcraft.press_pull")),
        ("Fillet", cmd("solidcraft.fillet")),
        ("Hole", cmd("solidcraft.hole")),
        ("Move/Copy", cmd("solidcraft.move")),
        ("Joint", cmd("solidcraft.joint")),
        ("Measure", cmd("solidcraft.measure")),
        ("Appearance", cmd("solidcraft.appearance")),
    ],
};

static SOLIDCRAFT_SKETCH: Menu = Menu {
    title: "SolidCraft",
    icons: &[],
    items: &[
        ("Line", cmd("solidcraft.line")),
        ("Rectangle", cmd("solidcraft.rectangle")),
        ("Circle", cmd("solidcraft.circle")),
        ("Dimension", cmd("solidcraft.dimension")),
        ("Trim", cmd("solidcraft.trim")),
        ("Offset", cmd("solidcraft.offset")),
        ("Project", cmd("solidcraft.project")),
        ("Construction", cmd("solidcraft.construction")),
    ],
};

static SOLIDCRAFT_VIEW: Menu = Menu {
    title: "SolidCraft",
    icons: &[],
    items: &[
        ("Home View", cmd("solidcraft.view_home")),
        ("Look At", cmd("solidcraft.look_at")),
        ("Redo", cmd("solidcraft.redo")),
        ("Show/Hide", cmd("solidcraft.show_hide")),
        ("Isometric", cmd("solidcraft.view_iso")),
        ("Delete", cmd("solidcraft.delete")),
        ("Undo", cmd("solidcraft.undo")),
        ("Fit Selection", cmd("solidcraft.fit_selection")),
    ],
};

use Action::Menu as Open;
use VirtualKey::{Alt, Ctrl, Esc, Fit, Front, K1, K2, K3, K4, Menu as MenuKey, Right, Shift, Top};

const ONSHAPE: Profile = Profile {
    title: "Onshape",
    names: &["Onshape"],
    banks: &[
        (
            "Part Studio",
            &[
                (MenuKey, Open(&ONSHAPE_PART)),
                (K1, cmd("newSketch")),
                (K2, Open(&ONSHAPE_PART_CREATE)),
                (K3, Open(&ONSHAPE_PART_TOOLS)),
                (K4, cmd("cPlane")),
            ],
        ),
        (
            "Sketch",
            &[
                (MenuKey, Open(&ONSHAPE_SKETCH)),
                (K1, cmd("DIMENSION")),
                (K2, Open(&ONSHAPE_SKETCH_CREATE)),
                (K3, Open(&ONSHAPE_SKETCH_TOOLS)),
                (K4, cmd("extrude")),
            ],
        ),
        (
            "Assembly",
            &[
                (MenuKey, Open(&ONSHAPE_ASSEMBLY)),
                (K1, cmd("insertPartOrAssembly")),
                (K2, Open(&ONSHAPE_MATES)),
                (K3, Open(&ONSHAPE_ASSEMBLY_TOOLS)),
                (K4, cmd("mateConnector")),
            ],
        ),
        (
            "Render Studio",
            &[
                (K1, cmd("ID_INSERT")),
                (K2, cmd("ID_RENDER_SCENE")),
                (K3, cmd("ID_TRANSFORM")),
                (K4, cmd("ID_PROJECTOR")),
            ],
        ),
        ("", &[(MenuKey, Open(&VIEWS))]),
    ],
    reads_device: false,
    handles: &[],
};

const SOLIDWORKS: Profile = Profile {
    title: "SolidWorks",
    names: &["SLDWORKS.EXE"],
    banks: &[
        (
            "swDocPART",
            &[
                (MenuKey, Open(&SOLIDWORKS_PART)),
                (K1, cmd("APP_45")), // Sketch
                (K2, Open(&SOLIDWORKS_SKETCH)),
                (K3, Open(&SOLIDWORKS_FEATURES)),
                (K4, cmd("APP_61")), // Mirror Entities
            ],
        ),
        (
            "swDocASSEMBLY",
            &[
                (MenuKey, Open(&SOLIDWORKS_ASSEMBLY)),
                (K2, cmd("APP_90")),      // Mate
                (K3, cmd("APP_119")),     // Edit Component
                (K4, cmd("APP_1037995")), // Shortcut Bar
            ],
        ),
        (
            "swDocDRAWING",
            &[
                (MenuKey, Open(&SOLIDWORKS_DRAWING)),
                (K2, Open(&SOLIDWORKS_DRAWING)),
                (K3, Open(&SOLIDWORKS_ANNOTATE)),
                (K4, cmd("APP_36")), // Note
            ],
        ),
        (
            "",
            &[
                (MenuKey, Open(&SOLIDWORKS_FILE)),
                (K1, cmd("APP_619")), // Full Screen View
                (K2, cmd("APP_1")),   // New
                (K3, cmd("APP_0")),   // Open
                (K4, cmd("APP_620")), // Save As
            ],
        ),
    ],
    reads_device: false,
    handles: &[],
};

const KICAD: Profile = Profile {
    title: "KiCad",
    names: &["kicad.exe", "pcbnew.exe", "eeschema.exe"],
    banks: &[
        (
            "PCB_DRAW_PANEL_GAL",
            &[
                (MenuKey, Open(&KICAD_PCB)),
                (K1, cmd("pcbnew.InteractiveRouter.SingleTrack")),
                (K2, cmd("pcbnew.InteractiveDrawing.via")),
                (K3, cmd("common.Interactive.search")),
                (K4, cmd("common.Control.show3DViewer")),
            ],
        ),
        (
            "EDA_3D_CANVAS",
            &[
                (MenuKey, Open(&KICAD_3D)),
                // Stock has showAxis, which KiCad 10 no longer has.
                (K1, cmd("3DViewer.Control.showNavigator")),
                (K2, cmd("common.Control.zoomRedraw")),
                (K3, cmd("3DViewer.Control.flipView")),
                (K4, cmd("3DViewer.Control.toggleOrtho")),
            ],
        ),
        (
            "SCHEMATIC_EDITOR",
            &[
                (MenuKey, Open(&KICAD_SCHEMATIC)),
                (K1, cmd("common.Control.updateSchematicFromPCB")),
                (K2, Open(&KICAD_DRAW)),
                (K3, Open(&KICAD_SYMBOL)),
                (K4, cmd("eeschema.InteractiveDrawing.placeSymbol")),
            ],
        ),
    ],
    reads_device: false,
    handles: &[],
};

const FUSION360: Profile = Profile {
    title: "Fusion",
    names: &["Fusion360.exe", "Fusion.exe"],
    banks: &[(
        "",
        &[
            (MenuKey, Open(&FUSION)),
            (K1, cmd("Extrude")),
            (K2, cmd("Revolve")),
            (K3, cmd("FusionHoleCommand")),
            (K4, cmd("PatternRectangular")),
        ],
    )],
    reads_device: false,
    handles: &[],
};

/// Reads the device itself and knows nothing of its keys.
const ORCASLICER: Profile = Profile {
    title: "OrcaSlicer",
    names: &["orca-slicer.exe", "orca-slicer", "orcaslicer"],
    banks: &[(
        "",
        &[
            (MenuKey, Open(&ORCA)),
            (K1, cmd("orca.gizmo_move")),
            (K2, cmd("orca.gizmo_scale")),
            (K3, cmd("orca.gizmo_rotate")),
            (K4, cmd("orca.gizmo_flatten")),
            (Fit, cmd("orca.view_default")),
            // The stock profile goes to the default view before others.
            (Top, ctrl!('0', '1')),
            (Front, ctrl!('0', '3')),
            (Right, ctrl!('0', '6')),
        ],
    )],
    reads_device: true,
    handles: &[],
};

/// Leaves the device to us once it is connected (`bridge.rs`). Until then it
/// reads the device itself, and gives its keys jobs of its own: on a
/// SpaceMouse Pro all but 1-4 (Menu opens its settings for the device).
/// Source: MEASURED in crates/space-mouse/src/buttons.rs of 0.69.1. Other
/// devices we know start without jobs there.
const SOLIDCRAFT: Profile = Profile {
    title: "SolidCraft",
    names: &["solidcraft.exe", "solidcraft"],
    banks: &[(
        "",
        &[
            (MenuKey, Open(&SOLIDCRAFT_VIEW)),
            (K1, Open(&SOLIDCRAFT_MODEL)),
            (K2, Open(&SOLIDCRAFT_SKETCH)),
            (K3, Open(&SOLIDCRAFT_VIEW)),
            (K4, cmd("solidcraft.search")),
        ],
    )],
    reads_device: false,
    handles: &[(
        0xC62B,
        &[MenuKey, Fit, Top, Right, Front, Esc, Alt, Shift, Ctrl],
    )],
};

/// The applications of this system.
pub static PROFILES: &[Profile] = if LINUX {
    linux::PROFILES
} else {
    &[
        ONSHAPE, SOLIDWORKS, KICAD, FUSION360, ORCASLICER, SOLIDCRAFT,
    ]
};

/// The profile of an application, by executable or connection name.
pub fn find(exe: &str, app: &str) -> Option<&'static Profile> {
    let is = |n: &&'static str| n.eq_ignore_ascii_case(exe) || n.eq_ignore_ascii_case(app);
    PROFILES.iter().find(|p| p.names.iter().any(&is))
}

impl Profile {
    /// What `key` does while `bank` is active; `None` if it goes to the
    /// application as it is.
    pub fn action(&self, bank: &str, key: VirtualKey) -> Option<Action> {
        [bank, ""].iter().find_map(|name| self.in_bank(name, key))
    }

    /// Whether the application handles this key of the device itself while it
    /// is not connected.
    pub fn handles(&self, device: u16, key: VirtualKey) -> bool {
        let mut all = self.handles.iter();
        all.any(|(d, keys)| *d == device && keys.contains(&key))
    }

    /// The same without looking in the bank "".
    pub fn in_bank(&self, bank: &str, key: VirtualKey) -> Option<Action> {
        let (_, keys) = self.banks.iter().find(|b| b.0 == bank)?;
        keys.iter().find(|k| k.0 == key).map(|k| k.1)
    }
}

/// Every menu, with the first name of its application; the one for
/// applications without a profile has none.
pub fn menus() -> impl Iterator<Item = (&'static str, &'static Menu)> {
    let keys = |p: &'static Profile| p.banks.iter().flat_map(|b| b.1).map(|k| (p.names[0], k.1));
    let menu = |(app, action)| match action {
        Open(menu) => Some((app, menu)),
        _ => None,
    };
    PROFILES
        .iter()
        .flat_map(keys)
        .filter_map(menu)
        .chain([("", &EDIT)])
}

/// What `key` does in applications without a profile that are not connected.
pub fn general(key: VirtualKey) -> Option<Action> {
    (key == MenuKey).then_some(Open(&EDIT))
}

/// The keyboard key that `key` is, in every application (`KB_*`).
pub fn keyboard_key(key: VirtualKey) -> Option<u16> {
    Some(match key {
        VirtualKey::Esc => ESC,
        VirtualKey::Alt => 0xA4,
        VirtualKey::Shift => 0xA0,
        VirtualKey::Ctrl => CTRL,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[cfg(windows)]
    fn commands() {
        let p = find("3DxService.exe", "Onshape").unwrap();
        assert_eq!(p.action("Part Studio", K1), Some(cmd("newSketch")));
        assert_eq!(p.action("Sketch", K4), Some(cmd("extrude")));
        assert_eq!(p.action("Part Studio", VirtualKey::K5), None);
        assert_eq!(p.action("Part Studio", Fit), None);
        assert_eq!(p.action("Something new", K1), None);
        assert_eq!(p.action("Something new", MenuKey), Some(Open(&VIEWS)));
        // SolidWorks: an assembly has no key 1 of its own.
        let p = find("sldworks.exe", "sldworks.exe").unwrap();
        assert_eq!(p.action("Default", K2), Some(cmd("APP_1")));
        assert_eq!(p.action("swDocASSEMBLY", K1), Some(cmd("APP_619")));
        assert_eq!(find("other.exe", ""), None);
        assert_eq!(general(K1), None);
        assert_eq!(general(MenuKey), Some(Open(&EDIT)));
    }

    #[test]
    fn windows_of_kicad() {
        let p = linux::PROFILES.iter().find(|p| p.title == "KiCad").unwrap();
        let key = |title: &str, key| p.action(linux::bank(title), key);
        let route = cmd("pcbnew.InteractiveRouter.SingleTrack");
        assert_eq!(key("a [Read Only] \u{2014} PCB Editor", K1), Some(route));
        assert!(matches!(
            key("a \u{2014} Schematic Editor", MenuKey),
            Some(Open(_))
        ));
        assert_eq!(key("a \u{2014} KiCad 10.0", K1), None);
    }

    /// Every action, those in menus included.
    fn all() -> Vec<Action> {
        let mut all: Vec<_> = PROFILES
            .iter()
            .flat_map(|p| p.banks)
            .flat_map(|b| b.1)
            .map(|k| k.1)
            .collect();
        all.push(Open(&EDIT));
        let inner: Vec<_> = all
            .iter()
            .filter_map(|a| match a {
                Open(m) => Some(m.items.iter().map(|i| i.1)),
                _ => None,
            })
            .flatten()
            .collect();
        assert!(inner.iter().all(|a| !matches!(a, Open(_))), "nested menu");
        all.extend(inner);
        all
    }

    #[test]
    fn every_keystroke_is_released() {
        for action in all() {
            let Action::Keys(keys) = action else { continue };
            let mut down = Vec::new();
            for &(k, pressed) in keys {
                if pressed {
                    down.push(k);
                } else {
                    down.retain(|&d| d != k);
                }
            }
            assert!(down.is_empty(), "{keys:?}");
        }
    }
}
