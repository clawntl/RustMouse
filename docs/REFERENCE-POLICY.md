# Reference & Source Policy

Tidy3DMouse reimplements interfaces and functionality for interoperability with 3Dconnexion hardware and software without enforcing clean-room separation.

## Allowed
- Analyzing installed 3DxWare binaries (static RE, runtime tracing) and referencing available 3Dconnexion source code, SDK headers, samples, or documentation.
- Copying, porting, or adapting 3Dconnexion source code, SDK headers, sample code, structs, constants, command IDs, GUIDs, wire formats, and reference implementations as needed to build Tidy3DMouse.
- Quoting decompiled output or source excerpts in `docs/FINDINGS.md` and `docs/spec/` as evidence or reference.
- Using official documentation and SDKs for third-party hosts (SolidWorks, Solid Edge, Photoshop, Unity, Unreal, Windows).

## Constraints to Keep
- **No 3DxWare runtime files:** Do not ship, download, or load 3DxWare binaries or runtime files in Tidy3DMouse.
- **No third-party host file modification:** Integrate only through documented host extension points.
- **Nothing resident:** Keep on-demand startup and idle/quit exit behavior.
- **Attribution & license check:** Record provenance for copied or adapted 3Dconnexion material with code comments only.

## Workflow
1. Record reverse-engineering and reference findings in `docs/FINDINGS.md`, and distill protocols/ABIs into `docs/spec/`.
2. Implement components in Rust (plus required thin host glue) using specs, reverse-engineering findings, and reference/3Dconnexion sources as helpful.
3. Verify compatibility against reference binaries, runtime traces, and target host applications.