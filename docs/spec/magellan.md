# Magellan window-message transport

This is the legacy protocol that Magellan-era apps use. They never load siappdll. Instead they talk to a hidden server window through registered window messages and `WM_COPYDATA`. In the stock stack, `UdTrans\mwmtrans.dll` serves it inside `3DxService.exe`. RustMouse must serve it too (hard requirement 1). The codecs are in `rustmouse-spw-proto::magellan`.

**Source.** `UdTrans\mwmtrans.dll` 2.8.26171.3006, x64, SHA-256 `c3e6c7e363cfa89acecf7dddaef2de806d5f19b563026e0a7b189cc26f744018` (3DxWare 10.9.14). The addresses below are VAs at image base 0x180000000 and are tagged **M**. A **[trace]** tag means the fact was confirmed against a capture of `Cube3D.exe` taken with a SpaceMouse Pro on 2026-12-09, using `tools/oracle/mwmtrace.js`. That capture is the golden test `crates/spw-proto/tests/traces/cube3d-magellan.trace`.

## 1. Server window and messages

`UdTransInit` (M:0x180003a10) does the following:

- Registers eight window messages, in this order: `CommandEvent`, `MotionEvent`, `ButtonPressEvent`, `ButtonReleaseEvent`, `SyncCommandEvent`, `SyncGetEvent`, `SyncSetEvent`, `V3DCMDEvent`. The ids differ per session and need not be consecutive (another app can register a message in between, e.g. `CommandEvent` 0xC1B6 then `MotionEvent` 0xC1B8 **[trace]**), so both sides look them up by name.
- Calls `ChangeWindowMessageFilter(…, MSGFLT_ADD)` (M:0x180008bd0) for `CommandEvent`, the three sync messages and `WM_COPYDATA`, so a lower-integrity app can reach the server.
- Registers the class `MAGELLAN_3D_CONTROLLER`: style `CS_HREDRAW|CS_VREDRAW`, background `COLOR_WINDOW+1`, window procedure M:0x1800082f0.
- Creates the window "Magellan 3D Controller" with style 0x02CF0000 (`WS_OVERLAPPEDWINDOW|WS_CLIPCHILDREN|WS_CLIPSIBLINGS`, not visible) at (1, 1, 10, 10), then sets `GWLP_USERDATA` = 0x29BA2.
- Posts `CommandEvent(0x6C38, 0)` to `HWND_BROADCAST` (M:0x180008d30) so apps that are already running can register.
- Parses the command-line switches `-catiaZeroEvents=` and `-catiaZeroDelay=`. These control the extra zero motion events sent to CATIA (M:0x1800069d0, "SendSmallNonZeroThenZeroEvent").

Apps find the window by class or title. Every server-to-app message is posted to the window the app registered. `WM_COPYDATA` is the exception: it is sent, and its wParam is the server window.

## 2. `CommandEvent`

The wParam holds a code. Handlers are in the window procedure M:0x1800082f0; the senders are named in the table.

| Code | Direction | lParam | Meaning |
|---|---|---|---|
| 0x6C2F | app → server | the app's window | Register the window. It is sent again on activation. The server answers with a sync query (§5) **[trace]**. A request naming the server's own window is refused. When Cube3D closed, it sent one with the server's window **[trace]**. |
| 0x6C30 | app → server | f32 bits | Not handled by mwmtrans (it goes to `DefWindowProc`). Cube3D sent 0.5 and 1.0 when buttons were pressed **[trace]**. |
| 0x6C31 | app → server | integer | Only logged (string resource 0x1A). Cube3D sent 0xFA and 0x7D **[trace]**. |
| 0x6C32 | app → server | integer | Only logged (string resource 0x12). Cube3D sent 4 **[trace]**. |
| 0x6C35 | app → server | hashCode << 16 \| flag | Enable the connection (flag ≠ 0) or disable it. |
| 0x6C38 | server → broadcast | 0 | The server has started (M:0x180008d30). |
| 0x6C39 | server → app | device type | Device type (M:0x180009b00). CNEXT.EXE, 3DEXPERIENCE.EXE and DELMIA.EXE get 0xC629 (SpacePilot Pro) for any device type above 0xC629. SolidWorks received 1 for a SpaceMouse Pro **[trace]**: the value is not the USB product ID. |
| 0x6C3A | app → server | the app's window | Ask for 0x6C39. |
| 0x6C3B | app → server | the app's window | Ask for 0x6C3C. Cube3D sends this first **[trace]**. |
| 0x6C3C | server → app | 0x10000 | Device port. The lParam is always 0x10000 (M:0x18000a080) **[trace]**. |

