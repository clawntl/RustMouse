# NavLib C API (`TDxNavLib.dll`)

NavLib apps (KiCad, Fusion's NavLib path, Solid Edge and others) load `TDxNavLib.dll` and talk to it through five C exports. They register property accessors that the library calls back to read and move the app's view. Tidy3DMouse's `tdxnavlib` must export the same ABI and make the same calls. The property vocabulary is in `tidy3dmouse-nl-proto::property`. The browser bridge (spec/nlproxy.md) uses the same names.

Sources:
- `SDK`: the 3Dconnexion NavLib SDK headers `navlib.h` and `navlib_types.h`, as bundled in KiCad's `thirdparty/3dxware_sdk/inc/navlib` (© 2014-2021 3Dconnexion).
- `K`: KiCad 10.0 `_pl_editor.dll`, SHA-256 `d6db4e2dbda510043dfb5f4f04551f33d505dd56052ec9282773352a0bd625c9`, Ghidra 12.2.
- `[trace]`: KiCad 10.0 against the stock `TDxNavLib.dll` 0.9.26171.3006 (x64, hash in FINDINGS §1) on 2026-12-09, recorded with `tools/oracle/navlibtrace.js`. Golden tests:
  - `crates/nl-proto/tests/traces/kicad.navlib` for the API side;
  - `crates/spw-proto/tests/traces/kicad.trace` for the SpaceWare side.

## 1. Loading [K]

KiCad calls `LoadLibraryW(L"TDxNavLib")` (the default search order, so it finds `System32\TDxNavLib.dll`). It then resolves `NlCreate`, `NlClose`, `NlReadValue`, `NlWriteValue` and `NlGetType`, and fails if any of them is missing.

KiCad creates its NavLib plug-in only when both of these are true:
- its advanced-config switch is on (the default);
- `HKLM\Software\3Dconnexion\3DxSoftware` has a string value `Version` that is at least `"10.7.2"`.

The version comparison goes component by component. On a tie it also requires the installed string to have no more components than `10.7.2`. 3DxWare 10.9.14 writes `10.9.14.745`, which passes because 9 > 7.

**The Tidy3DMouse installer must therefore write `Version`**, with a value greater than 10.7.2 in the second component (for example `10.9.14.745`). Without it, KiCad never loads our DLL.

## 2. Exports [SDK]

All exports are `__cdecl`.

```c
long NlCreate(nlHandle_t *pnh, const char *appname,
              const accessor_t accessors[], size_t count,
              const nlCreateOptions_t *options);
long NlClose(nlHandle_t nh);
long NlReadValue(nlHandle_t nh, property_t name, value_t *value);
long NlWriteValue(nlHandle_t nh, property_t name, const value_t *value);
propertyType_t NlGetType(property_t name);
```

- `nlHandle_t` and `param_t` are `uint64_t`.
- `property_t` is a `const char*` name.
- `accessor_t` is `{property_t name; fnGet; fnSet; param_t param}` (32 bytes on x64).
- The callbacks are `long fnGet(param_t, property_t, value_t*)` and `long fnSet(param_t, property_t, const value_t*)`.
- `nlCreateOptions_t` is `{uint32 size = 12; bool bMultiThreaded; nlOptions_t options}`. In the options, `row_major_order = 2` and `nonqueued_messages = 1`.

`value_t` is `{int32 type; union at +8}`. The union is up to 128 bytes, because a matrix is 16 doubles, so `value_t` is 136 bytes. The type codes are `propertyType_t`, from −2 (auto) to 14 (imagearray). Strings are `{ptr, length}` pairs, and in the trace the length counts the NUL.

**Errors** are `0x8004xxxx`, where facility 4 is NavLib and the low word is the errc:

| Code | errc | Meaning |
|---|---|---|
| `0x80040001` | EPERM | invalid_operation |
| `0x80040005` | EIO | error |
| `0x80040028` | ENOSYS | function_not_supported |
| `0x80040078` | ENODATA | no_data_available |

## 3. Session [trace]

1. The app calls `NlCreate`, one per view: "KiCAD PCB" for the PCB editor, and "KiCAD 3D" each time the 3D viewer opens. KiCad registers 29 accessors and passes options `{12, false, none}`, so matrices are column-major. Inside `NlCreate`, before it returns, the library already calls `hit.selectionOnly`'s setter.
2. The app sets up the instance with `NlWriteValue`:
   - `frame.timingSource` = 0 (the library drives timing);
   - `commands.activeSet` = `"PCB_DRAW_PANEL_GAL"` or `"EDA_3D_CANVAS"`, sent as a cstr;
   - `commands.tree` (an `SiActionNodeEx_t*`);
   - `images` (an image array of 376 for the PCB editor);
   - `focus` = true.
3. While the cap moves, the library:
   - sets `motion` true;
   - reads `view.affine`, `view.extents`, `view.perspective`, `view.rotatable`, `model.extents`, `selection.empty` and the others it needs;
   - sets `hit.*`, then reads `hit.lookat` for the pivot;
   - each frame, sets `transaction` = n, then `view.affine` and/or `view.extents`, then `transaction` = 0. Here n counts up from 1 for each instance.
   - sets `motion` false when the cap stops.
4. **Buttons.**
   - Fit, T, R, F and Roll are handled inside the library as view writes.
   - Keys bound to app commands become `commands.activeCommand` = `"<command id>"` followed by `""`. In the PCB editor, keys 1–4 gave `pcbnew.InteractiveRouter.SingleTrack`, `pcbnew.InteractiveDrawing.via`, `common.Interactive.search` and `common.Control.show3DViewer`.
5. **Focus.** On focus changes the app writes `focus` and the library sets `settings.changed` to a counter.
6. The app calls `NlClose` when the view goes away.

Value types on the wire:
- The library sends `commands.activeCommand` as a **cstr**, although the table declares string.
- It sends `hit.aperture` as a **double**, although the table declares float.

How KiCad's accessors refuse calls (Tidy3DMouse must tolerate all of these):
- Both views return ENODATA to `view.target` and `view.constructionPlane` reads.
- The PCB editor also returns ENODATA to `hit.lookat` reads, EPERM to `pivot.*` and `hit.*` writes, and EIO to `view.extents` writes.
- The 3D viewer returns ENOSYS to `hit.aperture` and `hit.selectionOnly` writes.

## 4. SpaceWare side [trace]

The stock library opens one SpaceWare connection per instance, named by `appname`. So pcbnew holds several connections at once, and a SiSync query's hashCode belongs to whichever connection it was sent to. Buttons arrive as:
- V3DCMDs 2, 3, 5, 6 and 9;
- type-10 app events carrying the KiCad command ids, which the library turns into `commands.activeCommand`.

## 5. Engine laws (stock defaults)

Measured with `bins/tdxnavlib/examples/navprobe.rs`, which runs a NavLib DLL privately on our siappdll and rmservice. Implemented in `crates/navlib`; the code comments give the stock addresses.

- **Cap motion:** 0.008 per count per second on every axis, linear. The first frame is 1/120 s; later steps are the `frame.time` difference, at most 64 ms. The scene turns about the pivot; pan scales with the view size, zoom with the distance (perspective) or as `exp` of the extents (orthographic). The SiApp z axis points into the screen, so a roll of `rz` turns the camera by `+rz` about its own z axis, while `rx` and `ry` turn it by `-rx` and `-ry`.
- **2D:** with `view.rotatable` false an orthographic view never rotates: view commands only fit, quarter turns do nothing. When it faces `view.constructionPlane`, the cap does not rotate it, commands do, and `pivot.visible` stays false. This is judged again every frame.
- **`view.target`:** the first frame of a motion is as above. If it moved the camera, `pivot.position` becomes the target (even over a user pivot, until the motion ends) and the camera orbits: it turns about the point on its axis at the target's depth, does not pan, and zooms by that depth (0x180052870). An orthographic view command first orbits that point too. All this only if the app has no setter for `view.target`, as in our probe. If it has one, there is no orbit: the camera turns about the pivot and pans as usual, and each frame writes `view.target` just before `view.affine`, on the camera's axis at the depth the target had (`onshape.wamp`, 30 frames). [unknown] What a view command does then; ours writes it the same way.
- **Pivot:** the app's (`pivot.position` written, `pivot.user` true); else the hit point if the model does not fit in the view; else the previous pivot if inside the model; else the model's centre. The selection plays no part. It is chosen at the first motion and at each motion's end.
- **Hit tests:** perspective views always ask for one hit when the pivot is chosen, though only the case above uses it. `hit.selectionOnly` false is written at a motion's start unless the last test hit something.
- **View commands:** 600 ms, accelerating for 100 ms and decelerating for 500 ms, about the pivot. Fit uses the selection if there is one, with a 1.2 margin in orthographic views only. Cap motion adds to an animation; quarter turns leave the zoom to the cap.
- **Zoom buttons** (0x2A–0x31): held for 240 ms, then 1.5× per 300 ms. They need `pointer.position`. Orthographic views zoom towards it, or about the axis with 0x2C, 0x2D and 0x31. Perspective views zoom towards what the pointer ray hits (those three: as far ahead as the last hit); without a hit, by the depth of the model's front, or half the depth of its far side from inside it.
- **Saved views:** V3DCMD 0x70–0x72 save, 0x4C–0x4E recall.
- **Threads:** callbacks run in the thread that called `NlCreate`, through its message loop, or in a library thread with `bMultiThreaded`. Writing `frame.time` runs the frame inside the call.
- **Frames:** the library's own timer ticks about every 5 ms. A motion ends about 100 ms after the cap rests.

`tools/oracle/navdiff/diff.py` compares both DLLs on random scenes (seeds 1–5: 1,440 scenes, about 36,000 writes, no difference beyond the ones below). 96 stock recordings are golden tests in `crates/navlib/tests`.

**In a real app:** `runwith` (`bins/tdxnavlib/examples/runwith.rs`) starts rmservice and an app that has our siappdll and TDxNavLib already loaded, so nothing needs installing. KiCad 10's PCB editor and 3D viewer work this way with a SpaceMouse Pro (owner-tested live, 2026-12-21).

**Different on purpose:**

- When an app writes `pivot.position` before the first motion, stock writes 0, 0, 0 back to it. Ours writes the app's value.
- Cap motion during a Fit that started the motion: stock drops it and never writes `motion` false. Ours applies it and ends.
- Cap motion with a `view.target` during an animation: stock's camera matrix gets sheared. Ours stays a rotation.
- With `bMultiThreaded`, stock writes `hit.selectionOnly` for a command before anything else, and also after a hit. Ours keeps the usual order.
- Whether a view that was just fitted "fits" is a matter of rounding, so the hit test after a fit may be there in one and not in the other.

The stock library also aborts now and then inside `NlCreate` (0xC0000409; 14 of 600 probe runs, 13 of them with `bMultiThreaded`; ours 0 of 600 on the same server).

## 6. Commands and settings [observed]

- `commands.tree`, `images` and `commands.activeSet` go to `SiAppCmdWriteActions`, `SiAppCmdWriteActionImages` and `SiAppCmdActivateActionSet`. With ours, a tree or images written while there is no device server are lost.
- The library publishes 12 settings through `SiAppCfgSetValue`, follows their changes, and keeps all but `SuspendInput` in `%APPDATA%\3Dconnexion\3DxWare\navlib\<app>.user.config`. Tidy3DMouse uses the same files, so existing settings stay. Every change also writes `settings.changed`.
- Toggle buttons: 0xA6 Examine, 0xA7 FreeCamera, 0xA8 TargetCamera, 0xA9 Helicopter, 0xAA Walk, 0xAC LockHorizon, 0xAD MoveObjects, 0xAE SuspendInput. (An earlier note said they do nothing; that probe's siappdll had no settings.)

| Setting (default) | Effect |
|---|---|
| `MotionModel` (`Examine`) | below |
| `AutoPivot` (true) | off: the pivot is the model's centre |
| `PivotVisibility` (`ShowMovingPivot`) | or `ShowPivot`, `HidePivot` |
| `LockHorizon` (false) | after each rotation the camera's x axis is made horizontal |
| `SuspendInput` (false) | the cap does nothing |
| `MoveObjects` (false) | with a selection, the cap moves `selection.affine` and the pivot |
| `SelectionFollower` (false) | the selection's centre is the pivot |
| `LockSketchPlane` (true) | off: the cap also rotates views that face the construction plane |
| `LockTo3dviews`, `AutokeyAnimation` (false), `FirstPersonEaseOut` (600), `FloorQueryRate` (1) | none found |

**Motion models.** `Orbit` and `TargetCamera` are `Examine` with the cap reversed. In perspective views the others turn the camera about itself by π/400 rad per count and second (half for roll) and move it by 28/375, 14/375 and 35/375 m (x, y, z), divided by `model.unitsToMeters`; there is no pivot. `Helicopter` stays level and moves horizontally or straight up. `Walk` has no up and, with a `model.floorPlane`, approaches 1.5 m above it by 0.0922 m per frame. In orthographic views they all act like `Orbit`.

55 recorded cases are golden tests (`crates/navlib/tests/models.txt`). `Helicopter` starting from a rolled camera differs by up to 0.015 units once.

**Not verified:** random scenes with settings (`diff.py --settings`) still differed in 55 of 60 when last compared, mostly at the first write, before a fix to when the pivot is chosen. That run has not been repeated.

**The stock library opens message boxes** ("STR_HINT", "... saved") on the screen, most likely for the saved-view commands, so `navdiff` runs it only with `NAVDIFF_STOCK=1`. Ask whoever uses the computer first.
