# TDxInput COM API (`TDxInput.dll`)

`TDxInput.dll` is an in-process COM server. It gives scripting and .NET clients a 3D mouse through dual (IDispatch) interfaces and connection-point events. Internally it is a SpaceWare client like the others. Tidy3DMouse's `bins/tdxinput` must register and implement the same CLSIDs, IIDs and dispids, and the same type library. No TDxInput app is available here, so the oracle is our own client, `bins/tdxinput/examples/tdxclient.rs`.

Sources:
- `TLB`: the type library embedded in `3DxWinCore\Win64\TDxInput.dll` 1.3.26171.3006 (SHA-256 `d46e2f94…dce4bb`, FINDINGS §1), read with `LoadTypeLibEx(REGKIND_NONE)`.
- `REG`: the registry of this machine.
- `[trace]`: `tdxclient` against the stock DLL on 2026-12-09, plus `s80trace.js` on 3DxService. Golden tests:
  - `bins/tdxinput/tests/traces/stock.tdxclient` (`stock_client_trace.rs`) for the API side;
  - `crates/spw-proto/tests/traces/tdxinput.trace` (`trace_tdxinput`) for the SpaceWare side.

## 1. Type library [TLB]

Library `TDxInput` `{7858B9E0-5793-4BE4-9B53-661D922790D2}`, version 1.0, LCID 0, "3Dconnexion TDxInput 1.0 Type Library". All interfaces are dual (flags `0x1040`, dual + oleautomation) and derive from IDispatch, so their own methods start at vtable slot 7.

| Coclass | CLSID | Default interface (IID) | Source events (IID) |
|---|---|---|---|
| Device | `82C5AB54-C92C-4D52-AAC5-27E25E22604C` | ISimpleDevice `CB3BF65E-0816-482A-BB11-64AF1E837812` | _ISimpleDeviceEvents `8FE3A216-E235-49A6-9136-F9D81FDADEF5` |
| Sensor | `85004B00-1AA7-4777-B1CE-8427301B942D` | ISensor `F3A6775E-6FA1-4829-BF32-5B045C29078F` | _ISensorEvents `E6929A4A-6F41-46C6-9252-A8CC53472CB1` |
| Keyboard | `25BBE090-583A-4903-A61B-D0EC629AC4EC` | IKeyboard `D6F968E7-2993-48D7-AF24-8B602D925B2C` | _IKeyboardEvents `6B6BB0A8-4491-40CF-B1A9-C15A801FE151` |
| TDxInfo | `1A960ECE-0E57-4A68-B694-8373114F1FF4` | ITDxInfo `00612962-8FB6-47B2-BF98-4E8C0FF5F559` | |
| Vector3D | `740A7479-C7C1-44DA-8A84-B5DE63C78B32` | IVector3D `8C2AA71D-2B23-43F5-A6ED-4DF57E9CD8D5` | |
| AngleAxis | `512A6C3E-3010-401B-8623-E413E2ACC138` | IAngleAxis `1EF2BAFF-54E9-4706-9F61-078F7134FD35` | |
| ActionNode | `82361188-13A6-4A86-B5A5-E69C44234B28` | IActionNode `D4C8448B-8C99-4512-B8E9-CD0C3A5967BC` | |
| ActionImage | `80215DFA-2B8E-4E4E-AAD5-AC2BE751B61B` | IActionImage `E1A1F616-B5CB-4FD9-B9AF-33E5F7CCDB8D` | |

The coclass flags are `0x402` (`TYPEFLAG_FCANCREATE | TYPEFLAG_FAGGREGATABLE`), except for Device and TDxInfo (`0x2`, creatable only). Every coclass is creatable. (An earlier version of this page called `0x402` noncreatable, which was wrong.)

`bins/tdxinput/src/typelib.rs` builds this library with `ICreateTypeLib2`; there is no MIDL. `build.rs` embeds it as resource `TYPELIB 1`. `examples/tlbdump.rs` prints a library one fact per line. Its output for the stock library is `bins/tdxinput/tests/typelib/{x86_64,x86}.txt`, and ours matches it line for line (`tests/golden.rs`). Each dump runs in a process of its own, because oleaut32 caches a loaded library per process by LIBID.

