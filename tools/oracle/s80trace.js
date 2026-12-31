// Frida capture of the stock SpaceWare IPC server, for the Tidy3DMouse oracle
// (docs/PLAN.md §3.2). Dev-machine tool only: never shipped, never loaded by
// Tidy3DMouse.
//
// Attach to 3DxService.exe after it has loaded UdTrans\s80trans.dll.
// Addresses are RVAs in s80trans.dll 3.10.26171.3006, SHA-256
// 056e9d6e60f48302e1d95804b39f95df285a6e22c4ba0d96415ebb7248e93f72
// (3DxWare 10.9.14); see docs/spec/spaceware-ipc.md §2 and §6.
//
// Each observation is one line, appended to TRACE_PATH and also sent as a
// Frida message:
//   req  t=<ms> tid=<n> cmd=<hex> wants=<0|1> len=<n> data=<hex>
//   rep  t=<ms> tid=<n> status=<i32> len=<n> data=<hex>
//   evt  t=<ms> tid=<n> map=<n> seq=<n> kind=<hex> len=<n> data=<hex>
//   post t=<ms> tid=<n> hwnd=<hex> msg=<hex> wparam=<hex> lparam=<hex> ok=<0|1>
// Payloads longer than MAX_DUMP bytes are cut; len is always the full length.

const TRACE_PATH = "%TRACE_PATH%";
const MAX_DUMP = 8192;

const RVA = {
  dispatch: 0x8930, // FUN_180008930: request dispatcher
  reply: 0x2100, // FUN_180002100(len or negative status)
  sendEvent: 0x2190, // FUN_180002190(conn, kind, data, len)
  pCmd: 0x44970, // int* -> header +0x08
  pWants: 0x44978, // int* -> header +0x0C
  pLen: 0x44980, // int* -> header +0x10
  pData: 0x44988, // u8*  -> header +0x14
};

const mod = Process.getModuleByName("s80trans.dll");
const base = mod.base;
const end = base.add(mod.size);
const t0 = Date.now();
const file = TRACE_PATH.indexOf("%") === 0 ? null : new File(TRACE_PATH, "ab");

function hex(ptr, len) {
  if (len <= 0 || ptr.isNull()) return "";
  const n = Math.min(len, MAX_DUMP);
  const bytes = new Uint8Array(ptr.readByteArray(n));
  let s = "";
  for (let i = 0; i < bytes.length; i++) s += (bytes[i] < 16 ? "0" : "") + bytes[i].toString(16);
  return s;
}

function g(rva) {
  return base.add(rva).readPointer();
}

function emit(kind, fields) {
  const line = kind + " t=" + (Date.now() - t0) + " tid=" + Process.getCurrentThreadId() + " " + fields;
  if (file !== null) {
    file.write(line + "\n");
    file.flush();
  }
  send(line);
}

Interceptor.attach(base.add(RVA.dispatch), {
  onEnter() {
    const cmd = g(RVA.pCmd).readS32();
    const wants = g(RVA.pWants).readS32();
    const len = g(RVA.pLen).readS32();
    emit("req", "cmd=0x" + cmd.toString(16) + " wants=" + wants + " len=" + len +
      " data=" + hex(g(RVA.pData), len));
  },
});

Interceptor.attach(base.add(RVA.reply), {
  onEnter(args) {
    const v = args[0].toInt32();
    const len = v < 0 ? 0 : v;
    emit("rep", "status=" + (v < 0 ? v : 1) + " len=" + len + " data=" + hex(g(RVA.pData), len));
  },
});

Interceptor.attach(base.add(RVA.sendEvent), {
  onEnter(args) {
    const conn = args[0];
    const kind = args[1].toUInt32();
    const len = args[3].toUInt32() & 0xffff;
    // conn+8: mapNum (byte); conn+0x40: u16 sequence counter
    emit("evt", "map=" + conn.add(8).readU8() + " seq=" + conn.add(0x40).readU16() +
      " kind=0x" + kind.toString(16) + " len=" + len + " data=" + hex(args[2], len));
  },
});

const postMessage = Process.getModuleByName("user32.dll").getExportByName("PostMessageW");
Interceptor.attach(postMessage, {
  onEnter(args) {
    const ra = this.returnAddress;
    this.ours = ra.compare(base) >= 0 && ra.compare(end) < 0;
    if (this.ours) {
      this.f = "hwnd=" + args[0] + " msg=" + args[1] + " wparam=" + args[2] + " lparam=" + args[3];
    }
  },
  onLeave(ret) {
    if (this.ours) emit("post", this.f + " ok=" + (ret.toInt32() !== 0 ? 1 : 0));
  },
});

emit("start", "module=" + mod.path + " base=" + base + " size=" + mod.size);
