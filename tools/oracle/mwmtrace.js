// Frida capture of the stock Magellan window-message transport, for the
// Tidy3DMouse oracle (docs/PLAN.md §3.2). Dev-machine tool only: never shipped,
// never loaded by Tidy3DMouse.
//
// Attach to 3DxService.exe after it has loaded UdTrans\mwmtrans.dll.
// Addresses are RVAs in mwmtrans.dll 2.8.26171.3006, SHA-256
// c3e6c7e363cfa89acecf7dddaef2de806d5f19b563026e0a7b189cc26f744018
// (3DxWare 10.9.14); see docs/spec/magellan.md.
//
// One line per observation, appended to TRACE_PATH and sent as a message:
//   msgs t=<ms> hidden=<hwnd> command=<id> motion=<id> press=<id> release=<id>
//        sync_cmd=<id> sync_get=<id> sync_set=<id> v3dcmd=<id>
//   in   t=<ms> msg=<hex> wparam=<hex> lparam=<hex> [copy_data=<hex> data=<hex>]
//   out  t=<ms> api=<post|send> hwnd=<hex> msg=<hex> wparam=<hex> lparam=<hex> ok=<0|1>
//        [copy_data=<hex> data=<hex>]
// "in" is a message the hidden "Magellan 3D Controller" window received from
// an app; "out" is a message mwmtrans posted or sent to an app.

const TRACE_PATH = "%TRACE_PATH%";
const MAX_DUMP = 8192;

const RVA = {
  wndProc: 0x82f0, // FUN_1800082f0: hidden window procedure
  hidden: 0x441e0, // HWND of the hidden window
  command: 0x441d8, // registered message ids (UINT)
  motion: 0x44038,
  press: 0x43efc,
  release: 0x43ef8,
  syncCmd: 0x441e8,
  syncGet: 0x4403c,
  syncSet: 0x441dc,
  v3dcmd: 0x4414c,
};
const WM_COPYDATA = 0x4a;

const mod = Process.getModuleByName("mwmtrans.dll");
const base = mod.base;
const end = base.add(mod.size);
const t0 = Date.now();
const file = TRACE_PATH.indexOf("%") === 0 ? null : new File(TRACE_PATH, "ab");

function hex(ptr, len) {
  if (len <= 0 || ptr.isNull()) return "";
  const bytes = new Uint8Array(ptr.readByteArray(Math.min(len, MAX_DUMP)));
  let s = "";
  for (let i = 0; i < bytes.length; i++) s += (bytes[i] < 16 ? "0" : "") + bytes[i].toString(16);
  return s;
}

function emit(kind, fields) {
  const line = kind + " t=" + (Date.now() - t0) + " " + fields;
  if (file !== null) {
    file.write(line + "\n");
    file.flush();
  }
  send(line);
}

// COPYDATASTRUCT { ULONG_PTR dwData; DWORD cbData; PVOID lpData; }
function copyData(lparam) {
  const cds = ptr(lparam);
  const len = cds.add(8).readU32();
  return " copy_data=" + cds.readPointer() + " data=" + hex(cds.add(16).readPointer(), len);
}

const ids = {};
for (const k of ["command", "motion", "press", "release", "syncCmd", "syncGet", "syncSet", "v3dcmd"]) {
  ids[k] = base.add(RVA[k]).readU32();
}
const ours = new Set(Object.values(ids));
ours.add(WM_COPYDATA);

emit("msgs", "hidden=" + base.add(RVA.hidden).readPointer() + " command=0x" + ids.command.toString(16) +
  " motion=0x" + ids.motion.toString(16) + " press=0x" + ids.press.toString(16) +
  " release=0x" + ids.release.toString(16) + " sync_cmd=0x" + ids.syncCmd.toString(16) +
  " sync_get=0x" + ids.syncGet.toString(16) + " sync_set=0x" + ids.syncSet.toString(16) +
  " v3dcmd=0x" + ids.v3dcmd.toString(16));

Interceptor.attach(base.add(RVA.wndProc), {
  onEnter(args) {
    const msg = args[1].toUInt32();
    if (!ours.has(msg)) return;
    let f = "msg=0x" + msg.toString(16) + " wparam=" + args[2] + " lparam=" + args[3];
    if (msg === WM_COPYDATA) f += copyData(args[3]);
    emit("in", f);
  },
});

function hookOut(name, api) {
  const fn = Process.getModuleByName("user32.dll").getExportByName(name);
  Interceptor.attach(fn, {
    onEnter(args) {
      const ra = this.returnAddress;
      this.mine = ra.compare(base) >= 0 && ra.compare(end) < 0;
      if (!this.mine) return;
      const msg = args[1].toUInt32();
      this.f = "api=" + api + " hwnd=" + args[0] + " msg=0x" + msg.toString(16) + " wparam=" + args[2] +
        " lparam=" + args[3];
      if (msg === WM_COPYDATA) this.f += copyData(args[3]);
    },
    onLeave(ret) {
      if (!this.mine) return;
      // ok goes before the optional copy_data fields so every line ends in data
      const i = this.f.indexOf(" copy_data=");
      const ok = " ok=" + (ret.toInt32() !== 0 ? 1 : 0);
      emit("out", i < 0 ? this.f + ok : this.f.slice(0, i) + ok + this.f.slice(i));
    },
  });
}
hookOut("PostMessageW", "post");
hookOut("SendMessageW", "send");
