# Changes

## Unreleased

- The list of applications in the settings window has only those that are installed or have settings of their own.
- A first driver for Linux, in place of spacenavd, with packages for Debian, Ubuntu, Arch and CachyOS. The settings window is there too, with speeds for each application. Not yet tried with a real device.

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
