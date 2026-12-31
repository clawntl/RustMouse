// Frida capture of the stock SolidWorks add-in at work, for the Tidy3DMouse
// oracle (docs/PLAN.md §3.2, docs/spec/solidworks.md). Dev-machine tool only:
// never shipped, never loaded by Tidy3DMouse.
//
// Attach to SLDWORKS.EXE while it has TDxSW64.dll 3.8.0.21825 loaded (SHA-256
// 653dd997f464d7a98afc84f4144b6b4e124a6e2507955f3aa92325483a949e3d, 3DxWare
// 10.9.14). The RVAs below belong to that file; the script refuses others by
// their size in memory and the first bytes of the hooked functions.
//
// It only reads. It hooks four functions of the add-in, and around each
// movement asks SolidWorks for the view, with the calls the add-in itself
// makes, on the same thread. No document names, paths or texts are recorded.
//
// One line per observation, appended to TRACE_PATH every 250 ms (or sent as
// messages when no path is set). Lists are comma-separated doubles, "-" is
// "not available":
//   start   t= base= options=<name:value,...>
//   options t= <name:value,...>                 when one changes
//   motion  t= doc=<1 part|2 assembly|3 drawing> in=<6 i16> persp=<0|1>
//           scale=<before>/<after> trans=<3>/<3> orient=<16>/<16>
//           pivot=<3> fixed=<point>,<axis> axis=<3>
//           [comp=<16>/<16> centre=<3>]          while a part is dragged
//   pivot   t= found=<0|1> at=<3>                the automatic pivot's search
//   command t= id=<text>                         a command from the driver
//   v3dcmd  t= code=<n> scale=.. trans=.. orient=..   a view key

const TRACE_PATH = "%TRACE_PATH%";

// Functions of the add-in, their first bytes, and the DLL's SizeOfImage.
const RVA = { motion: 0x43430, pivot: 0x552e0, command: 0x32b10, v3dcmd: 0x32eb0 };
const FIRST = {
  motion: "488bc44889581848", pivot: "488bc45553565741",
  command: "405356574883ec30", v3dcmd: "40534883ec208d42",
};
const IMAGE_SIZE = 0x296000;
// Offsets in its objects.
const OBJ = { data: 0x88, app: 0x90, component: 0x50, centre: 0x68 };
const DATA_PIVOT = 0x88;
const OPTIONS = {
  autoPivot: 0xb0, pivotVisibility: 0xb4, keepInView: 0xb8, change: 0xbc,
  zoomToCursor: 0xc0, scaleConstant: 0xc4, moveDrawingViews: 0xc8,
  stopPartDetach: 0xcc, partMoving: 0xd0, scrollTreeViews: 0xd8,
  checkCollision: 0xdc, moreAccurate: 0xe0, stopOnCollision: 0xe4,
  hearClashes: 0xe8, smartMates: 0xec, subPartMoveAlongZ: 0xf0,
  disableHighlight: 0xf4,
};
// Vtable offsets of SolidWorks' interfaces (sldworks.tlb).
const VT = {
  release: 0x10,
  app: { activeDoc: 0x528 },
  doc: { activeView: 0x58, type: 0x2e0 },
  view: { perspective: 0xd0, orientation: 0x118, translation: 0x128, scale: 0x208 },
  component: { xform: 0x58 },
};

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

// Calls method `offset` of a COM object with one out argument.
const methods = {};
function call(object, offset, out) {
  const target = object.readPointer().add(offset).readPointer();
  const key = target.toString();
  if (!(key in methods)) methods[key] = new NativeFunction(target, "int", ["pointer", "pointer"]);
  return methods[key](object, out);
}
const releases = {};
function release(object) {
  const target = object.readPointer().add(VT.release).readPointer();
  const key = target.toString();
  if (!(key in releases)) releases[key] = new NativeFunction(target, "uint32", ["pointer"]);
  releases[key](object);
}
function getObject(object, offset) {
  const out = Memory.alloc(8);
  if (call(object, offset, out) < 0) return ptr(0);
  return out.readPointer();
}
function hex(p, n) {
  let s = "";
  for (let i = 0; i < n; i++) s += p.add(i).readU8().toString(16).padStart(2, "0");
  return s;
}
function doubles(p, n) {
  const values = [];
  for (let i = 0; i < n; i++) values.push(p.add(8 * i).readDouble());
  return values.join(",");
}
// Room for more numbers than any of the calls writes.
function getDoubles(object, offset, n) {
  const out = Memory.alloc(8 * 32);
  return call(object, offset, out) < 0 ? "-" : doubles(out, n);
}

