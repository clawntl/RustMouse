//! A scripted NavLib app, to record what a `TDxNavLib.dll` does.
//!
//! `navprobe <TDxNavLib.dll> <siappdll.dll> <script>` prints every call in
//! both directions, in the format of `tools/oracle/navlibtrace.js`.
//!
//! It is private: a server of its own runs in this process under a name
//! prefix, and the library uses the debug build of *our* siappdll, which
//! `TIDY3DMOUSE_PREFIX` points there. An installed 3DxWare is not involved.
//!
//! Script lines (`#` starts a comment):
//! - `prop <name> <value>`: what the app answers when asked for a property;
//!   `prop <name> none` refuses. Setters change it.
//! - `accessor <name>`: one more property the library may read
//! - `options <n> [mt]`: `nlOptions_t` and `bMultiThreaded` for `create`
//! - `create`, `close`
//! - `write <name> <value>`: `NlWriteValue`
//! - `read <name> <type>`: `NlReadValue`
//! - `motion x y z rx ry rz`: device motion in the SiApp frame
//! - `key <virtual key> <0|1>`
//! - `cmd <V3DCMD> <0|1>`, `app <command id> <0|1>`: action events
//! - `tree`, `images`: `NlWriteValue` of a small command tree and its images
//! - `setting <key> <value>`: another program changes the app's settings file
//! - `files`: print the files siappdll keeps for the app's commands
//! - `frames <n> <ms>`: n times `frame.time`, that many ms apart
//! - `wait <ms>`: pump messages

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    probe::run();
}

