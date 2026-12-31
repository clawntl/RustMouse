#!/usr/bin/env bash
# Puts the files of Tidy3DMouse's installer into `package`, under the names they
# are installed with (tidy.toml):
#   tools/package.sh <folder with the 64-bit build> <folder with the 32-bit DLLs>
# Build both with `-C target-feature=+crt-static`: the DLLs are loaded by other
# programs, on computers that may not have Microsoft's C library.
set -euo pipefail
x64=${1:?folder with the 64-bit build}
x86=${2:?folder with the 32-bit DLLs}
to="$(dirname "$0")/../package"
mkdir -p "$to/x64" "$to/x86"
cp "$x64/rmservice.exe" "$to/3DxService.exe"
cp "$x64/remove3dx.exe" "$to/"
# Made by tools/licenses.py.
cp "$x64/licenses.txt" "$to/"
for dll in siappdll spwini TDxNavLib TDxInput; do
  cp "$x64/$dll.dll" "$to/x64/"
  cp "$x86/$dll.dll" "$to/x86/"
done
# SolidWorks only exists for 64 bits.
cp "$x64/Tidy3DMouseSW.dll" "$to/x64/"
