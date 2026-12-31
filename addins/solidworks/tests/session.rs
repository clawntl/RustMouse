//! The built DLL in something like SolidWorks: objects with the members it
//! uses, a fake device on Tidy3DMouse's server, and our siappdll. The program is
//! run from a file named `SLDWORKS.EXE`, as the server tells applications by
//! that.
#![cfg(windows)]

use std::process::Command;

use tidy3dmouse_dllexports::built_file;

const INNER: &str = "TIDY3DMOUSE_TEST_SOLIDWORKS";

#[test]
fn session() {
    if std::env::var_os(INNER).is_some() {
        return inside::run();
    }
    let folder = std::env::temp_dir().join(format!("tidy3dmouse-sw-{}", std::process::id()));
    std::fs::create_dir_all(folder.join("Tidy3DMouse")).unwrap();
    // No mark on the user's screen, and no look at what is under the cursor.
    let settings = r#"{"solidworks": {"show_centre": false, "scroll_trees": false}}"#;
    std::fs::write(folder.join(r"Tidy3DMouse\settings.json"), settings).unwrap();
    let exe = folder.join("SLDWORKS.EXE");
    std::fs::copy(std::env::current_exe().unwrap(), &exe).unwrap();
    // As installed: siappdll is next to the add-in.
    let siappdll = built_file(Some("tidy3dmouse-siappdll"), "siappdll.dll");
    let addin = built_file(None, "Tidy3DMouseSW.dll");
    std::fs::copy(siappdll, folder.join("siappdll.dll")).unwrap();
    std::fs::copy(addin, folder.join("Tidy3DMouseSW.dll")).unwrap();
    let out = Command::new(&exe)
        .args(["--exact", "session", "--nocapture"])
        .env(INNER, "1")
        .env("APPDATA", &folder)
        .env("LOCALAPPDATA", &folder)
        .env("ADDIN", folder.join("Tidy3DMouseSW.dll"))
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&folder);
    let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
    let (output, errors) = (text(&out.stdout), text(&out.stderr));
    assert!(
        out.status.success() && output.contains("all done"),
        "{output}\n{errors}"
    );
}

mod inside {
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::path::Path;
    use std::time::{Duration, Instant};

