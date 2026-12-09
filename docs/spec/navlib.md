# NavLib C API (`TDxNavLib.dll`)

NavLib apps (KiCad, Fusion's NavLib path, Solid Edge and others) load `TDxNavLib.dll` and talk to it through five C exports. They register property accessors that the library calls back to read and move the app's view. RustMouse's `tdxnavlib` must export the same ABI and make the same calls. The property vocabulary is in `rustmouse-nl-proto::property`. The browser bridge (spec/nlproxy.md) uses the same names.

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

**The RustMouse installer must therefore write `Version`**, with a value greater than 10.7.2 in the second component (for example `10.9.14.745`). Without it, KiCad never loads our DLL.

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

How KiCad's accessors refuse calls (RustMouse must tolerate all of these):
- Both views return ENODATA to `view.target` and `view.constructionPlane` reads.
- The PCB editor also returns ENODATA to `hit.lookat` reads, EPERM to `pivot.*` and `hit.*` writes, and EIO to `view.extents` writes.
- The 3D viewer returns ENOSYS to `hit.aperture` and `hit.selectionOnly` writes.

## 4. SpaceWare side [trace]

The stock library opens one SpaceWare connection per instance, named by `appname`. So pcbnew holds several connections at once, and a SiSync query's hashCode belongs to whichever connection it was sent to. Buttons arrive as:
- V3DCMDs 2, 3, 5, 6 and 9;
- type-10 app events carrying the KiCad command ids, which the library turns into `commands.activeCommand`.
