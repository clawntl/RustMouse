# SolidWorks add-in

`Tidy3DMouseSW.dll`: moves views, drawings and, if the user wants, the selected part of an assembly with the 3D mouse, and runs the commands of its keys and menus. What 3Dconnexion's add-in does, and how this one differs, is in [docs/spec/solidworks.md](../../docs/spec/solidworks.md).

The view, its centre of rotation and the view keys work in SolidWorks (owner-tested, 2026-12-22). So does moving the selected part, also into the depth. **Not yet tried there:** collisions and Smart Mates. `tests/movements.rs` compares its arithmetic with movements recorded in SolidWorks; `tests/session.rs` runs the DLL in a stand-in for SolidWorks.

- `math.rs`: how a movement changes a view or a part. No Windows in it.
- `object.rs`, `model.rs`: SolidWorks' objects, by the names of their members.
- `addin.rs`: the device's events, and what they do.
- `marker.rs`: the mark at the centre of rotation.
- `commands.rs`, `commands.tsv`: SolidWorks' command numbers and the menu items that run them.
- `log.rs`: `%LOCALAPPDATA%\Tidy3DMouse\logs\solidworks.log`, how it started; `crates/logs` keeps earlier ones for two weeks.
- `com.rs`: the COM class and its registration.

The installer registers it (`DllRegisterServer`): the class, `HKLM\SOFTWARE\SolidWorks\AddIns`, and for the user `HKCU\SOFTWARE\SolidWorks\AddInsStartup`. That needs an administrator. Nothing of SolidWorks is changed. Do not do it on the owner's computer without asking.
