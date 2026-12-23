# Specifications

Protocol and ABI specs written from docs/FINDINGS.md and reference analysis.

- `spaceware-ipc.md`: SpaceWare IPC (s80), the siappdll ↔ 3DxService protocol.
- `siappdll.md`: what siappdll does on the app's side of it: hints, restarts, stock bugs.
- `spwini.md`: the registry settings behind `spwini.dll`.
- `magellan.md`: the legacy Magellan window-message transport (mwmtrans).
- `solidworks.md`: what 3Dconnexion's SolidWorks add-in does, and how ours differs.
- `tdxinput.md`: the TDxInput COM API: type library, registration, behaviour.
- `navlib.md`: the NavLib C API (`TDxNavLib.dll`) as KiCad uses it, plus KiCad's registry gate.
- `spnav.md`: the socket of spacenavd, which applications use on Linux.
- `nlproxy.md`: the browser bridge (3DxNLServer): discovery, WAMP v1, navlib RPC.
