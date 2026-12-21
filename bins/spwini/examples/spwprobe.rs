//! Prints what the getters of any `spwini.dll` return, to compare ours with
//! the stock one: `spwprobe <dll>`. It never calls a function that writes.

#[cfg(windows)]
// Every call names its function type right there.
#[allow(clippy::missing_transmute_annotations)]
fn main() {
    use std::ffi::{CString, c_void};
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows_sys::Win32::System::Registry::HKEY_LOCAL_MACHINE;

    fn w(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }
    fn text(b: &[u16]) -> String {
        String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())])
    }
    fn ansi(b: &[u8]) -> String {
        String::from_utf8_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]).into()
    }

    let path = std::env::args().nth(1).expect("path of a spwini.dll");
    // SAFETY: loads the DLL the user named.
    let dll = unsafe { LoadLibraryW(w(&path).as_ptr()) };
    assert!(!dll.is_null(), "cannot load {path}");
    let find = |name: &str| {
        let name = CString::new(name).unwrap();
        // SAFETY: a loaded module and a NUL-terminated name.
        unsafe { GetProcAddress(dll, name.as_ptr().cast()) }.expect("export")
    };
    macro_rules! call {
        ($name:literal, ($($ty:ty),*), $($arg:expr),*) => {{
            type F = unsafe extern "system" fn($($ty),*) -> i32;
            // SAFETY: the stock signature (docs/spec/spwini.md); every
            // pointer is to a live local of the size passed.
            unsafe { std::mem::transmute::<_, F>(find($name))($($arg),*) }
        }};
    }

    for name in [
        "UdInitGetKeepOnTop",
        "UdInitGetDisplayAtStartup",
        "UdInitGetQuickTipEnabled",
        "UdInitGetLinear",
        "UdInitGetDisableBeeps",
        "UdInitGetDisableLEDs",
        "UdInitGetSearchWarnOpt",
        "UdInitGetDeadBand",
        "UdInitGetCapturedKeysEnabled",
        "UdInitGetNonlinearFactor",
        "UdInitGetUSBDataRate",
        "UdInitGetAutoSave",
        "UdInitGetLogLevel",
        "UdInitGetLCDLayout",
        "UdInitGetCatiaLocaleNumber",
        "UdInitGetControlLCDMon",
        "UdInitGetDisableOnScreenDisplay",
        "UdInitGetDisableCATIASMProIsSPP",
        "UdInitGetDisableRadialMenus",
    ] {
        type F = unsafe extern "system" fn(*mut c_void) -> i32;
        let mut v = 0x5555_5555u32;
        // SAFETY: all of these take one pointer to 4 bytes.
        let f = unsafe { std::mem::transmute::<_, F>(find(name)) };
        // SAFETY: as above; null is refused.
        let (r, null) = unsafe { (f((&raw mut v).cast()), f(std::ptr::null_mut())) };
        println!("{name}: {r} {v:#x}, null {null}");
    }

    type P16 = *mut u16;
    type P8 = *mut u8;
    let (mut a, mut b) = ([0x55u16; 0x400], [0x55u16; 0x400]);
    let (mut c, mut d) = ([0x55u8; 0x400], [0x55u8; 0x400]);
    let (pa, pb) = (a.as_mut_ptr(), b.as_mut_ptr());
    let (pc, pd) = (c.as_mut_ptr(), d.as_mut_ptr());
    for cap in [0x100, 5] {
        let r = call!("UdInitGetHomeDirW", (P16, i32, P16, i32), pa, cap, pb, cap);
        println!("HomeDirW {cap}: {r} {:?} {:?}", text(&a), text(&b));
        let r = call!("UdInitGetHomeDir", (P8, i32, P8, i32), pc, cap, pd, cap);
        println!("HomeDir {cap}: {r} {:?} {:?}", ansi(&c), ansi(&d));
    }
    let r = call!(
        "UdInitGet3DxSoftwareHomeDirVersionW",
        (P16, i32, P16, i32),
        pa,
        0x100,
        pb,
        0x100
    );
    println!("3DxSoftware: {r} {:?} {:?}", text(&a), text(&b));
    println!("NumDevices: {}", call!("UdInitGetNumDevices", (),));
    for i in 0..4 {
        let mut kind = 0x55u32;
        let r = call!(
            "UdInitGetDevInfoW",
            (i32, P16, P16, i32, *mut u32),
            i,
            pa,
            pb,
            0x100,
            &raw mut kind
        );
        println!("DevInfoW {i}: {r} {:?} {:?} {kind}", text(&a), text(&b));
    }
    let r = call!("UdInitGetCurrentLocaleW", (P16), pa);
    println!(
        "LocaleW: {r} {:?} {:?} {:x?}",
        text(&a),
        text(&a[0x200..]),
        &a[0x208..0x20A]
    );
    let r = call!("UdInitGetCurrentLocale", (P8), pc);
    println!(
        "Locale: {r} {:?} {:?} {:x?}",
        ansi(&c),
        ansi(&c[0x200..]),
        &c[0x208..0x20C]
    );
    for name in [
        "UdInitGetCurrentConfigW",
        "UdInitGetCurrentUserW",
        "UdInitGetCurrentAppW",
    ] {
        type F = unsafe extern "system" fn(P16, i32) -> i32;
        // SAFETY: a buffer and its length in characters.
        let r = unsafe { std::mem::transmute::<_, F>(find(name))(pa, 0x100) };
        println!("{name}: {r} {:?}", text(&a));
    }
    for name in [
        "UdInitGetCurrentConfig",
        "UdInitGetCurrentUser",
        "UdInitGetCurrentApp",
    ] {
        type F = unsafe extern "system" fn(P8, i32) -> i32;
        // SAFETY: a buffer and its length in characters.
        let r = unsafe { std::mem::transmute::<_, F>(find(name))(pc, 0x100) };
        println!("{name}: {r} {:?}", ansi(&c));
    }
    let mut app = w("SldWorks.exe");
    for name in ["UdInitGetCurrentConfigExW", "UdInitGetDisabledConfigsW"] {
        type F = unsafe extern "system" fn(P16, P16, i32) -> i32;
        // SAFETY: a string, and a buffer with its length.
        let r = unsafe { std::mem::transmute::<_, F>(find(name))(app.as_mut_ptr(), pa, 0x100) };
        println!("{name}: {r}");
    }
    for i in 0..4 {
        let r = call!(
            "UdInitEnumCurrentConfigsW",
            (i32, P16, i32, P16, i32),
            i,
            pa,
            0x100,
            pb,
            0x200
        );
        println!("EnumCurrentConfigs {i}: {r}");
    }
    println!("LogFileW: {}", call!("UdInitGetLogFileW", (P16), pa));
    let (mut m, mut n) = (5i32, 5i32);
    let r = call!(
        "UdInitGetTrainerProgress",
        (*mut i32, *mut i32),
        &raw mut m,
        &raw mut n
    );
    println!("TrainerProgress: {r} {m} {n}");
    for name in [
        "UdInitGetPersonalEditionDateW",
        "UdInitGetPersonalEditionDateOverrideW",
    ] {
        type F = unsafe extern "system" fn(P16, i32) -> i32;
        // SAFETY: a buffer and its length in characters.
        let r = unsafe { std::mem::transmute::<_, F>(find(name))(pa, 0x100) };
        println!("{name}: {r} {:?}", text(&a));
    }
    let time = |t: &FILETIME| (t.dwLowDateTime, t.dwHighDateTime);
    let (mut v, mut t) = (0x55u32, FILETIME::default());
    let r = call!(
        "UdInitGetCleanSettingsInfo",
        (*mut u32, *mut FILETIME),
        &raw mut v,
        &raw mut t
    );
    println!("CleanSettings: {r} {v:#x} {:?}", time(&t));
    let r = call!(
        "UdInitGetAutoCheckForUpdates",
        (*mut u32, *mut FILETIME),
        &raw mut v,
        &raw mut t
    );
    println!("AutoCheckForUpdates: {r} {v:#x} {:?}", time(&t));
    let mut key = w("software\\3Dconnexion");
    let r = call!(
        "UdInitGet3DxInfo",
        (*mut c_void, P16, *mut FILETIME),
        HKEY_LOCAL_MACHINE,
        key.as_mut_ptr(),
        &raw mut t
    );
    println!("3DxInfo: {r} {:?}", time(&t));
    let mut id = w("3DxService");
    let r = call!(
        "UdInitGetCfgDirW",
        (P16, P16, i32, P16, i32),
        id.as_mut_ptr(),
        pa,
        0x100,
        pb,
        0x100
    );
    println!("CfgDirW: {r} {:?} {:?}", text(&a), text(&b));
    let mut key = w("software\\3Dconnexion\\3DxWare");
    let r = call!(
        "UdInitGetProductNameHomeDirW",
        (P16, P16, i32, P16, i32),
        key.as_mut_ptr(),
        pa,
        0x100,
        pb,
        0x100
    );
    println!("ProductNameHomeDirW: {r} {:?} {:?}", text(&a), text(&b));
    for name in ["Version", "", "Nothing"] {
        let r = call!(
            "UdInitGetProductNameValueW",
            (P16, P16, P16, i32),
            key.as_mut_ptr(),
            w(name).as_mut_ptr(),
            pa,
            0x100
        );
        println!("ProductNameValueW {name:?}: {r} {:?}", text(&a));
    }
}

#[cfg(not(windows))]
fn main() {}
