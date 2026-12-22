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

## `navlibtrace.js`

Frida script for NavLib clients, for example KiCad. It hooks the exports of the stock `TDxNavLib.dll` (`NlCreate`, `NlClose`, `NlReadValue`, `NlWriteValue`) in the app process, plus the property accessors the app registers. It logs every call with decoded `value_t` values (docs/spec/navlib.md). Apps load the DLL on demand, so spawn the app with the script loaded (REA `start_frida_session` with `mode: spawn`, `load_frida_script`, then `resume_frida_session`); the script waits for the DLL. Output is buffered. Run `s80trace.js` on 3DxService at the same time to see the library's SpaceWare side.

## `swtrace.js`

Frida script for the stock SolidWorks add-in. Attach it to `SLDWORKS.EXE`, not to 3DxService. Around each movement it logs the input, the view before and after, the centre of rotation, and the dragged part; also the commands and view keys. It records no document names. It hooks functions of `TDxSW64.dll` 3.8.0.21825 by address and refuses any other file. What to do while it records is in docs/spec/solidworks.md §9. Not yet run.

## TDxInput

No third-party TDxInput app is available, so the oracle is our own client, `cargo run -p rustmouse-tdxinput --example tdxclient -- 60`. It opens a small window; click it so it has focus, then use the device. It prints the API side to stdout. Run `s80trace.js` on 3DxService at the same time for the SpaceWare side.

## `nltrace.js`

Frida script for the browser bridge. Attach it to the x86 `3DxNLServer.exe` (1.5.25282.21893), not to 3DxService. It hooks `SSL_read`, `SSL_read_ex`, `SSL_write`, `SSL_write_ex` and `SSL_free` in the bridge's `libssl-3.dll`, and logs the plaintext of every TLS connection as hex: HTTP, then raw WebSocket frames. Lines are buffered and written every 250 ms. An earlier version wrote and flushed on every call, which made Onshape lag badly. Decode the frames by reassembling each connection's byte stream per direction, splitting off the HTTP header, then unmasking the client frames. See docs/spec/nlproxy.md. To see the bridge's SpaceWare side at the same time, run `s80trace.js` on 3DxService.

Scrub web traces before committing: document URLs (the WAMP `self` PREFIX), session cookies if any, and large base64 images.

Before committing a trace to `crates/spw-proto/tests/traces/`, check it for personal data (paths, user names) and trim long motion runs.
