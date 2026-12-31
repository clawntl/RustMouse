//! The settings functions on a scratch registry: HKCU and HKLM are
//! redirected for this process, so nothing real is read or written. One
//! test, because that redirection is per process.
#![cfg(windows)]

use std::ptr::null_mut;

use spwini::*;
use windows_sys::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RegCloseKey, RegCreateKeyW, RegDeleteTreeW,
    RegOverridePredefKey,
};

fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn p<T>(v: &mut [T]) -> Ptr<T> {
    // SAFETY: every use passes a live local large enough for the call.
    unsafe { Ptr::new(v.as_mut_ptr()) }
}

fn s(v: &[u16]) -> String {
    let n = v.iter().position(|&c| c == 0).unwrap();
    String::from_utf16_lossy(&v[..n])
}

/// Redirects both hives to `HKCU\Software\Tidy3DMouseTest-<pid>`.
struct Scratch {
    path: Vec<u16>,
    keys: [HKEY; 2],
}

impl Scratch {
    fn new() -> Self {
        let root = format!("Software\\Tidy3DMouseTest-{}", std::process::id());
        let keys = ["HKCU", "HKLM"].map(|h| {
            let mut key = null_mut();
            // SAFETY: NUL-terminated path, valid out pointer.
            let r = unsafe {
                RegCreateKeyW(
                    HKEY_CURRENT_USER,
                    w(&format!("{root}\\{h}")).as_ptr(),
                    &mut key,
                )
            };
            assert_eq!(r, 0);
            key
        });
        for (hive, key) in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
            .into_iter()
            .zip(keys)
        {
            // SAFETY: predefined key and an open key.
            assert_eq!(unsafe { RegOverridePredefKey(hive, key) }, 0);
        }
        Self {
            path: w(&root),
            keys,
        }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        // SAFETY: undoes `new`; the tree deleted is this test's own.
        unsafe {
            RegOverridePredefKey(HKEY_CURRENT_USER, null_mut());
            RegOverridePredefKey(HKEY_LOCAL_MACHINE, null_mut());
            for k in self.keys {
                RegCloseKey(k);
            }
            RegDeleteTreeW(HKEY_CURRENT_USER, self.path.as_ptr());
        }
    }
}