The members are listed below as dispid, then name. `get`/`put` mark properties.

- **ISimpleDevice**:
  1 `Connect()`, 2 `Disconnect()`, 3 get `Sensor` → ISensor, 4 get `Keyboard` → IKeyboard, 5 get `Type` → long, 6 get `IsConnected` → VARIANT_BOOL, 7 `LoadPreferences(BSTR name)`, 8 `WriteActions(VARIANT actions)`, 9 `WriteImages(VARIANT images)`.
- **_ISimpleDeviceEvents**:
  1 `DeviceChange(long reserved)`, 2 `ActionExecute(BSTR id, VARIANT_BOOL pressed)`.
- **ISensor**:
  1 get `Translation` → IVector3D, 2 get `Rotation` → IAngleAxis, 3 get `Device` → IDispatch, 4 get `Period` → double.
- **_ISensorEvents**:
  1 `SensorInput()`.
- **IKeyboard**:
  1 get `Keys` → long, 2 get `ProgrammableKeys` → long, 3 `GetKeyLabel(long key)` → BSTR, 4 `GetKeyName(long key)` → BSTR, 5 get `Device` → IDispatch, 6 `IsKeyDown(long key)` → VARIANT_BOOL, 7 `IsKeyUp(long key)` → VARIANT_BOOL.
- **_IKeyboardEvents**:
  1 `KeyDown(int keyCode)`, 2 `KeyUp(int keyCode)`.
- **IVector3D**:
  get/put 1 `X`, 2 `Y`, 3 `Z`, 4 `Length` (doubles).
- **IAngleAxis**:
  get/put 1 `X`, 2 `Y`, 3 `Z`, 4 `Angle` (doubles).
- **ITDxInfo**:
  1 `RevisionNumber()` → BSTR.
- **IActionNode**:
  get/put 1 `Id`, 2 `Label`, 3 `Description` (BSTRs).
- **IActionImage**:
  get/put 1 `Id`; get 2 `Type` (long), 3 `FilePath`, 4 `Index` (long), 5 `ResourceId`, 6 `ResourceType`, 7 `ImageArray` (VARIANT); 8 `SetImageFile(BSTR, long)`, 9 `SetImageResource(BSTR, BSTR, BSTR, long)`, 10 `SetImageData(VARIANT, long)`.

## 2. Registration [REG]

Read-only queries of this machine's `HKCR`:

- `CLSID\{clsid}`: default value = the display name, `AppID` = `{7858B9E0-5793-4BE4-9B53-661D922790D2}` (the LIBID). Subkeys `InprocServer32` (path, `ThreadingModel` = `Apartment`), `ProgID`, `VersionIndependentProgID`, `Programmable`, `TypeLib`.
- `TDxInput.<Class>.1` → `CLSID`; `TDxInput.<Class>` → `CLSID` and `CurVer`.
- `AppID\{LIBID}` = "TDxInput".
- `TypeLib\{LIBID}\1.0`: `0\win32` and `0\win64` paths, `FLAGS` = 0, `HELPDIR`.
- Interfaces: `ProxyStubClsid32` = `{00020424-0000-0000-C000-000000000046}` (the type-library marshaler).

Our `DllRegisterServer` writes the same keys (`src/factory.rs`, `entries`) and calls `RegisterTypeLib`; `DllUnregisterServer` deletes them and calls `UnRegisterTypeLib`. Tests never call either.

The coclasses are registered under `HKCR\CLSID\{…}\InprocServer32` = `C:\Program Files\3Dconnexion\3DxWare\3DxWinCore\Win64\TDxInput.dll`, with ThreadingModel `Apartment`. All eight coclasses are registered. Their ProgIDs are `TDxInput.<Class>.1` (for example `TDxInput.Device.1`), except for two irregular ones: `TDxInput.IActionImage.1` and `TDxInput.IActionNode.1`. The registered names are `<Class> Object`, except Device, which is "3Dconnexion 3D Mouse". A Win32 copy and the .NET interop assembly `TDx.TDxInput.dll` (version 1.3.26171.3006, public key token `3bbf7d14b78dc9f5`) sit next to it.

