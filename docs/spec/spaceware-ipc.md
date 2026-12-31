# SpaceWare IPC

The private protocol between `siappdll.dll` (and everything layered on it: TDxNavLib, TDxInput, the vendor add-ins) and the 3DxWare server. On the server side it lives in the `UdTrans\s80trans.dll` plug-in loaded by `3DxService.exe`, not in 3DxService itself.

Everything here comes from static analysis with REA/Ghidra, checked against live captures of the stock server (`tools/oracle/s80trace.js`, 2026-12-09; golden tests in `crates/spw-proto/tests/oracle_traces.rs`). **[trace]** marks facts seen in those captures. Tags: **[observed]** seen in decompiled code, **[inferred]** reasoned from it, **[unknown]** still open.

## 0. Binaries and address tags

Every address in this document carries one of these prefixes. Versions are 3DxWare 10.9.14 / 3DxWinCore 17.9.14.3006 (build 26171).

| Tag | File | Version | SHA-256 |
|---|---|---|---|
| `S64:` | `System32\siappdll.dll` (x64) | 4.3.26171.3006 | `f15edf12328f96dcf5bc106260b1a94407b68c5d895ab3e5faad5ad9ad13d362` |
| `S32:` | `SysWOW64\siappdll.dll` (x86) | 4.3.26171.3006 | `5028c91f23abab1138224dd5b97e0dcc192129e5108741bc5026b81a9d735c3b` |
| `T80:` | `3DxWinCore\UdTrans\s80trans.dll` (x64) | 3.10.26171.3006 | `056e9d6e60f48302e1d95804b39f95df285a6e22c4ba0d96415ebb7248e93f72` |

All multi-byte integers are little-endian. "H" is a handle-width field, see §3.

## 1. Kernel objects [observed]

| Name | Type | Created by | Notes |
|---|---|---|---|
| `SpaceWareMemMap` | file mapping, 0x2191D4 bytes | server (`T80:0x180001870`) | NULL DACL, low-integrity label `S:(ML;;NW;;;LW)`, so low-IL clients can open it |
| `SpaceWareAppLock` | mutex | server | serialises clients; held for one request/reply exchange |
| `SpaceWareDvrPoke` | semaphore | server | client → server: "a request is in the buffer" |
| `SpaceWareAppPoke` | semaphore | server | server → client: "the reply is in the buffer" |
| `SpaceWareDvrLock` | mutex | server | server-internal only; clients never open it |
| `SpaceWareMemMap%02d` | file mapping, 0x710 bytes, one per open connection (00–99) | server (`T80:0x180001e50`) | per-connection event ring, §6 |
| `SpaceWareMessage%02d` | registered window message | both | format string at `S64:0x1800c3a60`; the id actually used is returned by OPEN |
| `SpaceWare Driver Class` | window class | server | siappdll looks for it before launching the server |

Clients open with `OpenFileMappingW(FILE_MAP_WRITE)`, `OpenMutexW(0x1F0001)`, `OpenSemaphoreW(0x1F0003)` (`S64:0x18001c8b0`). A failed mapping open is error -3 (-0x14 when access is denied).

## 2. Shared request buffer [observed]

`SpaceWareMemMap` layout:

| Offset | Type | Meaning |
|---|---|---|
| 0x00 | u64 | server token, `_time64(0)` at creation. Zero means "not ready" (connect error -9). A changed value means the server restarted ([siappdll.md](siappdll.md) §4) |
| 0x08 | i32 | command id (request) / status (reply) |
| 0x0C | i32 | wants_reply flag (request) |
| 0x10 | i32 | payload length |
| 0x14 | bytes | payload, at most 2,200,000 bytes |

### 2.1 Exchange

Client send helper `S64:0x18001ce80` (`FUN_18001ce80(cmd, data, len, wants_reply)`), receive helper `S64:0x18001cfe0` (`FUN_18001cfe0(buf, cap)`); x86 equivalents `S32:0x1001ac70` (`__fastcall`) and its sibling.

1. Wait on `SpaceWareAppLock`, timeout 30 s.
2. Write cmd, wants_reply, len and the payload.
3. Release `SpaceWareDvrPoke`.
4. If wants_reply is 0: wait on `SpaceWareAppPoke` (20 s), release the mutex, done.
5. Otherwise the receive helper waits on `SpaceWareAppPoke` (20 s), copies `min(len, cap)` bytes of payload, and releases the mutex. It returns the reply length, or -1 on error.
6. A negative value at +0x08 in the reply is an error code.

The server's reply helper `T80:0x180002100` writes the status into +0x08 (1 = success, or a negative code), the reply payload, and releases `AppPoke`. The dispatcher is `T80:0x180008930`.

Header status codes from the dispatcher and reply helper [observed]:

| Status | Meaning |
|---|---|
| 1 | success |
| −0xD | payload too short |
| −0xE | unknown command |
| −0xF | the handler replied although no reply was wanted |
| −0x10 | a reply was wanted but the handler gave none |

If wants_reply is 0 the server copies the payload, releases `AppPoke` at once, and handles the command after that. Command 4 (never sent by siappdll) makes the server quit: at least 4 payload bytes, reply `u32 0`.

An unknown app handle gives payload status 2; the comparison uses only the low 32 bits. Resync (0xC9) on an unknown handle returns 0.

Most replies begin with their own `i32 status` inside the payload; 0 is success (`SpwErrorVal` semantics).

## 3. Handle width [observed]

Requests that address an open connection start with the server-side app handle "H", stored by siappdll at `conn+0x10`.