## 3. Motion

`MotionEvent` is posted by M:0x180006640, once per device motion report. The device period is 16–17 ms **[trace]**.

The wParam carries translation and the lParam carries rotation. Each is one 32-bit word holding three signed fields:

| Bits | Field |
|---|---|
| 0–10 | x (11 bits, −1024…1023) |
| 11–21 | y (11 bits, −1024…1023) |
| 22–31 | z (10 bits, −512…511) |

The encoding is `(x & 0x7FF | y << 11) & 0x3FFFFF | z << 22`. On x64 the upper 32 bits of the wParam and lParam are zero.

The values come from the device sample `[tx, ty, tz, rx, ry, rz]` (`SiSpwEvent::mData`):

1. Tz and Rz are negated.
2. Each triple is scaled into range while keeping its direction (M:0x180006450). Each component is checked in turn, low bound first, then high bound. If a component is out of range, all three are multiplied by `limit / value` as an f64 and truncated toward zero.
3. Each component is clamped.

The un-negated sample is also stored in the shared block (`PTR_DAT_180042ad8 + 0x40…0x54`). The user's event filter runs before each post. When the cap returns to rest, an all-zero sample (wParam = lParam = 0) is posted **[trace]**.

## 4. Buttons

M:0x180007460 sends button events from internal button events (type 0xC = press, anything else = release):

- `ButtonPressEvent`: wParam = button number n (1-based), lParam = `1 << (n − 1)`.
- `ButtonReleaseEvent`: wParam = n, lParam = 0.

With a SpaceMouse Pro under the default Cube3D profile, these button numbers arrived **[trace]**: 31 (lParam 0x40000000; the first button pressed, which per the requested order was Menu), 3, 5, 6 and 9. These match the SpaceWare function numbers for T, R, F and Roll (spaceware-ipc §6.3). Fit, keys 1–4, Esc, Alt, Shift and Ctrl produced no button messages in this run.

V3DCMDs are not delivered as `V3DCMDEvent`. M:0x180007670 sends them as `WM_COPYDATA` with **dwData 0x11** (event type 17), cbData 0x88. The payload is {u32 pressed, u32 function, 128 zero bytes} **[trace: SolidWorks]**. App action commands go out from M:0x180007950 as `WM_COPYDATA` with **dwData 10** and cbData = len + 5. The payload is {u32 pressed, ASCII action ID, NUL}, the same as the SpaceWare type-10 record without its type word **[trace: SolidWorks]**. Both are sent (not posted), with wParam = the server window. Press and release each send one message; for actions the release follows at once.

Which path a button takes depends on the app and its profile. Cube3D gets Magellan button messages. SolidWorks gets none: Fit, T, R, F and Roll arrive as V3DCMDs 2, 3, 5, 6 and 9 (the SpaceWare function numbers), and keys 1–4 as the add-in's action IDs `APP_619`, `APP_90`, `APP_119`, `APP_1037995` **[trace]**. Menu sends nothing to either app; the service opens its radial menu.

## 5. SiSync over messages

These are the same packets as spaceware-ipc §7: {size, hashCode, opcode, item, args}. The hashCode is computed the same way, `sum(toupper(exe file name)) + hwnd`, keeping the low 16 bits. For example, `CUBE3D.EXE` gives 678, and 678 + 0xA00B9C → 0x0E42 **[trace]**.

The three sync messages share one wParam layout: **hashCode << 16 | item**.

**Server → app** (`UdTransSendSync`, M:0x180004ab0):

- Opcode 1 (command) is posted as `SyncCommandEvent` with lParam 0. The focus query (item 2) arrives this way **[trace]**.
- Opcode 3 (set, which is also the reply to a get) is posted as `SyncSetEvent`. Its lParam depends on the item:

| Item | lParam |
|---|---|
| 0x01 VERSION | `args[0] << 16 \| args[1] & 0xFFFF` |
| 0x04 NUM_FUNCTIONS, 0x0C AXES_STATE | `args[0] & 0xFFFF` |
| 0x06 BUTTON_ASSIGNMENT, 0x0B FILTER | `args[1] << 16 \| args[0] & 0xFFFF`, i.e. filter in the low word and value in the high word **[trace]** |
| 0x0E–0x14 SCALE_* | the f32 bits of `args[0]`. The stock server reads 8 bytes here, so the high half of a 64-bit lParam is whatever follows in the packet. |
| 0x05 FUNCTION, 0x09 AXIS_LABEL, 0x0A ORIENTATION | Not posted. These are sent as `WM_COPYDATA` with dwData 0x6C3F and the whole packet. |

