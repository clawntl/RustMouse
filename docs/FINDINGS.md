# Reverse-engineering findings

All findings are against **3DxWare 10.9.14 / 3DxWinCore 17.9.14.3006 (build 26171)**, Windows 11 x64, analyzed 2026-12-08. The first ones came from static analysis with REA (Ghidra 12.2, PE/managed/Rust readers) and from inspecting the running system, without a device. Later ones, marked with their dates, also come from live recordings with a SpaceMouse Pro (§9.1, §10).

Confidence tags:
- **[observed]**: seen directly (exports, imports, strings, decompiled code, process list)
- **[inferred]**: reasoned from observations
- **[unknown]**: still open

## 1. Reference binaries

| File | Version | SHA-256 |
|---|---|---|
| `3DxWinCore\3DxService.exe` | 17.9.26171.3006 | `a7debf2ded0b85fa2f6961dde0956803564507199fb0667f7faab61fd1470479` |
| `3DxWinCore\3DxNS_Local.exe` | 1.1.26171.3006 | `76cc2b79dd8889409a8f672b16242b7d19b5685b74030011a6a62dee1628ad0b` |
| `System32\siappdll.dll` (x64) | 4.3.26171.3006 | `f15edf12328f96dcf5bc106260b1a94407b68c5d895ab3e5faad5ad9ad13d362` |
| `SysWOW64\siappdll.dll` (x86) | 4.3.26171.3006 | `5028c91f23abab1138224dd5b97e0dcc192129e5108741bc5026b81a9d735c3b` |
| `System32\TDxNavLib.dll` (x64) | 0.9.26171.3006 | `5f8361f7358f8efb35e80a33cbc5277e76ff6d1ca2f50507bf5ee75386f35c40` |
| `SysWOW64\TDxNavLib.dll` (x86) | 0.9.26171.3006 | `2fa7972157ce1abdd7229cf4276df063b48d1b979a98f1aa263088768358c49d` |
| `System32\spwini.dll` (x64) | 11.2.26171.3006 | `74e1b991b9bdb1092a1336166ca55f5cec174e4dbfbd861825193b3aa5cc6f40` |
| `SysWOW64\spwini.dll` (x86) | 11.2.26171.3006 | `3ad4065e8223886a68574907a704bc1250935eae0984045ea07940f75354d9af` |
| `3DxWinCore\Win64\TDxInput.dll` | 1.3.26171.3006 | `d46e2f94d19a989eb2f249a39ca1d4355b8c2aa206e728cb4d23613aa5dce4bb` |
| `3DxWinCore\Win32\TDxInput.dll` | 1.3.26171.3006 | `8b6b70f2ae4babdf547d8c088e30acb2d9ceca491f88c2ee4cd5d8cffcb37e88` |
| `3DxWinCore\3DxProfileServer.exe` | 1.0.26171.3006 | `8f12ea0b9eaa11ea09b914334ac9fb1516687288609b24b68c791a9bcde236c2` |
| `3DxWinCore\Mgl3DCtlrRPCService.exe` | 2.0.26171.3006 | `2db2dc793e16ca7dbaff3ffd4caa32f6f9a509fec65defc94134da31fd93738d` |
| `3DxWinCore\3DxPieMenus.exe` | 2.4.26171.3006 | `ed647316c6ab9e43031271696b23b82b32e682888de0936d21df2e70328196cf` |
| `(x86) 3DxNLServer\bin\3dxnlserver.exe` | 1.5.25282.21893 | `a771eb6633c5b271661b7cd1efe80ce8e01b5482bd933ea8aac8d2aabc8b7493` |
| `3DxSolidWorks\TDxSW64.dll` | 3.8.0.21825 | `653dd997f464d7a98afc84f4144b6b4e124a6e2507955f3aa92325483a949e3d` |
| `3DxSolidEdge\TDxSolidEdge.dll` | 4.0.4.25301 | `03a3283ea5c59931541b2c2196e56a5b6a3ce28d5f02673eddb976e6bd87ef8d` |
| `3DxWinCore\UdDev\HIDDev.dll` | 10.8.26171.3006 | `d7b4c5612834db49606881908cf956262b50404ce0cd152635e69bd29a1b8c58` |
| `3DxWinCore\UdTrans\s80trans.dll` | 3.10.26171.3006 | `056e9d6e60f48302e1d95804b39f95df285a6e22c4ba0d96415ebb7248e93f72` |
| `3DxWinCore\UdTrans\kmjtrans.dll` | 3.1.26171.3006 | `db8936e1b67e43f843e6295be6d7730357509e40a4454ec5bd1b849192cc2c74` |
| `3DxWinCore\UdTrans\mwmtrans.dll` | 2.8.26171.3006 | `c3e6c7e363cfa89acecf7dddaef2de806d5f19b563026e0a7b189cc26f744018` |
| `3DxWinCore\UdTrans\3DxNLServerTrans.dll` | 1.0.26171.3006 | `05f35d727b20cf33a3b43b18a76c76e84b14486ee6376d09c874b45e2449ad52` |
| `3DxWinCore\Drivers\3DxHID\Win64\3dxhid.inf` | DriverVer 1.6.7.695 | `75d78eb0e279048465959fd447dd3f652501941acfc7ca5c116ce70c3a2a0f75` |