- 64-bit Windows: H is 8 bytes. The x64 DLL sends it natively; the x86 DLL under WOW64 sends it sign-extended to 8 bytes.
- 32-bit Windows: H is 4 bytes.
- The x64 code has a 16-byte branch when `IsWow64Process` is true; it is dead code.

A Rust server only ever runs on 64-bit Windows, so H = 8 bytes in practice; the codec still supports 4.

## 4. Startup sequence [observed]

1. Connect (§1). The u64 token must be non-zero.
2. **cmd 2** handshake, no payload, wants reply. Reply `{u32 max_payload = 2200000, u32 ring_size = 0x708}`.
3. `SiInitialize` (`S64:0x18001e090`) calls `IsWow64Process`, registers `SpaceWareMessage%02d`, then sends **cmd 3** `{u64 1}`; the reply u32 must be 0, otherwise error 0xC.
4. **cmd 0x65**, no payload; the reply u32 is the number of devices and is kept as the "initialized" marker (`S64:DAT_1800deea0`).

On-demand launch: if connect fails with -3, -4 or -9, siappdll reads `<home>` with `UdInitGetHomeDirW` (spwini), checks `<home>\3DxService.exe`, starts it with `CreateProcessW` when no `SpaceWare Driver Class` window exists, polls `FindWindowW` every 500 ms up to 10 times and retries the connect up to 20 times at 500 ms. Tidy3DMouse's server must create a window of that class (or siappdll replacement must launch it) to satisfy this.

Tidy3DMouse's siappdll starts `rmservice.exe` if that is next to it (a build folder), otherwise `<home>\3DxService.exe`, without a console window. It never starts 3DxWare's server, which it recognises by the `UdTrans` folder in `<home>`: that one stays resident and takes the device. With only 3DxWare installed and nothing running, connecting fails.

## 5. Command table

Sender addresses are in `S64`; the x86 DLL uses the same ids, payloads (with H per §3) and reply flags. "R" = wants_reply.

| Cmd | Name (export) | R | Request after H | Reply |
|---|---|---|---|---|
| 0x02 | handshake | 1 | (no H, empty) | `u32 max_payload, u32 ring_size` |
| 0x03 | init | 1 | (no H) `u64 1` | `u32` must be 0 |
| 0x65 | num devices | 1 | (no H, empty) | `u32 count` |
| 0x67 | SiGetDevicePort | 1 | — | 0x194 bytes: `i32 status, u32 devID, u32 devType, u32 devClass, char devName[128], char portName[260]` |
| 0x68 | SiGetDriverInfo | 1 | (no H, empty) | 0x110 bytes: `i32 status, u32 major, u32 minor, u32 build, char version[128], char date[128]` |
| 0x72 | SiClose | 0 | — | — |
| 0x76 | SiBeep | 0 | `char pattern[15]` | — |
| 0x77 | SiRezero | 0 | — | — |
| 0x78 | SiGrabDevice | 1 | `u32 exclusive` | `i32 status` |
| 0x79 | SiReleaseDevice | 0 | — | — |
| 0x7A | SiGetDeviceInfo | 1 | — | 0x9C bytes: `i32 status, u32 devType, u32 numButtons, u32 numDegrees, u32 canBeep, u32 major, u32 minor, char firmware[128]` |
| 0x7C | SiSetUiMode | 0 | `u32 mode` | — |
| 0x7D | SiSync set/command | 0 | SiSync packet (§7) | — |
| 0x7E | SiSync get | 1 | SiSync packet (§7) | `i32 status` + reply packet (§7.2) |
| 0x7F | SiGetDeviceName | 1 | — | `i32 status, char name[128]` |
| 0x80 | SiGetButtonName | 1 | `u32 button` | `i32 status, char name[128]` |
| 0x81 | SiGetDeviceImageFileName | 1 | `u32 buf_len` | `i32 status` + name, up to `buf_len + 8` bytes; an 8-byte reply with status 0x14 carries `u32 required_len` [observed `S64:0x180022810`] |
| 0x83 | SiSetLEDs | 0 | `u32 mask` | — |
| 0x84 | SiGetButtonV3DK | 1 | `u32 button` | `i32 status, u32 v3dk` |
| 0x85 | SiGetButtonNameV3DK | 1 | `u32 v3dk` | 0x84 bytes: `i32 status, char name[128]` (`S64:0x1800225f0`) |
| 0x86 | SiOpen / SiOpenEx | 1 | (no H) §5.1 | §5.1 (receive buffer 0x20) |
| 0x87 | SiOpenPort / SiOpenPortEx | 1 | (no H) §5.2 | §5.2 (receive buffer 0x1AC) |
| 0x88 | SiGrabAttach_ProcessID | 1 | `u32 pid` | `i32 status, H handle, u32 mapNum, u32 msg` |
| 0x89 | SiGrabSet_GrabType | 0 | `u32 type` (≤ 7) | — |
| 0x8A | SiGrabRemove_GrabType | 0 | `u32 type` | — |
| 0x8B | SiGrabFilterResponse | 0 | 20-byte event header, `u32`, `u32 len`, `len` bytes (≤ 0x1404) | — |
| 0x8C | SiSetImage | 0 | `u32 count` (≤ 1), 48-byte SiImage header, data of length `hdr+0x24` | — |
| 0x8D | SiMoveImage | 0 | `u32, u32` | — |
| 0x8E | SiSlideImage | 0 | `u32, u32` | — |
| 0xC9 | resync | 1 | — | `u16 seq` |

