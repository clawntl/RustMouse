# The socket of spacenavd

On Linux, applications use a 3D mouse through [spacenavd](https://github.com/FreeSpacenav/spacenavd) and its client library, libspnav. `bins/spnavd` serves the same socket in its place.

Sources: spacenavd 476a17b (`src/proto.h`, `proto.c`, `proto_unix.c`, `event.c`, `dev.c`, `dev_usb_linux.c`, `cfgfile.c`) and libspnav 3cba90f (`src/spnav.c`), both read on 2026-12-23. spacenavd is GPL-3.0, whose section 13 allows combining it with AGPL-3.0.

## 1. Socket

A stream socket at `/run/spnav.sock` (`/var/run` is a link to `/run`) that everybody may connect to. All numbers are `i32` in the computer's byte order.

A client starts with version 0. It may then ask for version 1 with the four bytes `0x7FAA5500 | version`; the answer is the same with the version it gets. As a float this is not a number, so an old server ignores it, and libspnav takes no answer within 300 ms for version 0.

- **Version 0**: the client may send a float at any time, its sensitivity.
- **Version 1**: the client sends requests of 32 bytes: `0x7FAA0000 | request`, then seven values. The answer has the same first number, and in the last value 0 for success or -1.

## 2. Events

32 bytes: the type and seven values.

| Type | | Values | Wanted with |
|---|---|---|---|
| 0 | movement | X, Y, Z, turning about X, Y, Z, milliseconds since the last one | 0x01 |
| 1, 2 | button pressed, released | number, 1 or 0 | 0x02 |
| 3 | device | 0 came or 1 went, number, type, vendor, product | 0x04 |
| 4 | setting changed | the request that asks for it, six values | 0x08 |
| 5 | axis of the device, unchanged | axis, value | 0x10 |
| 6 | button of the device, unchanged | number, 1 or 0 | 0x20 |

Clients get movements and buttons, and with version 1 devices as well, until they ask for something else.

**Axes.** X is right, Y up, and Z away from the user: from the device's X right, Y towards the user, Z down, that is `x, -z, -y`, and the same for turning. It is the frame of SiApp (`rmservice`'s `siapp_frame`). Values of a device whose report descriptor calls them absolute are stretched to -500 to 500; the older devices call them relative and stay as they are, up to about 350. After this come the dead zone (2), the sensitivities, and that of the client.

**Buttons.** The number is the bit in the device's report, except for the SpaceMouse Pro family (`bnhack_smpro`): 0 to 3 are the keys 1 to 4, then Menu, Fit, T, R, F, Roll, Lock (10), Esc, Alt, Shift and Ctrl (14).

## 3. Requests

`bins/spnavd/src/proto.rs` has all numbers. 0x1000 and up are about the client (name, sensitivity, what it wants), 0x2000 about the device (name, file, axes, buttons, USB ID, type), 0x3000 are the settings, each with the next number to ask for it, and 0x3FFE to 0x4000 save them, load them and set them back.

Texts go in pieces of 24 bytes. The last value is the number of bytes that are left, with 0x10000 added after the first piece. Setting a text gets no answer.

## 4. Ours

Differences on purpose:

- systemd opens the socket and starts the server when a client connects. The server ends 10 seconds after the last one has left, and switches the light off. spacenavd always runs.
- It reads `/dev/hidraw*`, with the same report decoder as on Windows. spacenavd reads the kernel's input device and takes it for itself, so that the desktop does not move the pointer with it; ours tells libinput to ignore it with a udev rule.
- `/etc/spnavrc` is read but never written. What a client saves goes to `/var/lib/tidy3dmouse/spnavrc`, which then counts instead.
- All devices move the view. With spacenavd only the one found last does. Questions are about the one used last.
- When a device is unplugged while it moves, clients get the end of the movement and of the buttons.
- A client that does not read gets only the newest movement later; from spacenavd it may miss the end of one.
- With "dominant axis" the strongest direction counts at any time. If two axes of the device are the same axis for clients, they add up.

Requests of our own, with which the settings window and `tidy3dmouse-session` tell the driver what it needs: the driver runs as a user of its own and cannot read anybody's files. spacenavd refuses them.

