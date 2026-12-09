# Specifications

Protocol and ABI specs written from docs/FINDINGS.md and reference analysis. First: `spaceware-ipc.md` (phase 1).

- `spaceware-ipc.md`: SpaceWare IPC (s80), the siappdll ↔ 3DxService protocol.
- `magellan.md`: the legacy Magellan window-message transport (mwmtrans).
- `tdxinput.md`: the TDxInput COM API: type library, registration, behaviour.
- `navlib.md`: the NavLib C API (`TDxNavLib.dll`) as KiCad uses it, plus KiCad's registry gate.
- `nlproxy.md`: the browser bridge (3DxNLServer): discovery, WAMP v1, navlib RPC.
