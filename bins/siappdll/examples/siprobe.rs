//! Loads a `siappdll.dll` by path, calls it like an app would and prints
//! every result. Run it with the stock DLL and with ours against the same
//! server and compare the output.
//!
//! `siprobe <path to siappdll.dll> [seconds to print events] [poll] [risky]`
//!
//! `risky` is for our DLL on `rmservice` only. It adds two calls that break
//! the stock stack (3DxWare 10.9.14): `SiGetButtonV3DK` aborts inside the
//! stock x64 DLL, and `SiSyncGetCurrentButtonBank` made the stock server
//! exit when our DLL sent it.
//!
//! It changes no settings: no `SiSyncSet*` except the sync id, no LEDs.

#[cfg(windows)]
mod probe {
    use std::ffi::{CStr, c_void};
    use std::ptr::{null, null_mut};
    use std::time::{Duration, Instant};

    use windows_sys::Win32::Foundation::{HMODULE, HWND};
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, SetForegroundWindow,
        WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    };

    type H = usize;
    const EVENT: usize = 0x1404 / 4;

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

    fn text(b: &[u8]) -> String {
        let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
        String::from_utf8_lossy(&b[..n]).into_owned()
    }

    fn dword(b: &[u8], at: usize) -> u32 {
        u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
    }

    #[repr(C, packed(4))]
    struct EventData {
        msg: u32,
        wparam: usize,
        lparam: isize,
    }

    fn describe(e: &[u32]) -> String {
        match e[0] {
            1..=4 | 0x12 | 0x15 => format!(
                "type {} buttons {:x?} motion {:?} period {}",
                e[0],
                &e[1..5],
                e[5..11].iter().map(|&v| v as i32).collect::<Vec<_>>(),
                e[11]
            ),
            11 => format!("type 11 sync, op {} item {:#x}", e[3], e[4]),
            t => format!("type {t} {:x?}", &e[1..5]),
        }
    }

    fn window() -> HWND {
        // SAFETY: a system class; everything else may be null.
        unsafe {
            let w = CreateWindowExW(
                0,
                wide("STATIC").as_ptr(),
                wide("Tidy3DMouse siprobe").as_ptr(),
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
        }
    }

    pub fn main() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let path = args.first().expect("usage: siprobe <dll> [seconds] [poll]");
        let seconds: f64 = args.get(1).map_or(0.5, |s| s.parse().expect("seconds"));
        let flag = |f: &str| args.iter().skip(2).any(|a| a == f);
        let (poll, risky) = (flag("poll"), flag("risky"));
        // SAFETY: loading the DLL the user named is the point.
        let dll = Dll(unsafe { LoadLibraryW(wide(path).as_ptr()) });
        assert!(!dll.0.is_null(), "{}", std::io::Error::last_os_error());

        // Before SiInitialize.
        let r = call!(dll, SiGetDeviceID(1 => H) -> i32);
        println!("uninitialized: {r} error {}", dll.error());
        for i in -1..=0x18 {
            let s = call!(dll, SpwErrorString(i => i32) -> *const i8);
            // SAFETY: a static NUL-terminated string.
            println!("error {i}: {:?}", unsafe { CStr::from_ptr(s.cast()) });
        }
        println!(
            "init {} error {}",
            call!(dll, SiInitialize() -> i32),
            dll.error()
        );
        println!("init again {}", call!(dll, SiInitialize() -> i32));
        println!("devices {}", call!(dll, SiGetNumDevices() -> i32));
        for i in [-1, 0, 1, 50] {
            println!(
                "index {i}: {} error {}",
                call!(dll, SiDeviceIndex(i => i32) -> i32),
                dll.error()
            );
        }
        let mut buf = vec![0u8; 0x400];
        let b = buf.as_mut_ptr();
        for (name, r) in [
            ("driver", call!(dll, SiGetDriverInfo(b => *mut u8) -> i32)),
            ("library", {
                println!("{:?} {:?}", text(&buf[12..140]), text(&buf[140..268]));
                call!(dll, SiGetLibraryInfo(b => *mut u8) -> i32)
            }),
        ] {
            println!("{name} info: {r}");
        }
        println!(
            "library {}.{}.{} {:?} {:?}",
            dword(&buf, 0),
            dword(&buf, 4),
            dword(&buf, 8),
            text(&buf[12..140]),
            text(&buf[140..268])
        );

        // Open: bad arguments first.
        let hwnd = window();
        let mut open = vec![0u8; 0x230];
        let o = open.as_mut_ptr();
        println!("bad close {}", call!(dll, SiClose(12345 => H) -> i32));
        call!(dll, SiOpenWinInitEx(o => *mut u8, hwnd as usize => usize) -> i32);
        call!(dll, SiOpenWinAddHintBoolEnum(o => *mut u8, 3 => u32, 1 => i32) -> ());
        call!(dll, SiOpenWinAddHintStringEnum(o => *mut u8, 1 => u32, wide("3.4.4").as_ptr() => *const u16) -> ());
        let name = wide("Tidy3DMouse probe");
        let any = 0xFFFF_FFFFu32;
        let h = call!(dll, SiOpenEx(name.as_ptr() => *const u16, any => u32, null() => *const u8, 0 => i32, o => *mut u8) -> H);
        println!("mode 0: {h} error {}", dll.error());
        let mode = if poll { 2 } else { 1 };
        let h = call!(dll, SiOpenEx(name.as_ptr() => *const u16, any => u32, null() => *const u8, mode => i32, o => *mut u8) -> H);
        println!("open: {} error {}", h != 0, dll.error());
        assert_ne!(h, 0);
        let again = call!(dll, SiOpen(c"again".as_ptr().cast() => *const u8, any => u32, null() => *const u8, mode => i32, o => *mut u8) -> H);
        println!("open again: same {}", again == h);

        println!("device id {:#x}", call!(dll, SiGetDeviceID(h => H) -> i32));
        println!(
            "connection {}",
            call!(dll, SiGetConnectionID(h => H) -> usize) != 0
        );
        buf.fill(0);
        let r = call!(dll, SiGetDeviceInfo(h => H, b => *mut u8) -> i32);
        println!(
            "info: {r} {:?} {:x?}",
            text(&buf[..128]),
            (0x80..0x98)
                .step_by(4)
                .map(|i| dword(&buf, i))
                .collect::<Vec<_>>()
        );
        buf.fill(0);
        let r = call!(dll, SiGetDeviceName(h => H, b => *mut u8) -> i32);
        println!("name: {r} {:?}", text(&buf[..128]));
        buf.fill(0);
        let r = call!(dll, SiGetDevicePort(h => H, b => *mut u8) -> i32);
        println!(
            "port: {r} {:?} {:?} {:?}",
            [dword(&buf, 0), dword(&buf, 4), dword(&buf, 8)],
            text(&buf[12..140]),
            text(&buf[140..400])
        );
        for button in [1, 2, 31] {
            buf.fill(0);
            let r = call!(dll, SiGetButtonName(h => H, button => u32, b => *mut u8) -> i32);
            println!("button {button}: {r} {:?}", text(&buf[..128]));
            if risky {
                let mut key = 0u32;
                let r =
                    call!(dll, SiGetButtonV3DK(h => H, button => u32, &mut key => *mut u32) -> i32);
                println!("  key {r} {key}");
            }
            buf.fill(0);
            let r = call!(dll, SiGetButtonNameV3DK(h => H, button => u32, b => *mut u8) -> i32);
            println!("  v3dk {button}: {r} {:?}", text(&buf[..128]));
        }
        // Never ask for the image name with a small buffer: that overruns a
        // buffer in the stock server (HIDDev.dll 10.8.26171.3006) and kills
        // 3DxService.
        let room = 0x200u32;
        buf.fill(0);
        let mut len = room;
        let r =
            call!(dll, SiGetDeviceImageFileName(h => H, b => *mut u8, &mut len => *mut u32) -> i32);
        println!(
            "image ({room}): {r} len {len} {:?} error {}",
            text(&buf),
            dll.error()
        );
        buf.fill(0);
        let mut len = room;
        let r = call!(dll, SiGetCompanyLogoFileName(b => *mut u8, &mut len => *mut u32) -> i32);
        println!("logo ({room}): {r} len {len} {:?}", text(&buf));
        println!(
            "icon {}",
            !call!(dll, SiGetCompanyIcon() -> *mut c_void).is_null()
        );

        // Settings.
        let (mut x, mut y) = (0u32, 0u32);
        let r = call!(dll, SiSyncGetVersion(h => H, &mut x => *mut u32, &mut y => *mut u32) -> i32);
        println!("sync version {r} {x}.{y}");
        let r = call!(dll, SiSyncGetNumberOfFunctions(h => H, &mut x => *mut u32) -> i32);
        println!("functions {r} {x}");
        for (index, room) in [(0u32, 64u32), (1, 64), (2, 3), (3, 64), (100_000, 64)] {
            let mut name = [0u16; 64];
            let (mut number, mut cap) = (0u32, room);
            let r = call!(dll, SiSyncGetFunction(h => H, index => u32, &mut number => *mut u32, name.as_mut_ptr() => *mut u16, &mut cap => *mut u32) -> i32);
            println!(
                "function {index} ({room}): {r} {number} cap {cap} {:?} error {}",
                String::from_utf16_lossy(&name).trim_end_matches('\0'),
                dll.error()
            );
        }
        for button in [1u32, 2, 31] {
            let r = call!(dll, SiSyncGetButtonAssignment(h => H, button => u32, &mut x => *mut u32) -> i32);
            println!("assignment {button}: {r} {x}");
        }
        for (axis, room) in [(0u32, 64u32), (1, 64), (2, 2), (6, 64), (7, 64)] {
            let mut label = [0u16; 64];
            let mut cap = room;
            let r = call!(dll, SiSyncGetAxisLabel(h => H, axis => u32, label.as_mut_ptr() => *mut u16, &mut cap => *mut u32) -> i32);
            println!(
                "axis {axis} ({room}): {r} cap {cap} {:?}",
                String::from_utf16_lossy(&label).trim_end_matches('\0')
            );
        }
        let mut axes = [0i32; 6];
        let r = call!(dll, SiSyncGetOrientation(h => H, axes.as_mut_ptr() => *mut i32) -> i32);
        println!("orientation {r} {axes:?}");
        for f in 0..=4u32 {
            x = 0;
            let r = call!(dll, SiSyncGetFilter(h => H, f => u32, &mut x => *mut u32) -> i32);
            println!("filter {f}: {r} {x}");
        }
        let r = call!(dll, SiSyncGetAxesState(h => H, &mut x => *mut u32) -> i32);
        println!("axes state {r} {x:#x}");
        let mut scale = 0f32;
        for (i, r) in [
            call!(dll, SiSyncGetScaleOverall(h => H, &mut scale => *mut f32) -> i32),
            call!(dll, SiSyncGetScaleTx(h => H, &mut scale => *mut f32) -> i32),
            call!(dll, SiSyncGetScaleRz(h => H, &mut scale => *mut f32) -> i32),
        ]
        .into_iter()
        .enumerate()
        {
            println!("scale {i}: {r} {scale}");
        }
        if risky {
            let room = 64u32;
            let mut bank = [0u16; 64];
            let mut cap = room;
            let r = call!(dll, SiSyncGetCurrentButtonBank(h => H, bank.as_mut_ptr() => *mut u16, &mut cap => *mut u32) -> i32);
            println!(
                "bank ({room}): {r} cap {cap} {:?}",
                String::from_utf16_lossy(&bank).trim_end_matches('\0')
            );
        }
        x = 0;
        let r = call!(dll, SiSyncGetLEDIntensityOverall(h => H, &mut x => *mut u32) -> i32);
        println!("led intensity {r} {x}");
        x = 0;
        let r =
            call!(dll, SiSyncGetLCDBacklightIntensityOverall(h => H, &mut x => *mut u32) -> i32);
        println!("lcd intensity {r} {x}");
        println!(
            "sync id {}",
            call!(dll, SiSyncSetSyncID(h => H, 0 => u32) -> i32)
        );
        println!("grab {}", call!(dll, SiGrabDevice(h => H, 1 => i32) -> i32));

        // Events, from the app's message loop or by polling.
        let mut event = vec![0u32; EVENT];
        let end = Instant::now() + Duration::from_secs_f64(seconds);
        while Instant::now() < end {
            let mut msg = MSG::default();
            // SAFETY: `msg` is valid; the messages belong to this thread.
            while unsafe { PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) } != 0 {
                let mut data = EventData {
                    msg: 0,
                    wparam: 0,
                    lparam: 0,
                };
                call!(dll, SiGetEventWinInit(&mut data => *mut EventData, msg.message => u32, msg.wParam => usize, msg.lParam => isize) -> i32);
                if !poll {
                    let mut owner: H = 0;
                    let ours = call!(dll, SiIsSpaceWareEvent(&mut data => *mut EventData, &mut owner => *mut H) -> i32);
                    let r = call!(dll, SiGetEvent(h => H, 0 => i32, &mut data => *mut EventData, event.as_mut_ptr() => *mut u32) -> i32);
                    if ours & 0xFF != 0 {
                        println!("event: owner {} code {r} {}", owner == h, describe(&event));
                    }
                }
                // SAFETY: a message just retrieved.
                unsafe { DispatchMessageW(&msg) };
            }
            if poll {
                let r = call!(dll, SiGetEvent(h => H, 0 => i32, null_mut() => *mut EventData, event.as_mut_ptr() => *mut u32) -> i32);
                if event[1..11].iter().any(|&v| v != 0) {
                    println!("polled: {r} {}", describe(&event));
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if !poll {
            let r = call!(dll, SiGetEvent(h => H, 0 => i32, null_mut() => *mut EventData, event.as_mut_ptr() => *mut u32) -> i32);
            println!("nothing queued: {r}");
        }

        println!("release {}", call!(dll, SiReleaseDevice(h => H) -> i32));
        println!("close {}", call!(dll, SiClose(h => H) -> i32));
        println!(
            "after close {} error {}",
            call!(dll, SiGetDeviceID(h => H) -> i32),
            dll.error()
        );
        call!(dll, SiTerminate() -> ());
        println!("after terminate {}", call!(dll, SiRezero(h => H) -> i32));
    }
}

fn main() {
    #[cfg(windows)]
    probe::main();
}
