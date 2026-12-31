//! The applications on Linux.
//!
//! Only web pages have a connection for commands there (the bridge). The
//! others use libspnav or read the device themselves, so what a key does is a
//! shortcut of the application (`commands/kicad-linux.tsv`, `freecad.tsv`,
//! `blender.tsv`).

use tidy3dmouse_hid::VirtualKey;

use super::Action::Menu as Open;
use super::VirtualKey::{
    Alt, Ctrl, Esc, Fit, Front, K1, K2, K3, K4, Menu as MenuKey, Right, RollCw, Shift, Top,
};
use super::{CANCEL, Menu, ONSHAPE, ORCASLICER, Profile, SOLIDCRAFT, cmd};

static KICAD_PCB: Menu = Menu {
    title: "PCB",
    icons: &[],
    items: &[
        ("Footprint", cmd("pcbnew.EditorControl.placeFootprint")),
        ("Route Track", cmd("pcbnew.InteractiveRouter.SingleTrack")),
        ("Via", cmd("pcbnew.InteractiveDrawing.via")),
        ("Rule Area", cmd("pcbnew.InteractiveDrawing.ruleArea")),
        ("Measure", cmd("common.Interactive.measureTool")),
        ("Filled Zone", cmd("pcbnew.InteractiveDrawing.zone")),
        CANCEL,
        ("Text", cmd("pcbnew.InteractiveDrawing.text")),
    ],
};
static KICAD_3D: Menu = Menu {
    title: "3D Viewer",
    icons: &[],
    items: &[
        ("Top", cmd("3DViewer.Control.viewTop")),
        ("Front", cmd("3DViewer.Control.viewFront")),
        ("Right", cmd("3DViewer.Control.viewRight")),
        ("Flip Board", cmd("3DViewer.Control.flipView")),
        ("Bottom", cmd("3DViewer.Control.viewBottom")),
        ("Refresh", cmd("common.Control.zoomRedraw")),
        ("Left", cmd("3DViewer.Control.viewLeft")),
        ("Back", cmd("3DViewer.Control.viewBack")),
    ],
};
static KICAD_SCHEMATIC: Menu = Menu {
    title: "Schematic",
    icons: &[],
    items: &[
        ("Symbol", cmd("eeschema.InteractiveDrawing.placeSymbol")),
        (
            "Wire",
            cmd("eeschema.InteractiveDrawingLineWireBus.drawWires"),
        ),
        ("Power", cmd("eeschema.InteractiveDrawing.placePowerSymbol")),
        ("Label", cmd("eeschema.InteractiveDrawing.placeLabel")),
        ("Update PCB", cmd("common.Control.updatePcbFromSchematic")),
        ("Sheet", cmd("eeschema.InteractiveDrawing.drawSheet")),
        CANCEL,
        (
            "Text",
            cmd("eeschema.InteractiveDrawing.placeSchematicText"),
        ),
    ],
};
static KICAD_DRAW: Menu = Menu {
    title: "Draw",
    icons: &[],
    items: &[
        (
            "Bus",
            cmd("eeschema.InteractiveDrawingLineWireBus.drawBuses"),
        ),
        (
            "Bus Entry",
            cmd("eeschema.InteractiveDrawing.placeBusWireEntry"),
        ),
        ("Junction", cmd("eeschema.InteractiveDrawing.placeJunction")),
        (
            "No Connect",
            cmd("eeschema.InteractiveDrawing.placeNoConnect"),
        ),
        (
            "Global Label",
            cmd("eeschema.InteractiveDrawing.placeGlobalLabel"),
        ),
        (
            "Lines",
            cmd("eeschema.InteractiveDrawingLineWireBus.drawLines"),
        ),
    ],
};

static BLENDER_OBJECT: Menu = Menu {
    title: "Blender",
    icons: &[],
    items: &[
        ("Move", cmd("blender.move")),
        ("Rotate", cmd("blender.rotate")),
        ("Scale", cmd("blender.scale")),
        ("Edit Mode", cmd("blender.edit_mode")),
        ("Frame All", cmd("blender.frame_all")),
        ("Shading", cmd("blender.shading")),
        ("Undo", cmd("blender.undo")),
        ("Add", cmd("blender.add")),
    ],
};
static BLENDER_MESH: Menu = Menu {
    title: "Mesh",
    icons: &[],
    items: &[
        ("Extrude", cmd("blender.extrude")),
        ("Inset", cmd("blender.inset")),
        ("Bevel", cmd("blender.bevel")),
        ("Loop Cut", cmd("blender.loop_cut")),
        ("Knife", cmd("blender.knife")),
        ("Merge", cmd("blender.merge")),
        ("New Face", cmd("blender.make_edge_face")),
        ("Delete", cmd("blender.delete")),
    ],
};
static BLENDER_VIEW: Menu = Menu {
    title: "View",
    icons: &[],
    items: &[
        ("Frame All", cmd("blender.frame_all")),
        ("Camera", cmd("blender.camera")),
        ("Perspective", cmd("blender.perspective")),
        ("X-Ray", cmd("blender.xray")),
        ("Local View", cmd("blender.local_view")),
        ("Hide", cmd("blender.hide")),
        ("Show Hidden", cmd("blender.show_hidden")),
        ("Shading", cmd("blender.shading")),
    ],
};

