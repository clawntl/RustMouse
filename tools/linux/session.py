#!/usr/bin/env python3
"""Tries an installed RustMouse with the real libspnav, as programs use it.

  session.py systemd   as root, on a computer with systemd: the device is made
                       with the kernel's uhid, and the socket starts the server
  session.py window <folder>
                       after "systemd": the settings window, which needs a
                       screen (xvfb-run); puts pictures of it into the folder
  session.py x11 <folder>
  session.py sway <folder>
                       after "systemd": keys, menus and older programs with
                       rustmouse-session, on a screen of X11 (xvfb-run), and
                       keys and menus on Wayland, for which it starts sway
  session.py kwin <folder>
                       the same for KDE's window manager, which it starts, with
                       a pipe as the device and without the driver. Not as root
  session.py alone     starts the server itself, with a pipe as the device

Made for GitHub's computers and for containers. The virtual SpaceMouse Pro moves
the view of every program that has a 3D mouse open.
"""

import ctypes
import glob
import json
import os
import select
import struct
import subprocess
import sys
import tempfile
import time
import zlib

PROGRAM = "/usr/lib/rustmouse/rustmouse-spnavd"
SERVICE = "rustmouse-spnavd.service"
SOCKET = "rustmouse-spnavd.socket"
NAME = "3Dconnexion SpaceMouse Pro"
# Made up after the reports of a SpaceMouse Pro: X, Y, Z and Rx, Ry, Rz as
# relative axes, 32 button bits, and an output report for the light.
AXES = "16 a2fe 26 5e01 36 88fa 46 7805 75 10 95 03 81 06"
DESCRIPTOR = bytes.fromhex(
    "0501 0908 a101"
    f"a100 8501 0930 0931 0932 {AXES} c0"
    f"a100 8502 0933 0934 0935 {AXES} c0"
    "a102 8503 0509 1901 2920 1500 2501 3500 4500 7501 9520 8102 c0"
    "a102 8504 0508 094b 1500 2501 7501 9501 9102 9507 9103 c0"
    "c0"
)


class Uhid:
    """A device that the kernel makes for us (linux/uhid.h)."""

    def __init__(self):
        self.fd = os.open("/dev/uhid", os.O_RDWR)
        head = struct.pack("<I128s64s64sHHIIII", 11, NAME.encode(), b"test", b"",
                           len(DESCRIPTOR), 3, 0x046D, 0xC62B, 0x111, 0)
        os.write(self.fd, head + DESCRIPTOR)
        self.lights = []

    def report(self, data):
        os.write(self.fd, struct.pack("<IH", 12, len(data)) + data)

    def light(self):
        """What the light was told since the last time."""
        while select.select([self.fd], [], [], 0.5)[0]:
            event = os.read(self.fd, 4380)
            if struct.unpack_from("<I", event)[0] == 6:
                size = struct.unpack_from("<H", event, 4 + 4096)[0]
                self.lights.append(event[4 : 4 + size])
        out, self.lights = self.lights, []
        return out

    def close(self):
        os.close(self.fd)


class Pipe:
    """A device that is only a pipe, for a server that is told to look there."""

    def __init__(self, folder):
        about = f"{folder}/sys/hidraw0/device"
        os.makedirs(about)
        os.makedirs(f"{folder}/dev")
        with open(f"{about}/report_descriptor", "wb") as f:
            f.write(DESCRIPTOR)
        with open(f"{about}/uevent", "w") as f:
            f.write(f"HID_ID=0003:0000046D:0000C62B\nHID_NAME={NAME}\n")
        os.mkfifo(f"{folder}/dev/hidraw0")
        self.fd = os.open(f"{folder}/dev/hidraw0", os.O_RDWR)

    def report(self, data):
        os.write(self.fd, data)
        # A pipe does not keep them apart.
        time.sleep(0.05)

    def close(self):
        os.close(self.fd)


class Event(ctypes.Structure):
    """spnav_event: motion is x, y, z, rx, ry, rz, period; button is press, bnum."""

    _fields_ = [("type", ctypes.c_int), ("v", ctypes.c_int * 15)]


spnav = ctypes.CDLL("libspnav.so.0") if sys.argv[1] != "kwin" else None


