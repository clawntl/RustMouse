# Reverse-engineering findings

All findings are against **3DxWare 10.9.14 / 3DxWinCore 17.9.14.3006 (build 26171)**, Windows 11 x64, analyzed 2026-12-08. They come from static analysis with REA (Ghidra 12.2, PE/managed/Rust readers) and from inspecting the running system. **No device was connected**, so nothing here comes from observing live HID or IPC traffic.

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

## 2. Runtime footprint [observed]

| Process | Started by | Role | Working set |
|---|---|---|---|
| `3DxService.exe -quiet` | `HKLM\Software\Microsoft\Windows\CurrentVersion\Run` value "3DxWare Service" | Core server | 66 MB |
| `3DxNLServer.exe` (x86) | 3DxService | Browser bridge; listens on **127.51.68.120:8181 and :8182** | 15 MB |
| `3DxPieMenus.exe` | 3DxService | Radial menus | 44 MB |
| `3DxProfileServer.exe -Embedding` | COM activation | Profile COM server | 24 MB |
| `Mgl3DCtlrRPCService` | Windows service, **Auto** | RPC broker | 7 MB |

Kernel components:
- `3dxhid` (HID filter, Manual; loads with the device)
- `KMJHidMini` (`3dxkmj.sys`, running)
- `KMJShim` (`3dxshim.sys`, running)
- Device node "3Dconnexion KMJ Emulator" (`ROOT\HIDCLASS\0000`)

## 3. `3DxNS_Local.exe` is a notifier, not the driver [observed]

- It is .NET Framework 4.8 WPF, assembly `3DxNS_Local` 1.1.26171.3006, namespace `NotificationServer_Local`.
- Types: `App`, `MainWindow`, `MyNotificationActivator`, `DesktopNotificationManagerCompat`, `ShellLink`, `Placeholders`.
- It shows Windows toasts for product news (`DefNews.xml`), firmware upgrades and new devices, using the `Global\3DxNS_Local` mutex.
- RustMouse does not need an equivalent.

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
| SolidCraft | **no driver**: `hidapi 2.6.7` (hidapi-rs) plus its own report-descriptor parsing; also a `spacenavd` path | binary strings, THIRD-PARTY-LICENSES.txt |

## 5. SpaceWare IPC (client side, `siappdll` x64) [observed]

Source file name in build paths: `...\3DxWinCore-main\driver\dll\siappdll\src\appsi.cpp`.

### 5.1 Connect: `FUN_18001c8b0`
1. `OpenFileMappingW(FILE_MAP_WRITE, FALSE, L"SpaceWareMemMap")`. On failure: error -3, or -0x14 if access is denied.
2. `MapViewOfFile(..., FILE_MAP_WRITE, 0, 0, 0)` → base `p`.
3. `OpenMutexW(0x1F0001, FALSE, L"SpaceWareAppLock")`.
4. `OpenSemaphoreW(0x1F0003, FALSE, L"SpaceWareDvrPoke")`.
5. `OpenSemaphoreW(0x1F0003, FALSE, L"SpaceWareAppPoke")`.
6. Header pointers into the view: `p+8`, `p+0xC`, `p+0x10`, `p+0x14`. The qword `*p` must be non-zero, otherwise error -9.
7. Send command **2** with no payload (`FUN_18001ce80(2, NULL, 0, 1)`), then receive 8 bytes (`FUN_18001cfe0(buf, 8)`). The reply is two u32s, stored in globals; probably protocol version and connection ID [inferred].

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

### 5.4 Open questions [unknown]
- Shared-memory layout beyond the header, buffer sizes, framing used by `FUN_18001ce80` / `FUN_18001cfe0`, and lock/semaphore discipline.
- The full command table (every caller of `FUN_18001ce80`).
- The event payload delivered with `SpaceWareMessage00`, and `SiGetEvent` decoding.
- The `GetFactory` / `IFactory` / `IAppext` vtables.
- Differences in the x86 `siappdll` (calling conventions, struct packing).

## 6. Exported APIs [observed]

- **siappdll.dll**: 119 exports.
  - `SiInitialize`, `SiTerminate`, `SiOpen*`, `SiGetEvent`, `SiPeekEvent`, `SiDispatch`, `SiIsSpaceWareEvent`, `SiGetDeviceInfo`, `SiBeep`, `SiRezero`, `SiSetLEDs`
  - `SiSync*` (scales, filters, axes, button assignment, LED/LCD intensity)
  - `SiAppCmd*` (action sets/images), `SiAppCfg*` (value get/set and change handlers)
  - button banks, `SiGrab*`, `SiSetImage`/`SiMoveImage`/`SiSlideImage`, `RegisterCallback`/`UnregisterCallback`, `GetFactory`
  - Data export: `SpwErrorVal`.
- **TDxNavLib.dll**: `NlCreate`, `NlClose`, `NlReadValue`, `NlWriteValue`, `NlGetType`.
  - RTTI value types: `navlib::matrix`, `point`, `vector`, `box`, `plane`, `frustum`, `cstr_t`, `string_t`, `imagearray_t`.
  - Internals: `CNavigationManagerImpl`, `CNavigationProperties`, `UpdateClientViewport`.