Local copies live in the gitignored `oracle\` folder: `oracle\3Dconnexion\3DxWare\…` (the `Program Files` tree), `oracle\System32\` and `oracle\SysWOW64\` (siappdll, spwini, TDxNavLib) and `oracle\3Dconnexion-x86\3DxNLServer\`. All hashes above were re-checked against those copies on 2026-12-09.

## 2. Runtime footprint [observed]

| Process | Started by | Role | Working set |
|---|---|---|---|
| `3DxService.exe -quiet` | `HKLM\Software\Microsoft\Windows\CurrentVersion\Run` value "3DxWare Service" | Core server | 66 MB |
| `3DxNLServer.exe` (x86) | 3DxService | Browser bridge; listens on **127.51.68.120:8181 and :8182** | 15 MB |
| `3DxPieMenus.exe` | 3DxService | Radial menus | 44 MB |
| `3DxProfileServer.exe -Embedding` | COM activation | Profile COM server | 24 MB |
| `Mgl3DCtlrRPCService` | Windows service, **Auto** | RPC broker | 7 MB |

Shutdown [observed, 2026-12-09]: the tray icon gives the owner no way to stop the stack; they end the processes in Task Manager. After `3DxService.exe` was ended, `3DxSmartUi` kept running as an orphan. This is the behaviour Tidy3DMouse's "tray Quit really quits" requirement replaces.

Kernel components:
- `3dxhid` (HID filter, Manual; loads with the device)
- `KMJHidMini` (`3dxkmj.sys`, running)
- `KMJShim` (`3dxshim.sys`, running)
- Device node "3Dconnexion KMJ Emulator" (`ROOT\HIDCLASS\0000`)

## 3. `3DxNS_Local.exe` is a notifier, not the driver [observed]

- It is .NET Framework 4.8 WPF, assembly `3DxNS_Local` 1.1.26171.3006, namespace `NotificationServer_Local`.
- Types: `App`, `MainWindow`, `MyNotificationActivator`, `DesktopNotificationManagerCompat`, `ShellLink`, `Placeholders`.
- It shows Windows toasts for product news (`DefNews.xml`), firmware upgrades and new devices, using the `Global\3DxNS_Local` mutex.
- Tidy3DMouse does not need an equivalent.

## 4. Client to server topology [observed]

Every client API ends up in `siappdll.dll`, which talks to `3DxService.exe` over the private "SpaceWare" IPC.

| Client | Path to the driver | Evidence |
|---|---|---|
| SiApp apps | `siappdll.dll` exports | export table (119 exports) |
| `TDxNavLib.dll` | loads `siappdll` and calls `SiOpen*`, `SiAppCmd*`, `SiAppCfg*`; transport named `siapp::s80trans` / `libtdx::s80trans` | strings: `siappdll`, `s80_proxy`, `CS80ProxyWindow`, `SpaceWareMessage00` |
| `TDxInput.dll` (COM) | `siappdll` (`SiOpen*`) | strings |
| SolidWorks add-in `TDxSW64.dll` | imports `siappdll.dll`, uses `GetFactory` → `CID_SIAPPDLL_Factory`, `CID_SIAPPDLL_Appext` | strings; siappdll export #119 `GetFactory`; RTTI `tdx::IFactory`, `siappdll::IAppext` |
| Solid Edge add-in | `TDxNavLib` (`NlCreate`) | strings |
| Unreal plugin | `siappdll` (`SiOpenEx`, `SiOpenWinAddHint*`, `SiAppCmd*`, `SiAppCfg*`) and `NlCreate` | strings |
| Unity plugin (.NET `TDx.SpaceMouse.Navigation3D.dll`) | `TDxNavLib` via `NativeNavlibWrapper` | managed strings |
| `3DxNLServer.exe` | `TDxNavLib` | strings |
| OrcaSlicer (and the other RawInput-transport apps) | **no driver API**: raw input (`WM_INPUT`) on the HID collection; under stock, `3dxhid.sys` rewrites those reports per app profile (§4.2) | imports, strings, Frida |
| SolidCraft | **no driver API**: `hidapi 2.6.7` (hidapi-rs) plus its own report-descriptor parsing; also a `spacenavd` path. It does read its 3DxWare app profile XML (§4.1) | binary strings, THIRD-PARTY-LICENSES.txt, disassembly |

### 4.1 SolidCraft and the stock stack [static + observed, 2026-12-09]

SolidCraft 0.59.0 (`solidcraft.exe`, SHA-256 `b8f9a1af…d7ff1`) must stay unaffected (PLAN §3.2).

- **No client API.** The running process loads `hid.dll` and none of siappdll, TDxNavLib, TDxInput or spwini. It is not a SpaceWare, Magellan, NavLib or browser-bridge client, so replacing those changes nothing for it.
- **HID.** It reads the device through hidapi in shared mode. It coexists with our reader and with 3DxService (§9.1, "Concurrent readers"). Its log says `3D mouse: hid 046d:c62b read through the hidraw device (driver setting Automatic)`.
- **The 3DxWare app profile.** SolidCraft reads `%APPDATA%\3Dconnexion\3DxWare\Cfg\solidcraft-KMJ.xml` and re-applies it when the file changes (log line `3D mouse: applying updated 3DxWare axis profile`). It ignores a file over 1 MiB (`ignoring oversized 3DxWare profile`).
  - 3DxService created this file on 2026-10-27 as a keyboard/mouse-emulation profile, `InheritsFromID` `ID_Default_KMJ_Cfg`.
  - Its last axis maps input `HIDMultiAxis_Rx` to output `HIDMouse_Wheel`, reversed. So under stock, tilting the cap in SolidCraft also produces wheel input [inferred from the profile]. Tidy3DMouse drops this emulation (CLAUDE.md requirement 1).
- **Profile fields SolidCraft reads** [static]. Source: the parser around VA `0x14943d1f0`–`0x14943e900`; axis-name matcher at `0x14943d0f0`; quick-xml 0.41.0. Per `Axis`, it reads:
  - `Input/ActionID` and `Output/ActionID`, where `HIDMultiAxis_X`, `_Y`, `_Z`, `_Rx`, `_Ry`, `_Rz` map to axes 0–5;
  - `Enabled` and `Reversed` (case-insensitive "true");
  - `Scale` (a finite double).
  
  It also reads `OverallScale` (a double). It does not compare against `Min`, `Max`, `Grab`, `InheritsFromID` or the signature. What a non-axis output such as `HIDMouse_Wheel` does there is [unknown].
- **Consequence for Tidy3DMouse.**
  - Leave the user's existing `Cfg\*.xml` in place (never delete it on install or uninstall).
  - If our settings UI offers axis settings for SolidCraft, write them to this file with these fields. Otherwise SolidCraft keeps reading the last values 3DxWare saved.
- **Keys and menus (wanted: owner, 2026-12-22).** SolidCraft is open source (Apache-2.0/MIT, https://github.com/tangency-labs/solidcraft; `docs/3d-mouse.md` and `docs/book/src/guide/shortcuts.md` of `main`, read 2026-12-22, about 0.69.1). [documented, nothing tried yet]
  - It assigns the device's keys itself (Preferences › Input › 3D mouse › Buttons), so a key set in both places would act twice. On a SpaceMouse Pro (`046d:c62b`) every key but 1–4, Roll and the rotation lock starts with a job: Menu opens SolidCraft's settings for the device, Fit, T, R and F are views, and Esc, Alt, Shift and Ctrl are the keyboard keys (`MEASURED` in `crates/space-mouse/src/buttons.rs`, `default_button_jobs` in `crates/ui-egui/src/space_mouse.rs`, tag `v0.69.1`; installed: 0.69.1, `solidcraft.exe` SHA-256 `729a815552066a4625bf8b211c6bfac6c2ac0d2e1839c78784afaec16f0d4709`). Other devices start without jobs, and so does a SpaceMouse Enterprise that is read directly.
  - It ignores wheel turns that 3DxWare makes from the cap.
  - **Navigation bridge** ("Navigate with a device app on this computer", off by default). SolidCraft connects to `127.0.0.1:8765` (port can be changed) and tries again every second. Both sides send JSON lines of at most 4096 bytes. The other program can send `hello` (with `device`, a name in the USB strings: SolidCraft then leaves that 3D mouse alone), `motion` (six axes, −1 to 1, at least every 0.5 s), `rest`, `button`, `view`, and with `"state":1` it gets `context` (`sketch`, the ribbon tab, the workspace) and, for command IDs given in `watch`, those `unavailable` now.
  - The bridge cannot start a command: that needs its keyboard shortcut (which the user can change), or a key with a job in SolidCraft's Buttons section (`button` 1–255).
  - **Control channel** (`docs/control-protocol.md`): JSON lines on `127.0.0.1:27878` (to 27893), with a token from `%LOCALAPPDATA%\SolidCraft\control\<port>.token`. `ui.start` starts any command, also those without a shortcut (Revolve, Shell, Create Sketch). It is made for AI agents, and the user can turn it off ("Let AI agents connect"; the document calls it both on and off by default). Not used.
  - **Done** (connects to SolidCraft 0.69.1 live): `bins/rmservice/src/bridge.rs` is the other end of the bridge. The first thing it sends after `hello` is `rest`: from the first `motion`, `rest` or `button` on, SolidCraft reads no other 3D mouse. From then on all keys and the motion are ours, at our speeds; keys that are views go as `view`, the rest are shortcuts (`commands/solidcraft.tsv`) and menus. `button` is not used. A share of 1 is a deflection of 350, and more than that is cut off, so speeds above 1 reach SolidCraft's full speed earlier but do not raise it: that is SolidCraft's own speed setting, which applies as well.
  - **Axes over the bridge** [observed live, 2026-12-22]. SolidCraft always uses `DriverMapping::object_mode` there: Ry and Rz swapped and reversed, so tilting sideways rolls and twisting spins. Read directly, it uses `solidcraft-KMJ.xml` instead, if there is one, and the one 3DxWare left here maps Ry and Rz to themselves. A user who corrected that in SolidCraft (the two axes assigned the other way round and inverted) gets the correction twice over the bridge, as these preferences apply to both. Resetting them gives over the bridge what the user had before. Do not change our axes for this: they are right for everyone else.
  - Without the bridge, menus are on keys 1–3 and Command Search on 4, and the keys SolidCraft handles itself on a SpaceMouse Pro are left to it (`Profile::handles`).
  - **Turntable orbit gets stuck at the poles** [static, `main` of 2026-12-22, and a simulation of its formulas]. With Orbit = Turntable, `Camera::orbit` (`crates/viewport/src/camera.rs`) stops the pitch just before ±90°. `orbit_on_screen` (`crates/ui-egui/src/navigation.rs`) turns the cap's tilt by the view's roll first, and the cap's spin rolls the view. So in a view from below or above that is rolled by 90°, tilting changes only the yaw, in both directions: the view turns on the spot and does not leave the pole. Rolled by 180°, tilting works the other way round. Not rolled, it comes back. "Keep the horizon level with the 3D mouse" takes the roll out, and Orbit = Free has no limit. It is not caused by Tidy3DMouse, which sends SolidCraft no motion.
  - **Busy processor (2026-12-31).** While SolidCraft 0.78 rebuilt a design on every core, movements waited up to 0.5 s in rmservice: Windows raises the program in front from priority 8 to 10. The threads that movements pass through now run at time-critical priority, and only the newest of several waiting movements is used. `cargo run --release -p rmservice --example busy` measures it on one core: 230 to 330 ms before, 9 ms after. With 0.2.2 it works fine so far for the owner (2026-12-31). SolidCraft's own frames can still be slow, and its `screenshot` tool with a `camera` moves the user's view.
  - **Open.** Other menus for sketch, part, assembly and drawing: `context` is only in `main`, 0.69.1 does not send it. SolidCraft does not start rmservice, so that stays open together with the same question for Magellan apps.

### 4.2 OrcaSlicer and the RawInput transport [observed, 2026-12-10]

OrcaSlicer (`C:\Program Files\OrcaSlicer`; `OrcaSlicer.dll` 155,810,112 bytes, no version resource; `orca-slicer.exe` SHA-256 `ea986e5415d872974fe1befaea46570f8be1f153b8e4d29c30eef525b509884d`) must keep working. The owner confirmed it works under stock 3DxWare.

- **No driver API.** OrcaSlicer loads no 3DxWare DLL, and no 3DxWare module is injected into it. It uses its own `Mouse3DController` (the PrusaSlicer code: `Mouse3DController::connect_device`, hidapi enumeration, "3Dconnexion settings" dialog). On Windows it reads the device through **raw input**: `RegisterRawInputDevices`, then `GetRawInputData` on `WM_INPUT`. Its config has `use_legacy_3DConnexion: true`.
- **Stock profile.** `3DxWinCore\Cfg\OrcaSlicer.xml` (stock, matches `orca-slicer\.exe`) sets `<Transport>RawInput</Transport>`. It also has `ResponseCurve` 1.7, `ScaleX` 30, `ScaleY` 4, `ScaleZ` 30, `ScaleRx/Ry/Rz` 2.6, and buttons mapped to keystroke macros. 20 stock profiles use this transport (counts: S80 95, KMJ 33, MWM 22, RawInput 20, HID 1). Besides OrcaSlicer they include prusa-slicer, BambuStudio, Blender, FreeCAD, CrealityPrint, AnycubicSlicer(Next), LycheeSlicer and the CHITUBOX apps.
- **3DxWare rewrites the reports raw-input apps get.** Recorded at the same time while the owner used OrcaSlicer: `GetRawInputData` inside OrcaSlicer (Frida), and `hidmon --raw` (a shared-mode `ReadFile` on the same collection).
  - Both saw 1,694 reports, all from the same collection, `\\?\HID#VID_046D&PID_C62B#a&3a637d53&0&0000` (usage page 1, usage 8). The two report sequences did not align exactly.
  - **Motion** keeps its sign but is scaled non-linearly per axis. Device values (±350) became up to 14,364: TX and TZ about ×30 at full deflection (for example 326 → 14,344), TY about ×6 (−329 → −2,106), rotations about ×4 (−350 → −1,388). This matches the profile's scales and response curve.
  - **Buttons** are zeroed in report 3, except bit 8 (Roll), which passed through. The other buttons acted through 3DxWare's keystroke macros.
  - `hidmon` saw the true, unscaled reports. So the rewrite is applied only to the raw-input path.
