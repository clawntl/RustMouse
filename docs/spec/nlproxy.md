# Browser bridge (`3DxNLServer`) protocol

Web 3D apps (Onshape and others built on 3Dconnexion's JavaScript client, `3dconnexion.js`) talk to the device through a local bridge, `3DxNLServer.exe`. The bridge then reaches the driver as an ordinary SpaceWare client. Tidy3DMouse's `nlserver` must speak both sides. Codecs: `tidy3dmouse-nl-proto`. Golden test: `crates/nl-proto/tests/traces/onshape.wamp`.

Sources:
- `N`: `3DxNLServer\bin\3dxnlserver.exe` (x86) 1.5.25282.21893, SHA-256 `a771eb6633c5b271661b7cd1efe80ce8e01b5482bd933ea8aac8d2aabc8b7493` (3DxWare 10.9.14), strings.
- `[trace]`: Onshape in Firefox 153 against the stock bridge on 2026-12-09, recorded with `tools/oracle/nltrace.js` (plaintext at `SSL_read` / `SSL_write` of libssl-3.dll), plus `s80trace.js` on 3DxService for the bridge's SpaceWare side.

The recorder slowed the bridge noticeably (Onshape was laggy during the capture), so timings in the trace are not representative. Message content and ordering are.

## 1. Transport

| | |
|---|---|
| Address | `127.51.68.120` (loopback; FINDINGS §2) |
| Discovery | HTTPS on 8181 |
| Session | WSS on 8182 |
| TLS | OpenSSL 3 via Boost.Beast. The bridge installs a local certificate (`create_cert.dll`, `N`), which the browser must trust. |
| `Server` header | `3DxNLServer` on every response |

### 1.1 Discovery [trace]

```
GET /3dconnexion/nlproxy HTTP/1.1
Host: 127.51.68.120:8181
Accept: application/json; charset=utf-8
Origin: https://cad.onshape.com
```

The reply is `200 OK` with these headers:
- `Access-Control-Allow-Origin` echoing the Origin
- `Content-Type: application/json; charset=utf-8`
- `Cache-Control: no-cache`
- `X-Content-Type-Options: nosniff`

The body is exactly (44 bytes):

```
{ "port" : 8182, "version" : "1.5.0.21893" }
```

### 1.2 WebSocket upgrade [trace]

```
GET / HTTP/1.1
Host: 127.51.68.120:8182
Origin: https://cad.onshape.com
Sec-WebSocket-Protocol: wamp
Sec-WebSocket-Extensions: permessage-deflate
```

The reply is `101 Switching Protocols` with `Sec-WebSocket-Protocol: wamp`. It carries no `Sec-WebSocket-Extensions`, so the bridge declines compression.
- Every message is one text frame.
- Client frames are masked, as the WebSocket spec requires.
- The page closes with status 1001 (going away).

[unknown] Which Origins the stock bridge accepts. Onshape's was accepted.

### 1.3 Preflight (`N`, strings)

The stock bridge also answers CORS and private-network preflights: its strings include `Access-Control-Request-Private-Network`, `Access-Control-Allow-Private-Network`, `Access-Control-Allow-Methods` and `Access-Control-Allow-Headers`. Chromium-based browsers may ask before a public page can reach a loopback address. Firefox did not ask in the trace.

### 1.4 Certificates (`create_cert.dll`, and the certificates on the dev machine)

- Setup makes a CA, "3Dconnexion CA (auto-generated)": RSA 2048, two years, path length 0. It is in the Root stores of both the machine and the user.
- The CA signs a server certificate for `IP:127.51.68.120, DNS:127.51.68.120`.
- The bridge has NSS calls and a `Mozilla\Firefox` path (`N`), so it probably adds its CA to Firefox's own certificate database.

## 2. WAMP v1

The binary also carries `wamp_2_json_session` (`N`), but the browser asks for subprotocol `wamp`, and what flows is **WAMP v1**: JSON arrays with the type code first.

| Code | Message | Shape | Seen |
|---|---|---|---|
| 0 | WELCOME | `[0, sessionId, 1, serverIdent]` | server, first frame |
| 1 | PREFIX | `[1, prefix, uri]` | page |
| 2 | CALL | `[2, callId, procUri, args…]` | page |
| 3 | CALLRESULT | `[3, callId, result]` | both |
| 4 | CALLERROR | `[4, callId, errorUri, desc(, details)]` | page |
| 5 | SUBSCRIBE | `[5, topicUri]` | page |
| 8 | EVENT | `[8, topicUri, event]` | server |

UNSUBSCRIBE (6) and PUBLISH (7) were not seen.

Message details [trace]:
- The session id is 16 random alphanumerics.
- The server ident is `Nl-Proxy v1.5.0.21893 © 2000-2025 3Dconnexion. All rights reserved.` (UTF-8 ©).
- Call ids are page-chosen strings (`0.` plus base-36 digits, from `Math.random`), or 16 random alphanumerics for the server's calls.

## 3. The navlib RPC layer [trace]

### 3.1 Setup

1. The server sends WELCOME.
2. The page declares prefixes:
   - `3dx_rpc` = `wss://127.51.68.120/3dconnexion#`
   - `3dconnexion` = `wss://127.51.68.120/3dconnexion`
   - `self` = the page's own URL (the document URL; scrubbed in the trace)
3. The page CALLs `3dx_rpc:create` with `"3dconnexion:3dmouse"` and `"0.6.0"` (client version). The result is `{"connexion": "<id>"}`.
4. The page CALLs `3dx_rpc:create` with `"3dconnexion:3dcontroller"`, `"<connexion id>"` and `{"version":0.6,"name":"Onshape","rowMajorOrder":false}`. The result is `{"instance": <n>}`.
   - `name` becomes the SpaceWare application name (§4).
   - `rowMajorOrder: false` means matrices are column-major.
5. The page SUBSCRIBEs to `3dconnexion:3dcontroller/<n>`.

The stock server made its first call into the page (`self:update hit.selectionOnly false`) **before** it sent the step-4 result, so before the page subscribed. That call was never answered. A Tidy3DMouse bridge should hold page calls until the SUBSCRIBE.

### 3.2 Page → server: `3dx_rpc:update`

The page calls `3dx_rpc:update` with arguments `"3dconnexion:3dcontroller/<n>"` and `{ property: value, … }`, and the result is `{}`.

| Property | Value | When |
|---|---|---|
| `focus` | bool | tab gains or loses focus. The bridge answered these late (~1.3 s) under the recorder; 3 were unanswered at close. |
| `frame` | `{"timingSource":1}` once, then `{"time": <ms>}` | `timingSource` 1 = the page drives the animation loop; `time` once per animation frame while the view moves (`requestAnimationFrame` timestamp) |
| `commands` | `{"activeSet": id, "tree": {…}}` | command tree the user can bind to buttons |
| `images` | `[{"id", "type": 3, "index": 0, "data": base64}]` | icons for those commands, as SVG files (`SiImage` type 3 is "data") |

### 3.3 Server → page: calls carried in EVENTs

WAMP v1 has no server-to-client RPC. The server therefore puts a CALL inside an EVENT on the controller topic:

```
[8, "3dconnexion:3dcontroller/<n>", [2, "<callId>", "self:read",   "", "<property>"]]
[8, "3dconnexion:3dcontroller/<n>", [2, "<callId>", "self:update", "", "<property>", <value>]]
```

Element 3 is always `""`. The page answers with a top-level frame using the inner call id:
- a read is answered by `[3, callId, value]`, where the value may be `null`;
- an update is answered by `[3, callId, null]`;
- a rejected call is answered by `[4, callId, "self:read#generic" | "self:update#generic", "<property> unknown property"]`.

Properties are NavLib properties (the same names as the TDxNavLib C API):

| Property | Op | Notes |
|---|---|---|
| `motion` | update | true when the cap starts moving, false when it stops (28 pairs) |
| `transaction` | update | 1 before each frame's writes, 0 after |
| `view.affine` | read, update | camera-to-world, 16 floats column-major |
| `view.target` | read, update | Onshape rejects the update ("unknown property") but answers reads |
| `view.extents` | read, update | ortho extents `[minX,minY,minZ,maxX,maxY,maxZ]` |
| `view.perspective` | read | bool |
| `view.rotatable` | read | Onshape: error |
| `view.constructionPlane` | read | plane or null |
| `views.front` | read | front view matrix |
| `model.extents` | read | bounding box |
| `model.unitsToMeters` | read | Onshape: error |
| `coordinateSystem` | read | 16 floats |
| `selection.empty` | read | bool |
| `pivot.position` | update | `[x,y,z]` |
| `pivot.visible` | update | bool |
| `hit.lookfrom`, `hit.direction`, `hit.aperture`, `hit.selectionOnly` | update | hit-test parameters, then … |
| `hit.lookat` | read | … the hit point, or null |
| `settings.changed` | update | counter; Onshape: error |
| `commands.activeCommand` | update | id of a bound command when its button is pressed, then `""` |

**Per frame while moving.** The server writes `transaction` 1, then `view.affine`, `view.target` and (for ortho views) `view.extents`, then `transaction` 0. After that the page sends its next `frame` time. The trace keeps the first 40 frames; the remaining ~3,550 are dropped.

**Buttons.** Fit, T, R, F and Roll reach the bridge as V3DCMDs. The bridge executes them itself as view writes. Keys bound to Onshape commands come in as app events carrying the command id (§4), and the bridge forwards each one as a `commands.activeCommand` update, followed by `""`.

## 4. The bridge's SpaceWare side [trace]

`3DxNLServer.exe` is an x86 process that hosts TDxNavLib, which talks to the driver through siappdll over s80. Its profile sets `Transport` = `S80`. Under WOW64 its handles go out as 8 bytes, as spec/spaceware-ipc.md §3 says.

- There is one OPEN per controller, named by the controller's `name` ("Onshape").
- Golden test: `crates/spw-proto/tests/traces/nlserver-onshape.trace` (`trace_nlserver_onshape`).
- Events seen:
  - motion and zero events;
  - SiSync queries carrying the bridge's hashCode;
  - V3DCMDs 2/3/5/6/9;
  - type-10 app events carrying Onshape command ids (`newSketch`, `extrude`, `cPlane`).
- In one burst of zero events the server posted 21 notifications whose seq repeated the previous one. This happened while the bridge was slowed by the recorder and has not been seen with any other client.

`UdTrans\3DxNLServerTrans.dll` exists too, but in this session the bridge's traffic went through s80trans. [unknown] What `3DxNLServerTrans` carries.

## 5. Tidy3DMouse's bridge

`bins/nlserver` hosts our `tdxnavlib` as a Rust library (`Navigation`, `Client`), as the stock one hosts `TDxNavLib.dll`. Each controller is one navigation instance, and the page is its app. `bins/nlserver/tests/session.rs` runs a whole session over TLS on our siappdll and rmservice, with Onshape's recorded answers.

What each connection does:
- **Threads.** One thread serves all sockets. Each page also has a thread for its calls, because an instance may wait for the page's answers, and the socket thread brings those.
- **Reads** wait up to a second. A page that closes ends them at once. The engine reads at a motion's start and end and not per frame, so the round trips do not slow the animation. In the Walk model it also reads `model.floorPlane` during the motion.
- **Updates** are not waited for.

Deliberate differences from stock:
- Calls into the page wait for its SUBSCRIBE (§3.1).
- Only icons that the page sends as data are used. Icon types 1 and 2 name files on this computer, and a web page has no business with those.
- A page has at most 16 controllers, a message at most 32 MB, and there are at most 128 connections.

**Origins.** Any Origin is accepted and echoed. A page gets nothing but the device's motion and buttons, and only while it says that it has the focus and its browser is in front.

**Certificates** (`src/cert.rs`). `3DxService.exe --set-up-web` (the button in the settings window) makes them, keeps them in `%LOCALAPPDATA%\Tidy3DMouse\web`, and adds the CA to the current user's Root store; Windows asks first. `--remove-web` undoes both.
- The CA is limited to 127.51.68.120 by a critical name constraint.
- Its private key is never written to disk and is gone once it has signed the one server certificate, so nobody can sign another.
- They last five years.
- Nothing is written to Firefox's own database. Firefox and its relatives take the user's trusted CAs from Windows if `security.enterprise_roots.enabled` is on, but only when they start, so a browser that was open during that must be restarted. Seen with Waterfox 153.9.0, where Onshape then worked without any other setting (owner-tested live, 2026-12-22).

Error replies use the stock bridge's URIs (`wamp.error.*`, `com.3dconnexion.wamp.error.unknown_connexion`: `N`, strings). [unknown] Which one stock uses when.

**Where it runs** (`src/host.rs`). In Tidy3DMouse's server, `rmservice`, on threads of its own; there is no separate program (owner's decision, 2026-12-22). It listens as soon as there is a certificate, and stops when that goes. An error or a panic in it ends only the bridge, which tries again after 30 seconds; applications do not notice. The server starts with Windows, so a browser finds the bridge. Checked on the dev machine: it listens on both ports next to the SpaceWare, Magellan and SolidCraft sides, and `--quit` ends all of it. Not yet tried live with Onshape in this form.

On Linux the same bridge runs in `tidy3dmouse-session` ([spnav.md](spnav.md) §5). `--set-up-web` puts the authority into the databases of the user's browsers with NSS' `certutil` (`bins/nlserver/src/trust/linux.rs`). Onshape only looks for a 3D mouse where the browser says that it runs on Windows or a Mac, so the bridge serves a user script at `https://127.51.68.120:8181/tidy3dmouse.user.js` that says so to Onshape's pages, after how the project spacenav-ws gets around it [not tried with Onshape].