The server dispatcher also accepts 4, 0x69–0x71, 0x73, 0x74, 0x7B, 0x82 and 0xCA, which siappdll never sends [observed `T80:0x180008930`]. They are other transports' or tools' commands; Tidy3DMouse answers them with an error until a client is found that uses them.

### 5.1 OPEN (0x86) [observed `S64:0x18001e890`, reopen `S64:0x18001d8c0`]

Request, in order:

1. `u32 name_bytes`
2. app name, UTF-16, NUL-terminated (`name_bytes` bytes)
3. `u32 devID`: `SI_ANY_DEVICE` is `0xFFFFFFFF` [trace: 3DxTest, 3DxViewer10, actions sample], echoed in the reply
4. H: client-side connection pointer, opaque to the server
5. `u32 3`, `u32 0x80010000` (protocol/version constants [inferred])
6. `u32 open_flags`: bit 0 = hWnd came from SiOpenData, bit 1 = siappdll created its own window (`S64:0x18004c820`); valid range 1..15
7. H hwnd
8. H transCtl (`SiOpenData+8`)
9. `u32 0x3F`
10. `u32 libFlag` (`SiOpenData+0x21C`)
11. 16 bytes copied from `SiOpenData+0x220`: `u32 ?`, `u32 hints_len`, 8-byte pointer (meaningless to the server)
12. `hints_len` bytes of hints (from `SiOpenWinAddHint*`): entries `{u32 1, u32 id, u32 type, value}` with type 1 = `u32`, type 4 = `u32 byte_len` + UTF-16 [trace]. Named entries and types 2 and 3: [siappdll.md](siappdll.md) §3

Hints seen [trace]: id 1 = library version "3.4.4", id 2 = "17.9.14"; 3DxTest and NavLib also send id 3 = 1; NavLib adds ids 9 and 0xA = 1; TDxInput sends only id 8 = 1. Clients with id 3 = 1 get V3DCMD button events, the others classic ones [inferred].

x64 `SiOpenData`: `hWnd@0, transCtl@8, processID@0x10, WCHAR exeFile[260]@0x14, libFlag@0x21C, hints@0x220/0x224/0x228`.

Reply (24 bytes with an 8-byte H; siappdll receives into 0x20): `i32 status, H app_handle, u32 devID, u32 mapNum, u32 window_message`. The client opens `SpaceWareMemMap<mapNum:02>` (`S64:0x18001cc60`) and listens for `window_message` on its HWND.

### 5.2 OPENPORT (0x87) [observed `S64:0x18001f0b0`]

Same as OPEN except that item 3 (`u32 devID`) is replaced by a 400-byte `SiDevPort`:

| Offset | Field |
|---|---|
| 0x000 | u32 devID |
| 0x004 | u32 devType |
| 0x008 | u32 devClass |
| 0x00C | char devName[128] |
| 0x08C | char portName[260] |

Reply: `i32 status, H app_handle, SiDevPort (400 bytes, the server's view of the port), u32 mapNum, u32 window_message` (420 bytes with an 8-byte H). The same `SiDevPort` layout is the body of the 0x67 reply after its status.

## 6. Events

### 6.1 Ring (`SpaceWareMemMap%02d`, 0x710 bytes) [observed]

| Offset | Type | Meaning |
|---|---|---|
| 0x0 | u32 | head, written by the server |
| 0x4 | u32 | tail, written by the client |
| 0x8 | 0x708 bytes | ring |

Records: `u16 seq, u16 len (≤ 0x400), len bytes of raw SiSpwEvent`. Records wrap at the ring end. Server send path `T80:0x180002190`; client read `S64:0x18001d130` / `S64:0x18001d380`.

### 6.2 Notification [observed `S64:0x180025d70`]

The server posts `window_message` to the client HWND:

- `wParam = mapNum | counter << 8`: bits 8–15 are an 8-bit counter the event producer passes in (bits 16–23 of its length argument). In the traces it advanced on motion and zero events, not on command events, and continued across connections [trace]; it is the bit index of the period watermark (§6.3)
- `lParam = seq | kind << 16`

| kind | Meaning |
|---|---|
| < 0xF0 | a ring record with sequence `seq` is ready; the high word is that record's event type [trace] |
| 0xFC | inline event: event type in the low 16 bits, no ring record (siappdll itself posts 0xFC0013 and 0xFC0014) |
| 0xFD | event type 0x14 (reconnect); broadcast when a server starts |
| 0xFE | resync acknowledged |
| 0xFF | server shutting down: terminate and reconnect (`S64:0x18001d660`) |

Map numbers are handed out in increasing order (0, 1, 2, 3 for four successive apps), not reused at once [trace].

Sequence handling: if the record's seq is ahead, the client skips forward; a stale seq gives -0x12; a corrupt record gives -0x11, after which the client sends 0xC9 and continues from the returned seq. When the ring is full the server posts `seq-1` so the client notices the gap.

### 6.3 SiSpwEvent [observed layout, names from the SDK]

| Offset | Field |
|---|---|
| 0x00 | u32 type |
| 0x04 | `bData[4]`: button last, current, pressed, released (u32 each) |
| 0x14 | `mData[6]`: TX, TY, TZ, RX, RY, RZ (i32 each) |
| 0x2C | i32 period (ms, default 16) |

For other event types the bytes after `type` are a type-specific union [inferred from the SDK `SiSpwEvent`].

The record carries the raw event. `SiGetEvent` (core `S64:0x180049fe0`) multiplies `mData` by period (default 16 ms) unless flag bit 0 is set, which it is for types 2, 0x12 and 0x15.