    use Tidy3DMouseSW::Object;
    use Tidy3DMouseSW::com::{CLSID, ISwAddin};
    use Tidy3DMouseSW::math::{
        Input, Rot, Transform, Vec3, View, isometric_behind, part_moved, sub,
    };
    use rmservice::device::Input as DeviceInput;
    use rmservice::server::Device;
    use rmservice::win::{InputSender, Options, Service};
    use tidy3dmouse_hid::VirtualKey;
    use tidy3dmouse_spw_proto::event::Event;
    use windows::Win32::Foundation::{DISP_E_MEMBERNOTFOUND, E_NOTIMPL, HWND, RECT, VARIANT_BOOL};
    use windows::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, CoInitializeEx, DISPATCH_FLAGS, DISPATCH_PROPERTYPUT, DISPPARAMS,
        EXCEPINFO, IClassFactory, IDispatch, IDispatch_Impl, ITypeInfo,
    };
    use windows::Win32::System::LibraryLoader::{
        GetModuleFileNameW, GetModuleHandleW, GetProcAddress, LoadLibraryW,
    };
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::WindowsAndMessaging::WM_COMMAND;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DispatchMessageW, GetWindowRect, MSG, PM_REMOVE, PeekMessageW,
        TranslateMessage, WINDOW_EX_STYLE, WS_POPUP,
    };
    use windows::core::{GUID, HRESULT, HSTRING, Interface, PCWSTR, implement, w};

    /// One of SolidWorks' objects.
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum What {
        App,
        Frame,
        Maths,
        Document,
        View,
        Transform([f64; 16]),
        Selection,
        Configuration,
        Root,
        Component,
        Body,
        Sheet,
        Operator,
    }

    /// Pixels for a metre on the screen.
    const PER_METRE: f64 = 4000.0;
    const WIDTH: i32 = 800;
    const HEIGHT: i32 = 600;
    /// Where the component is in the assembly.
    const PLACE: Vec3 = [0.02, 0.0, 0.0];

    struct World {
        kind: i32,
        view: View,
        window: HWND,
        /// Half the size of the model's box.
        half: f64,
        /// Something is selected.
        selected: bool,
        blocked: bool,
        /// What was called, but for reading.
        log: Vec<String>,
        moved: Vec<Transform>,
        /// Where the last rays began and pointed.
        ray: Option<(Vec3, Vec3)>,
    }

    thread_local! {
        static WORLD: RefCell<Option<World>> = const { RefCell::new(None) };
        static NAMES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
    }

    fn world<R>(f: impl FnOnce(&mut World) -> R) -> R {
        WORLD.with_borrow_mut(|w| f(w.as_mut().unwrap()))
    }

    #[implement(IDispatch)]
    struct Fake(What);

    fn object(what: What) -> VARIANT {
        IDispatch::from(Fake(what)).into()
    }

    fn list(values: &[f64]) -> VARIANT {
        Tidy3DMouseSW::from_numbers(values)
    }

    fn objects(what: What) -> VARIANT {
        Tidy3DMouseSW::from_objects(&[Object(Fake(what).into())])
    }

    fn numbers(v: &VARIANT) -> Vec<f64> {
        Tidy3DMouseSW::numbers(v)
    }

    impl World {
        /// From the model to pixels: y down, z into the screen.
        fn pixels(&self) -> [f64; 16] {
            let v = &self.view;
            let flip = Rot([[1.0, 0.0, 0.0], [0.0, -1.0, 0.0], [0.0, 0.0, -1.0]]);
            let zero = v.on_screen([0.0; 3]);
            Transform {
                rot: v.rot.then(&flip),
                scale: v.scale * PER_METRE,
                shift: [
                    f64::from(WIDTH) / 2.0 + zero[0] * PER_METRE,
                    f64::from(HEIGHT) / 2.0 - zero[1] * PER_METRE,
                    -zero[2] * PER_METRE,
                ],
            }
            .to_array()
        }

        fn note(&mut self, name: &str, args: &[VARIANT]) {
            let args: Vec<String> = args.iter().map(short).collect();
            self.log.push(format!("{name}({})", args.join(",")));
        }

        fn member(&mut self, of: What, name: &str, args: &[VARIANT], put: bool) -> Option<VARIANT> {
            use What::*;
            let h = self.half;
            if put {
                match (of, name) {
                    (View, "Scale2") => self.view.scale = f64::try_from(&args[0]).ok()?,
                    (View, "Orientation2") => {
                        let (v, o) = (self.view, numbers(&args[0]));
                        self.view = Tidy3DMouseSW::math::View::new(v.scale, &o, &v.shift, false)?;
                    }
                    (View, "Translation2") => {
                        self.view.shift = numbers(&args[0]).try_into().ok()?;
                    }
                    (Operator, _) => self.note(name, args),
                    _ => return None,
                }
                return Some(VARIANT::default());
            }
            Some(match (of, name) {
                (App, "GetAddInObject") => VARIANT::default(),
                (App, "ActiveDoc") if self.kind == 0 => VARIANT::default(),
                (App, "ActiveDoc") => object(Document),
                (App, "Frame") => object(Frame),
                (App, "GetMathUtility") => object(Maths),
                (App, "RunCommand") | (Document, "Rebuild") => {
                    self.note(name, args);
                    true.into()
                }
                (Frame | View, "GetHWndx64" | "GetViewHWndx64") => {
                    (self.window.0 as isize as i64).into()
                }
                (Maths, "CreateTransform") => object(Transform(numbers(&args[0]).try_into().ok()?)),
                (Document, "GetType") => self.kind.into(),
                (Document, "GetTitle") => format!("Document {}", self.kind).as_str().into(),
                (Document, "ActiveView") => object(View),
                (Document, "GraphicsRedraw" | "GraphicsRedraw2") => VARIANT::default(),
                (View, "StartDynamics" | "StopDynamics") => {
                    self.note(name, args);
                    VARIANT::default()
                }
                (Document, "SelectionManager") => object(Selection),
                (Document, "GetActiveConfiguration") => object(Configuration),
                (Document, "GetBodies2") if self.kind == 1 => objects(Body),
                (Document, "GetBox") => list(&[PLACE[0] - h, -h, -h, PLACE[0] + h, h, h]),
                (Document, "GetCurrentSheet") => object(Sheet),
                (Document, "GetDragOperator") => object(Operator),
                (Document, "RayIntersections") => {
                    let point = |i: usize| numbers(&args[i]).try_into().ok();
                    self.ray = Some((point(1)?, point(2)?));
                    3.into()
                }
                // The ray meets the body in the plane through its middle.
                (Document, "GetRayIntersectionsPoints") => {
                    let (from, way) = self.ray?;
                    let t = -(0..3).map(|i| from[i] * way[i]).sum::<f64>();
                    // Six numbers for each, as SolidWorks 35.0 has it; the
                    // nearest is not the first.
                    let hit = |more: f64| {
                        let p: Vec3 = std::array::from_fn(|i| from[i] + way[i] * (t + more));
                        [0.0, 0.0, 1.0, p[0], p[1], p[2]]
                    };
                    list(&[hit(0.002), hit(0.0), hit(0.003)].concat())
                }
                (View, "Scale2") => self.view.scale.into(),
                (View, "Orientation2") => list(&self.view.orientation()),
                (View, "Translation2") => list(&self.view.shift),
                (View, "HasPerspective" | "Linked") => false.into(),
                (View, "Transform") => object(Transform(self.pixels())),
                (View, "GetVisibleBox") => {
                    let mut r = RECT::default();
                    // SAFETY: the test's own window.
                    unsafe { GetWindowRect(self.window, &mut r) }.ok()?;
                    list(&[r.left, r.top, r.right, r.bottom].map(f64::from))
                }
                (Transform(a), "ArrayData") => list(&a),
                (Selection, "GetSelectedObjectCount2") => i32::from(self.selected).into(),
                (Selection, "GetSelectedObjectsComponent4") => object(Component),
                (Selection, "GetSelectionPoint2") => list(&PLACE),
                (Configuration, "GetRootComponent3") => object(Root),
                (Root, "GetChildren") => objects(Component),
                (Component, "GetChildren") | (Component, "GetParent") => VARIANT::default(),
                (Component, "Visible") => 1.into(),
                (Component, "GetSuppression2" | "GetConstrainedStatus") => 2.into(),
                (Component, "IsFixed") => false.into(),
                (Component, "GetBox") => list(&[PLACE[0] - h, -h, -h, PLACE[0] + h, h, h]),
                (Component, "GetBodies2") => objects(Body),
                (Component, "Transform2") => object(Transform(
                    Tidy3DMouseSW::math::Transform {
                        rot: Rot::NONE,
                        shift: PLACE,
                        scale: 1.0,
                    }
                    .to_array(),
                )),
                (Body, "GetBodyBox") => list(&[-h, -h, -h, h, h, h]),
                (Sheet, "GetProperties2") => list(&[7.0, 0.0, 1.0, 1.0, 0.0, 0.4318, 0.2794, 0.0]),
                (Operator, "DragAsUI") => {
                    let t = Tidy3DMouseSW::math::Transform::from_array(&transform(&args[0])?)?;
                    if !self.blocked {
                        self.moved.push(t);
                    }
                    (!self.blocked).into()
                }
                (Operator, _) => {
                    self.note(name, args);
                    true.into()
                }
                _ => return None,
            })
        }
    }

    /// The numbers of a transform it was given.
    fn transform(v: &VARIANT) -> Option<Vec<f64>> {
        let o = Object(IDispatch::try_from(v).ok()?);
        // Not through `WORLD`, which is in use.
        INSIDE.set(true);
        let numbers = o.numbers("ArrayData", Vec::new());
        INSIDE.set(false);
        numbers
    }

    thread_local! {
        static INSIDE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    }

    fn short(v: &VARIANT) -> String {
        if let Ok(o) = IDispatch::try_from(v) {
            let _ = o;
            return "object".into();
        }
        match (bool::try_from(v), i32::try_from(v)) {
            (Ok(b), _) if v.vt().0 == 11 => b.to_string(),
            (_, Ok(n)) if v.vt().0 == 3 => n.to_string(),
            _ if v.vt().0 == 8 => "text".into(),
            _ => "list".into(),
        }
    }

    #[allow(non_snake_case)]
    impl IDispatch_Impl for Fake_Impl {
        fn GetTypeInfoCount(&self) -> windows::core::Result<u32> {
            Ok(0)
        }
        fn GetTypeInfo(&self, _: u32, _: u32) -> windows::core::Result<ITypeInfo> {
            Err(E_NOTIMPL.into())
        }
        fn GetIDsOfNames(
            &self,
            _: *const GUID,
            names: *const PCWSTR,
            _: u32,
            _: u32,
            ids: *mut i32,
        ) -> windows::core::Result<()> {
            // SAFETY: the caller's one name and its place for the number.
            unsafe {
                let name = (*names).to_string().unwrap();
                *ids = NAMES.with_borrow_mut(|all| {
                    let at = all.iter().position(|n| *n == name);
                    at.unwrap_or_else(|| {
                        all.push(name);
                        all.len() - 1
                    })
                }) as i32;
            }
            Ok(())
        }
        fn Invoke(
            &self,
            id: i32,
            _: *const GUID,
            _: u32,
            flags: DISPATCH_FLAGS,
            params: *const DISPPARAMS,
            result: *mut VARIANT,
            _: *mut EXCEPINFO,
            _: *mut u32,
        ) -> windows::core::Result<()> {
            let name = NAMES.with_borrow(|all| all[id as usize].clone());
            // SAFETY: the caller's arguments, last first.
            let args: Vec<VARIANT> = unsafe {
                let p = &*params;
                (0..p.cArgs as usize)
                    .rev()
                    .map(|i| (*p.rgvarg.add(i)).clone())
                    .collect()
            };
            let value = match (INSIDE.get(), self.0) {
                (true, What::Transform(a)) => Some(list(&a)),
                _ => world(|w| w.member(self.0, &name, &args, flags == DISPATCH_PROPERTYPUT)),
            };
            let Some(value) = value else {
                eprintln!("no {name} of {:?}", self.0);
                return Err(DISP_E_MEMBERNOTFOUND.into());
            };
            if !result.is_null() {
                // SAFETY: the caller's empty VARIANT.
                unsafe { result.write(value) };
            }
            Ok(())
        }
    }

    fn pump(time: Duration) {
        let end = Instant::now() + time;
        while Instant::now() < end {
            let mut m = MSG::default();
            // SAFETY: this thread's messages.
            unsafe {
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    if m.message == WM_COMMAND {
                        world(|w| w.log.push(format!("WM_COMMAND {:#x}", m.wParam.0)));
                    }
                    let _ = TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[track_caller]
    fn until(what: &str, mut done: impl FnMut() -> bool) {
        let end = Instant::now() + Duration::from_secs(20);
        while !done() {
            assert!(
                Instant::now() < end,
                "{what}: {:?}",
                world(|w| w.log.clone())
            );
            pump(Duration::from_millis(10));
        }
    }

    fn called(name: &str) -> usize {
        world(|w| w.log.iter().filter(|l| l.starts_with(name)).count())
    }

    /// Axes as siappdll gives them, back in the device's own.
    fn motion(m: [i16; 6]) -> DeviceInput {
        DeviceInput::Motion([m[0], -m[2], -m[1], m[3], -m[5], -m[4]])
    }

    /// Moves the cap for a moment, and waits until the add-in is done.
    #[track_caller]
    fn cap(device: &InputSender, m: [i16; 6]) {
        let before = called("StopDynamics");
        device.send(motion(m));
        until("a movement begins", || called("StartDynamics") > before);
        device.send(motion([0; 6]));
        until("it ends", || called("StopDynamics") > before);
    }

    /// Whether some number of equal steps leads from one view to the other.
    /// The server repeats a movement while the cap is held.
    fn leads(from: View, to: View, step: impl Fn(View) -> View) -> bool {
        let near = |a: &View| {
            let far = |x: Vec3, y: Vec3| sub(x, y).iter().any(|d| d.abs() > 1e-9);
            (a.scale - to.scale).abs() < 1e-9
                && !far(a.shift, to.shift)
                && !far(a.inner, to.inner)
                && (0..3).all(|i| !far(a.rot.0[i], to.rot.0[i]))
        };
        std::iter::successors(Some(from), |v| Some(step(*v)))
            .skip(1)
            .take(2000)
            .any(|v| near(&v))
    }

    fn start_server() -> InputSender {
        let prefix = format!("swaddin-{}-", std::process::id());
        // SAFETY: no other thread of ours reads it yet.
        unsafe { std::env::set_var("TIDY3DMOUSE_PREFIX", &prefix) };
        let options = Options {
            prefix,
            stock_message: true,
            idle_exit: None,
            hid: false,
            foreground: Some(std::process::id()),
            settings: None,
            bridge: None,
            rpc: None,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let service = Service::new(options).unwrap();
            tx.send(service.sender()).unwrap();
            service.run().unwrap();
        });
        let device = rx.recv().unwrap();
        device.send(DeviceInput::Added(Device {
            pid: 0xC62B,
            version: 0x0437,
            name: "SpaceMouse Pro".into(),
            buttons: 15,
            path: "fake".into(),
        }));
        device
    }

    /// The add-in, made as SolidWorks makes it.
    fn addin() -> ISwAddin {
        type GetClassObject =
            unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut c_void) -> HRESULT;
        let path = |name: &str| HSTRING::from(std::env::var(name).unwrap());
        // SAFETY: files that were just built, and an export of its own type.
        unsafe {
            let dll = LoadLibraryW(&path("ADDIN")).unwrap();
            let f = GetProcAddress(dll, windows::core::s!("DllGetClassObject")).unwrap();
            let f: GetClassObject = std::mem::transmute(f);
            let mut p = std::ptr::null_mut();
            f(&CLSID, &IClassFactory::IID, &mut p).ok().unwrap();
            IClassFactory::from_raw(p).CreateInstance(None).unwrap()
        }
    }

    fn write_settings(text: &str) {
        let folder = std::env::var("APPDATA").unwrap();
        std::fs::write(Path::new(&folder).join(r"Tidy3DMouse\settings.json"), text).unwrap();
    }

    pub fn run() {
        let device = start_server();
        // SAFETY: plain calls; the window is never shown.
        let window = unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            let style = WINDOW_EX_STYLE(0);
            CreateWindowExW(
                style,
                w!("STATIC"),
                None,
                WS_POPUP,
                50,
                50,
                WIDTH,
                HEIGHT,
                None,
                None,
                None,
                None,
            )
            .unwrap()
        };
        WORLD.set(Some(World {
            kind: 1,
            view: View {
                scale: 2.0,
                rot: Rot::of([0.4, -0.6, 0.1]),
                inner: [0.0; 3],
                shift: [0.01, -0.02, 0.0],
                perspective: false,
            },
            window,
            half: 0.01,
            selected: false,
            blocked: false,
            log: Vec::new(),
            moved: Vec::new(),
            ray: None,
        }));

        let addin = addin();
        let app: IDispatch = Fake(What::App).into();
        let mut ok = VARIANT_BOOL(0);
        // By its place in the table, as SolidWorks does, not by our own
        // declaration: the first method after those of IUnknown.
        type Connect =
            unsafe extern "system" fn(*mut c_void, *mut c_void, i32, *mut VARIANT_BOOL) -> HRESULT;
        // SAFETY: as SolidWorks calls it (sldappu.dll 35.0.0.5115,
        // `0x1805308f2`); `swpublished.tlb` has the method at byte 24,
        // the fourth entry of eight bytes.
        unsafe {
            let table = *addin.as_raw().cast::<*const Connect>();
            let connect = *table.add(3);
            connect(addin.as_raw(), app.as_raw(), 7, &mut ok)
                .ok()
                .unwrap();
        }
        assert!(ok.as_bool());
        // The connection is made a little later.
        until("the add-in connects", || {
            device.send(motion([40, 0, 0, 0, 0, 0]));
            called("StartDynamics") > 0
        });
        // Over our own siappdll, not one that Windows has: that may be
        // 3Dconnexion's, which starts their server.
        // SAFETY: a loaded module and a buffer with its length.
        let used = unsafe {
            let mut path = [0; 1024];
            let dll = GetModuleHandleW(w!("siappdll.dll")).unwrap();
            let n = GetModuleFileNameW(Some(dll), &mut path);
            String::from_utf16_lossy(&path[..n as usize])
        };
        let beside = Path::new(&std::env::var("ADDIN").unwrap()).with_file_name("siappdll.dll");
        assert_eq!(Path::new(&used), beside);
        device.send(motion([0; 6]));
        until("it rests", || called("StopDynamics") > 0);

        // A small part turns about its middle.
        let from = world(|w| w.view);
        let m = [30, -20, 50, 100, -60, 80];
        let input = Input::from_device(m.map(i32::from));
        cap(&device, m);
        let to = world(|w| w.view);
        assert!(
            leads(from, to, |v| v.moved(&input, [0.0; 3])),
            "{from:?} {to:?}"
        );
        assert!(world(|w| w.ray.is_none()));

        // A larger one about what is in the middle of the window.
        world(|w| {
            w.half = 1.0;
            w.view.shift = [0.01, 0.0, 0.0];
        });
        cap(&device, [1, 0, 0, 0, 0, 0]);
        let from = world(|w| w.view);
        let (start, way) = world(|w| w.ray.unwrap());
        let middle = from.on_screen(start);
        assert!(
            middle[0].abs() < 1e-3 && middle[1].abs() < 1e-3,
            "{middle:?}"
        );
        let t: f64 = -(0..3).map(|i| start[i] * way[i]).sum::<f64>();
        let centre: Vec3 = std::array::from_fn(|i| start[i] + way[i] * t);
        cap(&device, m);
        let to = world(|w| w.view);
        assert!(
            leads(from, to, |v| v.moved(&input, centre)),
            "{from:?} {to:?}"
        );

        // Its keys: a view, a turn, a view of our own, and a command.
        let press = |key: VirtualKey| {
            device.send(DeviceInput::Button(key, true));
            device.send(DeviceInput::Button(key, false));
        };
        press(VirtualKey::Top);
        until("the view from above", || called("WM_COMMAND 0x832d") == 1);
        press(VirtualKey::Fit);
        until("fit", || called("WM_COMMAND 0x8534") == 1);
        let before = world(|w| w.view.rot);
        press(VirtualKey::RollCw);
        let quarter = Rot::of([0.0, 0.0, -std::f64::consts::FRAC_PI_2]);
        let is = |a: Rot, b: Rot| {
            let far = |i: usize| sub(a.0[i], b.0[i]).iter().any(|d| d.abs() > 1e-9);
            !(0..3).any(far)
        };
        // SolidWorks has time to draw on the way.
        let mut seen = Vec::new();
        until("a quarter turn", || {
            let now = world(|w| w.view.rot);
            if seen.last().is_none_or(|&last| !is(last, now)) {
                seen.push(now);
            }
            is(now, before.then(&quarter))
        });
        assert!(seen.len() > 5, "{} pictures", seen.len());
        press(VirtualKey::Iso2);
        until("from behind", || {
            world(|w| is(w.view.rot, isometric_behind()))
        });
        press(VirtualKey::K1);
        until("Sketch", || called("WM_COMMAND 0x8074") == 1);

        // An assembly: with nothing selected the view moves, about the
        // component in the middle.
        world(|w| {
            w.kind = 2;
            w.half = 0.01;
            w.view.scale = 1.0;
            w.view.shift = [0.0; 3];
            w.view.inner = [0.0; 3];
        });
        write_settings(
            r#"{"solidworks": {"show_centre": false, "scroll_trees": false,
                "move_parts": true, "collisions": true}}"#,
        );
        let from = world(|w| w.view);
        cap(&device, m);
        let to = world(|w| w.view);
        assert!(
            leads(from, to, |v| v.moved(&input, PLACE)),
            "{from:?} {to:?}"
        );
        assert_eq!(called("BeginDrag"), 0);

        // With it selected, it moves instead of the view.
        world(|w| w.selected = true);
        cap(&device, m);
        let (seen, moved) = world(|w| (w.view, std::mem::take(&mut w.moved)));
        assert_eq!(seen, to);
        assert!(!moved.is_empty());
        let mut centre = PLACE;
        for t in moved {
            let (expect, new) = part_moved(&seen, &input, centre, false);
            assert!(sub(t.shift, expect.shift).iter().all(|d| d.abs() < 1e-12));
            assert!(is(t.rot, expect.rot));
            centre = new;
        }
        let drag: Vec<String> = world(|w| {
            let own = |l: &&String| !l.contains("Dynamics") && !l.contains("View");
            w.log.iter().filter(own).cloned().collect()
        });
        let expect = [
            "HighlightClashes(true)",
            "HearClashes(true)",
            "CollisionDetection(list,false,true)",
            "CollisionDetectionEnabled(true)",
            "AddComponent(object,false)",
            "BeginDrag()",
            "EndDrag()",
            "Rebuild(4)",
        ];
        assert!(drag.ends_with(&expect.map(String::from)), "{drag:?}");

        // A key switches back to the view.
        for pressed in [1, 0] {
            device.send(DeviceInput::Event(Event::App {
                pressed,
                action_id: "RustMouse_MoveParts".into(),
            }));
        }
        pump(Duration::from_millis(200));
        cap(&device, m);
        let after = world(|w| w.view);
        assert!(leads(to, after, |v| v.moved(&input, PLACE)));
        assert_eq!(called("BeginDrag"), 1);

        // A drawing: it does not turn.
        world(|w| w.kind = 3);
        let from = world(|w| w.view);
        cap(&device, m);
        let to = world(|w| w.view);
        assert!(leads(from, to, |v| v.moved_sheet(&input, [0.4318, 0.2794])));
        assert_eq!(from.rot, to.rot);

        // Without a document nothing happens; nor after it was switched off.
        world(|w| w.kind = 0);
        device.send(motion(m));
        pump(Duration::from_millis(200));
        device.send(motion([0; 6]));
        pump(Duration::from_millis(200));
        world(|w| w.kind = 1);
        // SAFETY: as SolidWorks calls it.
        unsafe { addin.DisconnectFromSW(&mut ok).ok().unwrap() };
        assert!(ok.as_bool());
        let calls = world(|w| w.log.len());
        device.send(motion(m));
        pump(Duration::from_millis(300));
        assert_eq!(world(|w| w.log.len()), calls);
        assert_eq!(world(|w| w.view), to);
        println!("all done");
    }
}
