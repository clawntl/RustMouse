# Tidy3DMouse

An open-source replacement, written in Rust, for the 3Dconnexion 3DxWare driver on Windows. It runs SpaceMouse devices without any of 3Dconnexion's software.

> **Status: early.** The installer is on the [releases page](https://github.com/clawntl/Tidy3DMouse/releases/latest). It is not signed, so Windows warns before it runs. What is new is in [CHANGELOG.md](CHANGELOG.md). So far the installer has replaced the real 3DxWare on one computer, on the second try. The applications below work with the installed version. See [what is left](docs/PLAN.md#5-what-is-left).

## What works

Tested by hand with a SpaceMouse Pro, on Windows, also with Tidy3DMouse installed in place of 3DxWare (2026-12-23):

| Application | Works through |
|---|---|
| SolidWorks | Magellan window messages. Tested with 3Dconnexion's own add-in installed. Ours moves the view and the selected part of an assembly, and runs the view keys, in SolidWorks |
| Fusion | `siappdll.dll` |
| KiCad | `TDxNavLib.dll` |
| Onshape, in a browser | the browser bridge, once it is set up in the settings window |
| OrcaSlicer | the device itself; Tidy3DMouse adds the buttons and menus. It is slower than with 3DxWare, whose Windows driver enlarged the movements. Set the speeds in OrcaSlicer, in the Prepare tab under View, Show 3Dconnexion Settings: Translate 25, Zoom 3 and Rotation 3 worked well |

There is also:

- **SolidCraft support** through its navigation bridge, once that is turned on in SolidCraft.
- **TDxInput**, the COM interface for scripts and older programs. No application that uses it was available, so it is tested with our own client.
- **Radial menus** on the Menu button, and on other keys in some applications.
- **A settings window**: speeds, and what each key does in each application on a short, long or double press. Its Test page has a 3D part that the device moves, and shows the six directions and the keys. It can be light or dark.
- **A tray icon** with the device, the status light, the motion, the speed, the settings and Quit.
- **Updates**: it looks for new versions on GitHub every 6 hours and says when there is one. It installs one only when you click, and you can switch the checks off.

### Devices

Only the SpaceMouse Pro has been tested. The other 3Dconnexion devices are recognised and drawn in the settings window, but their keys can't be set up yet, because the signals of their buttons are not known. The colour screens of the larger devices, wireless pairing and firmware updates are not supported.

### Linux and macOS

Linux is being worked on, for Arch, CachyOS, Debian and Ubuntu. **So far it has only been tested on GitHub's computers with a virtual device**, never with a real one or in a real application, and there is no release: the packages are the artifacts of the [CI runs](https://github.com/clawntl/Tidy3DMouse/actions/workflows/linux.yml). They have:

- a driver that programs such as KiCad, FreeCAD and Blender use in place of spacenavd, and only runs while one of them does
- a program in the user's session for the keys: shortcuts, text, and radial menus, in the application in front. It has a tray icon, and starts at sign-in unless you switch that off
- the browser bridge for Onshape. The settings window sets it up; Onshape also needs a small script in the browser, which the window opens
- the older protocol over X11
- the settings window, as on Windows but without updates

On Wayland, KDE, Sway and similar desktops tell which application is in front. GNOME does not, so there every application has the same keys, and menus open as a window of X11. To type on Wayland, the packages allow the user who sits at the computer to make a virtual keyboard (`/dev/uinput`), which then every program of that user may do. Before you remove the package, turn off web pages in the settings window: that takes the certificate out of your browsers.

macOS may follow: see [the plan](docs/PLAN.md#51-linux-and-macos).

### Not planned

The Solid Edge, Photoshop, Unity and Unreal add-ins, and the mode in which the device acts as a keyboard, mouse or joystick. A key can still press a keyboard shortcut.

## Goals

1. **Full compatibility.** Applications that work with the official driver keep working: those that use `siappdll.dll`, the Navigation Library, TDxInput, the browser bridge or the old Magellan messages, and SolidWorks.
2. **No 3DxWare files at all.** Tidy3DMouse is installed *instead of* 3DxWare, not on top of it. Its installer removes 3DxWare, after asking.
3. **No modification of other software.** It only uses the ways of extending an application that the application itself offers.
4. **Nothing running for no reason.** The official driver keeps about five processes and a service running (about 156 MB measured) and is hard to shut down. Tidy3DMouse has one background program. It starts with Windows unless you switch that off, and then starts only when an application needs it and ends after a minute without one. Quit really quits.
5. **Written in Rust.**

## Building

You need Windows, Rust 1.95 or newer, and Microsoft's C++ build tools.

```powershell
cargo build --release -p rmservice -p tidy3dmouse-ui
```

This makes the background program, `rmservice.exe` (installed as `3DxService.exe`), and the settings window, `tidy3dmouse-settings.exe`. Quit 3DxWare before you start `rmservice.exe --stay`: only one of them can serve the device. Applications find Tidy3DMouse's DLLs only once it is installed. `tools/package.sh` and `tidy.toml` describe the installer, which [CI](.github/workflows/installer.yml) builds and tests, and from which it makes releases. `tools/licenses.py` collects the licences of the libraries that go with it.

For Linux, build `tidy3dmouse-spnavd`, `tidy3dmouse-session` and `tidy3dmouse-ui` there. `tools/linux/package.sh` makes the packages, which [CI](.github/workflows/linux.yml) builds and tests.

[CLAUDE.md](CLAUDE.md) has the rules for changing the code and the checks to run before a commit.

## Layout

| Folder | Contents |
|---|---|
| `bins/rmservice` | the background program: device, applications, radial menus, tray icon |
| `bins/ui` | the settings window |
| `bins/siappdll`, `spwini`, `tdxnavlib`, `tdxinput` | the DLLs that applications load |
| `bins/nlserver` | the browser bridge, a library that runs inside `rmservice` |
| `bins/spnavd`, `bins/session` | for Linux: the driver, and the program in the user's session; their packages are in `packaging/linux` |
| `bins/remove3dx` | removes 3DxWare; without options it only lists what it finds |
| `crates` | shared libraries: protocols, device reports, navigation, radial menus |
| `addins` | the SolidWorks add-in |
| `docs` | [plan](docs/PLAN.md), [findings](docs/FINDINGS.md) and [specifications](docs/spec/README.md) |
| `tools` | recording and comparing with the original driver, and making the installer |

Some folders in `bins` and `crates` are still empty placeholders; each says so in its source. The look of the windows, the installer and the updater come from [tidy-kit](https://github.com/clawntl/tidy-kit).

## Legal

Tidy3DMouse is an independent interoperability project. It is not affiliated with or endorsed by 3Dconnexion. "3Dconnexion", "SpaceMouse" and "3DxWare" are trademarks of their owners and are used here only to describe compatibility. See [docs/REFERENCE-POLICY.md](docs/REFERENCE-POLICY.md) for how source and reference material is used.

## License

[AGPL-3.0](LICENSE)