Types (SDK numbering, from `si.h`; names from memory [inferred]): 1 button, 2 motion, 3 combo, 4 zero, 5 exception, 6 out-of-band, 7 orientation, 8 keyboard, 9 LPFK, 10 app, 11 sync, 12 button press, 13 button release, 14 device change, 15 mouse, 16 joystick, 17 cmd, 18 motion (HID), 19 setting changed, 20 reconnect.

Records seen in the traces [trace]:

| Type | Record | When |
|---|---|---|
| 1 button | 48 bytes, `bData` = last, current, pressed, released bitmasks | buttons, for clients without hint 3 (§5.1: actions sample, TDxInput) |
| 2 motion | 48 bytes, `mData` = TX..RZ, period 16–17 | cap deflected |
| 4 zero | 48 bytes; `bData` holds leftover junk, only type and period matter | cap back at rest |
| 10 app | `u32 10, u32 pressed, ASCII action ID, NUL` (variable) | a button the profile maps to one of the app's own actions (3DxViewer: `ID_MENU_OPEN` …) |
| 11 sync | `u32 11` + a SiSync packet (§7) | server query (item 2) when the app gains focus; filter sets (item 0xB) from the Rotate button |
| 17 cmd | 140 bytes: `u32 17, u32 pressed, u32 V3DCMD function`, zero padding | buttons, for clients whose OPEN hints ask for V3DCMD (3DxTest, NavLib). SpaceMouse Pro: Menu 1, Fit 2, T 3, R 5, F 6, Roll 9, keys 1–4 = 13–16 |

**Period watermark** [observed `T80:0x18000ca70`]. For motion and zero events the low bit of `period` is replaced by one bit of the string "(C) 1995-1996 Spacetec IMC Corporation. All rights reserved…": four characters chosen by the week of the year, bit `0x1F − (counter & 0x1F)`. That is why the counter exists and why periods jitter between 16 and 17. No stock client DLL contains the string, so nothing checks it; Tidy3DMouse sends the plain period.

Otherwise `period` is the time since that client's last motion or zero event, or 16 if that is outside 1..=160 ms.

Alt, Shift and Ctrl produce no event: the server turns them into keystrokes itself.

**Tidy3DMouse** (`bins/rmservice/src/profile.rs`). Esc, Alt, Shift and Ctrl press the real keyboard keys with `SendInput` in every application, for as long as the device key is down. Keys 1–4 send the application's own commands as type-10 events, chosen by its executable or connection name and its current button bank. There are profiles for Onshape, SolidWorks, KiCad and Fusion; the recorded sessions check them (`profiles_match_stock`). OrcaSlicer has no connection, so while its window is in front its keys become its keyboard shortcuts, as in its stock profile. SolidCraft connects to its navigation bridge (`bridge.rs`, `127.0.0.1:8765`) if the user turns that on, and is then a client like the others, with motion. If not, it gets shortcuts on keys 1–4 only: it handles the others itself, on a SpaceMouse Pro also Esc, Alt, Shift and Ctrl, which are then not typed (`Profile::handles`, FINDINGS §4.1). Other applications get keys 1–4 as before. Windows does not let `SendInput` reach a program that runs as administrator unless the server does too.

**User settings** (ours; `settings.rs`). `%APPDATA%\Tidy3DMouse\settings.json` holds what differs from the built-in profiles, by application (profile title, or executable in lower case; `""` for the rest). For a key the order is: user's setting in the active bank, profile in that bank, user's setting in bank `""`, profile in bank `""`. Speeds (overall, per axis, reversed, off, strongest only) apply to the axes in the application's frame, before the client's own SiSync filters. Applications that read the device themselves (OrcaSlicer, and SolidCraft without its bridge) do not get them. A setting can also replace the keyboard keys (Esc, Alt, Shift, Ctrl) and the rotation lock. A file that cannot be read changes nothing.

**Short, long and double presses** (ours; `server.rs`). A key can have an action for a long press (held for 450 ms) and one for a double press (the second press within 280 ms of the first release). They are looked up in the user's settings only, the active bank before bank `""`. A key without them acts when it is pressed, as before. With a long press the short action waits for the release, and with a double press for 280 ms more. Esc, Alt, Shift and Ctrl as keyboard keys never wait, because they are held as long as the device's key.

**Other actions** (ours). Besides commands, views, shortcuts and menus, a key or menu item can type text, open a program, file or address (`ShellExecuteW`), click the mouse, or change the motion for now: rotation or movement off, strongest axis only, faster, slower. Changes of the motion last until they are taken back or the server ends; the settings file stays as it is.

**Command lists** (`commands.rs`, `tables.rs`, `src/commands/*.tsv`, each with its source in the first line). The settings window offers what the application itself sent with `SiAppCmdWriteActions`, and our tables. The stock file goes away with the application, so rmservice keeps a copy of the last one in `%LOCALAPPDATA%\Tidy3DMouse\sent`. IDs `orca.*`, `solidcraft.*` and `windows.*` are ours: they stand for keyboard shortcuts, the defaults of OrcaSlicer 2.5.3 and SolidCraft 0.69.1. KiCad 10 has no `3DViewer.Control.showAxis` any more, which the stock profile still sends; ours sends `showNavigator`. Of Fusion's table only `Extrude`, `Revolve`, `FusionHoleCommand` and `PatternRectangular` have been tried live.