- **spwini.dll**: 83 exports, including `UdInitGetHomeDirW` (imported by siappdll by ordinal: #2 and #49).
- **TDxInput.dll**: COM in-proc.
  - CLSID `{82C5AB54-C92C-4D52-AAC5-27E25E22604C}` "3Dconnexion 3D Mouse"
  - CLSID `{1A960ECE-0E57-4A68-B694-8373114F1FF4}` "TDxInfo Object"
  - AppID `{7858B9E0-5793-4BE4-9B53-661D922790D2}`
- SolidWorks add-in: CLSID `{7B9E5423-5CD9-401A-94A8-D87AF12415CE}` "TDxSW Class", AppID `{E1CFFED9-B7CA-440E-A89E-053765366479}`.

## 7. 3DxService internals [observed strings, not yet decompiled]

- Device input:
  - Raw Input (`RegisterRawInputDevices`, `GetRawInputData`, `WM_INPUT`)
  - also watches keyboard and mouse for "CAD mouse" focus (`FocusHook.cpp:StartCadMouseWatchers`)
- `SendInput` for key emulation.
- Plug-ins: `UdDev\HIDDev.dll`, and `UdTrans\{kmjtrans,mwmtrans,s80trans,3DxNLServerTrans}.dll`.
- Per-app helper DLLs: `Win64\DLLs\{WinApps,MSOffice,CATIA,iexplore,DriverFunctions,win32utils}.dll`.
- News/firmware logic (`News::...`, `Run_FirmwareUpgrade`).

## 8. Other services

- **3DxNLServer**:
  - Boost.Beast HTTPS/WSS with WAMP (`wamp_session`, `wamp_2_json_session`, `http_upgrade_wamp_session`)
  - endpoint `/3dconnexion/nlproxy` replies `{ "port" : … }`
  - ships OpenSSL 3.0.16, NSS 3.46.1 and `create_cert.dll` (it installs a local certificate)
- **Mgl3DCtlrRPCService**:
  - "Magellan3DController RPC Service", using named pipes and MS-RPC (`I_RpcGetBuffer`, `RpcImpersonateClient`)
  - "Looking for driver RPC on endpoint: %s", `ChooseSessionRPCServer`, so it forwards to a per-session RPC endpoint in the driver
  - its callers are [unknown]

## 9. Supported devices (from `3dxhid.inf`) [observed]

| VID:PID | Device |
|---|---|
| 046D:C626 | SpaceNavigator |
| 046D:C628 | SpaceNavigator for Notebooks |
| 046D:C629 (MI_01) | SpacePilot Pro |
| **046D:C62B** | **SpaceMouse Pro** (owner's device) |
| 256F:C62C | "Lipari" |
| 256F:C62E / C62F | SpaceMouse Wireless / receiver |
| 256F:C631 / C632 | SpaceMouse Pro Wireless / receiver |
| 256F:C633 (MI_01) | SpaceMouse Enterprise |
| 256F:C635 | SpaceMouse Compact |
| 256F:C636 | SpaceMouse Module |
| 256F:C638 (+ _BLE) | SpaceMouse Pro Wireless Bluetooth Edition |
| 256F:C63A | SpaceMouse Wireless Bluetooth Edition |

The inf has more entries; extract the full list in phase 0 (still open).

### 9.1 HID reports

**SpaceMouse Pro (046D:C62B) [observed]** on 2026-12-09 with `hidmon --raw`. The device reports bcdDevice 0x0437, product string "SpaceMouse Pro", InputReportByteLength 7 and OutputReportByteLength 2. The capture is kept as a golden test in `crates/hid/tests/spacemouse_pro.rs`.
- Top-level collection: usage page 0x01 (Generic Desktop), usage 0x08 (Multi-axis Controller). Enumeration filters on it.
- Report 1: TX, TY, TZ as `i16` LE (6 bytes).
- Report 2: RX, RY, RZ as `i16` LE (6 bytes).
- Reports 1 and 2 alternate while the cap is deflected. After one all-zero pair at rest the device goes quiet.
- Axis range is ±350; rotation was seen pinned at 350.
- Report 3: button bitmask, 6 bytes LE.
- Button bit `n` is virtual key `V3DK = n + 1`. All 15 buttons confirmed: 0 Menu, 1 Fit, 2 T, 4 R, 5 F, 8 Roll, 12-15 keys 1-4, 22 Esc, 23 Alt, 24 Shift, 25 Ctrl, 26 Rotate.
- Shared-mode reads work on a machine with 3DxWare 10.9.14 and `3dxhid.sys` installed [observed]. Not yet confirmed: that they also work while `3DxService.exe` is running, and alongside SolidCraft.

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
- The conversion from this HID frame to the SiApp frame is still [unknown] and belongs to the server. Get it from 3DxService RE or oracle traces.
- `V3DK_*` values (1 Menu … 31 Minus) come from the SDK header `virtualkeys.hpp`. The values used by the SpaceMouse Pro buttons agree with the device; the rest are transcribed from memory and still unverified.
- Still [unknown]: LED/LCD output reports, wireless-receiver reports (battery, pairing), and the button reports of the Enterprise and other large devices.