static FREECAD_VIEW: Menu = Menu {
    title: "FreeCAD",
    icons: &[],
    items: &[
        ("Fit All", cmd("Std_ViewFitAll")),
        ("Isometric", cmd("Std_ViewIsometric")),
        ("Show/Hide", cmd("Std_ToggleVisibility")),
        ("Fit Selection", cmd("Std_ViewFitSelection")),
        ("Settings", super::Action::Settings),
        ("Redo", cmd("windows.redo")),
        CANCEL,
        ("Undo", cmd("windows.undo")),
    ],
};
static FREECAD_SKETCH: Menu = Menu {
    title: "Sketch",
    icons: &[],
    items: &[
        ("Line", cmd("Sketcher_CreateLine")),
        ("Rectangle", cmd("Sketcher_CreateRectangle")),
        ("Circle", cmd("Sketcher_CreateCircle")),
        ("Arc", cmd("Sketcher_CreateArc")),
        ("Fillet", cmd("Sketcher_CreateFillet")),
        ("Trim", cmd("Sketcher_Trimming")),
        ("External", cmd("Sketcher_Projection")),
        ("Polyline", cmd("Sketcher_CreatePolyline")),
    ],
};
static FREECAD_CONSTRAIN: Menu = Menu {
    title: "Constraints",
    icons: &[],
    items: &[
        ("Dimension", cmd("Sketcher_Dimension")),
        ("Horizontal/Vertical", cmd("Sketcher_ConstrainHorVer")),
        ("Parallel", cmd("Sketcher_ConstrainParallel")),
        ("Perpendicular", cmd("Sketcher_ConstrainPerpendicular")),
        ("Equal", cmd("Sketcher_ConstrainEqual")),
        ("Tangent", cmd("Sketcher_ConstrainTangent")),
        ("Symmetric", cmd("Sketcher_ConstrainSymmetric")),
        ("Lock", cmd("Sketcher_ConstrainLock")),
    ],
};

pub static PROFILES: &[Profile] = &[
    ONSHAPE,
    // Its windows are told apart by their titles.
    Profile {
        title: "KiCad",
        names: &["kicad", "pcbnew", "eeschema", "gerbview", "cvpcb"],
        banks: &[
            (
                "PCB_DRAW_PANEL_GAL",
                &[
                    (MenuKey, Open(&KICAD_PCB)),
                    (K1, cmd("pcbnew.InteractiveRouter.SingleTrack")),
                    (K2, cmd("pcbnew.InteractiveDrawing.via")),
                    (K3, cmd("common.Interactive.search")),
                    (K4, cmd("common.Control.show3DViewer")),
                    (Fit, cmd("common.Control.zoomFitScreen")),
                ],
            ),
            (
                "EDA_3D_CANVAS",
                &[
                    (MenuKey, Open(&KICAD_3D)),
                    (K1, cmd("3DViewer.Control.pivotCenter")),
                    (K2, cmd("common.Control.zoomRedraw")),
                    (K3, cmd("3DViewer.Control.flipView")),
                    (K4, cmd("3DViewer.Control.viewBottom")),
                    (Fit, cmd("common.Control.zoomFitScreen")),
                    (Top, cmd("3DViewer.Control.viewTop")),
                    (Front, cmd("3DViewer.Control.viewFront")),
                    (Right, cmd("3DViewer.Control.viewRight")),
                ],
            ),
            (
                "SCHEMATIC_EDITOR",
                &[
                    (MenuKey, Open(&KICAD_SCHEMATIC)),
                    (K1, cmd("eeschema.InteractiveDrawingLineWireBus.drawWires")),
                    (K2, Open(&KICAD_DRAW)),
                    (K3, cmd("common.Interactive.search")),
                    (K4, cmd("eeschema.InteractiveDrawing.placeSymbol")),
                    (Fit, cmd("common.Control.zoomFitScreen")),
                ],
            ),
        ],
        reads_device: false,
        handles: &[],
    },
    Profile {
        title: "Blender",
        names: &["blender"],
        banks: &[(
            "",
            &[
                (MenuKey, Open(&BLENDER_OBJECT)),
                (K1, cmd("blender.edit_mode")),
                (K2, Open(&BLENDER_MESH)),
                (K3, Open(&BLENDER_VIEW)),
                (K4, cmd("blender.search")),
            ],
        )],
        reads_device: false,
        // Views, and the four of the keyboard, which it types itself
        // (`intern/ghost/intern/GHOST_NDOFManager.cc`).
        handles: &[(
            0xC62B,
            &[Fit, Top, Right, Front, RollCw, Esc, Alt, Shift, Ctrl],
        )],
    },
    // It does nothing with buttons until the user sets that up in it.
    Profile {
        title: "FreeCAD",
        names: &["freecad", "freecad-python3", "freecad-daily", "freecad-git"],
        banks: &[(
            "",
            &[
                (MenuKey, Open(&FREECAD_VIEW)),
                (K1, cmd("Sketcher_Dimension")),
                (K2, Open(&FREECAD_SKETCH)),
                (K3, Open(&FREECAD_CONSTRAIN)),
                (K4, cmd("Std_ToggleVisibility")),
                (Fit, cmd("Std_ViewFitAll")),
                (Top, cmd("Std_ViewTop")),
                (Front, cmd("Std_ViewFront")),
                (Right, cmd("Std_ViewRight")),
                (VirtualKey::RollCw, cmd("Std_ViewRotateRight")),
            ],
        )],
        reads_device: false,
        handles: &[],
    },
    ORCASLICER,
    SOLIDCRAFT,
];

/// Which of KiCad's editors a window is, by its title: `board \u{2014} PCB
/// Editor`.
pub fn bank(title: &str) -> &'static str {
    let editors = [
        ("3D Viewer", "EDA_3D_CANVAS"),
        ("PCB Editor", "PCB_DRAW_PANEL_GAL"),
        ("Footprint Editor", "PCB_DRAW_PANEL_GAL"),
        ("Schematic Editor", "SCHEMATIC_EDITOR"),
        ("Symbol Editor", "SCHEMATIC_EDITOR"),
    ];
    let found = editors.iter().find(|(name, _)| title.contains(name));
    found.map_or("", |e| e.1)
}