**Radial menus** (`crates/radial`, contents in `profile.rs`). A key bound to a menu opens it at the mouse pointer and is not sent to the application. The chosen item is sent as an application event (type 10), pressed and released, to the connection the menu was opened for. The Menu key opens the active action set's menu, or a general one that types shortcuts in an application that is not connected; a connected application without a profile gets the button event. The contents are those of the stock profiles without the 3DxWare settings and numpad items. The icons (`icons.rs`) come from the application when the menu opens: what it wrote with `SiAppCmdWriteActionImages` (the newest `Cfg\Ext\<pid>.*.images.xml`, or the kept copy), the `PNG` resources of SolidWorks' `swStyleBlueu.dll`, KiCad's `images.tar.gz`, or files in Fusion's and OrcaSlicer's installation. Without one of these it is one of the shared icons of the kit (`tidy-icons`), which are our own drawings. The user can choose another for each item.

### 6.4 Axis frame [observed in `T80:0x18000dc50`]

s80trans builds motion events by copying the profile engine's `HIDMultiAxis_X/Y/Z/Rx/Ry/Rz` action values into `mData[0..5]`. The sender (`T80:0x18000d390`) then converts types 2 and 0x15 to the SiApp frame: `mData[1] = −Z, mData[2] = −Y`, and the same for the rotations [observed]:

`mData = [X, −Z, −Y, Rx, −Rz, −Ry]`

With the HID frame of FINDINGS §9.1 (X right, Y towards the user, Z down) this gives X right, Y up, Z away from the user. `HIDMultiAxis_*` equals the raw HID value under the default profile: inferred from `Cfg\Base.xml` and `AppDefCfg.xml` (same-named mapping, not reversed, scale 1.0), and consistent with the live test of 2026-12-21, where the owner found the directions in stock 3DxTest and KiCad on Tidy3DMouse as expected.

### 6.5 Routing [trace, observed]

- Grab (0x78) overrides the foreground process. NavLib clients grab, which is how 3DxNLServer gets motion while a browser is in front. Without a grab, events go to the foreground process; if it has several connections, to the newest.
- Release (0x79) and every other focus loss send a zero event, even if nothing was moving.
- A query (sync item 2) goes out on every focus gain and grab. After an OPEN it follows about 50 ms later, to the connection that has the focus.
- The Rotate button sends two filter sets on press: filter 1 (translation) = 1, then filter 2 (rotation) toggled.

### 6.6 Grab types, LEDs and banks [observed]

s80trans only parses these requests and hands them to the core through a callback table that `UdTransInit` (`T80:0x18000cc00`) copies in. The core is 3DxService.exe 17.9.26171.3006 (SHA-256 `a7debf2ded0b85fa2f6961dde0956803564507199fb0667f7faab61fd1470479`) and, for the device, HIDDev.dll 10.8.26171.3006 (SHA-256 `d7b4c5612834db49606881908cf956262b50404ce0cd152635e69bd29a1b8c58`).

- **Grab types.** A connection has one flag per type (`0x14002fc20` prints them). The names, from `0x1400268d0`: 0 None, 1 Soft, 2 AppHard, 3 AppSoft, 4 PostFilterListener, 5 Filter, 6 Listener, 7 Hard. Grab (0x78) is "set type 3" and Release (0x79) is "remove type 3" (`T80:0x180008930`); the `exclusive` argument of 0x78 is passed on beside it. 0x89/0x8A set and remove any type. A Filter grabber gets events first and hands each back with 0x8B; 3DxService stalls the device meanwhile ("GrabFilter: Stalling device event reading").
- **0x88 attach** gives a second process a new handle that shares the grabs of the grabber, for one process id or for all of its connections ("UdCtlGrabAttach_ProcessID … new AppHdl attached to all connections for processID").
- **LEDs (0x83).** `UdDevSetLEDs(dev, mask)` keeps only `mask != 0`. `0x180033ab0` then writes the 2-byte **output report `{0x04, on}`** with `WriteFile` (interrupt pipe). `on` is 1, or 3 on PID 0xC633 while a device flag at +0xEAC is clear; 0 turns the LED off. PID 0xC63C goes to `0x180033cd0` instead, which sends colour commands 0x24/0x25 (not decoded).
- **Banks.** `UdSyncHandleSyncCommand` (`0x140123080`) logs and handles more items than siappdll sends: 0x17 inject button event, 0x21/0x22 create/delete axis bank, 0x24/0x25 previous/next axis bank, 0x26/0x27 create/delete application bank, 0x29/0x2A previous/next application bank. Create button bank (0x1A) adds the bank to every device's bank chain of the application's profile (`0x14012ff00`). Next (0x1E, `0x14006f1e0`) and previous step through that chain per device. A current bank that is not in the chain falls back to the profile's default ("CButtonBankChain: … didn't find ButtonBank %s. Using Default").
- **LED/LCD intensity (0x2F/0x30)** are device settings (`LEDIntensity` and `LCDIntensity` in the device's config, written as integers); the SiSync value is `f32`.

- **Dispatch** (`0x1400517f0`): each device keeps a list of grabbers per type and hands an event to every grabber, from type 7 down to 0. At a Filter (5) it saves where it stopped, delivers to the filter and stops; the filter's 0x8B resumes from there with the event it hands back, so Listeners (6) see the raw event and PostFilterListeners (4) the filtered one. Who is in the lists depends on the focus: an attached handle's grabs join those of the application it is attached to ("AddAttachedAppHdls").
- **0x8B resume** (`0x14007a730`, reached through the s80trans callback): s80trans turns the returned `SiSpwEvent` into up to 7 internal events (`FUN_18000f650`) and passes the `u32` response. 3DxService resumes dispatch after the filter for each of them, with type mask 0xFF when the response is nonzero (the rest of the chain and the app get it) or 0x10 when it is zero (only PostFilterListeners).
- **0x88 reply** is `i32 status, H handle, u32 mapNum, u32 msg` (0x14 bytes with 8-byte handles): OPEN's reply without the device id.
- **LCD** (SetImage/MoveImage/SlideImage, 0x8C–0x8E) goes to WinUSB on devices with a display (`CWinUSBLCDMgr`, `WINUSBLCD.cpp`); not decoded.

What rmservice does (`bins/rmservice/src/server.rs`):
- grab types 1, 2, 3 and 7 take the device; the newest such grab wins, and the foreground rule applies when none is left.
- Listener (6) and PostFilterListener (4) get a copy of the focus's motion (paced like the focus's, each with its own filters and scales) and buttons; while a filter is in the way, PostFilterListeners get what it hands back instead.
- a Filter (5) gets the focus's motion and button events instead of the focus; the newest filter wins. Until it answers with 0x8B the next events wait (newer motion replaces waiting motion). A nonzero response sends the returned event to the focus, zero drops it. A filter that closes or removes type 5 lets what it held through unchanged. Sync events (queries, filter states) are not filtered.
- 0x88 opens a second event map on the grabber's window. The new handle's grabs apply only while the grabber (pid −1) or a connection of that process is the focus, and then they beat the focus's own.
- SiSetLEDs writes report `{4, mask != 0}` when the state changes, and `{4, 1}` again when that client closes. PID 0xC63C gets nothing. The user's setting (`light` in `settings.json`: on or off) counts more than the clients'.
- banks: the chain is the banks the client created, in order (profiles come in Phase 7). Next and previous wrap around; from a bank outside the chain they go to the first or last. Deleting the current bank empties it. 0x2E stores the group and sets the bank.
- LED and LCD intensity are kept per server, starting at 1.0 [inferred default].