def events(count):
    out = []
    end = time.time() + 5
    while len(out) < count and time.time() < end:
        e = Event()
        if spnav.spnav_poll_event(ctypes.byref(e)):
            # Devices (3) come and go, and only newer versions tell.
            if e.type in (1, 2):
                out.append((e.type, *e.v[: 6 if e.type == 1 else 2]))
        else:
            time.sleep(0.005)
    return out


def check(what, got, expect):
    if got != expect:
        sys.exit(f"FAILED: {what}: {got}, not {expect}")
    print(f"ok: {what}")


def use(device):
    """What a program does. The server has the device already."""
    device.report(bytes([1]) + struct.pack("<3h", 100, -200, 300))
    device.report(bytes([2]) + struct.pack("<3h", 10, 20, -30))
    device.report(bytes([1]) + bytes(6))
    device.report(bytes([2]) + bytes(6))
    expect = [(1, 100, -300, 200, 0, 0, 0), (1, 100, -300, 200, 10, 30, -20),
              (1, 0, 0, 0, 10, 30, -20), (1, 0, 0, 0, 0, 0, 0)]
    check("movements", events(4), expect)
    # Key 1, Menu, and Ctrl.
    for bit, number in [(12, 0), (0, 4), (25, 14)]:
        device.report(bytes([3]) + (1 << bit).to_bytes(4, "little"))
        device.report(bytes([3]) + bytes(4))
        check(f"button {number}", events(2), [(2, 1, number), (2, 0, number)])


def newer():
    """The questions of protocol 1, which older versions of libspnav lack."""
    if not hasattr(spnav, "spnav_protocol"):
        print("this libspnav only has protocol 0")
        return False
    check("protocol", spnav.spnav_protocol(), 1)
    name = ctypes.create_string_buffer(256)
    spnav.spnav_dev_name(name, 256)
    check("name", name.value.decode(), NAME)
    check("buttons", spnav.spnav_dev_buttons(), 15)
    check("axes", spnav.spnav_dev_axes(), 6)
    return True


def systemctl(*args):
    return subprocess.run(["systemctl", *args], capture_output=True, text=True).stdout.strip()


def with_systemd():
    check("socket", systemctl("is-active", SOCKET), "active")
    check("nothing runs yet", systemctl("is-active", SERVICE), "inactive")
    device = Uhid()
    time.sleep(1)
    subprocess.run(["udevadm", "settle"], check=True)
    folder = next(f for f in os.listdir("/sys/class/hidraw")
                  if NAME in open(f"/sys/class/hidraw/{f}/device/uevent").read())
    node = os.stat(f"/dev/{folder}")
    check("rights of the device", oct(node.st_mode & 0o777), "0o660")
    about = subprocess.run(["udevadm", "info", "--export-db"], capture_output=True, text=True).stdout
    ignored = [p for p in about.split("\n\n") if "LIBINPUT_IGNORE_DEVICE=1" in p]
    check("the desktop leaves it alone", bool(ignored), True)
    device.light()

    check("libspnav connects", spnav.spnav_open(), 0)
    time.sleep(1)
    check("the server runs", systemctl("is-active", SERVICE), "active")
    check("light on", device.light(), [b"\x04\x01"])
    use(device)
    if newer():
        spnav.spnav_cfg_set_sens.argtypes = [ctypes.c_float]
        spnav.spnav_cfg_get_sens.restype = ctypes.c_float
        check("a setting", spnav.spnav_cfg_set_sens(2.0), 0)
        check("saved", spnav.spnav_cfg_save(), 0)
    spnav.spnav_close()

    time.sleep(13)
    check("it ended by itself", systemctl("is-active", SERVICE), "inactive")
    check("light off", device.light(), [b"\x04\x00"])
    check("socket is still there", systemctl("is-active", SOCKET), "active")
    check("libspnav connects again", spnav.spnav_open(), 0)
    time.sleep(1)
    if hasattr(spnav, "spnav_cfg_get_sens"):
        check("the setting is still there", spnav.spnav_cfg_get_sens(), 2.0)
        check("back to normal", spnav.spnav_cfg_reset() or spnav.spnav_cfg_save(), 0)
    use(device)

    # Unplugged while the cap is held, and plugged in again.
    device.report(bytes([1]) + struct.pack("<3h", 100, 0, 0))
    check("one movement", events(1), [(1, 100, 0, 0, 0, 0, 0)])
    device.close()
    check("it stops when unplugged", events(1), [(1, 0, 0, 0, 0, 0, 0)])
    device = Uhid()
    time.sleep(4)
    use(device)
    spnav.spnav_close()
    device.close()


