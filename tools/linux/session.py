#!/usr/bin/env python3
"""Tries an installed RustMouse with the real libspnav, as programs use it.

  session.py systemd   as root, on a computer with systemd: the device is made
                       with the kernel's uhid, and the socket starts the server
  session.py window <folder>
                       after "systemd": the settings window, which needs a
                       screen (xvfb-run); puts pictures of it into the folder
  session.py alone     starts the server itself, with a pipe as the device

Made for GitHub's computers and for containers. The virtual SpaceMouse Pro moves
the view of every program that has a 3D mouse open.
"""

import ctypes
import json
import os
import select
import struct
import subprocess
import sys
import tempfile
import time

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


spnav = ctypes.CDLL("libspnav.so.0")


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
        for name, page in [("general", ["general"]), ("kicad", ["KiCad"]), ("add", ["add"]),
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


{"systemd": with_systemd, "window": with_window, "alone": alone}[sys.argv[1]]()
print("all is well")
