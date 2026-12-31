# Changes

## Unreleased

- RustMouse asks when there is an update: in the settings window, which keeps a button for it, and in the tray icon's menu. Windows shows one silent notification for each version.
- It looks for updates every 6 hours while it runs, not only when the settings window opens. "Check for updates automatically" switches all of this off.
- The release notes in the settings window are easier to read.

## v0.2.2 (2026-12-31)

- The 3D mouse no longer lags in RustMouse while a program uses the whole processor: movements waited for up to half a second. A program that is too busy to draw its view can still lag.

## v0.2.1 (2026-12-31)

- Restarting RustMouse no longer erases its log: earlier logs stay in `%LOCALAPPDATA%\RustMouse\logs` for two weeks.
- The log says when movements reached an application late, or SolidCraft was slow to take them.

## v0.2.0 (2026-12-29)

- The tray icon's menu on Windows has a new layout: tiles for the status light, one direction at a time and rotation, then the speed.
- The list of applications in the settings window has only those that are installed or have settings of their own.
- A first version for Linux, for Debian, Ubuntu, Arch and CachyOS. It is not part of this release: its packages are the artifacts of the [CI runs](https://github.com/clawntl/RustMouse/actions/workflows/linux.yml). It has a driver in place of spacenavd, keys and radial menus in the application in front, the bridge for Onshape, the older X11 protocol, a tray icon and the settings window, and has only been tested with a virtual device so far.

## v0.1.0 (2026-12-23)

The first version. RustMouse runs a SpaceMouse on Windows without any of 3Dconnexion's software, and is installed in place of 3DxWare.

**Works with** SolidWorks, Fusion, KiCad, Onshape, OrcaSlicer and SolidCraft, all tried with a SpaceMouse Pro on Windows 11. Other programs written for 3DxWare should work too, but have not been tried.

**Has**

- what programs expect of 3DxWare: `siappdll`, `spwini`, the Navigation Library, TDxInput, the bridge for web pages and the older window messages
- an add-in for SolidWorks
- radial menus, and keys that do something else on a short, long or double press
- a settings window with speeds and keys for each application, and a page to test the device
- one background program with a tray icon, which starts with Windows unless you switch that off

**Before you install**

- The installer removes 3DxWare, after asking. It keeps 3DxWare's settings unless you choose otherwise.
- It is not signed, so Windows shows a warning: choose "More info", then "Run anyway".
- Close your CAD programs first, and restart the computer afterwards.

**Good to know**

- Onshape: set up web pages in RustMouse's settings, then restart the browser. This adds a certificate authority, made on your computer, to those Windows trusts for you.
- OrcaSlicer: if it is slow, raise the speeds in OrcaSlicer itself, under View, Show 3Dconnexion Settings. Translate 25, Zoom 3 and Rotation 3 worked well.
- Only the keys of the SpaceMouse Pro family can be set up. Other devices are recognised but have not been tried.
- Not supported: the colour screens of the larger devices, wireless pairing, firmware updates, 32-bit Windows, and the Solid Edge, Photoshop, Unity and Unreal add-ins.
