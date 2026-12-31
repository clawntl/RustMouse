# The SolidWorks add-in

What 3Dconnexion's add-in for SolidWorks does. This is the behaviour our own add-in (Phase 11) has to reproduce; how it differs is in §10.

Source: static analysis of `3DxSolidWorks\TDxSW64.dll` 3.8.0.21825 (3DxWare 10.9.14, SHA-256 `653dd997f464d7a98afc84f4144b6b4e124a6e2507955f3aa92325483a949e3d`). Addresses are RVAs in that file. Interface and method names come from SolidWorks' own type library, `sldworks.tlb` of SOLIDWORKS 3DEXPERIENCE R2027x, matched by vtable offset. Everything is **[static]** unless marked otherwise. **[trace]** was seen in the recording made with `tools/oracle/swtrace.js` (§9).

## 1. Identity and registration

- COM class `{7B9E5423-5CD9-401A-94A8-D87AF12415CE}`, ProgID `TDxSW.TDxSW.1`, apartment threaded, `InprocServer32`. It implements SolidWorks' `ISwAddin` (`ConnectToSW`, `DisconnectFromSW`).
- SolidWorks finds it at `HKLM\SOFTWARE\SolidWorks\AddIns\{CLSID}`: default DWORD 1, `Title`, `Description`, and `DesktopAddinType` and `3DExperienceAddinType` = 2.
- Whether it starts with SolidWorks is the user's setting: `HKCU\SOFTWARE\SolidWorks\AddInsStartup\{CLSID}`, default DWORD 1 or 0 **[observed]**.

Our add-in has a CLSID of its own, so that it can never be confused with a stock one that is still installed: `{1B514D2C-5C78-4873-A30B-3D05EB48E1E3}`.

## 2. Connection to the driver

It uses the Magellan window messages (docs/spec/magellan.md; the recorded session is in §6a there), not SpaceWare. What this adds:

- It finds the driver's window by its class `MAGELLAN_3D_CONTROLLER` and posts 0x6C2F and 0x6C3A to it (`0x2c7d0`).
- A `MotionEvent` only says that there is motion. The add-in drops all but the newest one in its queue, then **asks for the movement over RPC**: procedure 3 of `Magellan3DController` (`0x45070`), which gives `[tx, ty, −tz, rx, ry, −rz]` as i16. If the message says that the device came to rest, it uses zeros. (`0x290e0`)
- `WM_COPYDATA` 10 is a command by its identifier (§6), 0x11 a view key (§5). It answers the sender before it acts on them.
- `siappdll.dll` is loaded only for `GetFactory` → `IAppext` (properties, and the list of commands for the settings window) and for `SiMessageBox` (the "STR_HINT" boxes).

## 3. Settings

Kept in `HKCU\SOFTWARE\3Dconnexion\3DxSolidWorks` as DWORDs (`0x458d0`, `0x45c60`), and offered to the driver's settings window as `IAppext` properties (`0x29d80`). Defaults are those of the constructor (`0x456a0`).

| Registry | Property | Default | Meaning |
|---|---|---|---|
| `AutoRotationCenter` | `AutoPivot` | 1 | choose the centre of rotation automatically (§4.3) |
| `ShowPivot` | `PivotVisibility` | 2 | 1 always (`ShowPivot`), 2 during motion, 3 never (`HidePivot`) |
| `KeepInView` | same | 0 | do not let the centre of rotation leave the window |
| `Change` | same | 0 | in drawings, swap zoom and up/down |
| `ZoomToCursor` | same | 1 | with the middle mouse button held, zoom at the cursor |
| `ScaleConstant` | same | 1 | keep the scale of a drawing view when moving it |
| `MoveDVOnSelect` | `MoveDrawingViews` | 0 | in drawings, move the selected view |
| `StopPartDetach` | same | 0 | |
| `PartMoving` | same | 0 | in assemblies, move the selected parts |
| `Banner` | – | 1 | |
| `ScrollTreeViews` | same | 1 | scroll a tree when the cursor is over it |
| `CheckCollision` | same | 0 | stop parts at others while moving them |
| `MoreAccurate` | same | 0 | |
| `StopOnCollision` | – | 1 | |
| `HearClashes` | same | 1 | sound at a collision |
| `SmartMates` | same | 0 | |
| `SubPartMoveAlongZ` | same | 0 | let parts move along the view's depth too |
| `DisableDynamicHighlight` | `DisableHighlight` | 0 | switch off SolidWorks' highlighting during motion |

