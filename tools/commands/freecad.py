"""Makes bins/rmservice/src/commands/freecad.tsv from FreeCAD's source files:

    python tools/commands/freecad.py <folder with FreeCAD's src>

The source is https://github.com/FreeCAD/FreeCAD, branch
releases/FreeCAD-1-1. Only commands with a shortcut are listed: FreeCAD has no
other way for a 3D mouse to start them.
"""

import re
import sys
from pathlib import Path

FILES = [
    "Gui/CommandDoc.cpp",
    "Gui/CommandLink.cpp",
    "Gui/CommandStd.cpp",
    "Gui/CommandView.cpp",
    "Mod/Assembly/CommandCreateJoint.py",
    "Mod/Assembly/CommandInsertLink.py",
    "Mod/PartDesign/Gui/Command.cpp",
    "Mod/Sketcher/Gui/Command.cpp",
    "Mod/Sketcher/Gui/CommandConstraints.cpp",
    "Mod/Sketcher/Gui/CommandCreateGeo.cpp",
    "Mod/Sketcher/Gui/CommandSketcherTools.cpp",
]
# Our own icons: FreeCAD's are inside its program.
ICONS = {
    "Std_ViewFitAll": "full-screen",
    "Std_ViewFitSelection": "zoom-in",
    "Std_ViewIsometric": "iso",
    "Std_ViewHome": "home",
    "Std_ToggleVisibility": "eye",
    "Std_ViewBoxZoom": "find",
    "Std_BoxSelection": "select-all",
    "Std_DlgPreferences": "settings",
    "Std_Import": "insert",
    "Std_SelectAll": "select-all",
    "Std_ViewRotateLeft": "rotate-left",
    "Std_ViewRotateRight": "rotate-right",
    "Sketcher_Dimension": "dimension",
    "Sketcher_CreatePoint": "point",
    "Sketcher_CreateLine": "line",
    "Sketcher_CreatePolyline": "sketch",
    "Sketcher_CreateArc": "arc",
    "Sketcher_CreateCircle": "circle",
    "Sketcher_CreateEllipseByCenter": "ellipse",
    "Sketcher_CreateRectangle": "rectangle",
    "Sketcher_CreateRegularPolygon": "polygon",
    "Sketcher_CreateSlot": "slot",
    "Sketcher_CreateBSpline": "spline",
    "Sketcher_CreateFillet": "fillet",
    "Sketcher_CreateChamfer": "chamfer",
    "Sketcher_Trimming": "trim",
    "Sketcher_Extend": "extend",
    "Sketcher_Split": "split",
    "Sketcher_Projection": "project",
    "Sketcher_Offset": "offset",
    "Sketcher_Symmetry": "mirror",
    "Sketcher_Translate": "move",
    "Sketcher_Rotate": "circular-pattern",
    "Sketcher_Scale": "scale",
    "Sketcher_ViewSketch": "sketch",
    "Sketcher_ConstrainHorVer": "lock-turn",
    "Sketcher_ConstrainParallel": "layers",
    "Sketcher_ConstrainPerpendicular": "axes",
    "Sketcher_ConstrainEqual": "swap",
    "Sketcher_ConstrainTangent": "arc",
    "Sketcher_ConstrainSymmetric": "mirror",
    "Sketcher_ConstrainLock": "lock",
    "Assembly_InsertLink": "insert",
    "Assembly_CreateJointFixed": "joint",
}
VIEWS = {"Top": "top", "Front": "front", "Right": "right", "Bottom": "bottom", "Left": "left", "Rear": "back"}


def keys(text):
    chords = []
    # "Ctrl+," ends with the key itself.
    for chord in re.split(r",\s*(?=.)", text.strip()):
        parts = re.split(r"\+(?=.)", chord.strip())
        names = {"Return": "Enter", ",": "Comma", "Del": "Delete", "Ins": "Insert", "Esc": "Esc"}
        chords.append("+".join(names.get(p, p.capitalize()) for p in parts))
    return ", ".join(chords)


def main():
    rows = {}
    for file in FILES:
        source = (Path(sys.argv[1]) / file).read_text(encoding="utf-8")
        if file.endswith(".py"):
            found = re.finditer(
                r'"MenuText": QT_TRANSLATE_NOOP\(\s*"(\w+)",\s*"([^"]+)",?\s*\),\s*"Accel": "([^"]+)"', source
            )
            for name, label, accel in (m.groups() for m in found):
                rows[name] = (label, accel)
            continue
        # From one constructor to the next.
        for part in re.split(r"\n\s*:\s*(?:Gui::)?\w+(?=\(\")", source)[1:]:
            name = re.match(r'\("(\w+)"', part)
            label = re.search(r'sMenuText\s*=\s*QT_TR_NOOP\("([^"]+)"\)', part)
            accel = re.search(r'sAccel\s*=\s*"([^"]+)"', part)
            if name and label and accel:
                rows.setdefault(name[1], (label[1], accel[1]))
    lines = []
    for name, (label, accel) in rows.items():
        label = re.sub(r"^&?\d ", "", label.replace("&", "")).strip("\u2026. ")
        side = VIEWS.get(name.removeprefix("Std_View"))
        icon = side or ICONS.get(name, "")
        lines.append("\t".join(("", name, label, icon and "own:" + icon, keys(accel))))
    out = Path(__file__).parents[2] / "bins/rmservice/src/commands/freecad.tsv"
    head = (
        "# FreeCAD 1.1's default shortcuts, made by tools/commands/freecad.py from its source"
        " (LGPL-2.1-or-later). The user can change them there.\n"
    )
    out.write_text(head + "\n".join(sorted(lines)) + "\n", encoding="utf-8", newline="\n")
    unused = [n for n in ICONS if n not in rows]
    print(len(lines), "no such command:", unused)


main()
