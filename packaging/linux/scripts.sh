# What the packages do besides putting their files in place. tools/linux/package.sh
# makes the scripts of both kinds of package from it.

rustmouse_start() {
    # Not in a container or while a system is being installed.
    [ -d /run/systemd/system ] || return 0
    # It has the same socket. Its package is gone, but it may still run.
    systemctl stop spacenavd.service 2>/dev/null || true
    systemctl daemon-reload || true
    udevadm control --reload || true
    modprobe uinput 2>/dev/null || true
    udevadm trigger --subsystem-match=hidraw --action=change || true
    udevadm trigger --subsystem-match=misc --sysname-match=uinput --action=change || true
    systemctl start rustmouse-spnavd.socket || true
}

rustmouse_stop() {
    # The kernel keeps 15 letters of the name. It ends as with Quit.
    pkill -TERM -x rustmouse-sessi 2>/dev/null || true
    [ -d /run/systemd/system ] || return 0
    systemctl stop rustmouse-spnavd.socket rustmouse-spnavd.service || true
}

rustmouse_forget() {
    # The saved settings.
    rm -rf /var/lib/private/rustmouse /var/lib/rustmouse
    [ -d /run/systemd/system ] || return 0
    systemctl daemon-reload || true
    udevadm control --reload || true
}
