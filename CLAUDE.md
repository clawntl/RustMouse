# CLAUDE.md: working on RustMouse

RustMouse is a full Rust replacement for the 3Dconnexion 3DxWare driver stack on Windows. Read [docs/PLAN.md](docs/PLAN.md) before starting any phase, and [docs/FINDINGS.md](docs/FINDINGS.md) for what has already been reverse-engineered.

## Hard requirements (do not trade these away)

1. **Full compatibility** with every client API 3DxWare supports. If a design choice drops support for any of them, it is wrong: SiApp, the Magellan window-message transport, NavLib (which KiCad uses), TDxInput COM, the browser bridge, the SolidWorks add-in and the legacy-app helpers.
   Out of scope (owner's decision, 2026-12-09): the Solid Edge, Photoshop, Unity and Unreal add-ins (their hosts are not available to test against) and keyboard/mouse/joystick emulation (`kmjtrans`, the KMJ drivers, a virtual joystick). Also out (2026-12-21): `3DxProfileServer.exe`, used only by 3DxWare's own UI. Button-to-keystroke actions (`SendInput`) stay in scope.
2. **No 3DxWare files** shipped, required or loaded at runtime. RustMouse replaces 3DxWare entirely.
3. **Never modify third-party software files** (SolidWorks, Fusion, KiCad, …). Integrate only through each host's documented extension points: registry add-in registration, user or shared plug-in folders, packages.
4. **Nothing resident.**
   - No HKLM/HKCU Run entries and no Auto-start services.
   - Start on demand: client-initiated launch, COM activation, service trigger-start.
   - Exit when idle; a tray Quit really quits.
5. **Rust everywhere.** The only exception is the tlbimp-generated .NET interop assembly for TDxInput.

## Reference & Source Policy

- **No clean-room restrictions:** Clean-room isolation is not required. Copying, porting, or adapting 3Dconnexion source code, SDK headers, sample code, protocol definitions, or reference implementations is allowed during planning and development.
- **Provenance & attribution:** When copying or adapting non-trivial code, structs, constants, or protocol details from 3Dconnexion sources or reference material, record the source file, SDK version, or binary reference in a code comment so provenance stays clear.
- **Standalone runtime & licensing:** Still satisfy hard requirements 1–5 (no 3DxWare files shipped or loaded at runtime, no modification of third-party host files, nothing resident). Note that this repository should be licensed under AGPL-3.0.

## Reverse-engineering workflow

- Use the **REA** tools (`reverse-engineer-anything` skill; `mcp__rea__*`) for static analysis: `open_binary` (Ghidra), `procedure_pseudo_code`, `xrefs`, `inspect_native_exports`, `inspect_pe_imports`, `inspect_managed_members`. Close the session with `close_binary` when done.
- Reference binaries are 3DxWare **10.9.14 / 3DxWinCore 17.9.14.3006 (build 26171)**. SHA-256 hashes are in FINDINGS.md. Always record the version and hash next to any address you cite.
- Runtime capture (Frida via REA) runs **only on a dev machine or VM with 3DxWare installed**, never as part of RustMouse itself.
- The stock stack is the **oracle**:
  - Rust server vs stock clients
  - Rust clients vs stock server
  - Rust vs Rust
  - captured traffic becomes golden tests
- When you learn something new, update `docs/FINDINGS.md` (and `docs/spec/` once it exists) in the same change.

## Build

- Targets: `x86_64-pc-windows-msvc` (everything) and `i686-pc-windows-msvc` (the client DLLs: siappdll, spwini, TDxNavLib, TDxInput, because 32-bit apps load them from SysWOW64). Install them with `rustup target add x86_64-pc-windows-msvc i686-pc-windows-msvc`. The MSVC build tools are required for linking.
- `cargo build --workspace`; client DLLs also with `--target i686-pc-windows-msvc`.
- DLL crates must keep their exported names and calling conventions identical to the stock DLLs: `extern "C"` on x64, and check `__cdecl` vs `__stdcall` per export on x86 before implementing. Verify with `inspect_native_exports` against the stock DLL.
- Windows API: use the `windows` / `windows-sys` crates; COM via `windows::core::implement`.
- Before committing: `cargo fmt --all`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
- Without the MSVC build tools, check the 32-bit side with `cargo clippy --workspace --exclude rustmouse-nlserver --all-targets --target i686-pc-windows-msvc`: the bridge's `ring` needs `cl.exe`. CI checks all of it.

## Conventions

- Crate names: `rustmouse-*` for libraries. Binary or cdylib crates that replace a stock component are named after it (`siappdll`, `spwini`, `tdxnavlib`, `tdxinput`, `rmservice`, …) and produce the stock file name.
- No `unsafe` outside FFI and Windows-API boundary modules; wrap it in safe APIs and document every invariant.
- No panics across FFI. Every exported function catches unwinds and returns the stock error code (`SpwErrorVal` semantics for SiApp).
- Logging: `tracing`, written to `%LOCALAPPDATA%\RustMouse\logs`, off by default above `info`.

## Status

Phase 0 done (device-verified on a SpaceMouse Pro). Phase 1 done: the SpaceWare IPC is decoded in `docs/spec/spaceware-ipc.md` and `rustmouse-spw-proto` has its codecs. Phase 2 done: `tools/oracle/s80trace.js` captures the stock server; traces of 3DxTest, 3DxViewer and the AppCmd sample are golden tests. The legacy Magellan window-message transport (`mwmtrans`) is decoded in `docs/spec/magellan.md`, captured with `tools/oracle/mwmtrace.js` (Cube3D golden test), with codecs in `spw-proto::magellan`. SolidWorks (Magellan) and Fusion (SpaceWare) are captured too. The browser bridge (3DxNLServer) is decoded in `docs/spec/nlproxy.md` from an Onshape capture (`tools/oracle/nltrace.js`), with WAMP v1 and navlib codecs in `rustmouse-nl-proto`. KiCad 10 (NavLib) is captured too: the C API is in `docs/spec/navlib.md` (`tools/oracle/navlibtrace.js`), and the property table is in `rustmouse-nl-proto::property`. TDxInput is decoded in `docs/spec/tdxinput.md` from its type library and our own client `bins/tdxinput/examples/tdxclient.rs` run against the stock DLL. SolidCraft is checked to be unaffected (it reads the HID device itself, plus its 3DxWare `Cfg` XML profile: FINDINGS §4.1). OrcaSlicer must keep working: it reads raw input, which stock `3dxhid.sys` rewrites per app profile (FINDINGS §4.2). Solid Edge, Photoshop, Unity, Unreal and `kmjtrans` are out of scope (requirement 1). `rustmouse-hid` has the device table, report decoder, virtual keys, Windows shared-mode reader and the `hidmon`/`axischeck` examples. Phase 3 done: `bins/rmservice` is the server (`server.rs` state machine, `win.rs` kernel objects and loop, `device.rs` HID threads). It gives the stock replies for every captured request (`tests/replay.rs`) and serves a real client in `tests/ipc.rs`. Stock 3DxTest and KiCad 10 (stock TDxNavLib) work on it (owner-tested live, 2026-12-21). Phase 4 is implemented: `bins/siappdll` (the SpaceWare client) and `bins/spwini` (all 83 functions). Both give the stock DLLs' results on the dev machine (x64, examples `siprobe` and `spwprobe`), and siappdll runs a whole session on rmservice (`tests/session.rs`). `crates/dllexports` links the stock names, ordinals and x86 decorations; `crates/capi` wraps pointer arguments. The 32-bit builds are only type-checked locally; CI links them. Phase 5 done: `crates/navlib` (the engine) and `bins/tdxnavlib` (the C API) write what the stock DLL writes on random scenes (`python tools/oracle/navdiff/diff.py <seed> <count>`; needs `oracle/`), apart from the deliberate differences in `docs/spec/navlib.md` §5. 96 stock recordings are golden tests (`crates/navlib/tests`), and `bins/tdxnavlib/tests/session.rs` runs the DLL on siappdll and rmservice. KiCad 10 works on our DLLs and server (owner-tested live, 2026-12-21; `bins/tdxnavlib/examples/runwith.rs` starts an app that way without installing anything). Phase 6 in progress: `SiAppCmd*`/`SiAppCfg*` (`bins/siappdll/src/appext.rs`, file format in `crates/appext`) and NavLib's commands, images, settings and motion models (`docs/spec/navlib.md` §6) are done, and so is `GetFactory`/`IAppext` (`bins/siappdll/src/factory.rs`, not yet tried with a real add-in); so are server-side grab types, the LED and button banks (`docs/spec/spaceware-ipc.md` §6.6). Grab listeners, filters and `SiGrabAttach_ProcessID` are served. Open: LCD images (WinUSB, no device here to test), and a repeat of the settings comparison (deferred by the owner, 2026-12-21: do not run it until asked). **Never run the stock TDxNavLib (`navdiff`, `navprobe` with `oracle/`) without asking the user: it opens message boxes over their work.** Phase 7 done: `bins/tdxinput` (the TDxInput COM DLL). Its type library and the interfaces each object answers match the stock ones (`tests/golden.rs`), and `tests/session.rs` runs it on our siappdll and rmservice (`docs/spec/tdxinput.md` §4–5). The profile server is out of scope (owner, 2026-12-21: only 3DxWare's own UI uses it). Phase 8 done: `bins/nlserver` (the browser bridge) hosts `tdxnavlib` as a Rust library, and `tests/session.rs` runs an Onshape-like page on it over TLS, siappdll and rmservice (`docs/spec/nlproxy.md` §5). Onshape works on it in Waterfox (owner-tested live, 2026-12-22), after `nlserver --setup`, which adds a certificate authority to the user's trusted ones, and a browser restart. **Never run `--setup` or `--remove` without asking the user.** Open: who starts the bridge. Phase 9 done: `rmservice` also serves the Magellan window messages and the RPC endpoint CATIA uses (`docs/spec/magellan.md` §8), so there is no broker service. It sends what the stock server sent in the Cube3D and SolidWorks traces, and SolidWorks works on it (owner-tested live, 2026-12-22). Open: who starts rmservice for Magellan apps. Phase 10 has started: `bins/rmservice/src/profile.rs` has the key profiles (keys 1–4 as commands in Onshape, SolidWorks, KiCad and Fusion; shortcuts in OrcaSlicer; Esc/Alt/Shift/Ctrl as real keys everywhere), owner-tested live in SolidWorks and OrcaSlicer (2026-12-22). siappdll starts `rmservice.exe` next to it and never 3DxWare's server (owner-tested with Onshape, 2026-12-22). Radial menus (the Menu button, and keys 2 and 3 in some apps) are in `crates/radial`, on a thread of rmservice; not yet tried live. The settings UI is open. **Tests that use the real server must not press Esc, Alt, Shift or Ctrl: it types on the user's keyboard.** Everything else is a stub. Work proceeds by the phases in docs/PLAN.md, tracked as GitHub issues labeled `phase-N`.
