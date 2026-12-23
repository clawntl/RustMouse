#!/usr/bin/env bash
# Makes the packages for Debian and Ubuntu, and for Arch Linux and CachyOS:
#   tools/linux/package.sh <rustmouse-spnavd> <rustmouse-session>
#     <rustmouse-settings> <licenses.txt> <folder for them>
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
url=https://github.com/clawntl/RustMouse
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$to"
to=$(cd "$to" && pwd)

files() {
    install -Dm755 "$program" "$1/usr/lib/rustmouse/rustmouse-spnavd"
    install -Dm755 "$session" "$1/usr/bin/rustmouse-session"
    install -Dm644 -t "$1/etc/xdg/autostart" "$from/rustmouse-session.desktop"
    install -Dm755 "$window" "$1/usr/bin/rustmouse-settings"
    install -Dm644 -t "$1/usr/share/applications" "$from/rustmouse-settings.desktop"
    install -Dm644 "$here/packaging/rustmouse.svg" \
        "$1/usr/share/icons/hicolor/scalable/apps/rustmouse-settings.svg"
    install -Dm644 -t "$1/usr/lib/systemd/system" "$from"/rustmouse-spnavd.{socket,service}
    # The socket is on without anybody having to enable it.
    mkdir -p "$1/usr/lib/systemd/system/sockets.target.wants"
    ln -s ../rustmouse-spnavd.socket "$1/usr/lib/systemd/system/sockets.target.wants/"
    install -Dm644 -t "$1/usr/lib/udev/rules.d" "$from/60-rustmouse.rules"
    install -Dm644 "$from/modules.conf" "$1/usr/lib/modules-load.d/rustmouse.conf"
    install -Dm644 "$licenses" "$1/$2/licenses.txt"
    install -Dm644 "$here/LICENSE" "$1/$2/$3"
}

# Debian and Ubuntu.
deb=$work/deb
files "$deb" usr/share/doc/rustmouse copyright
mkdir "$deb/DEBIAN"
cat > "$deb/DEBIAN/control" <<END
Package: rustmouse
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
 RustMouse Settings sets all of it up for each application.
END
script() {
    { echo "#!/bin/sh"; echo "set -e"; cat "$from/scripts.sh"; echo "$2"; } > "$deb/DEBIAN/$1"
    chmod 755 "$deb/DEBIAN/$1"
}
script postinst 'if [ "$1" = configure ]; then rustmouse_start; fi'
script prerm 'if [ "$1" = remove ]; then rustmouse_stop; fi'
script postrm 'if [ "$1" = remove ] || [ "$1" = purge ]; then rustmouse_forget; fi'
dpkg-deb --root-owner-group --build "$deb" "$to/rustmouse_${version}_amd64.deb"

# Arch Linux and CachyOS.
arch=$work/arch
files "$arch" usr/share/licenses/rustmouse LICENSE
cat > "$arch/.PKGINFO" <<END
pkgname = rustmouse
pkgbase = rustmouse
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
    echo 'post_install() { rustmouse_start; }'
    echo 'post_upgrade() { rustmouse_start; }'
    echo 'pre_remove() { rustmouse_stop; }'
    echo 'post_remove() { rustmouse_forget; }'
} > "$arch/.INSTALL"
cd "$arch"
owner=(--uid 0 --gid 0 --uname root --gname root)
bsdtar -czf .MTREE --format=mtree "${owner[@]}" \
    --options='!all,use-set,type,uid,gid,mode,time,size,sha256,link' .PKGINFO .INSTALL etc usr
bsdtar -cf - "${owner[@]}" .PKGINFO .INSTALL .MTREE etc usr |
    zstd -q -19 -f -o "$to/rustmouse-$version-1-x86_64.pkg.tar.zst"
ls -l "$to"
