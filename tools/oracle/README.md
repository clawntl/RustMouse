# Oracle capture tools

Dev-machine tools for recording the stock 3DxWare stack (docs/PLAN.md §3.2). They are never shipped, installed or loaded by RustMouse.

## `s80trace.js`

Frida script that logs every SpaceWare IPC request, reply, ring event and notification inside `3DxService.exe` (hooks in `UdTrans\s80trans.dll` 3.10.26171.3006; RVAs and the line format are documented in the script).

1. Start 3DxService (or any SiApp client, which launches it).
2. Replace `%TRACE_PATH%` in a copy of the script with an absolute Windows path (forward slashes are fine).
3. Attach with REA: `start_frida_session` (`mode: attach`, the 3DxService PID), then `load_frida_script` with the copy.
4. Start the client app and exercise it. Unload the script before reading or moving the trace file.

## `mwmtrace.js`

Frida script for the legacy Magellan window-message transport (hooks in `UdTrans\mwmtrans.dll` 2.8.26171.3006; see docs/spec/magellan.md). It logs the session's registered message ids, every message the hidden "Magellan 3D Controller" window receives (`in`), and every message mwmtrans posts or sends to an app (`out`), with `WM_COPYDATA` payloads. Use it the same way as `s80trace.js`, then start a Magellan app such as `Cube3D.exe`.

Before committing a trace to `crates/spw-proto/tests/traces/`, check it for personal data (paths, user names) and trim long motion runs.