`3DxPanZoom`, `3DxRotation` and `3DxDominant` are the driver's filters, not the add-in's.

## 4. Motion (`0x43430`)

Translation counts are divided by 46811.42857142857, rotation counts by 5851.428571428572 (radians). There is no clock: each message moves the view by its own amount.

Order of work:

1. With `ScrollTreeViews` and the cursor over a SysTreeView32 of SolidWorks, scroll the tree and treat the movement as zero (`0x42600`).
2. `ISldWorks.IActiveDoc2`, `IModelDoc2.GetType` (1 part, 2 assembly, 3 drawing), `IActiveView`. Without a document or a view there is nothing to do.
3. On the first sample: `IModelView.StartDynamics`; with `DisableHighlight`, user preference toggle 0x77 off.
4. Move the parts (§4.4), the drawing (§4.5) or the view (§4.1).
5. On a zero sample: end the drag, `StopDynamics`, `GraphicsRedraw` (drawings: `GraphicsRedraw2`), restore toggle 0x77, and with `AutoPivot` look for a new centre of rotation. So the centre is chosen **after** a movement, for the next one.

### 4.1 The view

Read with `HasPerspective`, `Scale2`, `IOrientation2` (16 doubles) and `ITranslation2`; written back with `Scale2`, `IOrientation2`, `ITranslation2`, then `GraphicsRedraw`.

Checked against 3742 recorded movements in SolidWorks (2026-12-22: a part, an assembly and a drawing from its own samples, parallel and perspective): the formulas below give the recorded scale, orientation and translation to within 1e-15 **[trace]**. 281 more scrolled the feature tree and left the view as it was.

`IOrientation2` is a 4×4 matrix by rows: the 3×3 rotation *O*, with a shift *d* in elements 12 to 14 and 1 in the last. SolidWorks shows a model point *x* at `scale·(x·O + d) + T`, with row vectors, *T* being `ITranslation2`. One movement:

- **Rotation** `O' = O·R`. The centre *p* (model space, metres) stays where it is through *d*, not through *T*: with `q = p·O + d`, `d' = (d − q)·R + q`. R is made from the three angles at once (`0x410c0`), with s and c the sines and cosines:

  ```
  cy·cz             cy·sz             −sy
  sx·sy·cz − cx·sz  sx·sy·sz + cx·cz  sx·cy
  cx·sy·cz + sx·sz  cx·sy·sz − sx·cz  cx·cy
  ```

- **Zoom**: `scale' = scale·(1 + 4·tz)`, kept between 0.0001 and 1000000.
- **Translation**: `T' = T + (tx, ty, tz)`. In a parallel view, x and y are also multiplied by scale'/scale first, so that the middle of the window stays. In perspective they are not.
- The stock add-in takes the model point at the middle of the window before the rotation and uses it after it, so x and y drift slightly when zooming and rotating in one movement: with `v = −T/scale`, it adds `((v − q)·R + q)·(scale − scale')` where the exact correction is `v·(scale − scale')`. Ours should use the exact one.
- With `KeepInView`, the centre of rotation is held inside the view's rectangle.
- With `ZoomToCursor` and the middle mouse button held, tz counts double, the point under the cursor stays, and there is no pan or rotation.
- A view that is linked to others (`Linked`) is not rotated.

### 4.2 Rotation about an axis

If the user has set an axis (§4.3), the rotation is about that axis only: the angle is 2.5 times the component of the rotation along it (`0x40d60`).