## 3. Behaviour [trace]

1. `TDxInfo.RevisionNumber()` returns `"1.3.26171"`, which is the file version without its last field.
2. Creating `Device` already opens an **unnamed** SpaceWare connection. Before `Connect`:
   - `Type` is already `50731`, which is `0xC62B`, the SpaceMouse Pro's USB product id;
   - `IsConnected` is false.
3. All three connection points accept an IDispatch sink. Stock queries the sink for the event IID, so the sink must answer that QueryInterface.
4. `LoadPreferences("Tidy3DMouse TDxInput client")` then `Connect()` opens a second SpaceWare connection **named after the preferences**, with no V3DCMD hints. After that, `IsConnected` is true, as **1**, not `VARIANT_TRUE` (-1).
5. **Keyboard.**
   - `Keys` and `ProgrammableKeys` are both 15.
   - Key n is siapp button number n (the bit index in the button mask), so blank entries are unused bits.
   - Names = labels: 1 Menu, 2 Fit, 3 T, 5 R, 6 F, 9 "Roll +", 13–15 "1"–"3".
   - The device's key 4 (bit 16) lies beyond `Keys` and is not exposed.
6. **Sensor.**
   - At rest, everything is 0 and `Period` = 16.67.
   - While moving, each `SensorInput` matches one motion event:
     - `Translation` holds the raw device counts (here up to about 1,800), and `Length` is its Euclidean norm;
     - `Rotation` is a unit axis plus `Angle` (raw counts, here up to about 2,450), or all zero;
     - `Period` = 16.
7. **Buttons** arrive as classic SpaceWare button events, and fire `KeyDown`/`KeyUp(code)`, where the code is the siapp button number: T 3, R 5, F 6, Roll 9. The Menu button (bit 31) fired **both** 31 and 32.
8. **Silent buttons.** With the default profile, Fit, keys 1–4, Esc, Alt, Shift and Ctrl produced no events at all.
9. One `DeviceChange` came right after `Advise`. Its `reserved` argument was an arbitrary value (-1318740096).
10. `Disconnect()` makes `IsConnected` false.

## 4. Internals [x64 DLL]

Addresses are in `3DxWinCore\Win64\TDxInput.dll` 1.3.26171.3006 (SHA-256 `d46e2f94…dce4bb`).

**Sensor** (`0x180017060`, `0x1800145a0`, `0x180016d70`).
- A motion event stores t = (tx, ty, −tz), r = (rx, ry, −rz) and the event's period.
- A motion event with all six axes 0 counts as a zero event. A zero event fires `SensorInput` only if the previous event was not one.
- `SensorInput` fires only while connected.
- `Translation` (`0x180016ad0`) is a new Vector3D each time.
- `Rotation` (`0x180016ba0`) is a new AngleAxis: angle = |r| and axis = r/|r| when |r| > 0, else all zero.
- Vector3D `Length` get is the norm (`0x18000b6f0`); put scales the vector when its length is above 0 (`0x18000b750`).

**Keyboard** (`0x180014d40`, `0x180015390`, `0x180016500`, `0x180016520`, `0x180017230`, `0x1800165e0`, `0x180016620`, `0x1800169c0`).
- The names are `SiGetButtonName(1..=n)` (an empty name when that fails), where n is `SiDevInfo` offset 0x84. `Keys` = `ProgrammableKeys` = the number of names.
- `GetKeyName`/`GetKeyLabel` take keys 1..=n; others give `E_FAIL`.
- `IsKeyDown`/`IsKeyUp` take keys 1..=31; others give `E_INVALIDARG`.
- A button event (`0x180014f90`) tests bits 1..=32 of each mask with an arithmetic shift. That is why bit 31 also gives key 32. All presses come first, then all releases.
- The key mask is always updated. `KeyDown`/`KeyUp` fire with a `VT_I4` only while connected.