- Opcode 2, and items not listed above, are not delivered; the server logs "Unknown opCode" or nothing.

In the Cube3D run, `SyncSetEvent` FILTER arrived as (1, 1), (2, 0), (1, 1), (2, 1) **[trace]**. That is translations on and rotations off, then both on: the user's toggles.

**App → server** (the window procedure). The server builds a packet with the given opcode, hashCode and item from the wParam, then hands it to the core:

| Message | Opcode | args from lParam |
|---|---|---|
| `SyncCommandEvent` | 1 | item 0x15: `[lo]`; item 0x17: two zero args; others: none |
| `SyncGetEvent` | 2 | items 5, 6, 9, 0x0B: `[lo]`; others: none |
| `SyncSetEvent` | 3 | 6: `[lo, (i16)hi]`; 7 and 0x0B: `[lo, hi]`; 0x0C: `[lo]`; 0x0E–0x14: `[lParam]` (f32 bits); others: none |

An app can also send a whole SiSync packet as `WM_COPYDATA` with dwData 0x6C3F. Packets with opcode 1 and item 0x19 or 0x2C (invoke action ID) are handled without an app lookup. Every other packet is routed by `hashCode & 0xFFFF`. The server copies the data and calls `ReplyMessage(1)` before handling it, so the sender is not blocked. Any other dwData is logged as "Unknown WM_COPYDATA message".

## 6. Observed session (Cube3D, [trace])

1. The app sends 0x6C3B; the server posts 0x6C3C (lParam 0x10000).
2. The app sends 0x6C2F (register), twice, then 0x6C3B again, then 0x6C2F again.
3. The app sends 0x6C32 (4) and 0x6C31 (0xFA).
4. The server posts a `SyncCommandEvent` query.
5. On each activation, the app sends 0x6C2F and the server posts the query again. The app never sent a `SyncGetEvent` back.
6. While the cap moves, the server posts `MotionEvent` and ends each movement with an all-zero sample. Buttons arrive as press/release pairs. Filter changes arrive as `SyncSetEvent`.
7. On close, the app sends 0x6C2F with the server's own window.

## 6a. Observed session (SolidWorks, [trace])

These observations are from SOLIDWORKS 3DEXPERIENCE R2027x with the 3Dconnexion Add-In for SOLIDWORKS 3.8.0.21825 (`TDxSW64.dll`, sha `653dd997…9e3d`). The golden tests are `solidworks-session.trace` and `solidworks-buttons.trace`. SolidWorks always uses this transport, never siappdll.

1. The app sends 0x6C2F (register) and 0x6C3A (get device type). The server posts 0x6C39 with lParam 1 and a `SyncCommandEvent` query.
2. Before the query reaches it, the app sends two SiSync sets as `WM_COPYDATA` 0x6C3F with **hashCode 0**: CURRENT_BANK (0x1C) "Default", and INFO_LINE (0x0D) {i32 −1, "No Document"}. After the query it uses its hashCode: 0x13B7 (`SLDWORKS.EXE` 905 + hwnd 0x10FB2).
3. On every query (every activation), the app sends `SyncGetEvent` FILTER 1, 2 and 3, one at a time. Each is answered at once by `SyncSetEvent` (filter, value). The answers were (1, 1), (2, 1), (3, 0); after a toggle, (2, 0). Between gets it re-sends CURRENT_BANK and INFO_LINE.
4. On document change, it sends CURRENT_BANK with the document type ("swDocASSEMBLY") and INFO_LINE with its name ("Assembly").
5. Filter changes from the device are pushed as unsolicited `SyncSetEvent`s.

The strings in these packets are UTF-16 and NUL-terminated. `size` includes 2 more bytes after the NUL, which hold uninitialised data. cbData equals `size`.

## 7. Open items

- What 0x6C30, 0x6C31 and 0x6C32 mean to the app. The stock server ignores them.
- `V3DCMDEvent` is registered but never sent.
- How the device type (1 for a SpaceMouse Pro) is derived.
- Why Fit and keys 1–4 produced nothing in Cube3D. In SolidWorks they work (§4), so this is Cube3D's profile.
- `kmjtrans.dll`, the other legacy transport.
