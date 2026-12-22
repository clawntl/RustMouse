# RustMouse

An open-source, Rust replacement for the 3Dconnexion 3DxWare driver stack on Windows: SpaceMouse, SpaceNavigator, SpacePilot and related 6-DoF devices.

> **Status: phase 0.** Device layer (`rustmouse-hid`) only; nothing usable yet. See [docs/PLAN.md](docs/PLAN.md).

## Goals

1. **Full compatibility.** Every application that works with the official driver keeps working. That includes apps using the SiApp API (`siappdll.dll`), the Navigation Library (`TDxNavLib.dll`), the TDxInput COM API and the browser bridge, plus the legacy Magellan protocol and SolidWorks, which needs an add-in. Not covered: the Solid Edge, Photoshop, Unity and Unreal add-ins, and the keyboard/mouse/joystick emulation mode.
2. **No 3DxWare files at all.** RustMouse is installed *instead of* 3DxWare, not on top of it.
3. **No modification of third-party software.** Integration happens only through each host's own extension mechanisms (add-in registration, plug-in folders, packages). No application files are patched or replaced.
4. **Nothing resident.** No Run key and no auto-start services. Components start when a 3D-mouse-aware app needs them and exit when it's done. Quit really quits. Exception (owner, 2026-12-22): the one server, with its tray icon, starts when the user signs in to Windows, unless they switch that off in the settings window.
5. **Written in Rust.** The only exception is the generated .NET COM interop assembly for TDxInput.

## Why

The official driver keeps about five processes and a Windows service running at all times (about 156 MB measured), and it is hard to shut down when you're not using a 3D mouse.

## Layout

```
crates/   shared libraries: protocol, device I/O, core logic, input, COM plumbing
bins/     the binaries that replace each stock component (server, DLLs, COM servers, UI)
addins/   host add-ins (SolidWorks)
docs/     plan, reverse-engineering findings, reference policy
```

## Legal

RustMouse is an independent interoperability project. It is not affiliated with or endorsed by 3Dconnexion. "3Dconnexion", "SpaceMouse" and "3DxWare" are trademarks of their owners and are used here only to describe compatibility. See [docs/REFERENCE-POLICY.md](docs/REFERENCE-POLICY.md) for source and reference usage notes.

## License

Licensed under [AGPL-3.0](LICENSE).