#[cfg(windows)]
mod probe {
    use std::collections::BTreeMap;
    use std::ffi::{CStr, CString, c_char, c_void};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, OnceLock};
    use std::thread::ThreadId;
    use std::time::{Duration, Instant};

    use rmservice::device::Input;
    use rmservice::server::Device;
    use rmservice::win::{Options, Service};
    use tidy3dmouse_hid::VirtualKey;
    use tidy3dmouse_spw_proto::event::Event;
    use windows_sys::Win32::Foundation::{HMODULE, MAX_PATH};
    use windows_sys::Win32::System::LibraryLoader::{
        GetModuleFileNameW, GetModuleHandleW, GetProcAddress, LoadLibraryW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, TranslateMessage,
    };

    const NO_DATA: i32 = 0x8004_0078_u32 as i32;

    /// `value_t`.
    #[repr(C, align(8))]
    #[derive(Clone, Copy)]
    struct Value {
        kind: i32,
        data: [u64; 16],
    }

    type Get = unsafe extern "C" fn(u64, *const c_char, *mut Value) -> i32;
    type Set = unsafe extern "C" fn(u64, *const c_char, *const Value) -> i32;

    #[repr(C)]
    struct Accessor {
        name: *const c_char,
        get: Option<Get>,
        set: Option<Set>,
        param: u64,
    }

    #[repr(C)]
    struct CreateOptions {
        size: u32,
        multithreaded: bool,
        options: u32,
    }

    /// What the library may read (`g`) and set (`s`).
    const PROPERTIES: &[(&str, &str)] = &[
        ("motion", "s"),
        ("transaction", "s"),
        ("frame.time", "g"),
        ("frame.timingSource", "g"),
        ("coordinateSystem", "g"),
        ("views.front", "g"),
        ("view.affine", "gs"),
        ("view.constructionPlane", "g"),
        ("view.extents", "gs"),
        ("view.fov", "gs"),
        ("view.frustum", "g"),
        ("view.perspective", "g"),
        ("view.target", "g"),
        ("view.rotatable", "g"),
        ("pointer.position", "g"),
        ("pivot.position", "gs"),
        ("pivot.user", "g"),
        ("pivot.visible", "s"),
        ("hit.lookfrom", "s"),
        ("hit.direction", "s"),
        ("hit.aperture", "s"),
        ("hit.lookat", "g"),
        ("hit.selectionOnly", "s"),
        ("model.extents", "g"),
        ("selection.empty", "g"),
        ("selection.extents", "g"),
        ("selection.affine", "gs"),
        ("commands.activeCommand", "s"),
        ("events.keyPress", "s"),
        ("events.keyRelease", "s"),
        ("settings.changed", "s"),
    ];

    static STATE: Mutex<BTreeMap<String, Value>> = Mutex::new(BTreeMap::new());

    fn doubles(kind: i32) -> usize {
        match kind {
            5 | 6 => 3,
            7 => 16,
            10 => 4,
            11 | 12 => 6,
            _ => 0,
        }
    }

    const NAMES: [&str; 15] = [
        "voidptr",
        "bool",
        "long",
        "float",
        "double",
        "point",
        "vector",
        "matrix",
        "string",
        "actionnodeex",
        "plane",
        "box",
        "frustum",
        "cstr",
        "imagearray",
    ];

    fn show(v: &Value) -> String {
        let name = NAMES.get(v.kind as usize).unwrap_or(&"?");
        let text = match v.kind {
            1 | 2 => (v.data[0] as i32).to_string(),
            3 => f32::from_bits(v.data[0] as u32).to_string(),
            4 => f64::from_bits(v.data[0]).to_string(),
            8 | 13 if v.data[0] != 0 => {
                // SAFETY: the library passes NUL-terminated strings.
                let s = unsafe { CStr::from_ptr(v.data[0] as *const c_char) };
                format!("{:?}", s.to_string_lossy())
            }
            k => v.data[..doubles(k)]
                .iter()
                .map(|&d| f64::from_bits(d).to_string())
                .collect::<Vec<_>>()
                .join(","),
        };
        format!("{name}:{text}")
    }

    fn parse(s: &str) -> Value {
        let (name, text) = s.split_once(':').unwrap_or((s, ""));
        let kind = NAMES.iter().position(|n| *n == name).expect("type") as i32;
        let mut data = [0u64; 16];
        match kind {
            1 | 2 => data[0] = text.parse::<i32>().unwrap_or(0) as u32 as u64,
            3 => data[0] = text.parse::<f32>().unwrap_or(0.0).to_bits().into(),
            4 => data[0] = text.parse::<f64>().unwrap_or(0.0).to_bits(),
            8 | 13 => {
                data[1] = text.len() as u64 + 1;
                data[0] = CString::new(text).unwrap().into_raw() as u64;
            }
            _ => {
                for (d, t) in data
                    .iter_mut()
                    .zip(text.split(',').filter(|t| !t.is_empty()))
                {
                    *d = t.parse::<f64>().expect("number").to_bits();
                }
            }
        }
        Value { kind, data }
    }

    static MAIN: OnceLock<ThreadId> = OnceLock::new();
    /// Whether the script is inside a call to the library.
    static CALLING: AtomicBool = AtomicBool::new(false);

    /// Where a callback runs, for `NAVPROBE_WHERE=1`.
    fn place() -> &'static str {
        if std::env::var_os("NAVPROBE_WHERE").is_none() {
            return "";
        }
        let main = MAIN.get() == Some(&std::thread::current().id());
        match (main, CALLING.load(Ordering::Relaxed)) {
            (true, true) => " [main, in call]",
            (true, false) => " [main, message]",
            (false, true) => " [other, in call]",
            (false, false) => " [other]",
        }
    }

    fn name_of(name: *const c_char) -> String {
        // SAFETY: the library passes the name the accessor was given.
        unsafe { CStr::from_ptr(name) }
            .to_string_lossy()
            .into_owned()
    }

    unsafe extern "C" fn get(_: u64, name: *const c_char, value: *mut Value) -> i32 {
        let name = name_of(name);
        let found = STATE.lock().unwrap().get(&name).copied();
        match found {
            Some(v) => {
                // SAFETY: the library passes a whole `value_t`.
                unsafe { value.write(v) };
                println!("get {name} {}{}", show(&v), place());
                0
            }
            None => {
                println!("get {name} none{}", place());
                NO_DATA
            }
        }
    }

    unsafe extern "C" fn set(_: u64, name: *const c_char, value: *const Value) -> i32 {
        let name = name_of(name);
        // SAFETY: only as much of the union as the type has is meaningful,
        // so only that is read.
        let v = unsafe {
            let kind = (*value).kind;
            let mut v = Value {
                kind,
                data: [0; 16],
            };
            let words = doubles(kind).max(if matches!(kind, 8 | 13) { 2 } else { 1 });
            std::ptr::copy_nonoverlapping(
                (&raw const (*value).data).cast::<u64>(),
                v.data.as_mut_ptr(),
                words,
            );
            v
        };
        println!("set {name} {}{}", show(&v), place());
        if !matches!(v.kind, 8 | 13) && name != "hit.aperture" {
            STATE.lock().unwrap().insert(name, v);
        }
        0
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    fn load(path: &str) -> HMODULE {
        // SAFETY: a DLL the user named.
        let h = unsafe { LoadLibraryW(wide(path).as_ptr()) };
        assert!(!h.is_null(), "cannot load {path}");
        h
    }

    fn find<F: Copy>(dll: HMODULE, name: &CStr) -> F {
        // SAFETY: a loaded module and a NUL-terminated name; every caller
        // names the export's own type, a function pointer.
        unsafe {
            let f = GetProcAddress(dll, name.as_ptr().cast()).expect("export");
            std::mem::transmute_copy(&f)
        }
    }

    fn pump(time: Duration) {
        let end = Instant::now() + time;
        loop {
            let mut msg = MSG::default();
            // SAFETY: `msg` is valid; the messages belong to this thread.
            unsafe {
                while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            if Instant::now() >= end {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// `SiActionNodeEx`.
    #[repr(C)]
    struct Node {
        size: u32,
        kind: i32,
        next: *const Node,
        children: *const Node,
        id: *const c_char,
        label: *const c_char,
        description: *const c_char,
    }

    fn node(
        kind: i32,
        next: *const Node,
        children: *const Node,
        [id, label, description]: [&'static CStr; 3],
    ) -> *const Node {
        Box::leak(Box::new(Node {
            size: size_of::<Node>() as u32,
            kind,
            next,
            children,
            id: id.as_ptr(),
            label: label.as_ptr(),
            description: description.as_ptr(),
        }))
    }

    /// A set "MAIN" with one category of two commands.
    fn tree() -> Value {
        let none = std::ptr::null();
        let b = node(2, none, none, [c"ID_B", c"Second", c"The second"]);
        let a = node(2, b, none, [c"ID_A", c"First", c"The first"]);
        let category = node(1, none, a, [c"CAT", c"Category", c""]);
        let set = node(0, none, category, [c"MAIN", c"Main", c""]);
        let mut data = [0; 16];
        data[0] = set as u64;
        Value { kind: 9, data }
    }

    /// `SiImage` with its file variant.
    #[repr(C)]
    struct Image {
        size: u32,
        kind: i32,
        id: *const c_char,
        file: *const c_char,
        index: usize,
        rest: [u8; 32 - 2 * size_of::<usize>()],
    }

    fn images() -> Value {
        let list = [(c"ID_A", 0), (c"ID_B", 3)].map(|(id, index)| Image {
            size: size_of::<Image>() as u32,
            kind: 1,
            id: id.as_ptr(),
            file: c"icons.dll".as_ptr(),
            index,
            rest: [0; 32 - 2 * size_of::<usize>()],
        });
        let mut data = [0; 16];
        data[0] = Box::leak(Box::new(list)).as_ptr() as u64;
        // `{pointer, size_t}`: on x86 both are in the first 8 bytes.
        if size_of::<usize>() == 8 {
            data[1] = 2;
        } else {
            data[0] |= 2 << 32;
        }
        Value { kind: 14, data }
    }

    fn folder(variable: &str, rest: &str) -> PathBuf {
        let base = std::env::var_os(variable).expect("folder");
        PathBuf::from(base).join("3Dconnexion/3DxWare").join(rest)
    }

    /// Files that were there before this process. Process ids are reused,
    /// so a file with ours may belong to a program that was killed.
    static FOREIGN: OnceLock<Vec<PathBuf>> = OnceLock::new();

    /// This process's files for commands and settings.
    fn files() -> Vec<PathBuf> {
        let foreign = FOREIGN.get().expect("listed at the start");
        ext_files()
            .into_iter()
            .filter(|f| !foreign.contains(f))
            .collect()
    }

    /// The files and their contents, once they stop changing: the library
    /// writes the settings one after another.
    fn settled_files() -> Vec<(PathBuf, String)> {
        let read = || -> Vec<(PathBuf, String)> {
            let text = |f: &PathBuf| std::fs::read_to_string(f).unwrap_or_default();
            files().into_iter().map(|f| (f.clone(), text(&f))).collect()
        };
        let mut last = read();
        for _ in 0..20 {
            pump(Duration::from_millis(250));
            let now = read();
            if now == last {
                break;
            }
            last = now;
        }
        last
    }

    fn ext_files() -> Vec<PathBuf> {
        let dir = folder("LOCALAPPDATA", "Cfg/Ext");
        let own = format!("{}.", std::process::id());
        let mut list: Vec<_> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(&own))
            .map(|e| e.path())
            .collect();
        list.sort();
        list
    }

    fn change_setting(key: &str, value: &str) {
        for f in files() {
            if !f.to_string_lossy().ends_with(".settings.xml") {
                continue;
            }
            let text = std::fs::read_to_string(&f).expect("settings");
            let new = format!("<Setting ID=\"{key}\"><Value>{value}</Value></Setting>");
            let start = text.find(&format!("<Setting ID=\"{key}\">"));
            let end = |i: usize| i + text[i..].find("</Setting>").unwrap() + "</Setting>".len();
            let at = text.find("</AppSettings>").expect("settings end");
            let (i, j) = start.map_or((at, at), |i| (i, end(i)));
            std::fs::write(&f, format!("{}{new}{}", &text[..i], &text[j..])).unwrap();
        }
    }

    pub fn run() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let [navlib, siapp, script] = &args[..] else {
            panic!("usage: navprobe <TDxNavLib.dll> <siappdll.dll> <script>");
        };
        let script = std::fs::read_to_string(script).expect("script");
        FOREIGN.set(ext_files()).unwrap();
        // The stock library keeps each app's settings from run to run, so
        // every run is an app of its own.
        let app = format!("navprobe-{}", std::process::id());
        let kept = folder("APPDATA", "navlib").join(format!("{app}.user.config"));
        let app = CString::new(app).unwrap();

        // The server's side of the session, to stderr.
        if std::env::var_os("NAVPROBE_LOG").is_some() {
            tracing_subscriber::fmt()
                .with_max_level(tracing_subscriber::filter::LevelFilter::TRACE)
                .with_ansi(false)
                .without_time()
                .with_writer(std::io::stderr)
                .init();
        }
        let prefix = format!("navprobe-{}-", std::process::id());
        // SAFETY: no other thread runs yet.
        unsafe { std::env::set_var("TIDY3DMOUSE_PREFIX", &prefix) };
        let (tx, rx) = std::sync::mpsc::channel();
        let server = Options {
            prefix,
            stock_message: true,
            idle_exit: None,
            hid: false,
            foreground: None,
            settings: None,
            bridge: None,
            rpc: None,
        };
        std::thread::spawn(move || {
            let service = Service::new(server).unwrap();
            tx.send(service.sender()).unwrap();
            service.run().unwrap();
        });
        let input = rx.recv().unwrap();
        input.send(Input::Added(Device {
            pid: 0xC62B,
            version: 0x0437,
            name: "SpaceMouse Pro".into(),
            buttons: 15,
            path: "fake".into(),
        }));

        // Loaded first, so that the library's own search for "siappdll"
        // finds this copy.
        let siapp = load(siapp);
        let mut path = [0u16; MAX_PATH as usize];
        // SAFETY: a loaded module and a buffer with its length.
        let found = unsafe {
            GetModuleFileNameW(siapp, path.as_mut_ptr(), MAX_PATH);
            GetModuleHandleW(wide("siappdll").as_ptr())
        };
        assert_eq!(found, siapp, "another siappdll is loaded");
        let navlib = load(navlib);

        type Create = unsafe extern "C" fn(
            *mut u64,
            *const c_char,
            *const Accessor,
            usize,
            *const CreateOptions,
        ) -> i32;
        let create: Create = find(navlib, c"NlCreate");
        let close: unsafe extern "C" fn(u64) -> i32 = find(navlib, c"NlClose");
        let write: Set = find(navlib, c"NlWriteValue");
        let read: Get = find(navlib, c"NlReadValue");
        let grab: unsafe extern "system" fn(*mut c_void, i32) -> i32 = find(siapp, c"SiGrabDevice");

        MAIN.set(std::thread::current().id()).unwrap();
        let mut handle = 0u64;
        let mut multithreaded = false;
        let mut options = 0;
        let mut extra: Vec<String> = Vec::new();
        let mut time = 1000.0f64;
        for line in script.lines() {
            let line = line.split('#').next().unwrap_or_default().trim();
            let words: Vec<&str> = line.split_whitespace().collect();
            let Some(command) = words.first() else {
                continue;
            };
            println!("> {line}");
            let number = |i: usize| words[i].parse::<i32>().expect("number");
            match *command {
                "prop" => {
                    let mut s = STATE.lock().unwrap();
                    if words[2] == "none" {
                        s.remove(words[1]);
                    } else {
                        s.insert(words[1].into(), parse(words[2]));
                    }
                }
                "accessor" => extra.push(words[1].into()),
                "options" => {
                    options = number(1) as u32;
                    multithreaded = words.get(2) == Some(&"mt");
                }
                "create" => {
                    let accessors: Vec<Accessor> = PROPERTIES
                        .iter()
                        .copied()
                        .chain(extra.iter().map(|n| (n.as_str(), "g")))
                        .map(|(name, access): (&str, &str)| Accessor {
                            name: CString::new(name).unwrap().into_raw(),
                            get: access.contains('g').then_some(get as Get),
                            set: access.contains('s').then_some(set as Set),
                            param: 1,
                        })
                        .collect();
                    let o = CreateOptions {
                        size: size_of::<CreateOptions>() as u32,
                        multithreaded,
                        options,
                    };
                    CALLING.store(true, Ordering::Relaxed);
                    // SAFETY: valid arguments; the names are leaked, the
                    // library copies the array.
                    let r = unsafe {
                        create(
                            &mut handle,
                            app.as_ptr(),
                            accessors.as_ptr(),
                            accessors.len(),
                            &o,
                        )
                    };
                    CALLING.store(false, Ordering::Relaxed);
                    println!("= {r:#x}");
                    pump(Duration::from_millis(200));
                    // Our siappdll's handles count up from 0x10. The device
                    // then goes to this process, focused or not.
                    // SAFETY: a wrong handle is only refused.
                    println!("grab {}", unsafe { grab(0x10 as *mut c_void, 1) });
                }
                "close" => {
                    // SAFETY: an open handle.
                    println!("= {:#x}", unsafe { close(handle) });
                }
                "write" => {
                    let name = CString::new(words[1]).unwrap();
                    let value = parse(words[2]);
                    CALLING.store(true, Ordering::Relaxed);
                    // SAFETY: valid name and value.
                    let r = unsafe { write(handle, name.as_ptr(), &value) };
                    CALLING.store(false, Ordering::Relaxed);
                    println!("= {r:#x}");
                }
                "read" => {
                    let name = CString::new(words[1]).unwrap();
                    let mut value = parse(words[2]);
                    // SAFETY: valid name and value.
                    let r = unsafe { read(handle, name.as_ptr(), &mut value) };
                    println!("= {r:#x} {}", show(&value));
                }
                "motion" => {
                    let m: Vec<i16> = words[1..].iter().map(|w| w.parse().unwrap()).collect();
                    // Back to the HID frame (`server::siapp_frame`).
                    let hid = [m[0], -m[2], -m[1], m[3], -m[5], -m[4]];
                    input.send(Input::Motion(hid));
                    pump(Duration::from_millis(100));
                }
                "key" => {
                    let key = VirtualKey::from_u32(number(1) as u32).expect("key");
                    input.send(Input::Button(key, number(2) != 0));
                    pump(Duration::from_millis(100));
                }
                "cmd" | "app" => {
                    let pressed = number(2) != 0;
                    let event = if *command == "cmd" {
                        Event::Cmd {
                            pressed: pressed.into(),
                            function: number(1) as u32,
                        }
                    } else {
                        Event::App {
                            pressed: pressed.into(),
                            action_id: words[1].into(),
                        }
                    };
                    input.send(Input::Event(event));
                    pump(Duration::from_millis(100));
                }
                "frames" => {
                    for _ in 0..number(1) {
                        time += f64::from(number(2));
                        println!("frame {time}");
                        let v = parse(&format!("double:{time}"));
                        CALLING.store(true, Ordering::Relaxed);
                        // SAFETY: valid name and value.
                        let r = unsafe { write(handle, c"frame.time".as_ptr(), &v) };
                        CALLING.store(false, Ordering::Relaxed);
                        if r != 0 {
                            println!("= {r:#x}");
                        }
                        pump(Duration::from_millis(2));
                    }
                }
                "tree" | "images" => {
                    let (name, value) = if *command == "tree" {
                        (c"commands.tree", tree())
                    } else {
                        (c"images", images())
                    };
                    // SAFETY: valid name and value; what it points to is
                    // never freed.
                    let r = unsafe { write(handle, name.as_ptr(), &value) };
                    println!("= {r:#x}");
                }
                "setting" => change_setting(words[1], words[2]),
                "files" => {
                    let pid = std::process::id().to_string();
                    for (f, text) in settled_files() {
                        let name = f.file_name().unwrap().to_string_lossy();
                        let name = name.replace(&pid, "PID");
                        println!(
                            "file {name} {}",
                            text.replace(&pid, "PID").replace("\r\n", "")
                        );
                    }
                }
                "wait" => pump(Duration::from_millis(number(1) as u64)),
                other => panic!("unknown command {other}"),
            }
        }
        if kept.exists() {
            std::fs::remove_file(&kept).expect("own file");
        }
        // The library's threads must not outlive the script.
        std::process::exit(0);
    }
}