## 7. SiSync packet [observed `S64:0x180022e20` (get), `S64:0x180023160` (set); item layouts from every `SiSync*` export, `S64:0x180049660..0x180049ca0`]

### 7.1 Request

After H: `u32 size, u32 hashCode, u32 opcode, u32 item, args…`. `size` counts the whole packet including this 16-byte header. Opcode 1 = command, 2 = get, 3 = set.

**hashCode** is the dword at `conn+0x5A0`. It starts at 0. `SiSyncSendQuery` sets it to the sum of `toupper(c)` over the process's module base name (ANSI, `K32GetModuleBaseNameA`) plus the app's HWND (`conn+0x1430`). The server keeps only the low 16 bits, sends that value in its query sync event, and the client uses it from then on [trace: 3DxTest `0x31F + 0x0326 = 0x645`, 3DxViewer10 sent `0x00530BB8`, server used `0x0BB8`].

### 7.2 Get reply

Get requests are padded with zeros up to siappdll's reply-buffer size; `size` gives the real packet length [trace]. The 0x7E reply is `i32 status` followed by a reply packet that repeats the request header (its own `size` first) with **opcode 3** in place of 2 [trace], and fills in the values. siappdll copies `size` bytes into the caller's buffer. If the buffer is too small, the server answers with 8 bytes, `i32 0x14, u32 required_size`, and siappdll returns `SPW_ERROR`-style 0x14 with the size.

### 7.3 Items

"wstr" is a NUL-terminated UTF-16 string that runs to the end of the packet. Offsets are from the start of the packet. Every string packet has 2 spare bytes after the NUL: with `len` the length without NUL, `size` is `2·len + 0x18` for 0x08, 0x09, 0x0D and 0x19, and `2·len + 0x14` for the bank names 0x1A–0x1C.

| Item | Export | Op | Request args | Get reply values |
|---|---|---|---|---|
| 0x01 | SiSyncGetVersion | 2 | — | +0x10 u32 major, +0x14 u32 minor |
| 0x02 | SiSyncSendQuery | 1 | — (recomputes hashCode, §7.1) | — |
| 0x04 | SiSyncGetNumberOfFunctions | 2 | — | +0x10 u32 count |
| 0x05 | SiSyncGetFunction | 2 | u32 index (size = `2·name_cap + 0x1A`) | +0x14 u32 absolute function number, +0x18 wstr name |
| 0x06 | SiSyncGet/SetButtonAssignment | 2/3 | u32 button [, u32 function] | +0x14 u32 function |
| 0x07 | SiSyncSetButtonAssignmentAbsolute | 3 | u32 button, u32 absolute function | — |
| 0x08 | SiSyncSetButtonName | 3 | u32 button, wstr | — |
| 0x09 | SiSyncGet/SetAxisLabel | 2/3 | u32 axis [, wstr] (get size = `2·cap + 0x16`) | +0x14 wstr label |
| 0x0A | SiSyncGet/SetOrientation | 2/3 | set: 6 × i32 (size 0x28) | +0x10 6 × i32 |
| 0x0B | SiSyncGet/SetFilter | 2/3 | u32 filter (1..3) [, u32 value] | +0x14 u32 value |
| 0x0C | SiSyncGet/SetAxesState | 2/3 | set: u32 mask (6 bits) | +0x10 u32 mask |
| 0x0D | SiSyncSetInfoLine | 3 | u32 duration, wstr | — |
| 0x0E | SiSyncGet/SetScaleOverall | 2/3 | set: f32 scale | +0x10 f32 |
| 0x0F–0x14 | SiSyncGet/SetScaleTx … Rz | 2/3 | set: f32 scale | +0x10 f32 |
| 0x15 | SiSyncInvokeAbsoluteFunction | 1 | u32 function | — |
| 0x16 | SiSyncSetButtonState | 3 | u32 button, u32 state | — |
| 0x18 | SiSyncSuspend/ResumeFileWriting | 1 | u32 1 = suspend, 0 = resume | — |
| 0x19 | SiSyncInvokeActionID | 1 | u32 flags, wstr action id | — |
| 0x1A | SiSyncCreateButtonBank | 1 | wstr | — |
| 0x1B | SiSyncDeleteButtonBank | 1 | wstr | — |
| 0x1C | SiSyncSet/GetCurrentButtonBank | 3/2 | set: wstr; get: +0x14 u32 cap (size = `2·cap + 0x18`) | +0x10 wstr |
| 0x1D | SiSyncPreviousButtonBank | 1 | — | — |
| 0x1E | SiSyncNextButtonBank | 1 | — | — |
| 0x20 | SiSyncSetSyncID / SiSyncSetGrabSyncID | 3 | u32 sync id | — |
| 0x2B | SiSyncSetButtonAssignmentV3DKey | 3 | u32 button, 0x1F4-byte assignment struct passed through (size 0x208) | — |
| 0x2C | invoke action ID with argument | 1 | u32 flags, wstr id, wstr argument | — |
| 0x2D | SiSyncSetTarget | 3 | 4 × u32, wchar[128], wchar[128] (size 0x220) | — |
| 0x2E | SiSyncSetCurrentButtonBankGroup | 3 | +0x10 wchar[128] group, +0x110 wstr bank (size `2·len + 0x214`) | — |
| 0x2F | SiSyncGet/SetLEDIntensityOverall | 2/3 | set: f32 | +0x10 f32 |
| 0x30 | SiSyncGet/SetLCDBacklightIntensityOverall | 2/3 | set: f32 | +0x10 f32 |