### 4.3 The centre of rotation (`0x59450`)

A centre or axis that the user has set wins. Otherwise, with `AutoPivot`, the last one found; without it, the middle of the model.

**Automatic** (`0x552e0`):

1. If all eight corners of the model's box are inside the window (`0x58750`), it is the middle of that box (`0x56400`). For a part the box is that of its visible bodies, for an assembly `IAssemblyDoc.IGetBox` (`0x58400`).
2. Otherwise a ray through the middle of the visible view, with a radius of 1/60 of the view's larger side in model units (`IModelDoc2.IRayIntersections`; `0x58d20`, `0x57350`). In perspective it starts at the eye. The nearest hit wins. Assemblies are searched component by component, visible and fully resolved ones only (`0x57840`).
   `GetRayIntersectionsPoints` then gives six numbers for each hit: body, ray, kind (1 a face, 4 near an edge) and the point, in no order that can be relied on (measured with SolidWorks 35.0.0 and options 10, 2026-12-22).
3. Nothing hit: once more with three times the radius. Still nothing: the centre does not change.

**Set by the user**, with commands of the add-in's toolbar or a key:

- "Set center point" (`0x4ea20`): a selected sketch point (types 0xB, 0x19), or the point at which something was picked. With nothing selected, back to automatic.
- "Set center axis" (`0x4ebc0`, `0x59500`): a selected sketch line (types 0xA, 0x18), an axis or an edge.
- `TDX_8` (`0x5e950`): the point of the model under the cursor; beside the model, back to the middle.
- Fit also goes back to the middle of the model.

The centre is drawn as a small picture with OpenGL into SolidWorks' view, at the view's `BufferSwapNotify` (`0x3ebc0`), as `PivotVisibility` says.

### 4.4 Moving parts

With `PartMoving` in an assembly and something selected. Start (`0x42d60`): `IAssemblyDoc.IGetDragOperator`, set up collisions, clash sound and Smart Mates on it, `IAddComponent`, `BeginDrag`. Each sample: the component's new transform, with the movement in the view's directions and rotation about the drag centre (`0x40230`), and inverse(old)·new goes to `IDragOperator`. End (`0x42980`): `EndDrag`, then `Rebuild`. The view does not move meanwhile. Movement along the view's depth is left out unless `SubPartMoveAlongZ`.

There is an older way with `ISetXformAndSolve` and a collision search of its own (`0x41c50`, `0x40a50`). When it is used is open (§8).

### 4.5 Drawings