def with_window():
    pictures = os.path.abspath(sys.argv[2])
    os.makedirs(pictures, exist_ok=True)
    device = Uhid()
    with open("/proc/self/comm") as f:
        own = f.read().strip()
    with tempfile.TemporaryDirectory() as folder:
        path = f"{folder}/settings.json"
        with open(path, "w") as f:
            json.dump({"speed": {"overall": 3.0}, "light": "off",
                       "apps": {own: {"speed": {"overall": 2.0}}}}, f)
        # As if KiCad was installed, and nothing else.
        os.makedirs(f"{folder}/applications")
        with open(f"{folder}/applications/org.kicad.kicad.desktop", "w") as f:
            f.write("[Desktop Entry]\nName=KiCad\nExec=kicad %f\n")
        os.environ["XDG_DATA_HOME"] = folder
        args = ["rustmouse-settings", "--settings", path]
        window = subprocess.Popen(args)
        time.sleep(8)
        check("the window is open", window.poll(), None)
        check("libspnav connects", spnav.spnav_open(), 0)
        time.sleep(1)
        device.report(bytes([1]) + struct.pack("<3h", 100, -200, 300))
        check("the speed of this program", events(1), [(1, 200, -600, 400, 0, 0, 0)])
        check("light off", device.light()[-1:], [b"\x04\x00"])
        for name, page in [("general", ["general"]), ("kicad", ["KiCad", "speed"]),
                           ("keys", ["KiCad", "SCHEMATIC_EDITOR", "K1"]),
                           ("menu", ["KiCad", "SCHEMATIC_EDITOR", "Menu", "1"]), ("add", ["add"]),
                           ("test", ["test", "sample"]), ("settings", ["settings"])]:
            for look in ["dark", "light"]:
                file = f"{pictures}/{name}-{look}.png"
                subprocess.run([*args, "--look", look, "--screenshot", file, "--page", *page],
                               check=True, timeout=60)
                check(f"picture {name}, {look}", os.path.getsize(file) > 10000, True)
        spnav.spnav_close()
        window.terminate()
        window.wait(5)
    device.close()


# The bits of the device's keys in its reports.
MENU, K1, K2, K3, ESC = 0, 12, 13, 14, 22
# What they do in the tests, for a program and for the older one.
KEYS = {
    "K1": {"keys": "Ctrl+S"},
    "K2": {"text": "Hi, RustMouse!"},
    "Menu": {"menu": {"title": "Test", "items": [
        {"label": n, "does": {"text": n}, "icon": f"own:{i}"}
        for n, i in [("Top", "star"), ("Right", "gear"), ("Bottom", "home"), ("Left", "check")]
    ]}},
}


def press(device, bit):
    device.report(bytes([3]) + (1 << bit).to_bytes(4, "little"))
    time.sleep(0.05)
    device.report(bytes([3]) + bytes(4))


class Session:
    """rustmouse-session, with settings of its own."""

    def __init__(self, folder, apps, *args):
        os.environ["XDG_CONFIG_HOME"] = f"{folder}/config"
        os.environ["XDG_DATA_HOME"] = f"{folder}/data"
        os.environ["RUSTMOUSE_LOG"] = "debug"
        os.makedirs(f"{folder}/config/RustMouse")
        with open(f"{folder}/config/RustMouse/settings.json", "w") as f:
            json.dump({"apps": {a: {"buttons": {"": KEYS}} for a in apps}}, f)
        self.log = f"{folder}/session.log"
        with open(self.log, "w") as f:
            self.process = subprocess.Popen(["rustmouse-session", *args], stderr=f)
        time.sleep(3)
        self.has("running")

    def has(self, text, seconds=10):
        """Waits until it has said something."""
        end = time.time() + seconds
        while time.time() < end:
            with open(self.log) as f:
                if text in f.read():
                    print(f"ok: it said {text!r}")
                    return
            time.sleep(0.1)
        sys.exit(f"FAILED: it did not say {text!r}")

    def quit(self):
        check("another one asks it to end", subprocess.run(["rustmouse-session", "--quit"]).returncode, 0)
        check("it ended", self.process.wait(5), 0)

    def show(self):
        with open(self.log) as f:
            print("--- rustmouse-session said:", f.read(), "---", sep="\n")