#[test]
fn settings() {
    let _scratch = Scratch::new();
    let mut v = [7i32];
    let (mut a, mut b) = ([0u16; 0x200], [0u16; 0x200]);

    // Nothing there yet.
    assert_eq!(UdInitGetHomeDirW(p(&mut a), 0x200, p(&mut b), 0x200), 1);
    assert_eq!((UdInitGetKeepOnTop(p(&mut v)), v[0]), (1, 7));
    assert_eq!((UdInitGetDeadBand(p(&mut v)), v[0]), (1, 0));
    assert_eq!(
        (UdInitGetCurrentConfigW(p(&mut a), 0x200), s(&a)),
        (0, "any.scg".into())
    );
    assert_eq!(UdInitGetNumDevices(), 0);
    assert_eq!(UdInitGetKeepOnTop(Ptr::NULL), 4);

    assert_eq!(UdInitSetHomeDir(p(&mut w("C:\\3Dx\\"))), 0);
    assert_eq!(
        UdInitGetHomeDirW(p(&mut a), 0x200, p(&mut b), 0x200),
        1,
        "needs both"
    );
    assert_eq!(UdInitSetVersion(p(&mut w("10.9.14"))), 0);
    assert_eq!(UdInitGetHomeDirW(p(&mut a), 0x200, p(&mut b), 0x200), 0);
    assert_eq!((s(&a), s(&b)), ("C:\\3Dx\\".into(), "10.9.14".into()));
    let (mut c, mut d) = ([0xFFu8; 16], [0xFFu8; 16]);
    assert_eq!(UdInitGetHomeDir(p(&mut c), 16, p(&mut d), 16), 0);
    assert!(c.starts_with(b"C:\\3Dx\\\0") && d.starts_with(b"10.9.14\0"));
    assert_eq!(
        UdInitGetHomeDir(p(&mut c), 3, p(&mut d), 16),
        1,
        "too small"
    );
    assert!(c.starts_with(b"C:"), "ANSI outputs stay on failure");

    assert_eq!(UdInitSetKeepOnTop(-3), 0);
    assert_eq!((UdInitGetKeepOnTop(p(&mut v)), v[0]), (0, -3));
    assert_eq!(UdInitSetLogLevel(0xAB), 0);
    assert_eq!((UdInitGetLogLevel(p(&mut v)), v[0]), (0, 0xAB));
    let mut f = [0f32];
    assert_eq!(UdInitSetNonlinearFactor(1.5), 0);
    assert_eq!((UdInitGetNonlinearFactor(p(&mut f)), f[0]), (0, 1.5));
    assert_eq!((UdInitGetControlLCDMon(p(&mut v)), v[0]), (0, 3));
    let (mut x, mut y) = ([0], [0]);
    assert_eq!(UdInitSetWndCoordinate(2, 10, -20), 0);
    assert_eq!(UdInitGetWndCoordinate(2, p(&mut x), p(&mut y)), 0);
    assert_eq!((x, y), ([10], [-20]));
    assert_eq!(UdInitSetWndCoordinate(4, 1, 1), 4);

    // Devices.
    let mut kind = [0u32];
    assert_eq!(UdInitAddDevice(p(&mut w("USB")), p(&mut w("Pro")), 6), 1);
    assert_eq!(UdInitAddDevice(p(&mut w("")), p(&mut w("Pro")), 6), 4);
    assert_eq!(
        UdInitAddDeviceEx(5, p(&mut w("COM1")), p(&mut w("Ball")), 2),
        2
    );
    assert_eq!(UdInitGetNumDevices(), 2);
    assert_eq!(
        UdInitGetDevInfoW(5, p(&mut a), p(&mut b), 0x200, p(&mut kind)),
        0
    );
    assert_eq!((s(&a), s(&b), kind), ("COM1".into(), "Ball".into(), [2]));
    assert_eq!(
        UdInitGetDevInfoW(3, p(&mut a), p(&mut b), 0x200, p(&mut kind)),
        1
    );
    assert_eq!(s(&b), "Unknown");

    // Per-app configs, case-insensitive.
    let app = || w("SLDWORKS.exe");
    assert_eq!(
        UdInitSetCurrentConfigEx(p(&mut app()), p(&mut w("sw.scg")), 1),
        0
    );
    let mut lower = w("sldworks.EXE");
    assert_eq!(
        UdInitGetCurrentConfigExW(p(&mut lower), p(&mut a), 0x200),
        0
    );
    assert_eq!(s(&a), "sw.scg");
    assert_eq!(
        UdInitEnumCurrentConfigsW(0, p(&mut a), 0x200, p(&mut b), 0x400),
        0
    );
    assert_eq!((s(&a), s(&b)), ("sldworks.exe".into(), "sw.scg".into()));
    assert_eq!(
        UdInitEnumCurrentConfigsW(1, p(&mut a), 0x200, p(&mut b), 0x400),
        1
    );

    // The locale struct: name, code, LCID.
    let mut locale = [0u16; 0x20C];
    assert_eq!(UdInitGetCurrentLocaleW(p(&mut locale)), 1);
    assert_eq!(
        (s(&locale), s(&locale[0x200..])),
        ("Unknown".into(), "en-US".into())
    );
    let mut ansi = [0u8; 0x20C];
    ansi[0x208..].copy_from_slice(&0x407u32.to_le_bytes());
    assert_eq!(UdInitSetCurrentLocale(p(&mut ansi)), 0);
    assert_eq!(UdInitGetCurrentLocaleW(p(&mut locale)), 0);
    assert_eq!((s(&locale), locale[0x208]), ("German".into(), 0x407));
    assert_eq!(s(&locale[0x200..]), "DE-DE");

    // Another settings key.
    assert_eq!(UdInitSetCurrentApp(p(&mut w("\\Other"))), 0);
    assert_eq!(UdInitGetCurrentAppW(p(&mut a), 0x200), 0);
    assert_eq!(s(&a), "software\\3Dconnexion\\3DxWare\\Other");
    assert_eq!(UdInitGetKeepOnTop(p(&mut v)), 1);
    assert_eq!(UdInitSetCurrentApp(p(&mut w(""))), 0);
    assert_eq!(UdInitGetKeepOnTop(p(&mut v)), 0);

    assert_eq!(
        UdInitClean3Dx(HKEY_CURRENT_USER, p(&mut w("Software\\Else"))),
        4
    );
    assert_eq!(UdInitClean(), 0);
    assert_eq!(UdInitGetKeepOnTop(p(&mut v)), 1);
    assert_eq!(UdInitGetHomeDirW(p(&mut a), 0x200, p(&mut b), 0x200), 1);
}