No rotation. tx and ty are multiplied by (sheet width + sheet height) / 0.4953, tz is not; the depth of the translation does not change. Zooming keeps the middle of the sheet's place in the window: `T' = T·k + c·(1 − k) + (tx, ty)·f`, with k = scale'/scale and c half the sheet's size (0.2159, 0.1397 for the 17 × 11 inch sheet) **[trace]**. `Change` turns (ty, tz) into (−tz, ty). With `MoveDrawingViews` and a view selected, that view moves (`0x42320`), and is also scaled when `ScaleConstant` is 0.

## 5. View keys (`WM_COPYDATA` 0x11, `0x32eb0`)

| V3DCMD | Action |
|---|---|
| 2 fit | centre of rotation back to the middle, then SolidWorks' command 0x8534 |
| 3 top, 4 left, 5 right, 6 front, 7 bottom, 8 back, 0xB iso 1 | SolidWorks' commands 0x832D, 0x832E, 0x832F, 0x832B, 0x8330, 0x832C, 0x8331 (posted as `WM_COMMAND`) |
| 9, 0xA roll | a quarter turn in 15 steps, `IModelView.RollBy` |
| 0x22–0x25 spin, tilt | a quarter turn in 15 steps, `RotateAboutAxis`, about the view's other two axes |
| 0xC iso 2 | computed by the add-in (`0x34fb0`) |
| 0x26 | the add-in's own menu (`0x5c210`) |
| 0x2A–0x2D | zoom by the factor in the message, at the cursor (0x2A, 0x2B) or the middle |
| 0x30, 0x31 zoom in, out | short press: ×5 at the cursor, ×0.2 at the middle (`0x5c010`); held for 240 ms: continuous, about 60 steps a second, until released |
| 0x70–0x72 save view | the current view as a named view "3Dconnexion V1" to "V3" **in the document**, then a "saved" box |
| 0x4C–0x4E recall view | that named view, or a "hold to save" box |

Which of these numbers the driver sends for which key is in magellan.md §6a. All of them only work in parts and assemblies, but for the standard views and fit.

## 6. Commands by identifier (`WM_COPYDATA` 10, `0x32b10`)

`<kind><number>`; ignored while SolidWorks' window is disabled (a dialog is open).

| Kind | Meaning |
|---|---|
| `MNU_n` | `WM_COMMAND` n |
| `APP_n` | n is one of SolidWorks' own command numbers (as used in its API); a table of 3416 entries gives the `WM_COMMAND` (`0x240d0`) |
| `TLB_n` | `WM_COMMAND` n, from a toolbar |
| `TDX_0`…`TDX_9` | the add-in's own: 0–7 its toolbar's, 8 centre under the cursor, 9 its menu |

It gives the driver the list of commands per document type, with names and pictures read from SolidWorks' menus and toolbars (`0x2a6b0`), and tells it the type as the button bank: `Default`, `swDocPART`, `swDocASSEMBLY`, `swDocDRAWING`, `swDocSDM`.

## 7. Menu and toolbar

- A menu and a toolbar in SolidWorks (`0x518d0`, `ISldWorks.AddMenu`, `AddMenuItem2`): centre point, centre axis, speed up, down and reset, pan/zoom, rotate, dominant axis, sub-part movement, properties, help; next and previous configuration.
- Its pop-up menu: rotate, pan/zoom, speed, customise buttons, centre of rotation (auto, always show, show on motion, hide), advanced, move selected objects, scroll tree views, check for collision.
- The "Advanced" dialog: collision check, stop and sound, more accurate, Smart Mates, highlighting.

## 8. Open

- Moving parts (§4.4) is not recorded: the switch for it could not be found in SolidWorks. Neither are `KeepInView`, `ZoomToCursor` with the middle button, a centre or axis set by the user, `Change` and `MoveDrawingViews`.
- What `StopPartDetach` and `MoreAccurate` change, and when the older way of moving parts (§4.4) is used.
- Which toolbar command each of `TDX_0` to `TDX_7` is.
- Whether SolidWorks turns the view itself when the stock add-in is off. (With Tidy3DMouse's server and the stock add-in, it works: owner-tested, 2026-12-22.)

## 9. Recording it

`tools/oracle/swtrace.js` (see `tools/oracle/README.md`). It needs the stock add-in, a running driver (Tidy3DMouse's will do, as the input is recorded too), and a model that contains nothing private, although the script records no names. What to do while it records, a few seconds each, with a pause between the steps:

1. A part, all of it in view: each of the six axes on its own, both ways; then all together.
2. Zoom in until the model is larger than the window; rotate. Zoom out until it is small; rotate.
3. Perspective on: rotate and zoom.
4. The view keys (T, R, F, roll, fit) and keys 1–4.
5. An assembly: rotate; then "Move selected objects" with a loose part selected: move and turn it.
6. A drawing: pan and zoom.
7. The cursor over the feature tree: move the cap.

Done on 2026-12-22 but for "Move selected objects" and keys 1–4, with copies of SolidWorks' samples (`sldBenchmarking\Macro`: `cavity.sldprt`, `pipingassembly.sldasm`, `cavity.slddrw`) and Tidy3DMouse's server. The recording is `oracle/solidworks-motion.trace` (not in the repository); an extract of 57 movements is the golden test of our add-in's arithmetic (`addins/solidworks/tests/movements.txt`).

## 10. Our add-in

`addins/solidworks` (`Tidy3DMouseSW.dll`, Rust). Its arithmetic is checked against the recording, and the built DLL runs in a stand-in for SolidWorks with our siappdll and server (`tests/session.rs`). The view and the view keys work in SolidWorks (owner-tested live, 2026-12-22); moving parts is not yet tried there.

How it is made:

- `ISwAddin` (`{DA306A0D-EAC5-4406-8610-B1DA805D9270}`) derives from `IUnknown`, not `IDispatch`: `ConnectToSW` is the fourth entry of its table (byte 24) and `DisconnectFromSW` the fifth (`swpublished.tlb` 23.0; called so by `sldappu.dll` 35.0.0.5115 at `0x1805308f2`). An add-in with the four `IDispatch` entries in between has `GetTypeInfoCount` called there, which writes into SolidWorks' main object. Our first build did that (2026-12-22): 3Dconnexion's add-in, loaded next, crashed, and SolidWorks kept "Connecting to 3DEXPERIENCE".
- It logs its start to `%LOCALAPPDATA%\Tidy3DMouse\logs\solidworks.log`; earlier logs stay there for two weeks.
- It uses SolidWorks' automation interface by the names of its members, with nothing of SolidWorks' type library built in.
- The device comes over SpaceWare (`siappdll.dll` next to the add-in), not the Magellan messages. z of the translation and rotation are turned to give the numbers of §2. By its name alone, Windows finds 3Dconnexion's on a computer with 3DxWare, which starts their server when none runs (seen live, 2026-12-22).
- While the stock add-in is loaded in the same SolidWorks, it does nothing.
- Only the newest movement is drawn when SolidWorks is slow, as with the stock one.
- Options are the part `solidworks` of Tidy3DMouse's `settings.json` (`crates/options`), which it reads when a movement begins. The settings window has them on SolidWorks' page.

- Commands `APP_n`, the standard views and fit are posted as the same menu commands as in §5 (the stock add-in's table is `addins/solidworks/src/commands.tsv`). `ShowNamedView2` and `ViewZoomtofit2` change the view without SolidWorks' transition, and `ISldWorks.RunCommand` came late: Full Screen took 1.2 to 1.4 s, but F11 did not (both seen live, 2026-12-22). `RunCommand` is left for numbers that are not in the table. As menu commands, Full Screen is quick (owner-tested). Mate keeps SolidWorks busy for 0.83 to 0.89 s, from our key and menu as from SolidWorks' own toolbar (measured on the test assembly, 2026-12-22).

What it does differently, on purpose:

- **Moving parts** is in the settings window, and can be switched by a key or menu item (command `RustMouse_MoveParts`). A part in a subassembly moves the whole subassembly; the stock add-in refuses it. If the selected part is fixed, fully constrained or not the only selection, the view moves. A part moves as far on the screen as the view would; the stock add-in does not take the view's scale into account.
- Zooming and turning at once does not make the view drift (§4.1).
- Roll, spin, tilt, the second isometric view and recalled views take a quarter of a second, each picture on a message of its own: SolidWorks does not draw while an add-in changes the view in a loop with `GraphicsRedraw` (seen live, 2026-12-22). The cap does nothing meanwhile.
- The keys that save and recall views keep them until SolidWorks ends, not in the document, and show no box.
- The centre of rotation is marked by a small window above the view, not drawn into it. In perspective it is not shown.
- The search for the centre stops after 0.2 seconds. Components whose boxes the ray does not meet are not searched.
- A point under the cursor is set as the centre by the command `RustMouse_CentreHere`; used beside the model, or with Fit, the centre is automatic again.

What it leaves out: `KeepInView`, `MoveDrawingViews`, `ScaleConstant`, `StopPartDetach`, `MoreAccurate` and `DisableDynamicHighlight` (all but `ScaleConstant` off by default there), an axis of rotation (§4.2), the held zoom keys (0x2A–0x31, which our server never sends), its own menu and toolbar in SolidWorks (Tidy3DMouse's settings window and radial menus do that), and the list of commands for the driver (our server has its own list).
