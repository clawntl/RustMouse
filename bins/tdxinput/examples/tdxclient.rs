//! TDxInput COM test client: the oracle for `tdxinput` (no third-party
//! TDxInput app is available, docs/PLAN.md §3.2). Run it against the stock
//! `TDxInput.dll` to record behaviour, and later against ours.
//!
//! Interfaces and dispids come from the type library embedded in the stock
//! `3DxWinCore\Win64\TDxInput.dll` 1.3.26171.3006 (SHA-256
//! d46e2f94d19a989eb2f249a39ca1d4355b8c2aa206e728cb4d23613aa5dce4bb,
//! 3DxWare 10.9.14); see docs/spec/tdxinput.md.
//!
//! Usage: `tdxclient [seconds]` (default 30). Prints one line per
//! observation to stdout:
//!   info / device / keyboard / key: static properties
//!   event t=<ms> <kind> ...: SensorInput (with the sensor state read in
//!   the handler), KeyDown, KeyUp, DeviceChange, ActionExecute

#[cfg(not(windows))]
fn main() {
    eprintln!("tdxclient: Windows only");
}

#[cfg(windows)]
fn main() -> windows_core::Result<()> {
    client::run()
}

#[cfg(windows)]
mod client {
    use std::cell::RefCell;
    use std::mem::ManuallyDrop;
    use std::time::{Duration, Instant};

