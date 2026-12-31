"""Makes bins/rmservice/src/commands/kicad.tsv, and kicad-linux.tsv with the
actions that have a shortcut, from KiCad's source files:

    python tools/commands/kicad.py <folder with the four files below> <images.tar.gz>

The files are in https://github.com/KiCad/kicad-source-mirror, branch 10.0;
the archive is in share/kicad/resources of an installed KiCad 10.0. Icons that
it does not have are left out.
"""

import re
import sys
import tarfile
from pathlib import Path

# KiCad gives a window the actions with its own prefix and the common ones
# (pcbnew/navlib/nl_pcbnew_plugin_impl.cpp and its siblings).
BANKS = {
    "pcbnew": "PCB_DRAW_PANEL_GAL",
    "eeschema": "SCHEMATIC_EDITOR",
    "3DViewer": "EDA_3D_CANVAS",
    "common": "",
}
FILES = ["actions.cpp", "pcb_actions.cpp", "sch_actions.cpp", "eda_3d_actions.cpp"]


def text(block, method):
    m = re.search(r"\." + method + r'\(\s*(?:_|_HKI)\(\s*((?:"(?:[^"\\]|\\.)*"\s*)+)\)', block)
    joined = m and "".join(re.findall(r'"((?:[^"\\]|\\.)*)"', m[1]))
    return joined and re.sub(r"\.\.\.$|\u2026$", "", joined.replace("&&", "&")).strip()


def hotkey(block):
    """The default shortcut as Tidy3DMouse writes it, or ""."""
    block = re.sub(r"#if defined\( __WXMAC__ \)(.*?)#else(.*?)#endif", r"\2", block, flags=re.S)
    block = re.sub(r"#if defined\( __WXMAC__ \)(.*?)#endif", "", block, flags=re.S)
    m = re.search(r"\.DefaultHotkey\(\s*(.+?)\s*\)\n", block)
    if not m:
        return ""
    parts = re.split(r" \+ ", re.sub(r"static_cast<int>\( (\w+) \)", r"\1", m[1]))
    held = [{"MD_CTRL": "Ctrl", "MD_ALT": "Alt", "MD_SHIFT": "Shift"}[p] for p in parts[:-1]]
    key = parts[-1].strip("'") if parts[-1] != "' '" else "Space"
    named = {"WXK_BACK": "Backspace", "WXK_RETURN": "Enter", ",": "Comma", "\\\\": "\\"}
    # On a US keyboard.
    shifted = {"~": "`", "{": "[", "}": "]", "<": "Comma", ">": ".", "?": "/", "+": "="}
    if key in shifted:
        held.append("Shift")
        key = shifted[key]
    if key in named:
        key = named[key]
    elif key.startswith("WXK_"):
        name = key[4:]
        key = {"PAGEUP": "PageUp", "PAGEDOWN": "PageDown"}.get(name, name.capitalize())
    elif not re.fullmatch(r"[A-Z0-9]|Space|Comma|[-=./;`\[\]]", key):
        return ""
    return "+".join(dict.fromkeys(held + [key]))


def main():
    rows = {}
    typed = {}
    with tarfile.open(sys.argv[2]) as archive:
        icons = {name.split("/")[-1] for name in archive.getnames()}
    for file in FILES:
        source = (Path(sys.argv[1]) / file).read_text(encoding="utf-8")
        for block in re.split(r"\nTOOL_ACTION\s+\w+::", source)[1:]:
            name = re.search(r'\.Name\(\s*"([^"]+)"', block)
            label = text(block, "FriendlyName") or text(block, "MenuText")
            icon = re.search(r"\.Icon\(\s*BITMAPS::(\w+)", block)
            bank = name and BANKS.get(name[1].split(".")[0])
            if label and bank is not None:
                known = icon and icon[1] + "_64.png" in icons
                rows[name[1]] = (bank, name[1], label, "app:" + icon[1] if known else "")
                if keys := hotkey(block):
                    typed[name[1]] = rows[name[1]] + (keys,)
    out = Path(__file__).parents[2] / "bins/rmservice/src/commands/kicad.tsv"
    head = "# KiCad 10.0's actions, made by tools/commands/kicad.py from its source (GPL-3.0-or-later).\n"
    lines = sorted("\t".join(row) for row in rows.values())
    out.write_text(head + "\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    out = out.with_name("kicad-linux.tsv")
    head = (
        "# KiCad 10.0's actions with a default shortcut, made by tools/commands/kicad.py from its"
        " source (GPL-3.0-or-later). The user can change them there.\n"
    )
    lines = sorted("\t".join(row) for row in typed.values())
    out.write_text(head + "\n".join(lines) + "\n", encoding="utf-8", newline="\n")
    print(len(rows), len(typed))


main()
