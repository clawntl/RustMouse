# siappdll client behaviour

What `siappdll.dll` does on the app's side of the [SpaceWare IPC](spaceware-ipc.md). `bins/siappdll` implements it. Addresses are for siappdll x64 4.3.26171.3006 (`S64`), x86 (`S32`) and `s80trans.dll` x64 (`T80`); hashes are in [FINDINGS §1](../FINDINGS.md).

## 1. Exports

Names, ordinals and x86 argument sizes are in `bins/siappdll/exports.txt`, taken from the stock DLLs.

- x86 exports are `__stdcall`. `SpwErrorVal` is exported data.
- `SiDispatch` handlers are `__cdecl` (`S32:0x100426c0`), but the callback of `RegisterCallback` is `__stdcall` (`S32:0x100428f0`).
- `SiTerminate` returns nothing.

## 2. Values handed to the app

- The DeviceInfo reply (0x7A) is `status, 6 × u32, firmware[128]` on the wire. The SDK struct has the firmware string first.
- `SiImage` is copied to the wire at its size in memory: 0x30 bytes on x64, 0x2C on x86.
- `SiGetCompanyLogoFileName` sets `*len` to the string length without the NUL. With too little room it returns 0x14 and the length including it.
- LED and LCD intensities are `f32`. The setters take the value as a `float` argument (x64: in XMM1, `S64:0x180025700`), not as its bits in an integer register.
- In events, the part of the union that the event type does not use holds whatever was there before.

## 3. Hints

`SiOpenWinAddHint*` append entries to a blob that `SiOpen` sends:

- by id: `{u32 1, u32 id, u32 type, value}`
- by name: `{u32 2, u32 name_bytes, name (UTF-16 with NUL), u32 type, value}`

Types: 1 bool (`u32`), 2 int, 3 float, 4 string (`u32 byte_len`, UTF-16 with NUL).

## 4. Server restarts

| Moment | Server | Client |
|---|---|---|
| Start, end of `UdTransInit` (`T80:0x18000cc00`) | `PostMessageW(HWND_BROADCAST, SpaceWareMessage00, pid & 0xFFFF, 0xFD0000)` | reopens its connections if the server is not the one it knows |
| Shutdown (`T80:0x180001bd0`) | zeroes the token, posts `lParam 0xFF0000` with `wParam` = map number to every connection | drops the connection, reconnects |
| Flush (`T80:0x1800025b0`) | posts `0xFE0000 \| seq` | continues reading at `seq` |

The stock token is the time in whole seconds, so a restart within one second goes unnoticed. rmservice uses nanoseconds; clients only compare for equality.

## 5. Bugs in the stock stack

Avoid these when testing against it. Tidy3DMouse does not copy them.

- `SiGetDeviceImageFileName` with a small buffer (seen with 4 bytes) crashes the stock **server**: 0xC0000409 in `HIDDev.dll` 10.8.26171.3006 at offset 0x6C4D4.
- `SiGetButtonV3DK` in the x64 DLL always aborts the **calling app** (0xC0000409).
- A `SiSyncGetCurrentButtonBank` request from our DLL timed out and the stock server exited, without a crash report. Whether the stock DLL has the same effect is **unknown**.

## 6. Commands and settings

`SiAppCmd*`, `SiAppCfg*`, `SiAppCleanUp` and `SiMessageBox` are described in [spaceware-ipc.md](spaceware-ipc.md) §8.2, `GetFactory` with `IAppext` in §8.3.

## 7. Checks

- `cargo run -p tidy3dmouse-siappdll --example appprobe -- <dll>` does the same for the app commands and settings. On rmservice, the stock DLL and ours print the same apart from numeric resource ids.
- `bins/siappdll/tests/factory.rs`: `GetFactory` as a C++ caller uses it, with Microsoft's `__RTDynamicCast`.
- `bins/siappdll/tests/session.rs`: a whole session on rmservice, including a server restart and polling.
- `cargo run -p tidy3dmouse-siappdll --example siprobe -- <dll>` prints what any siappdll returns. Against the stock server, the stock DLL and ours print the same, apart from uninitialised bytes in events. Its `risky` flag adds calls from §5; use it only with our DLL on rmservice.
