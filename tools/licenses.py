"""Collects the licences of the libraries that are built into Tidy3DMouse, whose
authors want them to go with the programs:

  python tools/licenses.py <file to write> <Cargo.toml> <packages> [<Cargo.toml> <packages>]...

Packages are separated by commas. Libraries that come without a file with their
licence are listed with its name.
"""

import json
import os
import re
import subprocess
import sys
from pathlib import Path

# LICENSES_TARGET: for another system.
TARGET = os.environ.get("LICENSES_TARGET", "x86_64-pc-windows-msvc")
NAMES = re.compile(r"^(licen[sc]e|copying|notice|unlicense|copyright|ofl)", re.I)


def shipped(manifest, roots):
    """What the packages are built from, without what only builds or tests."""
    call = ["cargo", "metadata", "--format-version=1", "--locked", "--filter-platform", TARGET]
    out = subprocess.run([*call, "--manifest-path", manifest], check=True, stdout=subprocess.PIPE)
    data = json.loads(out.stdout)
    packages = {p["id"]: p for p in data["packages"]}
    nodes = {n["id"]: n for n in data["resolve"]["nodes"]}
    members = set(data["workspace_members"])
    todo = [i for i in members if packages[i]["name"] in roots]
    if len(todo) != len(roots):
        sys.exit(f"{manifest}: not all of {roots} are there")
    seen = set()
    while todo:
        at = todo.pop()
        if at in seen:
            continue
        seen.add(at)
        for dep in nodes[at]["deps"]:
            if any(k["kind"] is None for k in dep["dep_kinds"]):
                todo.append(dep["pkg"])
    return [packages[i] for i in seen if packages[i]["source"]]


def texts(package):
    """Its licence files; those of a repository are at its top."""
    folder = Path(package["manifest_path"]).parent
    folders = [folder]
    if package["source"].startswith("git+"):
        folders += [f for f in folder.parents if (f / ".git").exists() or (f / "Cargo.lock").exists()][:1]
    for place in folders:
        files = [f for f in place.rglob("*") if f.is_file() and NAMES.match(f.name)]
        files = [f for f in files if f.suffix.lower() not in (".rs", ".py", ".toml", ".json")]
        if files:
            return [f.read_text("utf-8", "replace").replace("\r\n", "\n").strip() for f in sorted(files)]
    return []


def main():
    out, *rest = sys.argv[1:]
    packages = {}
    for manifest, roots in zip(rest[::2], rest[1::2]):
        for p in shipped(manifest, roots.split(",")):
            packages[p["name"], p["version"]] = p
    sysroot = subprocess.run(["rustc", "--print", "sysroot"], check=True, stdout=subprocess.PIPE, text=True)
    parts, users, missing = [], {}, []
    for (name, version), p in sorted(packages.items()):
        title = f"{name} {version}"
        found = texts(p)
        source = p["repository"] or p["homepage"] or ""
        parts.append(f"{title} - {p['license'] or 'see below'}  {source}".rstrip())
        if not found:
            missing.append((title, p["license"], p["authors"]))
        for text in dict.fromkeys(found):
            users.setdefault(text, []).append(title)
    rust = Path(sysroot.stdout.strip()) / "share/doc/rust"
    for file in sorted(rust.glob("LICENSE*")) + sorted(rust.glob("COPYRIGHT*")):
        if file.is_file() and file.suffix in ("", ".txt"):
            users.setdefault(file.read_text("utf-8", "replace").strip(), []).append("Rust's standard library")
    for title, licence, authors in missing:
        who = ", ".join(authors) or "its authors"
        print(f"no licence file: {title} ({licence}), {who}", file=sys.stderr)
    line = "=" * 78
    text = [
        "Tidy3DMouse is under the AGPL-3.0: https://github.com/clawntl/Tidy3DMouse has its",
        "source code. It is built with these libraries:",
        "",
        *parts,
    ]
    if missing:
        text += ["", "These come without a file with their licence, which is a usual one:", ""]
        text += [f"{t}: {l}. By {', '.join(a) or 'its authors'}" for t, l, a in missing]
    for body, titles in users.items():
        text += ["", line, "For " + ", ".join(titles), line, "", body]
    Path(out).write_text("\n".join(text) + "\n", "utf-8", newline="\n")
    print(f"{len(packages)} libraries, {len(users)} texts, {len(missing)} without a file")


main()
