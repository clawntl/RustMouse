//! Calls the app command and settings functions (`SiAppCmd*`, `SiAppCfg*`)
//! of a `siappdll.dll` like an app would, and prints every result and the
//! files it writes for the server. Run it with the stock DLL and with ours
//! against the same server and compare the output.
//!
//! `appprobe <path to siappdll.dll> [syncid=<n>] [bad=<n>]`
//!
//! `bad` makes one call the stock DLL may not survive, and nothing after it.
//!
//! The files are `%LOCALAPPDATA%\3Dconnexion\3DxWare\Cfg\Ext\<process id>.*`;
//! the probe deletes its own.

#[cfg(not(windows))]
fn main() {}

#[cfg(windows)]
fn main() {
    probe::main();
}

#[cfg(windows)]
mod probe {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::ffi::{CStr, CString, c_char, c_void};
    use std::path::PathBuf;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{HMODULE, HWND};
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, RegisterWindowMessageW,
        SetForegroundWindow, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    };

    type H = usize;

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    struct Dll(HMODULE);

    impl Dll {
        fn address(&self, name: &CStr) -> *const c_void {
            // SAFETY: a loaded module and a NUL-terminated name.
            let p = unsafe { GetProcAddress(self.0, name.as_ptr().cast()) };
            p.unwrap_or_else(|| panic!("no export {name:?}")) as *const c_void
        }

        fn error(&self) -> i32 {
            // SAFETY: SpwErrorVal is an exported int.
            unsafe { self.address(c"SpwErrorVal").cast::<i32>().read_volatile() }
        }
    }

    /// Calls an export with the argument types given.
    macro_rules! call {
        ($dll:expr, $name:ident($($v:expr => $t:ty),*) -> $r:ty) => {{
            let name = CStr::from_bytes_with_nul(concat!(stringify!($name), "\0").as_bytes()).unwrap();
            // SAFETY: the signature is the SDK's for this export; pointers
            // are to live buffers large enough for it.
            unsafe {
                let f: unsafe extern "system" fn($($t),*) -> $r =
                    std::mem::transmute($dll.address(name));
                f($($v),*)
            }
        }};
    }

    /// `SiActionNodeEx`.
    #[repr(C)]
    struct NodeEx {
        size: u32,
        kind: i32,
        next: *const NodeEx,
        children: *const NodeEx,
        id: *const c_char,
        label: *const c_char,
        description: *const c_char,
    }

    /// `SiActionNode`, the older one.
    #[repr(C)]
    struct Node {
        next: *const Node,
        children: *const Node,
        id: *const c_char,
        label: *const c_char,
        kind: i32,
    }

    /// `SiImage`: size, type, id, then a union.
    #[repr(C)]
    struct Image {
        size: u32,
        kind: i32,
        id: *const c_char,
        data: [usize; 4],
    }

    /// Strings and nodes live as long as the process.
    fn s(text: &str) -> *const c_char {
        CString::new(text).unwrap().into_raw()
    }

    fn opt(text: &str) -> *const c_char {
        if text == "-" { null() } else { s(text) }
    }

    fn keep<T>(v: T) -> *const T {
        Box::into_raw(Box::new(v))
    }

    /// A chain of nodes: kind, id, label, description, children; `-` is null.
    type Spec<'a> = (i32, &'a str, &'a str, &'a str, *const NodeEx);

    fn chain(nodes: &[Spec]) -> *const NodeEx {
        nodes
            .iter()
            .rev()
            .fold(null(), |next, &(kind, id, label, desc, children)| {
                keep(NodeEx {
                    size: size_of::<NodeEx>() as u32,
                    kind,
                    next,
                    children,
                    id: opt(id),
                    label: opt(label),
                    description: opt(desc),
                })
            })
    }

    fn old(nodes: &[(i32, &str, &str, *const Node)]) -> *const Node {
        nodes
            .iter()
            .rev()
            .fold(null(), |next, &(kind, id, label, children)| {
                keep(Node {
                    next,
                    children,
                    id: opt(id),
                    label: opt(label),
                    kind,
                })
            })
    }

    fn image(kind: i32, id: &str, data: [usize; 4]) -> Image {
        Image {
            size: size_of::<Image>() as u32,
            kind,
            id: opt(id),
            data,
        }
    }

    thread_local! {
        static FILES: RefCell<BTreeMap<String, String>> = const { RefCell::new(BTreeMap::new()) };
    }

    static HANDLE: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "system" fn changed(h: H, data: usize) {
        println!(
            "  handler: same handle {} data {data:#x}",
            HANDLE.load(Ordering::Relaxed) == h
        );
    }

    unsafe extern "system" fn changed2(h: H, data: usize) {
        println!(
            "  handler2: same handle {} data {data:#x}",
            HANDLE.load(Ordering::Relaxed) == h
        );
    }

    fn files() -> Vec<PathBuf> {
        let dir = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap())
            .join(r"3Dconnexion\3DxWare\Cfg\Ext");
        let mine = format!("{}.", std::process::id());
        std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_name().to_string_lossy().starts_with(&mine))
            .map(|e| e.path())
            .collect()
    }

    struct Probe {
        dll: Dll,
        h: H,
        hwnd: HWND,
        note: u32,
    }

    impl Probe {
        /// Runs the message loop, then prints which files changed.
        fn settle(&self) {
            let end = Instant::now() + Duration::from_millis(250);
            let mut event = vec![0u32; 0x501];
            while Instant::now() < end {
                let mut msg = MSG::default();
                // SAFETY: `msg` is valid; the messages are this thread's.
                while unsafe { PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) } != 0 {
                    if msg.message == self.note {
                        println!("  message {:#x}", msg.lParam);
                    }
                    let mut data = [0u8; 24];
                    let d = data.as_mut_ptr();
                    call!(self.dll, SiGetEventWinInit(d => *mut u8, msg.message => u32, msg.wParam => usize, msg.lParam => isize) -> i32);
                    let r = call!(self.dll, SiGetEvent(self.h => H, 0 => i32, d => *mut u8, event.as_mut_ptr() => *mut u32) -> i32);
                    if r == 5 && event[0] == 11 {
                        println!("  event sync {:x?}", &event[3..5]);
                    } else if r == 5 && event[0] > 4 {
                        println!("  event type {:#x}", event[0]);
                    }
                    // SAFETY: a message just retrieved.
                    unsafe { DispatchMessageW(&msg) };
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            let pid = std::process::id().to_string();
            let window = (self.hwnd as usize as u32).to_string();
            let tidy = |t: &str| t.replace(&window, "HWND").replace(&pid, "PID");
            FILES.with_borrow_mut(|old| {
                let mut seen = BTreeMap::new();
                for path in files() {
                    let name = tidy(&path.file_name().unwrap().to_string_lossy());
                    let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
                    seen.insert(name, tidy(&text));
                }
                for name in old.keys().filter(|n| !seen.contains_key(*n)) {
                    println!("  gone {name}");
                }
                for (name, text) in &seen {
                    if old.get(name) != Some(text) {
                        println!("  file {name}: {text:?}");
                    }
                }
                *old = seen;
            });
        }

        fn done(&self, what: &str, r: i32) {
            println!("{what}: {r} error {}", self.dll.error());
            self.settle();
        }

        fn get(&self, key: &str, room: u32) {
            let mut buf = [0x7Eu8; 64];
            let mut len = room;
            let r = call!(self.dll, SiAppCfgGetValue(self.h => H, s(key) => *const c_char, buf.as_mut_ptr() => *mut u8, &mut len => *mut u32) -> i32);
            let end = buf.iter().position(|&b| b == 0x7E).unwrap_or(64);
            println!(
                "get {key:?} ({room}): {r} len {len} {:?} error {}",
                String::from_utf8_lossy(&buf[..end]),
                self.dll.error()
            );
        }

        fn set(&self, key: &str, value: &str) {
            let r = call!(self.dll, SiAppCfgSetValue(self.h => H, s(key) => *const c_char, s(value) => *const c_char) -> i32);
            self.done(&format!("set {key:?} = {value:?}"), r);
        }

        fn write(&self, what: &str, tree: *const NodeEx) {
            let r =
                call!(self.dll, SiAppCmdWriteActions(self.h => H, tree => *const NodeEx) -> i32);
            self.done(what, r);
        }

        fn images(&self, what: &str, images: &[Image]) {
            let r = call!(self.dll, SiAppCmdWriteActionImages(self.h => H, images.as_ptr() => *const Image, images.len() as u32 => u32) -> i32);
            self.done(what, r);
        }

        fn axes(&self) {
            let (mut axes, mut filter) = (0u32, 0u32);
            call!(self.dll, SiSyncGetAxesState(self.h => H, &mut axes => *mut u32) -> i32);
            call!(self.dll, SiSyncGetFilter(self.h => H, 3 => u32, &mut filter => *mut u32) -> i32);
            println!("  axes {axes:#x} dominant {filter}");
        }
    }

    pub fn main() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let path = args
            .first()
            .expect("usage: appprobe <dll> [syncid=<n>] [bad=<n>]");
        let number = |key: &str| {
            args.iter()
                .find_map(|a| a.strip_prefix(key))
                .map(|v| v.parse::<u32>().expect("a number"))
        };
        // SAFETY: loading the DLL the user named is the point.
        let dll = Dll(unsafe { LoadLibraryW(wide(path).as_ptr()) });
        assert!(!dll.0.is_null(), "{}", std::io::Error::last_os_error());
        println!("init {}", call!(dll, SiInitialize() -> i32));
        // SAFETY: a system class; everything else may be null.
        let hwnd = unsafe {
            let w = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("Tidy3DMouse appprobe").as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                100,
                100,
                300,
                100,
                null_mut(),
                null_mut(),
                null_mut(),
                null(),
            );
            SetForegroundWindow(w);
            w
        };
        let mut open = vec![0u8; 0x230];
        let o = open.as_mut_ptr();
        call!(dll, SiOpenWinInitEx(o => *mut u8, hwnd as usize => usize) -> i32);
        let name = wide("Tidy3DMouse probe");
        let h = call!(dll, SiOpenEx(name.as_ptr() => *const u16, u32::MAX => u32, null() => *const u8, 1 => i32, o => *mut u8) -> H);
        assert_ne!(h, 0, "open: error {}", dll.error());
        HANDLE.store(h, Ordering::Relaxed);
        // SAFETY: a NUL-terminated name.
        let note = unsafe { RegisterWindowMessageW(wide("SpacewareMessage00").as_ptr()) };
        let p = Probe { dll, h, hwnd, note };
        let dll = &p.dll;
        p.settle();

        if let Some(n) = number("syncid=") {
            let r = call!(dll, SiSyncSetSyncID(h => H, n => u32) -> i32);
            p.done(&format!("sync id {n}"), r);
        }
        if let Some(n) = number("bad=") {
            let good = chain(&[(0, "S", "Set", "-", null())]);
            let r = match n {
                0 => call!(dll, SiAppCmdWriteActions(h => H, null() => *const NodeEx) -> i32),
                1 => call!(dll, SiAppCmdWriteActionSet(h => H, null() => *const Node) -> i32),
                2 => {
                    call!(dll, SiAppCmdWriteActionImages(h => H, null() => *const Image, 1 => u32) -> i32)
                }
                3 => {
                    call!(dll, SiAppCfgSetValue(h => H, s("k") => *const c_char, null() => *const c_char) -> i32)
                }
                4 => {
                    call!(dll, SiAppCfgSetValue(h => H, null() => *const c_char, s("v") => *const c_char) -> i32)
                }
                5 => {
                    p.images(
                        "no image id",
                        &[image(1, "-", [s("a.png") as usize, 0, 0, 0])],
                    );
                    0
                }
                6 => {
                    p.images("no file name", &[image(1, "I", [0; 4])]);
                    0
                }
                7 => {
                    let mut len = 0u32;
                    p.set("k", "value");
                    let r = call!(dll, SiAppCfgGetValue(h => H, s("k") => *const c_char, null_mut() => *mut u8, &mut len => *mut u32) -> i32);
                    println!("len {len}");
                    r
                }
                8 => {
                    let mut len = 64u32;
                    call!(dll, SiAppCfgGetValue(h => H, null() => *const c_char, null_mut() => *mut u8, &mut len => *mut u32) -> i32)
                }
                9 => {
                    call!(dll, SiAppCfgAddValueChangedHandler(h => H, null() => *const u8, 0 => usize) -> i32)
                }
                10 => {
                    call!(dll, SiAppCfgRemoveValueChangedHandler(h => H, null() => *const u8) -> i32)
                }
                11 => {
                    p.images("no kind", &[image(0, "I", [0; 4])]);
                    0
                }
                12 => {
                    p.images("no font", &[image(4, "I", [0; 4])]);
                    0
                }
                13 => {
                    p.images("no data", &[image(3, "I", [0, 4, 0, 0])]);
                    0
                }
                14 => {
                    p.images(
                        "resource without id",
                        &[image(2, "I", [s("a.dll") as usize, 0, 10, 0])],
                    );
                    0
                }
                _ => {
                    p.write("good", good);
                    0
                }
            };
            p.done(&format!("bad {n}"), r);
            finish(&p);
            return;
        }

        // A handle that is not open.
        let bad = 0x1234usize;
        let k = s("ActionSet");
        println!(
            "bad handle: {} {} {} {} {}",
            call!(dll, SiAppCmdWriteActions(bad => H, null() => *const NodeEx) -> i32),
            call!(dll, SiAppCmdActivateActionSet(bad => H, k => *const c_char) -> i32),
            call!(dll, SiAppCfgSetValue(bad => H, k => *const c_char, k => *const c_char) -> i32),
            call!(dll, SiAppCfgRemoveValueChangedHandler(bad => H, changed as *const c_void => *const c_void) -> i32),
            dll.error()
        );

        // Nothing written yet.
        for key in [
            "ActionSet",
            "3DxDominant",
            "3DxRotation",
            "3DxPanZoom",
            "none",
        ] {
            p.get(key, 64);
        }
        p.settle();
        println!(
            "null set {}",
            call!(dll, SiAppCmdActivateActionSet(h => H, null() => *const c_char) -> i32)
        );

        // Settings.
        p.set("Color", "red");
        p.set("Color", "red");
        p.set("Color", "blue");
        p.set("Size<&>\"'", " a <b> & \"c\" 'd'\n\u{e9} ");
        p.set("Empty", "");
        p.set("a.b", "dots");
        for (key, room) in [
            ("Color", 64),
            ("Color", 5),
            ("Color", 4),
            ("Color", 0),
            ("Size<&>\"'", 64),
            ("Empty", 64),
            ("a.b", 64),
            ("color", 64),
            ("3DxDominant", 5),
        ] {
            p.get(key, room);
        }

        // Handlers.
        let f = changed as *const c_void;
        let g = changed2 as *const c_void;
        for (what, func, data) in [
            ("add", f, 7usize),
            ("add again", f, 8),
            ("add second", g, 9),
        ] {
            let r = call!(dll, SiAppCfgAddValueChangedHandler(h => H, func => *const c_void, data => usize) -> i32);
            p.done(what, r);
        }
        p.set("Color", "green");
        p.set("Color", "green");
        p.set("3DxRotation", "false");
        p.axes();
        p.get("3DxRotation", 64);
        p.set("3DxRotation", "no");
        p.axes();
        p.set("3DxPanZoom", "false");
        p.axes();
        p.set("3DxPanZoom", "true");
        p.set("3DxDominant", "true");
        p.axes();
        p.get("3DxDominant", 64);
        p.set("3DxDominant", "false");
        p.axes();
        println!(
            "axes by sync {}",
            call!(dll, SiSyncSetAxesState(h => H, 7 => u32) -> i32)
        );
        p.settle();
        p.get("3DxRotation", 64);
        println!(
            "axes by sync {}",
            call!(dll, SiSyncSetAxesState(h => H, 0x3F => u32) -> i32)
        );
        p.settle();
        let r = call!(dll, SiAppCfgRemoveValueChangedHandler(h => H, g => *const c_void) -> i32);
        p.done("remove second", r);
        let r = call!(dll, SiAppCfgRemoveValueChangedHandler(h => H, g => *const c_void) -> i32);
        p.done("remove second again", r);
        p.set("Color", "black");

        // Commands.
        let actions = chain(&[
            (2, "ID_OPEN", "Open", "Opens a file", null()),
            (2, "ID_NONE", "-", "-", null()),
            (2, "-", "No id", "x", null()),
            (2, "ID_&", "A & <B>", "", null()),
        ]);
        let sub = chain(&[(2, "ID_SUB", "Sub", "-", null())]);
        let menus = chain(&[
            (1, "FILE", "File", "File menu", actions),
            (
                1,
                "EDIT",
                "-",
                "-",
                chain(&[(1, "INNER", "Inner", "-", sub)]),
            ),
            (1, "-", "No id", "-", sub),
            (1, "BARE", "Bare", "-", null()),
            (2, "ID_TOP", "Top", "-", null()),
        ]);
        p.write(
            "actions",
            chain(&[(0, "MAIN", "Main", "The main set", menus)]),
        );
        let r = call!(dll, SiAppCmdActivateActionSet(h => H, s("MAIN") => *const c_char) -> i32);
        p.done("activate", r);
        let r = call!(dll, SiAppCmdActivateActionSet(h => H, s("MAIN") => *const c_char) -> i32);
        p.done("activate again", r);
        p.write(
            "second set",
            chain(&[
                (0, "OTHER", "-", "-", sub),
                (0, "THIRD", "Third", "-", null()),
            ]),
        );
        p.write(
            "same set, new category",
            chain(&[(
                0,
                "MAIN",
                "Renamed",
                "New text",
                chain(&[(1, "VIEW", "View", "-", sub)]),
            )]),
        );
        let more = chain(&[
            (2, "ID_OPEN", "Open…", "-", null()),
            (2, "ID_SAVE", "Save", "Saves", null()),
        ]);
        p.write(
            "same category, more",
            chain(&[(
                0,
                "MAIN",
                "-",
                "-",
                chain(&[(1, "FILE", "File 2", "-", more)]),
            )]),
        );
        p.write("no id", chain(&[(0, "-", "x", "-", null())]));
        p.write("category at the top", menus);
        let mut wrong = chain(&[(0, "SIZE", "Size", "-", null())]).cast_mut();
        // SAFETY: a node made above, which nothing else uses.
        unsafe { (*wrong).size = 0x20 };
        p.write("wrong size", wrong);
        wrong = chain(&[
            (0, "FIRST", "First", "-", null()),
            (1, "CAT", "Cat", "-", sub),
        ])
        .cast_mut();
        p.write("category second", wrong);
        let old_menu = old(&[
            (
                1,
                "OLD",
                "Old menu",
                old(&[(2, "OLD_1", "One", null()), (2, "OLD_2", "-", null())]),
            ),
            (2, "OLD_TOP", "Top", null()),
        ]);
        let tree = old(&[(0, "OLDSET", "Old set", old_menu)]);
        let r = call!(dll, SiAppCmdWriteActionSet(h => H, tree => *const Node) -> i32);
        p.done("old tree", r);

        // Images.
        let png = [0x89u8, b'P', b'N', b'G', 13, 10, 26, 10, 1, 2, 3];
        let long: Vec<u8> = (0..=255).collect();
        let glyph = wide("\u{e700}");
        let list = [
            image(1, "ID_OPEN", [s(r"C:\icons\open.png") as usize, 0, 0, 0]),
            image(1, "ID_2", [s("many.ico") as usize, 3, 0, 0]),
            image(2, "ID_3", [s("app.dll") as usize, 101, 10, 0]),
            image(
                2,
                "ID_4",
                [
                    s("app.dll") as usize,
                    s("NAME") as usize,
                    s("PNG") as usize,
                    2,
                ],
            ),
            image(3, "ID_5", [png.as_ptr() as usize, png.len(), 0, 0]),
            image(3, "ID_6", [long.as_ptr() as usize, long.len(), 1, 0]),
            image(
                4,
                "ID_7",
                [
                    s("Segoe MDL2 Assets") as usize,
                    glyph.as_ptr() as usize,
                    0,
                    0,
                ],
            ),
        ];
        p.images("one image", &list[..1]);
        p.images("all images", &list);
        p.images("fewer images", &list[4..5]);
        p.images("no images", &[]);

        // A new id for the files.
        let r = call!(dll, SiSyncSetSyncID(h => H, 4242 => u32) -> i32);
        p.done("new sync id", r);
        p.set("Color", "white");
        p.get("ActionSet", 64);
        finish(&p);
    }

    fn finish(p: &Probe) {
        println!("close {}", call!(p.dll, SiClose(p.h => H) -> i32));
        p.settle();
        println!("get after close:");
        p.get("ActionSet", 64);
        call!(p.dll, SiTerminate() -> ());
        p.settle();
        println!("files left {}", files().len());
        for f in files() {
            let _ = std::fs::remove_file(f);
        }
    }
}