**Device.**
- `DeviceChange`'s argument is a `VT_I4`: the low 32 bits of the SiApp handle (`0x1800141b0`).
- SpaceWare event 14 (device change, `0x180016330`) reads the device info again. If the type changed or is 0, it rebuilds the keys and fires `DeviceChange`.
- `WriteActions(actions)` takes a one-dimensional `VT_ARRAY | VT_DISPATCH` of ActionNodes. They go to `SiAppCmdWriteActions` under one root action set "Default", labelled with the preferences name. Then `SiAppCmdActivateActionSet("Default")` runs.
- `ActionExecute(id, pressed)` fires for app-command events only after a `WriteActions` succeeded. `pressed` is a `VT_BOOL` of **1** or 0, not -1 (`0x180012930`).
- `WriteImages(images)` (`0x18000fa10`) needs `VT_ARRAY | VT_DISPATCH` with one dimension, else `E_INVALIDARG`. When `SiAppCmdWriteActionImages` fails it returns `E_UNEXPECTED`.
  - Each ActionImage is read through its properties (`0x180012cf0`) into an `SiImage` of 0x30 bytes (`0x180013250`), with strings in UTF-8.
  - Type 1 is a file: path at +0x10, index at +0x18.
  - Type 2 is a resource: file, id and type. The stock library leaves the index 0.
  - Type 3 is data: pointer, size, index. `ImageArray` must be `VT_ARRAY | VT_UI1`.

**Interfaces each object answers.** `examples/qiprobe.rs` asks each object, and each class factory, for a fixed list of IIDs. Its output for the stock DLL is `bins/tdxinput/tests/qi/stock.txt`, and ours is the same (`tests/golden.rs`).
- Every object answers IDispatch and IProvideClassInfo.
- Every object but TDxInfo answers ISupportErrorInfo.
- Sensor, Keyboard and Device also answer IProvideClassInfo2 and IConnectionPointContainer.
- None answers IMarshal or IAgileObject.
- The factories answer IClassFactory only.

The earlier unknowns are answered above:
- what `WriteActions` and `WriteImages` expect;
- when `ActionExecute` fires;
- what happens to the unnamed connection: `LoadPreferences` with a new name closes it and opens the named one.

## 5. Our implementation

`bins/tdxinput` builds `TDxInput.dll` with the four stock exports (`exports.txt`):
- `com.rs`: the interfaces, dispatch through the type library, and connection points;
- `objects.rs`: the value objects;
- `device.rs`: Device, Sensor and Keyboard;
- `factory.rs`: class factories and registration.

It is a SpaceWare client through `crates/siapp`, the loader of siappdll that TDxNavLib also uses. Events come to a hidden message-only window on the creating (apartment) thread.

`tests/session.rs` runs `examples/tdxclient.rs --private` on our DLL, our siappdll and an rmservice in the same process, under a name prefix, with a fake SpaceMouse Pro. It checks motion, rotation, zero events, keys (including Menu's 31 and 32), `DeviceChange`, `WriteActions`/`WriteImages` and `ActionExecute`. The script's results match §3 and §4.

Deliberate differences:
- No aggregation. `CreateInstance` with an outer object gives `CLASS_E_NOAGGREGATION`. The stock library is aggregatable, but no client is known to aggregate it.
- `DllCanUnloadNow` always returns `S_FALSE`. Our message window and its procedure live in the DLL.
- TDxInfo is not a singleton.
- When rmservice announces itself again (a restarted server), the Device reopens its connection.

A note for implementers: in windows-rs 0.101, `windows::Win32::System::Variant::VARIANT` calls `VariantClear` when dropped. A `VARIANT` that a COM method receives by value belongs to the caller. So our methods take it as `ManuallyDrop<VARIANT>`, and shallow copies passed to `Invoke` are `ManuallyDrop` too. Without that, the heap is corrupted (`STATUS_HEAP_CORRUPTION`).