- **Where.** The collection's function driver is `3dxhid` (`\Driver\3dxhid` over `\Driver\HidUsb`, `oem59.inf`). `3dxhid.sys` 1.6.7.695 lives in `DriverStore\FileRepository\3dxhid.inf_amd64_0987c9a3a40724b7\`, SHA-256 `a2683f6e196df49c32265084e1751c05b73962dd1cf1e3e09d68e8e636504755`. User32's raw-input entry points in OrcaSlicer are unpatched. So the driver rewrites the reports win32k reads for raw input, using the focused app's profile [inferred: the control path from 3DxService to the driver is not decoded].
- **Consequence for Tidy3DMouse.** Tidy3DMouse ships no kernel driver (PLAN §2), so without 3DxWare raw-input apps get the device's true reports.
  - OrcaSlicer's own code expects exactly those: PrusaSlicer's `Mouse3DController` divides by 350. It applies its own speed and deadzone settings, so motion feels different from stock: at the default speeds of 1 it is much slower (owner, 2026-12-23, without 3DxWare). Its dialog (View, Show 3Dconnexion Settings, in the Prepare tab) allows Translate up to 30, Zoom and Rotation up to 10 (`Mouse3DController.hpp`/`.cpp` of OrcaSlicer's repository); the owner uses 25, 3 and 3.
  - The keystroke macros 3DxWare ran for its buttons must come from Tidy3DMouse's per-app button actions (`SendInput`).
  - OrcaSlicer will now also see the button bits that 3DxWare used to zero. What it does with them is [unknown]. Check that the two don't double up.

## 5. SpaceWare IPC (client side, `siappdll` x64) [observed]

Source file name in build paths: `...\3DxWinCore-main\driver\dll\siappdll\src\appsi.cpp`.

### 5.1 Connect: `FUN_18001c8b0`
1. `OpenFileMappingW(FILE_MAP_WRITE, FALSE, L"SpaceWareMemMap")`. On failure: error -3, or -0x14 if access is denied.
2. `MapViewOfFile(..., FILE_MAP_WRITE, 0, 0, 0)` → base `p`.
3. `OpenMutexW(0x1F0001, FALSE, L"SpaceWareAppLock")`.
4. `OpenSemaphoreW(0x1F0003, FALSE, L"SpaceWareDvrPoke")`.
5. `OpenSemaphoreW(0x1F0003, FALSE, L"SpaceWareAppPoke")`.
6. Header pointers into the view: `p+8`, `p+0xC`, `p+0x10`, `p+0x14`. The qword `*p` must be non-zero, otherwise error -9.
7. Send command **2** with no payload (`FUN_18001ce80(2, NULL, 0, 1)`), then receive 8 bytes (`FUN_18001cfe0(buf, 8)`). The reply is `{u32 max_payload = 2200000, u32 ring_size = 0x708}` [observed in s80trans].

### 5.2 Initialize: `FUN_18001e090` (SiInitialize path)
- On connect success:
  - registers the window message `"SpaceWareMessage" + suffix`; the observed literal is `SpacewareMessage00` [inferred format `%s%02d`]
  - sends command **3** with payload `u64 = 1` and expects a ≥4-byte reply whose first u32 must be 0, else error 0xC
  - then sends command **0x65** and stores the ≥4-byte reply as a session value
- **On-demand launch.** On connect failure with -3, -4 or -9:
  1. `UdInitGetHomeDirW` (from spwini) gives `<home>`
  2. check that `<home>\3DxService.exe` exists
  3. if `FindWindowW(L"SpaceWare Driver Class", NULL)` is NULL, `CreateProcessW(<home>\3DxService.exe)` with cwd `<home>`
  4. poll `FindWindowW` every 500 ms (up to 10×), then retry the connect up to 20× at 500 ms

### 5.3 Other names [observed strings]
- Window classes: `SpaceWare Driver Class`, `SpaceWare Driver Window`, `SpaceWare Transport Class`
- Window messages: `SpaceWareShutdown`, `SpaceWareChangeGUIState` (in 3DxService)

### 5.4 Decoded protocol (Phase 1) [observed]

The full protocol is in [docs/spec/spaceware-ipc.md](spec/spaceware-ipc.md), with addresses in siappdll x64/x86 4.3.26171.3006 and s80trans 3.10.26171.3006 (hashes in §1). Summary:

- **The server side is `UdTrans\s80trans.dll`**, not 3DxService.exe: it creates `SpaceWareMemMap` (0x2191D4 bytes, NULL DACL, low-IL label), the AppLock mutex, both Poke semaphores and a private `SpaceWareDvrLock`, and dispatches commands at `0x180008930`.
- Header: `u64 token (_time64), i32 cmd/status, i32 wants_reply, i32 len, data` (max 2,200,000). AppLock wait 30 s, AppPoke wait 20 s. Server reply status 1 = OK.
- "H" handle fields are 8 bytes on 64-bit Windows for both x64 and WOW64 clients (x86 sign-extends), 4 bytes on 32-bit Windows.
- 30 commands siappdll can send (handshake 2, init 3, 0x65, 0x67–0x68, 0x72–0x8E, 0xC9), with payloads and reply flags; the server also accepts 15 ids siappdll never sends.
- Events go through a per-connection 0x710-byte map `SpaceWareMemMap%02d` (ring of `{u16 seq, u16 len, SiSpwEvent}`), announced by posting the registered `SpaceWareMessage%02d` id (returned by OPEN) with `wParam = mapNum|flags<<8`, `lParam = seq|kind<<16`.
- SiSync goes over 0x7D/0x7E as `{size, hashCode, opcode, item, args}`; 33 item codes.
- `GetFactory` / `IAppext` and `SiAppCmd*` / `SiAppCfg*` send **no XML over IPC**: they write `%LOCALAPPDATA%\3Dconnexion\3DxWare\Cfg\Ext\<pid>.<syncid>.{commands,images,settings}.xml` and then send SiSync 0x20 and 0x1C. `SiClose` deletes them; the stale ones on this machine (`12988.393834.*`, `436.395434.*`) come from processes that were killed. Layouts and behaviour: spec §8.2.
- **x86 siappdll** uses the same header offsets, the same 30 command ids and the same reply flags. Its internal send helper `0x1001ac70` is `__fastcall`; the exports checked so far are `__stdcall` (`SiOpen` `RET 0x14`, `SiBeep` `RET 0x8`).

- OPENPORT (0x87) carries a 400-byte `SiDevPort` (devID, devType, devClass, devName[128], portName[260]) in place of OPEN's devID; its reply is `status, H, SiDevPort, mapNum, msg`.
- Every `SiSync*` export is mapped to its item, opcode, arguments and reply offsets. The get reply is `i32 status` + a packet that echoes the request header. `SiSyncSendQuery` sets hashCode to the sum of `toupper` over the exe's module base name plus a per-connection seed (`conn+0x1430`, meaning unknown).
- The 9 IAppext slots are tied to their stores: slot 0/1/2 write/update/reset the settings, commands and images Ext files; 3 adds a commands tree; 4 sets `"ActionSet"`; 5/6 get/set a settings value; 7 adds a value-changed handler; 8 writes images. IAppext is a virtual base (thunks adjust `this` by `*(int*)(this-4)`).

Still [unknown]: the 0x2B V3DKey struct and SetTarget's four u32s, and the server-only commands. `IAppext` is in spec §8.3; SolidWorks itself uses it too (`CATVisFoundation.dll`). See spec §9.

## 6. Exported APIs [observed]

- **siappdll.dll**: 119 exports.
  - `SiInitialize`, `SiTerminate`, `SiOpen*`, `SiGetEvent`, `SiPeekEvent`, `SiDispatch`, `SiIsSpaceWareEvent`, `SiGetDeviceInfo`, `SiBeep`, `SiRezero`, `SiSetLEDs`
  - `SiSync*` (scales, filters, axes, button assignment, LED/LCD intensity)
  - `SiAppCmd*` (action sets/images), `SiAppCfg*` (value get/set and change handlers)
  - button banks, `SiGrab*`, `SiSetImage`/`SiMoveImage`/`SiSlideImage`, `RegisterCallback`/`UnregisterCallback`, `GetFactory`
  - Data export: `SpwErrorVal`.
  - Client behaviour, and requests that **crash the stock server** (do not send them to it): [spec/siappdll.md](spec/siappdll.md) §5.
- **TDxNavLib.dll**: `NlCreate`, `NlClose`, `NlReadValue`, `NlWriteValue`, `NlGetType`.
  - RTTI value types: `navlib::matrix`, `point`, `vector`, `box`, `plane`, `frustum`, `cstr_t`, `string_t`, `imagearray_t`.
  - Internals: `CNavigationManagerImpl`, `CNavigationProperties`, `UpdateClientViewport`.
- **spwini.dll**: 83 exports, including `UdInitGetHomeDirW` (imported by siappdll by ordinal: #2 and #49). All decoded in [spec/spwini.md](spec/spwini.md).
- **TDxInput.dll**: COM in-proc. Its type library, registration and behaviour are in [spec/tdxinput.md](spec/tdxinput.md). Its internals are decoded there too (§4): the sensor and keyboard rules, `WriteActions`/`WriteImages` and when `ActionExecute` fires. So is the list of interfaces each object answers. All eight coclasses are creatable (flags `0x402` = `FCANCREATE | FAGGREGATABLE`). `IsConnected` is 1, not -1.
  - CLSID `{82C5AB54-C92C-4D52-AAC5-27E25E22604C}` "3Dconnexion 3D Mouse"
  - CLSID `{1A960ECE-0E57-4A68-B694-8373114F1FF4}` "TDxInfo Object"
  - AppID `{7858B9E0-5793-4BE4-9B53-661D922790D2}`
- **3DxProfileServer.exe**: a COM `LocalServer32` (`-Embedding`) with type library "TDxProfileServerLib" (LIBID `{55D9E744-A279-4DF8-BA39-F67E9E846736}`, about 70 types).
  - Coclasses include Manager, Profiles, Devices, RunningApps, Appcfgs, Translator and DeviceProfile, with collections and events (`ProfileChanged`).
  - A scan of every file under 3DxWare 10.9.14 for its GUIDs and names (2026-12-21) finds these users only: 3DxSmartUi.exe (the settings UI), 3dxpiemenus.exe, 3DxVirtualLCD.exe, 3DxControls.dll (a .NET UI assembly, 1.0.26171.3006, SHA-256 `490d3107…6d79`, which uses Translator), 3DxService.exe (it only starts the server) and 3DxDiag.
  - The SolidWorks, Viewer and other add-in folders and the client DLLs (siappdll, TDxNavLib, TDxInput, spwini) do not refer to it.
  - So it is internal to 3DxWare's own UI, not a client API: no third-party app is known to use it.
- SolidWorks add-in: CLSID `{7B9E5423-5CD9-401A-94A8-D87AF12415CE}` "TDxSW Class", AppID `{E1CFFED9-B7CA-440E-A89E-053765366479}`. What it does is in spec/solidworks.md.

## 7. 3DxService internals [observed strings; grabs and banks decompiled]

- Grab types, grab dispatch (listeners, filters and their 0x8B resume, attach), LED handling and bank commands are decoded in `docs/spec/spaceware-ipc.md` §6.6 (3DxService 17.9.26171.3006, HIDDev.dll 10.8.26171.3006).

- Device input:
  - Raw Input (`RegisterRawInputDevices`, `GetRawInputData`, `WM_INPUT`)
  - also watches keyboard and mouse for "CAD mouse" focus (`FocusHook.cpp:StartCadMouseWatchers`)
- `SendInput` for key emulation.
- Plug-ins: `UdDev\HIDDev.dll`, and `UdTrans\{kmjtrans,mwmtrans,s80trans,3DxNLServerTrans}.dll`.
- Per-app helper DLLs: `Win64\DLLs\{WinApps,MSOffice,CATIA,iexplore,DriverFunctions,win32utils}.dll`.
- News/firmware logic (`News::...`, `Run_FirmwareUpgrade`).

### 7.1 What 3DxWare installs [observed]

Read from an installed 10.9.14 (build 26171) on 2026-12-22. `bins/remove3dx` removes all of it, except for what is said below; without options it lists what it finds. It tells Tidy3DMouse's own files and registry values from theirs, which have the same names: ours are made with Rust, and `Home Directory` names our folder.

- **Products.** One entry that users see, "3Dconnexion 3DxWare 10" (a bundle in `ProgramData\Package Cache`, with a `QuietUninstallString`), and eleven hidden Windows Installer products: 3DxWinCore, 3DxSoftware, Navigation Library Server, Viewer, Trainer, Assembly Demo, and the add-ins for SOLIDWORKS, Solid Edge, Photoshop, Unity and Unreal. All eleven can be removed one by one with `msiexec /x`, also while the bundle is still there (2026-12-23). The bundle's `install.exe /uninstall /quiet` ends with 1618 while another program is being installed (that day SolidCraft's update), as Windows Installer does; `remove3dx` then waits, up to 10 minutes.
- **Service and drivers.** `Mgl3DCtlrRPCService` (automatic); drivers `3dxhid`, `KMJHidMini` (`3dxkmj.sys`) and `KMJShim` (`3dxshim.sys`), from the packages `3dxhid.inf`, `3dxkmj.inf` and `winusb_dfu.inf`.
- **Start with Windows.** `3DxWare Service` in HKLM's `Run`.
- **Libraries.** `siappdll.dll`, `spwini.dll` and `TDxNavLib.dll` in `System32` and `SysWOW64`; `Launch3DxGUI.cpl` (SHA-256 `2d55b63e36f38e4380b8d22ded61463c7049813b2dfe72fbdb51f00daed8052a`) in `System32`. The .NET assemblies `TDx.TDxInput` and `TDx.SpaceMouse.Navigation3D` in the global assembly cache: Windows Installer counts who uses them, so `remove3dx` leaves them to it. (From the `File` tables of the packages, 2026-12-23.)
- **Shortcuts.** The folders `3Dconnexion` and `3Dconnexion Notifications` in everybody's Start menu, and `3Dconnexion Home` on everybody's desktop.
- **Registry.** `SOFTWARE\3Dconnexion` (64-bit, 32-bit and per user). `3DxWare` has `Home Directory` (`...\3DxWinCore\`, with a backslash at the end) and `Version` 17.9.14.3006; `3DxSoftware` has `Version` 10.9.14.745. COM classes of TDxInput, the profile server and the add-ins; the SolidWorks add-in `{7B9E5423-5CD9-401A-94A8-D87AF12415CE}`.
- **A trusted authority.** "3Dconnexion CA (auto-generated)" in the computer's trusted root certificates, for 3DxNLServer.
- **Settings.** `3Dconnexion` in `ProgramData`, and in each user's `AppData\Roaming` and `AppData\Local`.

## 8. Other services

- **3DxNLServer**:
  - Boost.Beast HTTPS/WSS with WAMP (`wamp_session`, `wamp_2_json_session`, `http_upgrade_wamp_session`)
  - endpoint `/3dconnexion/nlproxy` replies `{ "port" : … }`
  - the session is **WAMP v1** over WSS (subprotocol `wamp`), with a navlib RPC layer on top; decoded in [spec/nlproxy.md](spec/nlproxy.md) from an Onshape capture (§10)
  - ships OpenSSL 3.0.16, NSS 3.46.1 and `create_cert.dll` (it installs a local certificate)
- **Mgl3DCtlrRPCService**:
  - "Magellan3DController RPC Service", using named pipes and MS-RPC (`I_RpcGetBuffer`, `RpcImpersonateClient`)
  - "Looking for driver RPC on endpoint: %s", `ChooseSessionRPCServer`, so it forwards to a per-session RPC endpoint in the driver
  - it serves the `ncalrpc` endpoint `Magellan3DController` and forwards each call to the caller's session; without the service `mwmtrans.dll` serves that endpoint itself. Interface and callers: [spec/magellan.md](spec/magellan.md) §8 [static]
  - callers found: CATIA's `CATVisFoundation.dll` and the SolidWorks add-in's `TDxSW64.dll`
  - on the dev machine it is set to start automatically but was stopped with exit code 1067 (it had crashed)
  - Tidy3DMouse needs no such service: `rmservice` serves the endpoints

## 9. Supported devices (from `3dxhid.inf`) [observed]

Source: `3DxWinCore\Drivers\3DxHID\Win64\3dxhid.inf`, DriverVer 04/28/2026, 1.6.7.695 (hash in §1), section `[3Dconnexion.Mfg.NTamd64.10.0...16299]`. The inf has 49 hardware IDs covering 26 distinct VID/PIDs. All are in `crates/hid/src/devices.rs`. "Interface" is the `MI_xx`/`Colxx` qualifier the filter matches on; "BLE" means a second ID `HID\{00001812-0000-1000-8000-00805f9b34fb}_Dev_VID&02256f_PID&xxxx` matches the same device over Bluetooth LE.

| VID:PID | Device (inf description) | Interface | BLE |
|---|---|---|---|
| 046D:C626 | SpaceNavigator | | |
| 046D:C628 | SpaceNavigator for Notebooks | | |
| 046D:C629 | SpacePilot Pro | MI_01 | |
| **046D:C62B** | **SpaceMouse Pro** (owner's device) | | |
| 256F:C62C | "Lipari" (code name) | | |
| 256F:C62E | SpaceMouse Wireless | | |
| 256F:C62F | SpaceMouse Wireless Receiver | | |
| 256F:C631 | SpaceMouse Pro Wireless | | |
| 256F:C632 | SpaceMouse Pro Wireless Receiver | | |
| 256F:C633 | SpaceMouse Enterprise | MI_01 | |
| 256F:C63C | "Giotto" (code name) | MI_01&Col01 | |
| 256F:C635 | SpaceMouse Compact | | |
| 256F:C636 | SpaceMouse Module | | |
| 256F:C638 | SpaceMouse Pro Wireless Bluetooth Edition | | yes |
| 256F:C63A | SpaceMouse Wireless Bluetooth Edition | | yes |
| 256F:C650 | CadMouse | Col02; FW 1.06+: MI_01 | |
| 256F:C651 | CadMouse Wireless | Col02; FW 1.11+: MI_01 | yes (Col02) |
| 256F:C652 | Universal Receiver ("Wireless device UR") | MI_00..MI_04 &Col02, one per slot | |
| 256F:C654 | CadMouse Pro Wireless | MI_01 | yes (Col02) |
| 256F:C655 | CadMouse Compact | MI_01 | |
| 256F:C656 | CadMouse Pro | MI_01 | |
| 256F:C657 | CadMouse Pro Wireless Left | MI_01 | yes (Col02) |
| 256F:C658 | CadMouse Compact Wireless | MI_01 | yes (Col02) |
| 256F:C664 | Keyboard Pro (rev. 1): MI_05 keyboard, MI_00..MI_04 receiver slots | &Col02 | |
| 256F:C665 | Numpad Pro | Col02 | yes (Col02) |
| 256F:C668 | Keyboard Pro (rev. 2): MI_00 keyboard, MI_01..MI_05 receiver slots | &Col02 | |

Notes [inferred]:
- The filter also binds to CadMice, the Keyboard Pro and the Numpad Pro, which have no 6-DoF collection. 3DxService remaps their buttons. Tidy3DMouse enumeration filters on the Multi-axis Controller collection, so they are recognised by the table but not opened for motion; button support for them is a later phase.
- A 3D mouse paired to a universal receiver or a Keyboard Pro arrives on one of the receiver slot interfaces, under the receiver's PID. Its report format there is [unknown].

### 9.1 HID reports

**SpaceMouse Pro (046D:C62B) [observed]** on 2026-12-09 with `hidmon --raw`. The device reports bcdDevice 0x0437, product string "SpaceMouse Pro", InputReportByteLength 7 and OutputReportByteLength 2. The capture is kept as a golden test in `crates/hid/tests/spacemouse_pro.rs`.
- Top-level collection: usage page 0x01 (Generic Desktop), usage 0x08 (Multi-axis Controller). Enumeration filters on it.
- Report 1: TX, TY, TZ as `i16` LE (6 bytes).
- Report 2: RX, RY, RZ as `i16` LE (6 bytes).
- Reports 1 and 2 alternate while the cap is deflected. After one all-zero pair at rest the device goes quiet.
- Axis range is ±350; rotation was seen pinned at 350.
- Report 3: button bitmask, 6 bytes LE.
- Button bit `n` is virtual key `V3DK = n + 1`. All 15 buttons confirmed: 0 Menu, 1 Fit, 2 T, 4 R, 5 F, 8 Roll, 12-15 keys 1-4, 22 Esc, 23 Alt, 24 Shift, 25 Ctrl, 26 Rotate.
- Shared-mode reads work on a machine with 3DxWare 10.9.14 and `3dxhid.sys` installed [observed].
- **Concurrent readers [observed, 2026-12-09].** `hidmon` and SolidCraft (hidapi) both received motion at the same time. With `3DxService.exe` also running, hidmon still received every report and SolidCraft behaved the same, with no doubled motion. So Tidy3DMouse can read the device in shared mode alongside other readers, the stock service included.

**SolidCraft [static + observed, 2026-12-09].** Checked against SolidCraft 0.59.0 (`C:\Program Files\SolidCraft\solidcraft.exe`, 516 MB, SHA-256 `b8f9a1af090692c32f51daaad8da695be10bca1843e36e61a3ee6bc3aefd7ff1`). See §4.1.

**Other devices [inferred]**
- 256F devices are expected to send all six axes in report 1 (12 bytes). The decoder chooses by payload length.
- The button-to-virtual-key mapping of other models is [unknown].

**General**
- **Axis directions (SpaceMouse Pro) [observed]** with `axischeck`, 2026-12-09. The frame is right-handed: +X right, +Y towards the user, +Z down.

  | Movement | Axis | Sign |
  |---|---|---|
  | slide right | TX | + |
  | pull towards user | TY | + |
  | lift up | TZ | − |
  | tilt forward (top away from user) | RX | − |
  | tilt right (top to the right) | RY | − |
  | twist clockwise, seen from above | RZ | + |

  Tilts also produce translation in the same direction (forward tilt peaked RX −344 with TY −260; right tilt peaked RY −350 with TX +257). That is mechanical coupling; filtering it out is the server's job (dominant-axis mode).
- **HID → SiApp frame.** `mData = [X, −Z, −Y, Rx, −Rz, −Ry]` of the frame above, so SiApp has X right, Y up, Z away from the user. s80trans does the swap in `0x18000d390` [observed]; that the profile engine passes raw HID values on under the default profile is [inferred], and the live test of 2026-12-21 (stock 3DxTest and KiCad on rmservice) agrees. Details in `docs/spec/spaceware-ipc.md` §6.4.
- `V3DK_*` values (1 Menu … 31 Minus) come from the SDK header `virtualkeys.hpp`. The values used by the SpaceMouse Pro buttons agree with the device; the rest are transcribed from memory and still unverified.
- **LED [observed].** The stock driver writes output report `{0x04, on}` (2 bytes, `WriteFile`); any non-zero `SiSetLEDs` mask means on. PID 0xC63C uses colour commands instead. Details: `docs/spec/spaceware-ipc.md` §6.6.
- Still [unknown]: the LCD protocol (WinUSB, `WINUSBLCD.cpp`), the colour commands of PID 0xC63C, wireless-receiver reports (battery, pairing), and the button reports of the Enterprise and other large devices.

## 10. Runtime oracle (Phase 2) [observed]

Captured on 2026-12-09 on this machine (3DxWare 10.9.14, SpaceMouse Pro) with `tools/oracle/s80trace.js` attached to `3DxService.exe` through REA/Frida. The script hooks s80trans.dll 3.10.26171.3006 (hash in §1) at its dispatcher (RVA 0x8930), reply helper (0x2100), event send (0x2190) and its `PostMessageW` calls. Trimmed traces are golden tests in `crates/spw-proto/tests/traces/` and `oracle_traces.rs`; every request, reply, event and notification in them decodes with `tidy3dmouse-spw-proto`, and OPEN, SiSync and events re-encode byte for byte.

| Trace | Client | Transport | What it shows |
|---|---|---|---|
| `3dxtest-motion` | `3DxTest.exe` | siappdll (V3DCMD hints) | startup, OPEN, motion and zero events, CLOSE |
| `3dxtest-buttons` | `3DxTest.exe` | siappdll | V3DCMD event per button, sync filter events from Rotate |
| `actions-sample` | `actions_settings_sample.exe` | siappdll + AppCmd | Ext XML (`Transport` = `S80`), sync ID, classic button events, focus queries |
| `viewer` | `3DxViewer10.exe` | TDxNavLib → siappdll | driver/device info, scale/version gets, bank "Default", app (action ID) events |
| `fusion` | `Fusion360.exe` | siappdll (V3DCMD hints) | OPEN "Fusion 360", motion, V3DCMDs for Fit/T/R/F/Roll, Fusion command IDs for keys 1–4 |
| `cube3d-magellan` | `Cube3D.exe` | Magellan (mwmtrans) | registration, device port, motion, button messages, filter sets |
| `solidworks-session` | `SLDWORKS.exe` | Magellan (mwmtrans) | registration, device type, FILTER gets, bank/info-line packets, motion |
| `solidworks-buttons` | `SLDWORKS.exe` | Magellan (mwmtrans) | V3DCMDs and `APP_*` action IDs via `WM_COPYDATA` |
| `nlserver-onshape` | `3DxNLServer.exe` (x86) serving Onshape | TDxNavLib → siappdll | OPEN "Onshape", 8-byte handles from an x86 client under WOW64, V3DCMDs, Onshape command IDs, re-posted zero-event seq |
| `kicad` | `pcbnew.exe` (KiCad 10.0) | TDxNavLib → siappdll | three OPENs ("KiCAD PCB", "KiCAD 3D" ×2) held at once, V3DCMDs, KiCad command IDs |
| `tdxinput` | `tdxclient.exe` (our test client) | TDxInput COM → SpaceWare | unnamed OPEN at Device creation, OPEN named by LoadPreferences, classic button events |
| `tdxinput/tests/traces/stock.tdxclient` | `tdxclient.exe` | TDxInput COM API | type/keys/names, SensorInput state, KeyDown/KeyUp codes |
| `nl-proto/…/kicad.navlib` | `pcbnew.exe` | NavLib C API | NlCreate/NlWriteValue/accessor calls, frames, errors (`tools/oracle/navlibtrace.js`) |
| `nl-proto/…/onshape.wamp` | Onshape in Firefox | WSS/WAMP v1 to the bridge | discovery, setup, page↔server navlib calls, per-frame view writes (`tools/oracle/nltrace.js`) |

New facts (details in the spec):
- `SI_ANY_DEVICE` on the wire is `0xFFFFFFFF`.
- The notification lParam high word is the record's event type. wParam bits 8–15 are an 8-bit counter shared across connections: the bit index of a copyright watermark that s80trans hides in the event period (spec §6.3).
- Map numbers increase per OPEN (0, 1, 2, 3) rather than being reused at once.
- hashCode: the client sends `sum(toupper(exe name)) + HWND`; the server keeps the low 16 bits and pushes it back in its query sync event, which the client then uses.
- Get requests are zero-padded beyond their `size`; get replies echo opcode 3.
- Buttons reach the app in three ways depending on the client and profile: classic button events (type 1), V3DCMD events (type 17: Menu 1, Fit 2, T 3, R 5, F 6, Roll 9, keys 1–4 = 13–16) or app events (type 10, carrying the app's action ID). Alt, Shift and Ctrl become keystrokes and send nothing over IPC.
- On every focus change the server sends a SiSync query and the client re-reads axes state and filters (and NavLib re-sets bank "Default").
- 0x7A/0x7F replies carry uninitialised server memory after the string NUL.
- The stock stack left `Cfg\Ext` files from earlier processes, including PID 436, which was 3DxService itself.

**Legacy Magellan transport.** `Cube3D.exe` never touches siappdll. It talks to the hidden "Magellan 3D Controller" window (class `MAGELLAN_3D_CONTROLLER`) served by `UdTrans\mwmtrans.dll`. This is now decoded in [spec/magellan.md](spec/magellan.md) and captured with `tools/oracle/mwmtrace.js`; the golden test is `cube3d-magellan.trace`. Key facts:

- There are eight registered messages (`CommandEvent`, `MotionEvent`, `ButtonPressEvent`, `ButtonReleaseEvent`, `SyncCommandEvent`, `SyncGetEvent`, `SyncSetEvent`, `V3DCMDEvent`), plus `WM_COPYDATA`. UIPI is opened for the app-to-server ones.
- Motion is one post per sample. The wParam holds translation and the lParam holds rotation, each packed as 11/11/10-bit signed fields. Tz and Rz are negated, and each triple is scaled into range while keeping its direction.
- Buttons: press wParam = n, lParam = `1 << (n-1)`; release lParam = 0. With Cube3D's profile, T/R/F/Roll arrived as 3/5/6/9 and the first button (Menu) as 31. Fit and keys 1–4 sent nothing.
- SiSync travels as messages with wParam = hashCode << 16 | item. Arguments are packed per item into the lParam. FUNCTION, AXIS_LABEL and ORIENTATION, and any whole packet, travel as `WM_COPYDATA` with dwData 0x6C3F. The hashCode is computed as for SpaceWare: Cube3D gives 0x0E42.
- `CommandEvent` codes 0x6C2F–0x6C3C handle registration, device type and port, and the start-up broadcast. Cube3D also sends 0x6C30/31/32, which the stock server ignores.

**SolidWorks uses the Magellan transport.** SOLIDWORKS 3DEXPERIENCE R2027x, with the 3Dconnexion Add-In for SOLIDWORKS 3.8.0.21825 (`TDxSW64.dll`), never talks to s80trans. A probe hooking the `UdTrans*` exports of all four plug-ins showed that mwmtrans serves it. The probe also showed that 3DxService passes each device event through **every** transport plug-in's `UdTransSendEvent` (s80, mwm, kmj, 3DxNLServer, then `UdTransFlush`), and each plug-in acts only on its own connections. The captures (spec/magellan.md §6a) show the following:
- Buttons arrive only as `WM_COPYDATA`: V3DCMDs {pressed, function} with dwData 0x11, and keys 1–4 as action IDs `APP_*` with dwData 10.
- Bank and info-line text go app → server as whole SiSync packets. The first ones carry hashCode 0.
- On each activation the app gets FILTER 1–3 by message.
- The device type reported is 1.

**Fusion uses SpaceWare.** Fusion (Autodesk webdeploy build; `NuBase10.dll` holds the siappdll and NavLib references) opens a SpaceWare connection named "Fusion 360" with V3DCMD hints. Fit, T, R, F and Roll arrive as V3DCMDs 2/3/5/6/9; keys 1–4 arrive as type-10 app events carrying Fusion command IDs (`Extrude`, `Revolve`, `FusionHoleCommand`, `PatternRectangular`). The golden test is `fusion.trace`, and the existing SpaceWare checker passes it unchanged.

**Corpus coverage.** Captured: 3DxTest, 3DxViewer, the SDK samples, Cube3D, SolidWorks and Fusion. SolidWorks and Fusion are installed here; my earlier search missed them because it only looked for folder names under Program Files. Solid Edge, Photoshop, Unity, Unreal and `kmjtrans` were dropped from scope on 2026-12-09 (PLAN §1). No TDxInput app is installed, so TDxInput is captured with our own client, `bins/tdxinput/examples/tdxclient.rs` (spec/tdxinput.md). Key facts:
- `Device.Type` is the USB product id.
- Keys are siapp button numbers; `Keys` = 15 hides the SpaceMouse Pro's key 4.
- Buttons come as classic events; Menu fires KeyDown 31 and 32.
- `Translation` is in raw counts with `Length` as its norm; `Rotation` is a unit axis plus an angle.
- Creating Device opens an unnamed SpaceWare connection, and `LoadPreferences(name)` names the one `Connect` opens.

**KiCad uses NavLib.** KiCad 10.0 (`C:\Program Files\KiCad\10.0\bin`) builds 3Dconnexion's NavLib C++ wrapper (`TDx::SpaceMouse::Navigation3D::CNavlibImpl`; sources `3d-viewer/3d_navlib/*`, `pcbnew/navlib/nl_pcbnew_plugin_impl.cpp`) into `_pcbnew.dll`, `_eeschema.dll`, `_gerbview.dll`, `_cvpcb.dll` and `_pl_editor.dll` [observed strings]. TDxNavLib is not in their import tables: they load `TDxNavLib` at runtime and resolve `NlCreate`, `NlClose`, `NlGetType`, `NlReadValue` and `NlWriteValue`, and they read `Software\3Dconnexion\3DxSoftware`. So KiCad needs 3DxWare's TDxNavLib today and will run on our `tdxnavlib`.

KiCad details, from statics and a capture on 2026-12-09 (spec/navlib.md):
- **Load path.** It calls `LoadLibraryW(L"TDxNavLib")`, the default search order, which finds System32.
- **Registry gate.** It creates its NavLib plug-in only when `HKLM\Software\3Dconnexion\3DxSoftware` `Version` is at least `10.7.2`, so our installer must write that value. 3DxWare writes `10.9.14.745`.
- **Capture.** `tools/oracle/navlibtrace.js`, spawned with pcbnew. The golden tests are `nl-proto/tests/traces/kicad.navlib` and `spw-proto/tests/traces/kicad.trace`.
- **Instances.** There is one NavLib instance per view ("KiCAD PCB", "KiCAD 3D"), and each opens its own SpaceWare connection named after it.
- **Frames.** Each frame is `transaction` n (counting up), then `view.affine` / `view.extents`, then `transaction` 0.
- **Buttons.** Fit/T/R/F/Roll are V3DCMDs that the library handles itself. Keys 1–4 are KiCad command ids, delivered to the app as `commands.activeCommand`.
- **Value types.** The library sends string properties as cstr and `hit.aperture` as a double, although the SDK table declares them string and float.

**Onshape uses the browser bridge.** Captured on 2026-12-09 with `nltrace.js` on 3DxNLServer and `s80trace.js` on 3DxService (spec/nlproxy.md):
- Discovery is `GET https://127.51.68.120:8181/3dconnexion/nlproxy`, which returns `{ "port" : 8182, "version" : "1.5.0.21893" }`.
- The session is WSS on 8182 with subprotocol `wamp`, and is WAMP **v1**, although the binary also carries WAMP v2 strings. The bridge declines `permessage-deflate`.
- The page creates `3dconnexion:3dmouse` and then a `3dconnexion:3dcontroller` named "Onshape" (column-major matrices), subscribes to its topic, and pushes `focus`, `frame`, `commands` and `images` with `3dx_rpc:update`.
- The server calls back into the page as CALLs wrapped in EVENTs (`self:read` / `self:update` of NavLib properties such as `view.affine`, `motion`, `transaction`, `hit.*` and `commands.activeCommand`).
- Every animation frame while moving is one `frame` update followed by a `transaction`-bracketed set of view writes.
- The stock bridge calls into the page before the page has subscribed; that first call is lost.
- On the SpaceWare side the bridge is an ordinary x86 siappdll client named after the controller. Its handles are 8 bytes, which confirms spec/spaceware-ipc.md §3 for WOW64. Keys bound to Onshape commands arrive as type-10 app events, which the bridge forwards as `commands.activeCommand`.
- The recorder slowed the bridge enough that Onshape lagged, so trace timings are not representative.

## 11. Linux and macOS [read from packages and sources, nothing run]

Read on 2026-12-23. The packages are in `oracle/linux-1.8.0` and `oracle/macos-10.8.14` (never committed).

### 11.1 Linux

3Dconnexion's driver is 3DxWare 1.8.0 of 2014 (`3dxware-linux-v1-8-0.x86_64.tar.gz`, SHA-256 `dd84a6e2c08181fe529ed88173b59507b10ec1ecd8470e90ba3fe319d790eba4`): one daemon, `3dxsrv` (SHA-256 `2f9cd5016ac301cb7a4c4c8f96eff5be32c98551f0508435ed000e3877c1646b`), with a Motif control panel, demos (`xcube`, `xvalue`) and application configurations. It has no NavLib and no browser bridge. Applications receive X11 client messages (`MotionEvent`, `ButtonPressEvent`, `ButtonReleaseEvent`, `CommandEvent`; the window of the driver is "Magellan Window").

What applications use today is spacenavd (https://github.com/FreeSpacenav/spacenavd, GPL-3.0), which speaks those X11 messages too, and its own protocol on a Unix socket:

- **Socket.** `/var/run/spnav.sock`. The client library, libspnav, tries `SPNAV_SOCKET`, then `socket =` in `/etc/spnavrc`, then that path. `$XDG_RUNTIME_DIR/spnav.sock` is tried as well since 2026-09-25, which is in no release: Debian 13 and Arch have 1.2 without it, Debian 12 has 1.0. So the socket has to be at the system's path.
- **Events** are eight `int32`: the type (0 motion, 1 press, 2 release, and more in version 1), then the six axes and the period, or the button. Version 1 has requests of the same size (`libspnav/src/proto.h`); a client asks for it with `0x7faa5500 | version`, and takes no answer within 300 ms for version 0.
- **X11.** Format 16 client messages, with the axes from `data.s[2]`, the period in `data.s[8]` and the button in `data.s[2]` (`spacenavd/src/proto_x11.c`).

| Application | On Linux |
|---|---|
| KiCad | libspnav (`common/spacenav`). It gets movements and moves the view itself; there is no NavLib |
| FreeCAD, Blender | libspnav; Blender looks only at `SPNAV_SOCKET` and `/var/run/spnav.sock` |
| OrcaSlicer | the device itself (hidapi), or libspnav if it was built with it |
| SolidCraft | spacenavd's socket if there is one, else `/dev/hidraw*` (its `docs/3d-mouse.md`) |
| Onshape | nothing official. `RmStorm/spacenav-ws` imitates the browser bridge, and needs a user script in the page as well |
| Fusion, SolidWorks | not on Linux |

Reading `/dev/hidraw*` as a user needs a udev rule with `TAG+="uaccess"`. spacenavd is a package in Debian and Ubuntu, and in the AUR for Arch.

### 11.2 macOS

3DxWare 10.8.14 (r3928) (`3DxWareMac_v10-8-14_r3928.dmg`, SHA-256 `2da6881cecc7248b155073381f7580bb605d6107c9e98b47da239144f1358f6b`). It is for Intel and Apple processors, and has no kernel extension any more: its scripts delete an old `3Dconnexion.kext`.

- **`/Library/Frameworks/3DconnexionClient.framework`** 1.4.5 (binary SHA-256 `7df78c54c7d40943e2103b6a84dd9f810ae8375e82cb31fb2180e8f7855566ee`, macOS 14.6 or newer): the C API of most applications (`SetConnexionHandlers`, `RegisterConnexionClient`, `ConnexionClientControl`, …), with its headers inside.
- **`/Library/Frameworks/3DconnexionNavlib.framework`** 0.9.2 (`648ba4ead865707dfd9002261c4fcbbe06d60543c599c5961c9dc15a9b31712b`, macOS 10.15 or newer): `NlCreate`, `NlReadValue` and so on, as on Windows, with the same headers. KiCad wants `CFBundleShortVersionString` of this framework to be at least 10.8.0 according to its source (`libs/kiplatform/os/apple/drivers.mm`), which this one does not say: to be checked.
- **`3DconnexionHelper.app`**, the driver, started for each user by a launch agent (`com.3dconnexion.helper`).
- **`3DxNLServer.app`**, the browser bridge. A launch daemon gives the loopback device the address 127.51.68.120, which macOS does not answer on by itself (Linux does).
- Add-ins for Cinema 4D, Maya, Photoshop, SketchUp and Unreal.

How the frameworks talk to the helper is not decoded, and need not be if Tidy3DMouse replaces both. Whether applications load frameworks that are signed by someone else than 3Dconnexion is [unknown]; those that load 3Dconnexion's already accept another maker's signature than their own.