The scale values are IEEE `f32` (overall scale read back as `0x3F800000` = 1.0 [trace]). Get packets for fixed-size items are sent with only the 16-byte header (plus the selector u32 where one is listed); the reply-buffer size siappdll passes is 0x18, or 0x28 for orientation. Get requests for strings send the full reply size (`2·cap` plus the fixed part).

## 8. GetFactory / IAppext and SiAppCmd / SiAppCfg [observed]

`GetFactory("CID_SIAPPDLL_Factory")` (`S64:0x180044700`) returns a `CFactory` (`S64:0x180044830`; vtables `S64:0x1800c5648 / 0x1800c5690 / 0x1800c56a8`) that creates `CID_SIAPPDLL_Appext`. `IAppext` has 9 slots; the `CAppextImpl` vtable is `S64:0x1800c5418..0x1800c5458`:

| Slot | Thunk | Implementation | Signature (x64) | Does [inferred from callees] |
|---|---|---|---|---|
| 0 | `S64:0x1800446ac` | `S64:0x18003cc70` | `(this, p, out)` | writes the settings (`0x180046290`), commands (`0x180036560`) and images (`0x180029560`) Ext files, then notifies the server |
| 1 | `S64:0x1800446c4` | `S64:0x18003cec0` | `(this, p, out)` | counterpart of slot 0 on the same three stores (`0x180047170`, `0x1800374d0`, `0x180029ba0`) |
| 2 | `S64:0x18004464c` | `S64:0x18003d7e0` | `(this, p, bool)` | resets the three stores (`0x180038e20`, `0x18002a770`, `0x180048400`) |
| 3 | `S64:0x180044640` | `S64:0x18003d0f0` | `(this, u32* p)` | builds a commands tree and adds it (`0x180037ea0`) |
| 4 | `S64:0x1800446dc` | `S64:0x18003d240` | `(this, p)` | sets property `"ActionSet"` through its own vtable +0x30: activate action set |
| 5 | `S64:0x180044634` | `S64:0x18003d280` | `(this, void* buf, const char* key, size_t* len)` | settings get value (`0x180047550`); `*len` in/out, like `SiAppCfgGetValue` |
| 6 | `S64:0x1800446e8` | `S64:0x18003d3e0` | `(this, key, value)` | settings set value (`0x180047900`), like `SiAppCfgSetValue` |
| 7 | `S64:0x18004468c` | `S64:0x18003d4e0` | `(this, handler*)` | registers a value-changed handler (boost signals2), like `SiAppCfgAddValueChangedHandler` |
| 8 | `S64:0x18004461c` | `S64:0x18003d220` | `(this, p, size)` | images store (`0x180029c00`), like `SiAppCmdWriteActionImages` |

The thunks adjust `this` by the offset stored just before the vtable pointer (`this - *(int*)(this-4)`), i.e. IAppext is a virtual base. The slot argument types are pointers to the same C++ structures the `SiAppCmd*` / `SiAppCfg*` exports take; see §8.2 and §8.3.

AddRef/Release: `S64:0x18003c2a0` / `S64:0x18003c340`.

**None of this sends XML over the IPC.** IAppext, `SiAppCmd*` and `SiAppCfg*` write files to `%LOCALAPPDATA%\3Dconnexion\3DxWare\Cfg\Ext\<ProcessID>.<SyncID>.{commands,images,settings}.xml` (KnownFolder `{F1B32785-6FBA-4FCF-9D55-7B8E7F157091}`; writers `S64:0x1800388b0` commands, `S64:0x18002a200` images, `S64:0x180047e30` / `S64:0x180046290` settings). Roots are `AppCommandsExt`, `AppSettingsExt`, … with `ExtFormatVersion="1.0"` and `AppInfo{ExecutableName, SyncID, Transport (e.g. MWM), ProcessID}`. siappdll then tells the server with SiSync 0x20 (sync ID) and 0x1C (activate action set), and posts local 0xFC0013 notifications to itself. The server reads the files; `SiClose` deletes them (corrected: leftovers come from killed processes).