- `0x5200`, a text: this user's settings as JSON (`crates/options/src/driver.rs`): the speeds of all applications and of single ones, and whether the light stays off. It is answered once the text is complete. The driver keeps them in `/var/lib/tidy3dmouse/user-<number>.json`.
- `0x5201`: the answer is a text with the names of this user's programs that are connected, one in a line. The window offers them when an application is added.
- `0x5202`, a text: the keys that `tidy3dmouse-session` acts on, by application, as JSON (`Keys` in the same file). The driver does not give them to the application as well. It only takes this from a program of that name, and only for as long as that one runs.
- `0x5203`: the key in the first value goes down (second value 1) or up (0) for the application that a key of the device would go to. For keys that `tidy3dmouse-session` took and then does not use.
- `0x5204`, a text: the client speaks for this program from now on. `tidy3dmouse-session` does it for older programs (§5).

Whose program a client is comes from the kernel (`SO_PEERCRED`), and its name from `/proc/<pid>/comm`, or `cmdline` if that one is cut off. So each user's settings are only for their own programs. The speed of the application is applied after everything in `spnavrc` and before the client's own sensitivity. The light follows the user whose program connected last.

Missing:

- serial devices
- pressing keys by spacenavd's own settings (`kbmap`): kept, but requests for it fail, as with a spacenavd without X11. Ours are in the settings window
- the keys of devices whose reports are not known, above all the SpaceMouse Enterprise, which sends most of them in another report

Tests: `bins/spnavd/tests/session.rs` runs the program with a pipe as the device; `tools/linux/session.py` tries the packages with the real libspnav, on Ubuntu with systemd and a virtual SpaceMouse Pro made with uhid, and in containers of Debian and Arch Linux (`.github/workflows/linux.yml`). On Ubuntu it also opens the settings window on a virtual screen and checks that its speed reaches a program that uses libspnav, and tries `tidy3dmouse-session` (§5). Not yet tried with a real device or an application.

## 5. The program in the session

`tidy3dmouse-session` (`bins/session`) does what a system service must not: it sees which application is in front, types, and opens windows. It runs the server of Windows (`bins/rmservice/src/server.rs`) with its own `Platform`, and reads the devices itself. It is one process, started at sign-in by `/etc/xdg/autostart/tidy3dmouse-session.desktop` unless `manual_start` is set, and by the settings window. `--quit` ends it.

- **The application in front**: on X11 `_NET_ACTIVE_WINDOW`. On Wayland a script that KWin takes over D-Bus (`org.kde.kwin.Scripting`, KWin 5 and 6), else `wlr-foreign-toplevel-management`, else the active window of XWayland. GNOME on Wayland has none of these for its own windows.
- **Typing**: XTEST on X11, else two devices made with `/dev/uinput`, a keyboard and a mouse. Letters go by the user's layout, asked of X11 or XWayland, other keys by their place on a US keyboard. A text only has the characters that the layout has.
- **Radial menus** (`crates/radial/src/linux`): a layer of `wlr-layer-shell`, else a window of X11.
- **The driver** is told which keys are taken (`0x5202`) and the speeds, also when a key changes them. The program is connected to it only for that, and while a web page or SolidCraft is, so that the light is on. When it ends, it gives the applications all keys again.
- **Web pages**: the browser bridge ([nlproxy.md](nlproxy.md)), without `siappdll`: its connections go to the server over a channel (`bins/session/src/pages.rs`). The certificate goes into the databases of Firefox, Chromium and their relatives with `certutil`.
- **Older programs**, over X11: a window with the class `magellan_win`, whose number is in the root window's property `CommandEvent`. A program registers its window with a `CommandEvent` message whose third value is 27695, and sets the sensitivity with 27696. Movements and buttons are messages of format 16 (FINDINGS §11.1). Each program is a client of the driver. After spacenavd's `src/proto_x11.c`.

Tests: `bins/session/tests/pages.rs` has the Onshape-like page of the Windows test; `tools/linux/session.py` with `x11` (keys, a text, a menu, an older program with libspnav), `sway` (the virtual keyboard is read back) and `kwin` (the window in front, and that KWin 6.8 shows menus without a problem, but nobody has seen or clicked one there).
