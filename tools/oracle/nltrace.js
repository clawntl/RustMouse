// Frida capture of the stock browser bridge, for the Tidy3DMouse oracle
// (docs/PLAN.md §3.2). Dev-machine tool only: never shipped, never loaded
// by Tidy3DMouse.
//
// Attach to the x86 3DxNLServer.exe (3DxNLServer 1.5.25282.21893, SHA-256
// a771eb6633c5b271661b7cd1efe80ce8e01b5482bd933ea8aac8d2aabc8b7493). It
// serves HTTPS/WSS with Boost.Beast over OpenSSL 3 (libssl-3.dll), so the
// plaintext of every TLS connection passes through SSL_read / SSL_write:
// HTTP requests and responses, then raw WebSocket frames (client frames
// masked) carrying WAMP v1 JSON (subprotocol "wamp"); see
// docs/spec/nlproxy.md.
//
// One line per observation, appended to TRACE_PATH (or sent as messages
// when no path is set):
//   ssl  t=<ms> conn=<SSL*> dir=<in|out> len=<n> data=<hex>
//   tls  t=<ms> conn=<SSL*> event=<accept|free>
// "in" is bytes NLServer read from the browser, "out" bytes it wrote.

const TRACE_PATH = "%TRACE_PATH%";
const MAX_DUMP = 65536;

const t0 = Date.now();
const file = TRACE_PATH.indexOf("%") === 0 ? null : new File(TRACE_PATH, "ab");

function hex(ptr, len) {
  if (len <= 0 || ptr.isNull()) return "";
  const bytes = new Uint8Array(ptr.readByteArray(Math.min(len, MAX_DUMP)));
  let s = "";
  for (let i = 0; i < bytes.length; i++) s += (bytes[i] < 16 ? "0" : "") + bytes[i].toString(16);
  return s;
}

// Lines are buffered and written every 250 ms, never on the hooked thread:
// Onshape runs navigation as a synchronous request/response loop per frame,
// and a per-call write + flush + send() made it visibly lag (2026-12-09).
let pending = [];
function emit(kind, fields) {
  pending.push(kind + " t=" + (Date.now() - t0) + " " + fields);
}
function flush() {
  if (pending.length === 0) return;
  const chunk = pending.join("\n") + "\n";
  pending = [];
  if (file !== null) {
    file.write(chunk);
    file.flush();
  } else {
    send(chunk);
  }
}
setInterval(flush, 250);

const ssl = Process.getModuleByName("libssl-3.dll");

function hook(name, cb) {
  const p = ssl.findExportByName(name);
  if (p === null) {
    emit("note", "missing=" + name);
    return;
  }
  Interceptor.attach(p, cb);
}

// int SSL_read(SSL *s, void *buf, int num); returns bytes read
hook("SSL_read", {
  onEnter(args) {
    this.s = args[0];
    this.buf = args[1];
  },
  onLeave(ret) {
    const n = ret.toInt32();
    if (n > 0) emit("ssl", "conn=" + this.s + " dir=in len=" + n + " data=" + hex(this.buf, n));
  },
});

// int SSL_read_ex(SSL *s, void *buf, size_t num, size_t *readbytes); returns 1 on success
hook("SSL_read_ex", {
  onEnter(args) {
    this.s = args[0];
    this.buf = args[1];
    this.out = args[3];
  },
  onLeave(ret) {
    if (ret.toInt32() !== 1) return;
    const n = this.out.readU32();
    if (n > 0) emit("ssl", "conn=" + this.s + " dir=in len=" + n + " data=" + hex(this.buf, n));
  },
});

// int SSL_write(SSL *s, const void *buf, int num)
hook("SSL_write", {
  onEnter(args) {
    const n = args[2].toInt32();
    if (n > 0) emit("ssl", "conn=" + args[0] + " dir=out len=" + n + " data=" + hex(args[1], n));
  },
});

// int SSL_write_ex(SSL *s, const void *buf, size_t num, size_t *written)
hook("SSL_write_ex", {
  onEnter(args) {
    const n = args[2].toUInt32();
    if (n > 0) emit("ssl", "conn=" + args[0] + " dir=out len=" + n + " data=" + hex(args[1], n));
  },
});

hook("SSL_free", {
  onEnter(args) {
    emit("tls", "conn=" + args[0] + " event=free");
  },
});

emit("start", "module=" + ssl.path + " base=" + ssl.base);