    use windows::Win32::Foundation::DISP_E_MEMBERNOTFOUND;
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize, DISPATCH_FLAGS, DISPATCH_METHOD, DISPATCH_PROPERTYGET, DISPPARAMS,
        EXCEPINFO, IConnectionPointContainer, IDispatch, IDispatch_Impl, ITypeInfo,
    };
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Variant::{
        VAR_CHANGE_FLAGS, VARENUM, VARIANT, VT_BSTR, VT_DISPATCH, VT_I4, VariantChangeType,
        VariantClear,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, MSG,
        PM_REMOVE, PeekMessageW, RegisterClassW, SW_SHOW, ShowWindow, TranslateMessage,
        WINDOW_EX_STYLE, WNDCLASSW, WS_OVERLAPPEDWINDOW,
    };
    use windows_core::{BSTR, GUID, HSTRING, Interface, PCWSTR, implement, interface};

    /// coclass Device.
    const CLSID_DEVICE: GUID = GUID::from_u128(0x82c5ab54_c92c_4d52_aac5_27e25e22604c);
    /// coclass TDxInfo.
    const CLSID_TDXINFO: GUID = GUID::from_u128(0x1a960ece_0e57_4a68_b694_8373114f1ff4);
    const LOCALE_USER_DEFAULT: u32 = 0x400;

    // Outgoing dispinterfaces. The stock connection points query the sink
    // for these IIDs, so the sink has to implement them.
    #[interface("e6929a4a-6f41-46c6-9252-a8cc53472cb1")]
    unsafe trait ISensorEvents: IDispatch {}
    #[interface("6b6bb0a8-4491-40cf-b1a9-c15a801fe151")]
    unsafe trait IKeyboardEvents: IDispatch {}
    #[interface("8fe3a216-e235-49a6-9136-f9d81fdadef5")]
    unsafe trait ISimpleDeviceEvents: IDispatch {}

    #[derive(Clone, Copy)]
    enum SinkKind {
        Sensor,
        Keyboard,
        Device,
    }

    #[implement(ISensorEvents, IKeyboardEvents, ISimpleDeviceEvents)]
    struct Sink {
        kind: SinkKind,
        t0: Instant,
    }

    thread_local! {
        // The Sensor object, for reading its state in SensorInput. All COM
        // calls happen on this one STA thread.
        static SENSOR: RefCell<Option<IDispatch>> = const { RefCell::new(None) };
    }

    impl ISensorEvents_Impl for Sink_Impl {}
    impl IKeyboardEvents_Impl for Sink_Impl {}
    impl ISimpleDeviceEvents_Impl for Sink_Impl {}

    impl IDispatch_Impl for Sink_Impl {
        fn GetTypeInfoCount(&self) -> windows_core::Result<u32> {
            Ok(0)
        }
        fn GetTypeInfo(&self, _: u32, _: u32) -> windows_core::Result<ITypeInfo> {
            Err(windows::Win32::Foundation::E_NOTIMPL.into())
        }
        fn GetIDsOfNames(
            &self,
            _: *const GUID,
            _: *const PCWSTR,
            _: u32,
            _: u32,
            _: *mut i32,
        ) -> windows_core::Result<()> {
            Err(windows::Win32::Foundation::E_NOTIMPL.into())
        }
        fn Invoke(
            &self,
            dispid: i32,
            _: *const GUID,
            _: u32,
            _: DISPATCH_FLAGS,
            params: *const DISPPARAMS,
            _: *mut VARIANT,
            _: *mut EXCEPINFO,
            _: *mut u32,
        ) -> windows_core::Result<()> {
            // SAFETY: COM passes a valid DISPPARAMS for the duration of the
            // call (or null, which `args` handles).
            let args = unsafe { args(params) };
            let t = self.t0.elapsed().as_millis();
            match (self.kind, dispid) {
                (SinkKind::Sensor, 1) => {
                    let state = SENSOR.with_borrow(|s| s.as_ref().map(sensor_state));
                    println!("event t={t} sensor {}", state.unwrap_or_default())
                }
                (SinkKind::Keyboard, 1) => println!("event t={t} keydown code={}", args.join(",")),
                (SinkKind::Keyboard, 2) => println!("event t={t} keyup code={}", args.join(",")),
                (SinkKind::Device, 1) => {
                    println!("event t={t} devicechange reserved={}", args.join(","))
                }
                // Arguments arrive in reverse order: (pressed, id).
                (SinkKind::Device, 2) => {
                    println!("event t={t} action args={}", args.join(","))
                }
                (_, other) => {
                    println!("event t={t} unknown dispid={other} args={}", args.join(","));
                    return Err(DISP_E_MEMBERNOTFOUND.into());
                }
            }
            Ok(())
        }
    }

    /// Event arguments as strings, in the order COM passes them (reversed).
    ///
    /// # Safety
    /// `params` must be null or point to a valid DISPPARAMS whose `rgvarg`
    /// holds `cArgs` initialised VARIANTs.
    unsafe fn args(params: *const DISPPARAMS) -> Vec<String> {
        if params.is_null() {
            return Vec::new();
        }
        // SAFETY: per the function contract.
        let p = unsafe { &*params };
        (0..p.cArgs as usize)
            // SAFETY: `rgvarg` has `cArgs` elements.
            .map(|i| text(unsafe { &*p.rgvarg.add(i) }))
            .collect()
    }

    fn vt(v: &VARIANT) -> VARENUM {
        // SAFETY: reading the discriminant of an initialised VARIANT.
        unsafe { v.Anonymous.Anonymous.vt }
    }

    /// Any VARIANT as text (via VariantChangeType to BSTR).
    fn text(v: &VARIANT) -> String {
        let mut out = VARIANT::default();
        // SAFETY: `v` is initialised; `out` is an empty VARIANT that we
        // clear after reading.
        unsafe {
            if VariantChangeType(&mut out, v, VAR_CHANGE_FLAGS(0), VT_BSTR).is_err() {
                return format!("<vt {}>", vt(v).0);
            }
            let s =
                String::try_from(&*out.Anonymous.Anonymous.Anonymous.bstrVal).unwrap_or_default();
            let _ = VariantClear(&mut out);
            s
        }
    }

    fn i4(n: i32) -> VARIANT {
        let mut v = VARIANT::default();
        // SAFETY: writing the tag and matching union member of a fresh VARIANT.
        unsafe {
            (*v.Anonymous.Anonymous).vt = VT_I4;
            (*v.Anonymous.Anonymous).Anonymous.lVal = n;
        }
        v
    }

    fn bstr(s: &str) -> VARIANT {
        let mut v = VARIANT::default();
        // SAFETY: as in `i4`; the BSTR is owned by the VARIANT and freed by
        // VariantClear in `call`.
        unsafe {
            (*v.Anonymous.Anonymous).vt = VT_BSTR;
            (*v.Anonymous.Anonymous).Anonymous.bstrVal = ManuallyDrop::new(BSTR::from(s));
        }
        v
    }

    /// Late-bound call by name. `args` are in natural order.
    fn call(
        d: &IDispatch,
        name: &str,
        flags: DISPATCH_FLAGS,
        args: Vec<VARIANT>,
    ) -> windows_core::Result<VARIANT> {
        let wide = HSTRING::from(name);
        let names = [PCWSTR(wide.as_ptr())];
        let mut id = 0;
        let mut rev: Vec<VARIANT> = args.into_iter().rev().collect();
        let params = DISPPARAMS {
            rgvarg: rev.as_mut_ptr(),
            rgdispidNamedArgs: std::ptr::null_mut(),
            cArgs: rev.len() as u32,
            cNamedArgs: 0,
        };
        let mut result = VARIANT::default();
        // SAFETY: all pointers outlive the calls; `rev` holds initialised
        // VARIANTs that we clear afterwards.
        unsafe {
            d.GetIDsOfNames(
                &GUID::zeroed(),
                names.as_ptr(),
                1,
                LOCALE_USER_DEFAULT,
                &mut id,
            )?;
            let r = d.Invoke(
                id,
                &GUID::zeroed(),
                LOCALE_USER_DEFAULT,
                flags,
                &params,
                Some(&mut result),
                None,
                None,
            );
            for v in &mut rev {
                let _ = VariantClear(v);
            }
            r?;
        }
        Ok(result)
    }

    fn get(d: &IDispatch, name: &str) -> windows_core::Result<VARIANT> {
        call(d, name, DISPATCH_PROPERTYGET, Vec::new())
    }

    fn get_text(d: &IDispatch, name: &str) -> String {
        match get(d, name) {
            Ok(mut v) => {
                let s = text(&v);
                // SAFETY: `v` came from Invoke and is ours to clear.
                let _ = unsafe { VariantClear(&mut v) };
                s
            }
            Err(e) => format!("<error {:#x}>", e.code().0),
        }
    }

    fn get_dispatch(d: &IDispatch, name: &str) -> windows_core::Result<IDispatch> {
        let mut v = get(d, name)?;
        assert_eq!(vt(&v), VT_DISPATCH, "{name} is not an object");
        // SAFETY: tag checked above; clone the interface, then clear.
        let r = unsafe { (*v.Anonymous.Anonymous.Anonymous.pdispVal).clone() };
        // SAFETY: `v` is ours.
        let _ = unsafe { VariantClear(&mut v) };
        r.ok_or_else(|| windows::Win32::Foundation::E_POINTER.into())
    }

    fn sensor_state(sensor: &IDispatch) -> String {
        let (Ok(t), Ok(r)) = (
            get_dispatch(sensor, "Translation"),
            get_dispatch(sensor, "Rotation"),
        ) else {
            return "<no state>".into();
        };
        format!(
            "tx={} ty={} tz={} tlen={} rx={} ry={} rz={} angle={} period={}",
            get_text(&t, "X"),
            get_text(&t, "Y"),
            get_text(&t, "Z"),
            get_text(&t, "Length"),
            get_text(&r, "X"),
            get_text(&r, "Y"),
            get_text(&r, "Z"),
            get_text(&r, "Angle"),
            get_text(sensor, "Period"),
        )
    }

    fn advise(source: &IDispatch, iid: &GUID, sink: &IDispatch) -> windows_core::Result<u32> {
        let cpc: IConnectionPointContainer = source.cast()?;
        // SAFETY: plain COM calls on valid interfaces.
        unsafe { cpc.FindConnectionPoint(iid)?.Advise(sink) }
    }

    pub fn run() -> windows_core::Result<()> {
        let seconds: u64 = std::env::args()
            .nth(1)
            .and_then(|s| s.parse().ok())
            .unwrap_or(30);
        // SAFETY: once per thread; balanced by CoUninitialize below.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        let r = session(seconds);
        // SAFETY: balances CoInitializeEx; every interface was dropped in
        // `session`.
        unsafe { CoUninitialize() };
        r
    }

    extern "system" fn wndproc(
        hwnd: windows::Win32::Foundation::HWND,
        msg: u32,
        wparam: windows::Win32::Foundation::WPARAM,
        lparam: windows::Win32::Foundation::LPARAM,
    ) -> windows::Win32::Foundation::LRESULT {
        // SAFETY: forwarding a window message unchanged.
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    /// A plain visible window: the driver sends motion to the focused app,
    /// so the user clicks this window during a capture.
    fn focus_window() -> windows_core::Result<windows::Win32::Foundation::HWND> {
        let class = windows_core::w!("RustMouseTDxClient");
        // SAFETY: registering a class with the stock DefWindowProcW and
        // creating one window from it on this thread.
        unsafe {
            let instance = GetModuleHandleW(None)?.into();
            let wc = WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: instance,
                lpszClassName: class,
                ..Default::default()
            };
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                class,
                windows_core::w!("RustMouse TDxInput client: click here, then use the SpaceMouse"),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                640,
                200,
                None,
                None,
                Some(instance),
                None,
            )?;
            let _ = ShowWindow(hwnd, SW_SHOW);
            Ok(hwnd)
        }
    }

    fn session(seconds: u64) -> windows_core::Result<()> {
        let t0 = Instant::now();
        let hwnd = focus_window()?;
        // SAFETY: plain COM activation.
        let info: windows_core::Result<IDispatch> =
            unsafe { CoCreateInstance(&CLSID_TDXINFO, None, CLSCTX_INPROC_SERVER) };
        match info {
            Ok(info) => {
                let v = call(&info, "RevisionNumber", DISPATCH_METHOD, Vec::new());
                println!(
                    "info revision={}",
                    v.map(|v| text(&v))
                        .unwrap_or_else(|e| format!("<error {:#x}>", e.code().0))
                );
            }
            Err(e) => println!("info error={:#x}", e.code().0),
        }

        // SAFETY: plain COM activation.
        let device: IDispatch =
            unsafe { CoCreateInstance(&CLSID_DEVICE, None, CLSCTX_INPROC_SERVER)? };
        let sensor = get_dispatch(&device, "Sensor")?;
        SENSOR.set(Some(sensor.clone()));
        let keyboard = get_dispatch(&device, "Keyboard")?;
        println!(
            "device type={} connected={}",
            get_text(&device, "Type"),
            get_text(&device, "IsConnected")
        );

        let mk = |kind| -> IDispatch {
            let events: ISensorEvents = Sink { kind, t0 }.into();
            events.cast().expect("a dispinterface is an IDispatch")
        };
        let sinks = [
            (sensor.clone(), ISensorEvents::IID, mk(SinkKind::Sensor)),
            (
                keyboard.clone(),
                IKeyboardEvents::IID,
                mk(SinkKind::Keyboard),
            ),
            (
                device.clone(),
                ISimpleDeviceEvents::IID,
                mk(SinkKind::Device),
            ),
        ];
        for (src, iid, sink) in &sinks {
            match advise(src, iid, sink) {
                Ok(cookie) => println!("advise iid={iid:?} cookie={cookie}"),
                Err(e) => println!("advise iid={iid:?} error={:#x}", e.code().0),
            }
        }

        let r = call(
            &device,
            "LoadPreferences",
            DISPATCH_METHOD,
            vec![bstr("RustMouse TDxInput client")],
        );
        println!("loadpreferences ok={}", r.is_ok());
        let r = call(&device, "Connect", DISPATCH_METHOD, Vec::new());
        println!(
            "connect ok={} connected={} type={}",
            r.is_ok(),
            get_text(&device, "IsConnected"),
            get_text(&device, "Type")
        );
        println!(
            "keyboard keys={} programmable={}",
            get_text(&keyboard, "Keys"),
            get_text(&keyboard, "ProgrammableKeys")
        );
        let keys: i32 = get_text(&keyboard, "Keys").parse().unwrap_or(0);
        for k in 1..=keys.max(0) {
            let name =
                call(&keyboard, "GetKeyName", DISPATCH_METHOD, vec![i4(k)]).map(|v| text(&v));
            let label =
                call(&keyboard, "GetKeyLabel", DISPATCH_METHOD, vec![i4(k)]).map(|v| text(&v));
            println!(
                "key n={k} name={:?} label={:?}",
                name.unwrap_or_else(|e| format!("<error {:#x}>", e.code().0)),
                label.unwrap_or_else(|e| format!("<error {:#x}>", e.code().0))
            );
        }
        println!("sensor initial {}", sensor_state(&sensor));
        println!("ready seconds={seconds}");

        let end = Instant::now() + Duration::from_secs(seconds);
        let mut msg = MSG::default();
        while Instant::now() < end {
            // SAFETY: standard message pump on this STA thread.
            unsafe {
                while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                    let _ = TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
            }
            std::thread::sleep(Duration::from_millis(2));
        }

        let r = call(&device, "Disconnect", DISPATCH_METHOD, Vec::new());
        println!(
            "disconnect ok={} connected={}",
            r.is_ok(),
            get_text(&device, "IsConnected")
        );
        SENSOR.set(None);
        // SAFETY: our window, on this thread.
        let _ = unsafe { DestroyWindow(hwnd) };
        Ok(())
    }
}
