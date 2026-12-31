// Frida capture of a NavLib client talking to the stock TDxNavLib.dll, for
// the Tidy3DMouse oracle (docs/PLAN.md §3.2). Dev-machine tool only: never
// shipped, never loaded by Tidy3DMouse.
//
// Attach to (or spawn) the client process, e.g. KiCad's pcbnew.exe. Hooks the
// exports of TDxNavLib.dll 0.9.26171.3006 (x64, SHA-256
// 5f8361f7358f8efb35e80a33cbc5277e76ff6d1ca2f50507bf5ee75386f35c40,
// 3DxWare 10.9.14), waiting for the DLL if it is not loaded yet, and the
// property accessors the client registers with NlCreate.
//
// Types follow the NavLib SDK header navlib_types.h (as bundled in KiCad's
// thirdparty/3dxware_sdk, (c) 3Dconnexion): value_t is {int32 type; pad;
// union at +8}, accessor_t is {const char* name; fnGet; fnSet; uint64 param}.
//
// One line per observation, buffered and appended to TRACE_PATH every 250 ms
// (or sent as messages when no path is set):
//   create t= ret= nh= app= options=<hex> accessors=<name:g|s|gs,...>
//   close  t= nh= ret=
//   write  t= nh= prop= value=<v> ret=      client → navlib (NlWriteValue)
//   read   t= nh= prop= value=<v> ret=      client → navlib (NlReadValue)
//   get    t= param= prop= value=<v> ret=   navlib → client accessor fnGet
//   set    t= param= prop= value=<v> ret=   navlib → client accessor fnSet
// <v> is <type>:<payload>, e.g. bool:1, long:3, double:1.5, point:x,y,z,
// matrix:16 comma-separated doubles, string:<hex>, or <type>:? when unknown.

const TRACE_PATH = "%TRACE_PATH%";
const MAX_STR = 4096;

const TYPES = [
  "voidptr", "bool", "long", "float", "double", "point", "vector", "matrix",
  "string", "actionnodeex", "plane", "box", "frustum", "cstr", "imagearray",
];
const DOUBLES = { point: 3, vector: 3, matrix: 16, plane: 4, box: 6, frustum: 6 };

const t0 = Date.now();
const file = TRACE_PATH.indexOf("%") === 0 ? null : new File(TRACE_PATH, "ab");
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

function hexBytes(p, n) {
  if (p.isNull() || n <= 0) return "";
  const b = new Uint8Array(p.readByteArray(Math.min(n, MAX_STR)));
  let s = "";
  for (let i = 0; i < b.length; i++) s += (b[i] < 16 ? "0" : "") + b[i].toString(16);
  return s;
}

function fmtValue(v) {
  if (v.isNull()) return "null";
  const code = v.readS32();
  const name = code >= 0 && code < TYPES.length ? TYPES[code] : "type" + code;
  const u = v.add(8);
  try {
    switch (name) {
      case "voidptr":
      case "actionnodeex":
        return name + ":" + u.readPointer();
      case "bool":
        return "bool:" + u.readU32();
      case "long":
        return "long:" + u.readS32();
      case "float":
        return "float:" + u.readFloat();
      case "double":
        return "double:" + u.readDouble();
      case "string":
      case "cstr": {
        const p = u.readPointer();
        const n = u.add(8).readU64().toNumber();
        return name + ":" + n + ":" + hexBytes(p, n);
      }
      case "imagearray":
        return "imagearray:" + u.add(8).readU64();
      default: {
        const n = DOUBLES[name];
        if (n === undefined) return name + ":?";
        const d = [];
        for (let i = 0; i < n; i++) d.push(u.add(8 * i).readDouble());
        return name + ":" + d.join(",");
      }
    }
  } catch (e) {
    return name + ":?";
  }
}

const hookedAccessors = {};
function hookAccessor(fn, kind) {
  const key = kind + fn;
  if (fn.isNull() || hookedAccessors[key]) return;
  hookedAccessors[key] = true;
  Interceptor.attach(fn, {
    onEnter(args) {
      this.param = args[0];
      this.prop = args[1].readCString();
      this.value = args[2];
      if (kind === "set") emit("set", "param=" + this.param + " prop=" + this.prop + " value=" + fmtValue(this.value) + " ret=pending");
    },
    onLeave(ret) {
      if (kind === "get") {
        emit("get", "param=" + this.param + " prop=" + this.prop + " value=" + fmtValue(this.value) + " ret=" + ret.toInt32());
      } else if (ret.toInt32() !== 0) {
        emit("setret", "param=" + this.param + " prop=" + this.prop + " ret=" + ret.toInt32());
      }
    },
  });
}

function install(mod) {
  emit("start", "module=" + mod.name + " base=" + mod.base + " size=" + mod.size);
  const exp = (n) => mod.findExportByName(n);
  Interceptor.attach(exp("NlCreate"), {
    onEnter(args) {
      this.pnh = args[0];
      this.app = args[1].isNull() ? "" : args[1].readCString();
      const acc = args[2];
      const count = args[3].toInt32();
      const opts = args[4];
      const names = [];
      for (let i = 0; i < count; i++) {
        const a = acc.add(32 * i);
        const name = a.readPointer().readCString();
        const get = a.add(8).readPointer();
        const set = a.add(16).readPointer();
        names.push(name + ":" + (get.isNull() ? "" : "g") + (set.isNull() ? "" : "s"));
        hookAccessor(get, "get");
        hookAccessor(set, "set");
      }
      this.names = names.join(",");
      this.opts = opts.isNull() ? "null" : hexBytes(opts, opts.readU32());
    },
    onLeave(ret) {
      emit("create", "ret=" + ret.toInt32() + " nh=" + this.pnh.readU64() + " app=" + JSON.stringify(this.app) + " options=" + this.opts + " accessors=" + this.names);
      flush();
    },
  });
  Interceptor.attach(exp("NlClose"), {
    onEnter(args) {
      this.nh = args[0];
    },
    onLeave(ret) {
      emit("close", "nh=" + this.nh.toString(10) + " ret=" + ret.toInt32());
    },
  });
  for (const [api, kind] of [["NlWriteValue", "write"], ["NlReadValue", "read"]]) {
    Interceptor.attach(exp(api), {
      onEnter(args) {
        this.nh = args[0];
        this.prop = args[1].readCString();
        this.value = args[2];
        if (kind === "write") this.v = fmtValue(this.value);
      },
      onLeave(ret) {
        const v = kind === "write" ? this.v : fmtValue(this.value);
        emit(kind, "nh=" + this.nh.toString(10) + " prop=" + this.prop + " value=" + v + " ret=" + ret.toInt32());
      },
    });
  }
}

const loaded = Process.findModuleByName("TDxNavLib.dll");
if (loaded !== null) {
  install(loaded);
} else {
  // Clients load it on demand (KiCad: LoadLibraryW(L"TDxNavLib")).
  let done = false;
  const k32 = Process.getModuleByName("kernelbase.dll");
  for (const api of ["LoadLibraryW", "LoadLibraryExW"]) {
    Interceptor.attach(k32.findExportByName(api), {
      onLeave() {
        if (done) return;
        const m = Process.findModuleByName("TDxNavLib.dll");
        if (m !== null) {
          done = true;
          install(m);
        }
      },
    });
  }
  emit("note", "waiting for TDxNavLib.dll");
}