function snapshot(app) {
  const none = { doc: 0, persp: "-", scale: "-", trans: "-", orient: "-" };
  const doc = getObject(app, VT.app.activeDoc);
  if (doc.isNull()) return none;
  try {
    const out = Memory.alloc(8);
    if (call(doc, VT.doc.type, out) < 0) return none;
    none.doc = out.readS32();
    const view = getObject(doc, VT.doc.activeView);
    if (view.isNull()) return none;
    try {
      const persp = call(view, VT.view.perspective, out) < 0 ? "-" : out.readS16() ? 1 : 0;
      return {
        doc: none.doc,
        persp: persp,
        scale: getDoubles(view, VT.view.scale, 1),
        trans: getDoubles(view, VT.view.translation, 3),
        orient: getDoubles(view, VT.view.orientation, 16),
      };
    } finally {
      release(view);
    }
  } finally {
    release(doc);
  }
}

function options(data) {
  return Object.keys(OPTIONS).map((k) => k + ":" + data.add(OPTIONS[k]).readS32()).join(",");
}

function component(self) {
  const part = self.add(OBJ.component).readPointer();
  return part.isNull() ? "-" : getDoubles(part, VT.component.xform, 16);
}

let app = ptr(0);
let lastOptions = "";

function guard(what, f) {
  try {
    f();
  } catch (e) {
    emit("error", "in=" + what + " " + e.message);
  }
}

function hook(module) {
  const base = module.base;
  for (const name in RVA) {
    const first = module.size === IMAGE_SIZE ? hex(base.add(RVA[name]), 8) : "";
    if (first !== FIRST[name]) {
      emit("error", "in=start not the known TDxSW64.dll (" + name + ")");
      flush();
      return;
    }
  }
  emit("start", "base=" + base + " size=" + module.size);

  Interceptor.attach(base.add(RVA.motion), {
    onEnter(args) {
      this.ok = false;
      guard("motion", () => {
        this.self = args[0];
        this.data = args[0].add(OBJ.data).readPointer();
        app = args[0].add(OBJ.app).readPointer();
        if (this.data.isNull() || app.isNull()) return;
        const now = options(this.data);
        if (now !== lastOptions) {
          lastOptions = now;
          emit("options", now);
        }
        this.input = [0, 1, 2, 3, 4, 5].map((i) => args[1].add(2 * i).readS16()).join(",");
        this.comp = component(args[0]);
        this.before = snapshot(app);
        this.ok = true;
      });
    },
    onLeave() {
      if (!this.ok) return;
      guard("motion", () => {
        const a = this.before;
        const b = snapshot(app);
        const p = this.data.add(DATA_PIVOT).readPointer();
        let pivot = "pivot=-";
        if (!p.isNull()) {
          const point = p.add(0x10).readS32();
          const axis = p.add(0x14).readS32();
          const auto = !point && !axis && this.data.add(OPTIONS.autoPivot).readS32();
          pivot = "pivot=" + doubles(p.add(auto ? 0x50 : 0x20), 3) +
            " fixed=" + point + "," + axis + " axis=" + doubles(p.add(0x38), 3);
        }
        let line = "doc=" + a.doc + " in=" + this.input + " persp=" + a.persp +
          " scale=" + a.scale + "/" + b.scale + " trans=" + a.trans + "/" + b.trans +
          " orient=" + a.orient + "/" + b.orient + " " + pivot;
        const comp = component(this.self);
        if (comp !== "-" || this.comp !== "-") {
          line += " comp=" + this.comp + "/" + comp +
            " centre=" + doubles(this.self.add(OBJ.centre), 3);
        }
        emit("motion", line);
      });
    },
  });

  Interceptor.attach(base.add(RVA.pivot), {
    onEnter(args) {
      this.out = args[3];
    },
    onLeave(ret) {
      guard("pivot", () => {
        const found = ret.toInt32() & 0xff;
        emit("pivot", "found=" + found + " at=" + (found ? doubles(this.out, 3) : "-"));
      });
    },
  });

  Interceptor.attach(base.add(RVA.command), {
    onEnter(args) {
      guard("command", () => {
        const id = args[1].readPointer().readCString(64);
        // Only identifiers such as APP_1: nothing else is written down.
        emit("command", "id=" + (/^[A-Z]+_-?[0-9]+$/.test(id) ? id : "?"));
      });
    },
  });

  Interceptor.attach(base.add(RVA.v3dcmd), {
    onEnter(args) {
      this.code = args[1].toInt32();
    },
    onLeave() {
      guard("v3dcmd", () => {
        const s = app.isNull() ? null : snapshot(app);
        emit("v3dcmd", "code=" + this.code +
          (s ? " scale=" + s.scale + " trans=" + s.trans + " orient=" + s.orient : ""));
      });
    },
  });
}

const wait = setInterval(() => {
  const module = Process.findModuleByName("TDxSW64.dll");
  if (module === null) return;
  clearInterval(wait);
  guard("start", () => hook(module));
}, 250);