def listen():
    """What a program gets, for another test."""
    spnav.spnav_open()
    print(json.dumps(events(2)))
    sys.exit()


class XWindow:
    """A window of X11 with the keyboard, in front as window managers say it."""

    def __init__(self, name):
        self.x = ctypes.CDLL("libX11.so.6")
        self.test = ctypes.CDLL("libXtst.so.6")
        for f in ["XOpenDisplay", "XKeysymToString"]:
            getattr(self.x, f).restype = ctypes.c_void_p
        for f in ["XDefaultRootWindow", "XCreateSimpleWindow", "XInternAtom", "XLookupKeysym"]:
            getattr(self.x, f).restype = ctypes.c_ulong
        self.x.XKeysymToString.argtypes = [ctypes.c_ulong]
        self.d = d = ctypes.c_void_p(self.x.XOpenDisplay(None))
        root = ctypes.c_ulong(self.x.XDefaultRootWindow(d))
        self.w = ctypes.c_ulong(self.x.XCreateSimpleWindow(d, root, 0, 0, 1280, 1024, 0, 0, 0x406080))
        self.x.XSelectInput(d, self.w, ctypes.c_long(3))
        self.put(self.w, "WM_CLASS", 31, 8, f"{name}\0{name}\0".encode())
        self.x.XMapWindow(d, self.w)
        self.x.XSync(d, 0)
        self.x.XSetInputFocus(d, self.w, 0, ctypes.c_ulong(0))
        self.put(root, "_NET_ACTIVE_WINDOW", 33, 32, struct.pack("<Q", self.w.value))

    def put(self, window, name, kind, size, data):
        atom = ctypes.c_ulong(self.x.XInternAtom(self.d, name.encode(), 0))
        count = len(data) if size == 8 else len(data) // 8
        self.x.XChangeProperty(self.d, window, atom, ctypes.c_ulong(kind), size, 0, data, count)
        self.x.XSync(self.d, 0)

    def events(self, seconds):
        end = time.time() + seconds
        while time.time() < end:
            if self.x.XPending(self.d):
                e = ctypes.create_string_buffer(192)
                self.x.XNextEvent(self.d, e)
                yield e
            else:
                time.sleep(0.005)

    def keys(self):
        """The keys that arrived, and the text that they make."""
        keys, text = [], ""
        for e in self.events(1.5):
            kind = struct.unpack_from("<i", e)[0]
            if kind in (2, 3):
                sym = self.x.XLookupKeysym(e, 0)
                keys.append((ctypes.string_at(self.x.XKeysymToString(sym)).decode(), kind == 2))
                out = ctypes.create_string_buffer(8)
                if kind == 2:
                    size = self.x.XLookupString(e, out, 8, None, None)
                    text += out.raw[:size].decode()
        return keys, text

    def pointer(self, x, y):
        self.test.XTestFakeMotionEvent(self.d, -1, x, y, ctypes.c_ulong(0))
        self.x.XSync(self.d, 0)
        time.sleep(0.4)

    def click(self):
        for down in [1, 0]:
            self.test.XTestFakeButtonEvent(self.d, 1, down, ctypes.c_ulong(0))
            self.x.XSync(self.d, 0)
            time.sleep(0.1)


