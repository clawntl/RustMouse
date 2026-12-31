#!/usr/bin/env bash
# Makes the packages for Debian and Ubuntu, and for Arch Linux and CachyOS:
#   tools/linux/package.sh <tidy3dmouse-spnavd> <tidy3dmouse-session>
#     <tidy3dmouse-settings> <licenses.txt> <folder for them>
# The driver is built for x86_64-unknown-linux-musl, so it needs no library. The
# others need those of the desktop, and a C library that is not older than that
# of the computer it was built on (Ubuntu 22.04).
# Needs dpkg-deb, bsdtar and zstd.
set -euo pipefail
program=${1:?the program}
session=${2:?the program in the session}
window=${3:?the settings window}
licenses=${4:?licences of the libraries}
to=${5:?folder for the packages}
here=$(cd "$(dirname "$0")/../.." && pwd)
from=$here/packaging/linux
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$here/Cargo.toml" | head -1)
what="Driver for 3Dconnexion's 3D mice, in place of spacenavd"
url=https://github.com/clawntl/Tidy3DMouse
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$to"
to=$(cd "$to" && pwd)

files() {
    install -Dm755 "$program" "$1/usr/lib/tidy3dmouse/tidy3dmouse-spnavd"
    install -Dm755 "$session" "$1/usr/bin/tidy3dmouse-session"
    install -Dm644 -t "$1/etc/xdg/autostart" "$from/tidy3dmouse-session.desktop"
    install -Dm755 "$window" "$1/usr/bin/tidy3dmouse-settings"
    install -Dm644 -t "$1/usr/share/applications" "$from/tidy3dmouse-settings.desktop"
    install -Dm644 "$here/packaging/tidy3dmouse.svg" \
        "$1/usr/share/icons/hicolor/scalable/apps/tidy3dmouse-settings.svg"
    install -Dm644 -t "$1/usr/lib/systemd/system" "$from"/tidy3dmouse-spnavd.{socket,service}
    # The socket is on without anybody having to enable it.
    mkdir -p "$1/usr/lib/systemd/system/sockets.target.wants"
    ln -s ../tidy3dmouse-spnavd.socket "$1/usr/lib/systemd/system/sockets.target.wants/"
    install -Dm644 -t "$1/usr/lib/udev/rules.d" "$from/60-tidy3dmouse.rules"
    install -Dm644 "$from/modules.conf" "$1/usr/lib/modules-load.d/tidy3dmouse.conf"
    install -Dm644 "$licenses" "$1/$2/licenses.txt"
    install -Dm644 "$here/LICENSE" "$1/$2/$3"
}

# Debian and Ubuntu.
deb=$work/deb
files "$deb" usr/share/doc/tidy3dmouse copyright
mkdir "$deb/DEBIAN"
cat > "$deb/DEBIAN/control" <<END
Package: tidy3dmouse
Version: $version
Architecture: amd64
Maintainer: clawntl <63613756+clawntl@users.noreply.github.com>
Installed-Size: $(du -sk "$deb/usr" | cut -f1)
Depends: libc6 (>= 2.35), libgcc-s1, libegl1, libgl1, libwayland-client0, libwayland-egl1, libx11-6, libx11-xcb1, libxcursor1, libxi6, libxkbcommon0, libxkbcommon-x11-0, libxrandr2
Recommends: libnss3-tools, xdg-utils
Conflicts: spacenavd
Replaces: spacenavd
Provides: spacenavd
Section: utils
Priority: optional
Homepage: $url
Description: $what
 Works with every program that uses spacenavd, such as KiCad, FreeCAD and
 Blender. It only runs while one of them does. Another program runs in the user's
 session for the device's keys, radial menus and web pages such as Onshape.
 Tidy3DMouse Settings sets all of it up for each application.
END
script() {
    { echo "#!/bin/sh"; echo "set -e"; cat "$from/scripts.sh"; echo "$2"; } > "$deb/DEBIAN/$1"
    chmod 755 "$deb/DEBIAN/$1"
}
script postinst 'if [ "$1" = configure ]; then tidy3dmouse_start; fi'
script prerm 'if [ "$1" = remove ]; then tidy3dmouse_stop; fi'
script postrm 'if [ "$1" = remove ] || [ "$1" = purge ]; then tidy3dmouse_forget; fi'
dpkg-deb --root-owner-group --build "$deb" "$to/tidy3dmouse_${version}_amd64.deb"

# Arch Linux and CachyOS.
arch=$work/arch
files "$arch" usr/share/licenses/tidy3dmouse LICENSE
cat > "$arch/.PKGINFO" <<END
pkgname = tidy3dmouse
pkgbase = tidy3dmouse
pkgver = $version-1
pkgdesc = $what
url = $url
builddate = $(date +%s)
packager = clawntl
size = $(du -sb "$arch/usr" | cut -f1)
arch = x86_64
license = AGPL-3.0-only
conflict = spacenavd
provides = spacenavd
END
for name in gcc-libs glibc hicolor-icon-theme libglvnd libx11 libxcursor libxi libxkbcommon \
    libxkbcommon-x11 libxrandr wayland; do
    echo "depend = $name" >> "$arch/.PKGINFO"
done
for name in "nss: web pages such as Onshape" "xdg-utils: keys that open files and web pages"; do
    echo "optdepend = $name" >> "$arch/.PKGINFO"
done
{
    cat "$from/scripts.sh"
    echo 'post_install() { tidy3dmouse_start; }'
    echo 'post_upgrade() { tidy3dmouse_start; }'
    echo 'pre_remove() { tidy3dmouse_stop; }'
    echo 'post_remove() { tidy3dmouse_forget; }'
} > "$arch/.INSTALL"
cd "$arch"
owner=(--uid 0 --gid 0 --uname root --gname root)
bsdtar -czf .MTREE --format=mtree "${owner[@]}" \
    --options='!all,use-set,type,uid,gid,mode,time,size,sha256,link' .PKGINFO .INSTALL etc usr
bsdtar -cf - "${owner[@]}" .PKGINFO .INSTALL .MTREE etc usr |
    zstd -q -19 -f -o "$to/tidy3dmouse-$version-1-x86_64.pkg.tar.zst"
ls -l "$to"