## 8.2 SiAppCmd / SiAppCfg behaviour [observed]

Measured with `bins/siappdll/examples/appprobe.rs` on siappdll x64 4.3.26171.3006 and implemented in `bins/siappdll/src/appext.rs`; the file format is in `crates/appext`.

- **Setup.** The first writing call makes the connection's files. The sync ID is the low half of the server's handle from OPEN, even if the app has set another. `SiAppCfgGetValue` before that returns 20.
- **Trees.** `SiActionNodeEx` is `{u32 size, i32 type, next, children, id, label, description}` (0x30 bytes on x64); the older `SiActionNode` is `{next, children, id, label, type}`. Types: 0 set, 1 category, 2 action. The first node must be a set with an id, else the tree is ignored with result 0. Sets with a known id are merged by category.
- **Images.** `SiImage` is `{u32 size, i32 type, id, 32-byte union}`: 1 file (name, index), 2 resource (file, id, type, index), 3 data (pointer, size, index; base64 in the file), 4 glyph (font, UTF-16 text). An id written again is replaced.
- **Settings.** A thread watches the settings file (50 ms quiet time). On a change it posts event type 0x13, sends 0x1C if `ActionSet` changed, and calls the handlers, `void __stdcall (SiHdl, ULONG_PTR)`, on that thread. This includes the app's own changes.
- `3DxPanZoom`, `3DxRotation` and `3DxDominant` are not in the file: they are the server's axes state (bits 0x07 and 0x38) and filter 3. Anything but `false` is on.
- **Results of GetValue:** 0; 18 unknown key; 20 buffer too small, with the size needed.

**Different on purpose:** null arguments return 4 (stock throws through the app); numeric resource ids are written (stock loses them); actions directly in a set are matched by id (stock overwrites one with the next); one bad image does not discard the others; `SiAppCleanUp` deletes the files of processes that are gone (stock goes by the logon time); `SiMessageBox` is a plain message box.

## 8.3 The C++ interface [inferred: decompiled, not run against the stock DLL]

Implemented in `bins/siappdll/src/factory.rs`. Used by TDxSW64.dll, CATIA.dll, WinApps.dll and by SolidWorks itself (`CATVisFoundation.dll`, SOLIDWORKS 3DEXPERIENCE R2027x, SHA-256 `32d7cc63…` in `spiop` and `da524239…` in `surfacing`).

- The caller loads siappdll, calls `GetFactory("CID_SIAPPDLL_Factory")`, then slot 0 of the `IFactory` with `"CID_SIAPPDLL_Appext"`, which returns an `IObject*`. It turns that into an `IAppext*` with `dynamic_cast` (`CATIA.dll` x64 `0x1800126f0`), so the object needs MSVC run time type information. Objects come with one reference.
- Layout of an interface: method table, virtual base table, and the virtual base `IInterface` {AddRef, Release} at the displacement in entry 1 of the base table. `IObject` has no method table of its own.
- `IAppext` has no connection and sends nothing to the server: the caller names sync id and transport (null: `MWM`), and only the Ext files are written. The special `3Dx…` keys of `SiAppCfg*` do not exist here.

| Slot | Method (bool unless noted; `thiscall` on x86) |
|---|---|
| 0 | `(size_t syncId, const char* transport)` start; false for id 0 or if already started |
| 1 | same arguments: go on under another id, or start |
| 2 | `void ()` reset: withdraw everything |
| 3 | `(const SiActionNodeEx_t*)`; false if it is not a tree |
| 4 | `(const char* id)` activate an action set |
| 5 | `(const char* key, char* value, size_t* size)`; false with size 0 if unknown, with the needed size if there is no room |
| 6 | `(const char* key, const char* value)` |
| 7 | `ISlot* (boost::function<void()>)`, by value (40 bytes on x64, 32 on x86); `ISlot` slot 0 disconnects |
| 8 | `(const SiImage_t*, size_t)` |

Corrections to the table above: slot 5 takes the key first, slot 2 takes no arguments.

## 8.1 Observed session flow [trace]

1. Connect, handshake (2), init (3), device count (0x65); NavLib also reads driver info (0x68) and device info (0x7A).
2. OPEN (0x86) → app handle, map number, window message (`0xC185` in this session).
3. The server posts a sync event: SiSync query (item 2) with the server hashCode.
4. The client answers with gets of axes state (0xC, `0x3F`) and the dominant filter (0xB/3, `0`); NavLib also reads scale (0xE) and version (1, = 2.0) and sets the current bank (0x1C, `"Default"`). Apps using AppCmd set their sync ID (0x20) first.
5. Steps 3–4 repeat each time the app gains focus.
6. On exit the client clears its sync ID (0x20 = 0) and sends CLOSE (0x72).

Replies that carry fixed-size strings (0x7A, 0x7F) contain uninitialised server memory after the NUL; compare strings only up to it.

The Magellan sample `Cube3D.exe` does not use this protocol at all: it registers `MAGELLAN_3D_CONTROLLER` window messages and talks to a "Magellan 3D Controller" window, served by `UdTrans\mwmtrans.dll`. That legacy transport is specified in [magellan.md](magellan.md).

## 9. Open items [unknown]

- The 0x1F4-byte V3DKey assignment struct (0x2B) and the four u32s of SetTarget (0x2D).
- Server-only commands (0x69–0x71, 0x73, 0x74, 0x7B, 0x82, 0xCA).

All of these get confirmed or corrected by oracle traces (PLAN §3.2), which become golden tests in `tidy3dmouse-spw-proto`.