def on_x11():
    pictures = os.path.abspath(sys.argv[2])
    os.makedirs(pictures, exist_ok=True)
    device = Uhid()
    with open("/proc/self/comm") as f:
        own = f.read().strip()
    window = XWindow("testwindow")
    with tempfile.TemporaryDirectory() as folder:
        os.environ["XDG_RUNTIME_DIR"] = folder
        session = Session(folder, ["testwindow", own])
        try:
            session.has('class: "testwindow"')
            check("libspnav connects", spnav.spnav_open(), 0)
            time.sleep(1)
            window.keys()
            press(device, K1)
            keys = [("Control_L", True), ("s", True), ("s", False), ("Control_L", False)]
            check("a shortcut", window.keys()[0], keys)
            press(device, K2)
            check("a text", window.keys()[1], "Hi, RustMouse!")
            press(device, K3)
            check("only the key that is not ours", events(2), [(2, 1, 2), (2, 0, 2)])

            window.pointer(640, 500)
            press(device, MENU)
            time.sleep(1)
            window.pointer(640, 400)
            subprocess.run(["import", "-window", "root", f"{pictures}/menu-x11.png"], check=True)
            window.click()
            check("the item at the top", window.keys()[1], "Top")
            press(device, MENU)
            time.sleep(1)
            press(device, ESC)
            check("Esc of the device only closes it", window.keys()[1], "")
            window.click()
            check("it is closed", window.keys()[1], "")
            spnav.spnav_close()

            # The older protocol, with messages between windows.
            spnav.spnav_x11_open.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
            check("an older program", spnav.spnav_x11_open(window.d, window.w), 0)
            session.has("older program")
            time.sleep(1)
            device.report(bytes([1]) + struct.pack("<3h", 100, -200, 300))
            device.report(bytes([1]) + bytes(6))
            press(device, K3)
            got = []
            for e in window.events(2):
                event = Event()
                if spnav.spnav_x11_event(e, ctypes.byref(event)):
                    got.append((event.type, *event.v[: 6 if event.type == 1 else 2]))
            expect = [(1, 100, -300, 200, 0, 0, 0), (1, 0, 0, 0, 0, 0, 0), (2, 1, 2), (2, 0, 2)]
            check("its movements and buttons", got, expect)
            spnav.spnav_close()

            session.quit()
            # Another program, as this libspnav does not open twice after X11.
            other = subprocess.Popen([sys.executable, __file__, "listen"], stdout=subprocess.PIPE)
            time.sleep(2)
            press(device, K1)
            check("programs have every key again", json.loads(other.communicate()[0]),
                  [[2, 1, 0], [2, 0, 0]])
        finally:
            session.show()
            session.process.kill()
    device.close()


class Typed:
    """What the virtual keyboard sends."""

    def __init__(self):
        for path in glob.glob("/sys/class/input/event*/device/name"):
            with open(path) as f:
                if f.read().strip() == "RustMouse keyboard":
                    self.fd = os.open(f"/dev/input/{path.split('/')[4]}", os.O_RDONLY | os.O_NONBLOCK)

    def keys(self):
        time.sleep(1)
        out = []
        while select.select([self.fd], [], [], 0)[0]:
            _, _, kind, code, value = struct.unpack("<qqHHi", os.read(self.fd, 24))
            if kind == 1:
                out.append((code, value))
        return out


def with_window_open(folder, session, use):
    """Uses a window of Wayland: our own settings."""
    args = ["rustmouse-settings", "--settings", f"{folder}/other.json", "--page", "test"]
    window = subprocess.Popen(args)
    try:
        session.has('class: "rustmouse-settings"', 20)
        time.sleep(1)
        check("the window is open", window.poll(), None)
        use()
    finally:
        window.terminate()
        window.wait(5)


def start_desktop(folder, name, args, **env):
    os.environ["XDG_RUNTIME_DIR"] = folder
    os.environ["XDG_SESSION_TYPE"] = "wayland"
    os.environ.pop("DISPLAY", None)
    desktop = subprocess.Popen(args, env={**os.environ, **env})
    end = time.time() + 20
    while time.time() < end:
        there = [f for f in glob.glob(f"{folder}/wayland-*") if not f.endswith(".lock")]
        if there:
            os.environ["WAYLAND_DISPLAY"] = os.path.basename(there[0])
            time.sleep(2)
            check(f"{name} runs", desktop.poll(), None)
            return desktop
        time.sleep(0.1)
    sys.exit(f"FAILED: {name} does not start")


def on_sway():
    pictures = os.path.abspath(sys.argv[2])
    os.makedirs(pictures, exist_ok=True)
    device = Uhid()
    with tempfile.TemporaryDirectory() as folder:
        with open(f"{folder}/config", "w") as f:
            f.write("output HEADLESS-1 resolution 1280x900\nxwayland disable\n")
        desktop = start_desktop(folder, "sway", ["sway", "-c", f"{folder}/config"],
                                WLR_BACKENDS="headless", WLR_LIBINPUT_NO_DEVICES="1",
                                WLR_RENDERER="pixman")
        session = Session(folder, ["rustmouse-settings"])
        typed = Typed()

        def use():
            press(device, K1)
            check("a shortcut", typed.keys(), [(29, 1), (31, 1), (31, 0), (29, 0)])
            press(device, K2)
            check("a text", typed.keys()[:6], [(42, 1), (35, 1), (35, 0), (42, 0), (23, 1), (23, 0)])
            press(device, MENU)
            time.sleep(1)
            subprocess.run(["grim", f"{pictures}/menu-sway.png"], check=True)
            press(device, ESC)
            check("Esc of the device only closes it", [k for k in typed.keys() if k[1]], [])
            press(device, ESC)
            check("then it is a key", typed.keys(), [(1, 1), (1, 0)])

        try:
            with_window_open(folder, session, use)
            session.quit()
        finally:
            session.show()
            session.process.kill()
            desktop.terminate()
            desktop.wait(10)
    device.close()


