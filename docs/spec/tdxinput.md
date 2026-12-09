# TDxInput COM API (`TDxInput.dll`)

`TDxInput.dll` is an in-process COM server. It gives scripting and .NET clients a 3D mouse through dual (IDispatch) interfaces and connection-point events. Internally it is a SpaceWare client like the others. RustMouse's `bins/tdxinput` must register and implement the same CLSIDs, IIDs and dispids, and the same type library. No TDxInput app is available here, so the oracle is our own client, `bins/tdxinput/examples/tdxclient.rs`.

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
| Sensor | `85004B00-1AA7-4777-B1CE-8427301B942D` (noncreatable) | ISensor `F3A6775E-6FA1-4829-BF32-5B045C29078F` | _ISensorEvents `E6929A4A-6F41-46C6-9252-A8CC53472CB1` |
| Keyboard | `25BBE090-583A-4903-A61B-D0EC629AC4EC` (noncreatable) | IKeyboard `D6F968E7-2993-48D7-AF24-8B602D925B2C` | _IKeyboardEvents `6B6BB0A8-4491-40CF-B1A9-C15A801FE151` |
| TDxInfo | `1A960ECE-0E57-4A68-B694-8373114F1FF4` | ITDxInfo `00612962-8FB6-47B2-BF98-4E8C0FF5F559` | |
| Vector3D | `740A7479-C7C1-44DA-8A84-B5DE63C78B32` (noncreatable) | IVector3D `8C2AA71D-2B23-43F5-A6ED-4DF57E9CD8D5` | |
| AngleAxis | `512A6C3E-3010-401B-8623-E413E2ACC138` (noncreatable) | IAngleAxis `1EF2BAFF-54E9-4706-9F61-078F7134FD35` | |
| ActionNode | `82361188-13A6-4A86-B5A5-E69C44234B28` (noncreatable) | IActionNode `D4C8448B-8C99-4512-B8E9-CD0C3A5967BC` | |
| ActionImage | `80215DFA-2B8E-4E4E-AAD5-AC2BE751B61B` (noncreatable) | IActionImage `E1A1F616-B5CB-4FD9-B9AF-33E5F7CCDB8D` | |

The coclass flags are `0x402` (noncreatable) except for Device and TDxInfo (`0x2`).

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

The coclasses are registered under `HKCR\CLSID\{…}\InprocServer32` = `C:\Program Files\3Dconnexion\3DxWare\3DxWinCore\Win64\TDxInput.dll`, with ThreadingModel `Apartment`. All eight coclasses are registered. Their ProgIDs are `TDxInput.<Class>.1` (for example `TDxInput.Device.1`), except for two irregular ones: `TDxInput.IActionImage.1` and `TDxInput.IActionNode.1`. The registered names are `<Class> Object`, except Device, which is "3Dconnexion 3D Mouse". A Win32 copy and the .NET interop assembly `TDx.TDxInput.dll` (version 1.3.26171.3006, public key token `3bbf7d14b78dc9f5`) sit next to it.

## 3. Behaviour [trace]

1. `TDxInfo.RevisionNumber()` returns `"1.3.26171"`, which is the file version without its last field.
2. Creating `Device` already opens an **unnamed** SpaceWare connection. Before `Connect`:
   - `Type` is already `50731`, which is `0xC62B`, the SpaceMouse Pro's USB product id;
   - `IsConnected` is false.
3. All three connection points accept an IDispatch sink. Stock queries the sink for the event IID, so the sink must answer that QueryInterface.
4. `LoadPreferences("RustMouse TDxInput client")` then `Connect()` opens a second SpaceWare connection **named after the preferences**, with no V3DCMD hints. After that, `IsConnected` is true.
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

[unknown]
- What `WriteActions` and `WriteImages` expect (the ActionNode / ActionImage arrays).
- When `ActionExecute` fires (not seen with the default profile).
- What happens to the unnamed connection on `Connect`.