def png(file, width, height, stride, bgra):
    """Writes a picture of KWin's."""
    rows = []
    for y in range(height):
        row = bytearray(bgra[y * stride : y * stride + width * 4])
        row[0::4], row[2::4] = row[2::4], row[0::4]
        rows.append(b"\0" + bytes(row))
    def part(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    head = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    with open(file, "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + part(b"IHDR", head)
                + part(b"IDAT", zlib.compress(b"".join(rows))) + part(b"IEND", b""))


def kwin_picture(file):
    import dbus

    screen = dbus.SessionBus().get_object("org.kde.KWin", "/org/kde/KWin/ScreenShot2")
    read, write = os.pipe()
    about = screen.CaptureWorkspace(dbus.Dictionary({}, signature="sv"), dbus.types.UnixFd(write),
                                    dbus_interface="org.kde.KWin.ScreenShot2")
    os.close(write)
    with os.fdopen(read, "rb") as f:
        data = f.read()
    png(file, int(about["width"]), int(about["height"]), int(about["stride"]), data)


def on_kwin():
    # KWin looks for programs on the bus of the session.
    if "DBUS_SESSION_BUS_ADDRESS" not in os.environ:
        os.execvp("dbus-run-session", ["dbus-run-session", sys.executable, *sys.argv])
    pictures = os.path.abspath(sys.argv[2])
    os.makedirs(pictures, exist_ok=True)
    with tempfile.TemporaryDirectory() as folder:
        os.chmod(folder, 0o700)
        device = Pipe(folder)
        args = ["kwin_wayland", "--virtual", "--width", "1280", "--height", "900", "--no-lockscreen"]
        desktop = start_desktop(folder, "KWin", args, KWIN_SCREENSHOT_NO_PERMISSION_CHECKS="1")
        session = Session(folder, ["rustmouse-settings"], "--sys", f"{folder}/sys",
                          "--dev", f"{folder}/dev")

        def use():
            for _ in range(3):
                press(device, MENU)
                time.sleep(1.5)
                check("KWin runs with the menu", desktop.poll(), None)
                press(device, ESC)
                time.sleep(1)
                check("and after it", desktop.poll(), None)
            with open(session.log) as f:
                check("the menu had no problem", "radial menu failed" in f.read(), False)
            kwin_picture(f"{pictures}/closed-kwin.png")
            press(device, MENU)
            time.sleep(1.5)
            kwin_picture(f"{pictures}/menu-kwin.png")
            press(device, ESC)
            time.sleep(1)

        try:
            session.has("KDE tells which window is in front")
            with_window_open(folder, session, use)
            session.quit()
        finally:
            session.show()
            session.process.kill()
            desktop.terminate()
            desktop.wait(10)
        device.close()


def alone():
    with tempfile.TemporaryDirectory() as folder:
        device = Pipe(folder)
        args = ["--sys", f"{folder}/sys", "--dev", f"{folder}/dev"]
        args += ["--settings", f"{folder}/spnavrc", "--socket", f"{folder}/spnav.sock"]
        server = subprocess.Popen([PROGRAM, *args])
        os.environ["SPNAV_SOCKET"] = f"{folder}/spnav.sock"
        # Python's own environment does not reach C before this.
        ctypes.CDLL(None).setenv(b"SPNAV_SOCKET", f"{folder}/spnav.sock".encode(), 1)
        time.sleep(1)
        try:
            check("libspnav connects", spnav.spnav_open(), 0)
            newer()
            use(device)
            spnav.spnav_close()
        finally:
            server.terminate()
        check("it ends when asked", server.wait(5), 0)


MODES = {"systemd": with_systemd, "window": with_window, "x11": on_x11, "sway": on_sway,
         "kwin": on_kwin, "alone": alone, "listen": listen}
MODES[sys.argv[1]]()
print("all is well")
