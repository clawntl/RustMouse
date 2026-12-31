//! Drop-in `spwini.dll`: the `UdInit*` helpers around 3DxWare's registry
//! settings.
//!
//! Exported names, ordinals and x86 calling conventions are the stock DLL's
//! (`exports.txt`). Provenance for behaviour: spwini x64 of 3DxWinCore
//! 17.9.14.3006 (SHA-256 `74e1b991…6f40`), functions `0x180001170` to
//! `0x180007e00`.
//!
//! Results are 0 for success, 1 for failure and 4 for a bad argument. All
//! settings are strings under `software\3Dconnexion\3DxWare`, most of them
//! in HKCU. The functions without `W` take UTF-16 when they set and return
//! ANSI when they get, as in the stock DLL.

#![cfg(windows)]
// The exports keep their stock names.
#![allow(non_snake_case)]

mod reg;

use std::ptr::null_mut;
use std::sync::{Mutex, MutexGuard};

pub use tidy3dmouse_capi::Ptr;
use windows_sys::Win32::Foundation::FILETIME;
use windows_sys::Win32::Globalization::{CP_ACP, GetLocaleInfoW, WideCharToMultiByte};
use windows_sys::Win32::System::WindowsProgramming::GetUserNameW;

use reg::{HKEY, Hive, Key};

const OK: i32 = 0;
const FAILED: i32 = 1;
const BAD_ARGUMENT: i32 = 4;

/// Room for a number or port name, in characters.
const SMALL: usize = 0x200;

struct State {
    /// The current app's settings key (`UdInitSetCurrentApp`); empty means
    /// the default.
    base: Vec<u16>,
    /// `UdInitEnumCurrentConfigsW` in progress.
    configs: Option<Key>,
}

static STATE: Mutex<State> = Mutex::new(State {
    base: Vec::new(),
    configs: None,
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// The settings key in use.
fn base() -> Vec<u16> {
    let s = state();
    if s.base.is_empty() {
        reg::base()
    } else {
        s.base.clone()
    }
}

/// Characters without a NUL.
fn u(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

fn code(ok: bool) -> i32 {
    if ok { OK } else { FAILED }
}

fn read(hive: Hive) -> Option<Key> {
    Key::read(hive, &base())
}

fn write(hive: Hive) -> Option<Key> {
    Key::create(hive, &base())
}

/// Writes a setting.
fn put(hive: Hive, name: &str, value: &[u16]) -> i32 {
    code(write(hive).is_some_and(|k| k.set(&u(name), value)))
}

fn put_ptr(hive: Hive, name: &str, value: Ptr<u16>) -> i32 {
    value.string().map_or(BAD_ARGUMENT, |v| put(hive, name, &v))
}

/// A string for a buffer of `cap` characters, cut if necessary.
trait Text: Copy {
    /// Whether the getters store a default when they fail: the UTF-16 ones
    /// do, the ANSI ones leave the caller's buffer alone.
    const PRESETS: bool;

    fn text(s: &[u16]) -> Vec<Self>;
}

impl Text for u16 {
    const PRESETS: bool = true;

    fn text(s: &[u16]) -> Vec<u16> {
        s.to_vec()
    }
}

impl Text for u8 {
    const PRESETS: bool = false;

    fn text(s: &[u16]) -> Vec<u8> {
        let mut out = vec![0u8; s.len() * 4];
        // SAFETY: both buffers have the lengths passed; the default
        // character arguments may be null. Fails on an empty string.
        let n = unsafe {
            WideCharToMultiByte(
                CP_ACP,
                0,
                s.as_ptr(),
                s.len() as i32,
                out.as_mut_ptr(),
                out.len() as i32,
                std::ptr::null(),
                null_mut(),
            )
        };
        out.truncate(n.max(0) as usize);
        out
    }
}

/// Room of a caller's buffer in characters.
fn room(cap: i32) -> usize {
    cap.max(0) as usize
}

fn store<T: Text + Default>(out: Ptr<T>, cap: i32, s: &[u16]) {
    let cap = room(cap);
    if cap > 0 {
        let mut t = T::text(s);
        t.truncate(cap - 1);
        t.push(T::default());
        out.set_all(&t);
    }
}

/// Stores the default of a getter that may fail.
fn preset<T: Text + Default>(out: Ptr<T>, cap: i32, s: &[u16]) {
    if T::PRESETS {
        store(out, cap, s);
    }
}

/// The start of a string as a number, like `atol`: 0 if there is none.
fn number(s: &[u16]) -> i32 {
    let s = String::from_utf16_lossy(s);
    let s = s.trim_start();
    let digits = s.strip_prefix(['-', '+']).unwrap_or(s);
    let n = digits.bytes().take_while(u8::is_ascii_digit).count();
    let v = digits[..n].bytes().fold(0i32, |v, d| {
        v.wrapping_mul(10).wrapping_add((d - b'0').into())
    });
    if s.starts_with('-') {
        v.wrapping_neg()
    } else {
        v
    }
}

fn hex(s: &[u16]) -> i32 {
    let s = String::from_utf16_lossy(s);
    let s = s.trim_start();
    let s = s.strip_prefix("0x").unwrap_or(s);
    s.chars()
        .map_while(|c| c.to_digit(16))
        .fold(0u32, |v, d| v << 4 | d) as i32
}

/// Reads a setting as a number.
fn get(hive: Hive, name: &str, parse: fn(&[u16]) -> i32) -> Option<i32> {
    read(hive)?.string(name, SMALL).map(|s| parse(&s))
}

/// A number from HKCU. The output keeps its value if there is none.
fn get_user(name: &str, out: Ptr<i32>, parse: fn(&[u16]) -> i32) -> i32 {
    if out.is_null() {
        return BAD_ARGUMENT;
    }
    match get(Hive::User, name, parse) {
        Some(v) => {
            out.set(v);
            OK
        }
        None => FAILED,
    }
}

/// A number from HKCU or else HKLM, preset to 0. With `by_key` HKLM counts
/// only if the HKCU key does not exist.
fn get_either(name: &str, out: Ptr<i32>, by_key: bool) -> i32 {
    if out.is_null() {
        return BAD_ARGUMENT;
    }
    out.set(0);
    let user = get(Hive::User, name, number);
    let settled = by_key && read(Hive::User).is_some();
    let value = if settled {
        user
    } else {
        user.or_else(|| get(Hive::Machine, name, number))
    };
    match value {
        Some(v) => {
            out.set(v);
            OK
        }
        None => FAILED,
    }
}

/// Two strings from one key; both must be there.
fn pair(key: Option<Key>, names: [&str; 2], caps: [i32; 2]) -> Option<[Vec<u16>; 2]> {
    let key = key?;
    Some([
        key.string(names[0], room(caps[0]))?,
        key.string(names[1], room(caps[1]))?,
    ])
}

/// Stores two strings, cleared first.
fn store_pair<T: Text + Default>(
    out: [Ptr<T>; 2],
    caps: [i32; 2],
    find: impl FnOnce() -> Option<[Vec<u16>; 2]>,
) -> i32 {
    if out[0].is_null() || out[1].is_null() {
        return BAD_ARGUMENT;
    }
    preset(out[0], caps[0], &[]);
    preset(out[1], caps[1], &[]);
    let Some([a, b]) = find() else {
        return FAILED;
    };
    store(out[0], caps[0], &a);
    store(out[1], caps[1], &b);
    OK
}

fn home_dir<T: Text + Default>(dir: Ptr<T>, dir_cap: i32, ver: Ptr<T>, ver_cap: i32) -> i32 {
    let caps = [dir_cap, ver_cap];
    store_pair([dir, ver], caps, || {
        [Hive::Machine, Hive::User]
            .into_iter()
            .find_map(|h| pair(read(h), ["Home Directory", "Version"], caps))
    })
}

fn device_key(index: i32) -> Vec<u16> {
    u(&format!("Device {index}"))
}

/// Writes a device's values.
fn put_device(key: &Key, port: &[u16], name: &[u16], kind: u32) -> bool {
    key.set(&u("Comm Port"), port)
        && key.set(&u("Device String"), name)
        && key.set(&u("Device Type"), &u(&(kind as i32).to_string()))
}

/// Port and name arguments of the device functions.
fn device_args(port: Ptr<u16>, name: Ptr<u16>) -> Option<(Vec<u16>, Vec<u16>)> {
    let port = port.string().filter(|p| !p.is_empty())?;
    Some((port, name.string()?))
}

fn device_info<T: Text + Default>(
    index: i32,
    port: Ptr<T>,
    name: Ptr<T>,
    cap: i32,
    kind: Ptr<u32>,
) -> i32 {
    if index < 1 || port.is_null() || name.is_null() || kind.is_null() {
        return BAD_ARGUMENT;
    }
    kind.set(0);
    preset(name, cap, &u("Unknown"));
    let found = [Hive::User, Hive::Machine].into_iter().find_map(|h| {
        let key = read(h)?.sub(&device_key(index))?;
        Some((
            key.string("Comm Port", SMALL)?,
            key.string("Device String", room(cap))?,
            key.string("Device Type", SMALL)?,
        ))
    });
    let Some((p, n, k)) = found else {
        return FAILED;
    };
    store(port, SMALL as i32, &p);
    store(name, cap, &n);
    kind.set(number(&k) as u32);
    OK
}

/// Name, `ll-CC` code and LCID of the language set.
fn locale() -> (Vec<u16>, Vec<u16>, i32, i32) {
    let Some(id) = get(Hive::User, "CurrentLocale", number) else {
        return (u("Unknown"), u("en-US"), -1, FAILED);
    };
    let info = |kind: u32| {
        let mut buf = [0u16; SMALL];
        // SAFETY: `buf` has the length passed.
        let n = unsafe { GetLocaleInfoW(id as u32, kind, buf.as_mut_ptr(), buf.len() as i32) };
        // The count includes the NUL.
        buf[..(n.max(1) - 1) as usize].to_vec()
    };
    // LOCALE_SENGLANGUAGE, and the first two letters of
    // LOCALE_SABBREVLANGNAME and LOCALE_SABBREVCTRYNAME.
    let mut code: Vec<u16> = info(3).into_iter().take(2).collect();
    code.push(b'-'.into());
    code.extend(info(7).into_iter().take(2));
    (info(0x1001), code, id, OK)
}

/// The struct has room for 0x200 characters of name, 8 of code, then the
/// LCID.
fn store_locale<T: Text + Default>(out: Ptr<T>) -> i32 {
    if out.is_null() {
        return BAD_ARGUMENT;
    }
    let (name, code, id, result) = locale();
    let size = size_of::<T>();
    store(out, 0x200, &name);
    store(out.at::<T>(0x200 * size), 8, &code);
    out.at::<i32>(0x208 * size).set(id);
    result
}

fn current_config<T: Text + Default>(out: Ptr<T>, cap: i32) -> i32 {
    if out.is_null() {
        return BAD_ARGUMENT;
    }
    let default = u("any.scg");
    preset(out, cap, &default);
    // A missing key is fine, a missing value is not.
    let value = match read(Hive::User) {
        None => Some(default),
        Some(k) => k.string("Config", room(cap)),
    };
    if let Some(v) = &value {
        store(out, cap, v);
    }
    code(value.is_some())
}

fn lower(s: &[u16]) -> Vec<u16> {
    u(&String::from_utf16_lossy(s).to_lowercase())
}

/// Per-app setting in the subkey `group`.
fn put_app(group: &str, app: Ptr<u16>, value: Ptr<u16>) -> i32 {
    let (Some(app), Some(value)) = (app.string(), value.string()) else {
        return BAD_ARGUMENT;
    };
    let key = write(Hive::User).and_then(|k| k.sub_create(&u(group)));
    code(key.is_some_and(|k| k.set(&lower(&app), &value)))
}

fn get_app<T: Text + Default>(group: &str, app: &[u16], out: Ptr<T>, cap: i32) -> i32 {
    if app.is_empty() || out.is_null() {
        return BAD_ARGUMENT;
    }
    let value = read(Hive::User)
        .and_then(|k| k.sub(&u(group)))
        .and_then(|k| k.bytes(&lower(app), (room(cap) * 2) as u32));
    match value {
        Some(v) => {
            store(out, cap, &reg::characters(&v));
            OK
        }
        None => FAILED,
    }
}

fn window_values(kind: i32) -> Option<[String; 2]> {
    let size = match kind {
        1 => "Tiny",
        2 => "Small",
        3 => "Large",
        _ => return None,
    };
    Some(["X", "Y"].map(|axis| format!("{size} Window {axis}")))
}

fn user_name<T: Text + Default>(out: Ptr<T>, cap: u32) -> i32 {
    if out.is_null() {
        return BAD_ARGUMENT;
    }
    let out_cap = i32::try_from(cap).unwrap_or(i32::MAX);
    preset(out, out_cap, &u("none"));
    let mut buf = [0u16; 0x101];
    let mut len = buf.len() as u32;
    // SAFETY: `buf` has `len` characters.
    let ok = unsafe { GetUserNameW(buf.as_mut_ptr(), &mut len) } != 0 && len <= cap;
    if ok {
        // The count includes the NUL.
        store(out, out_cap, &buf[..len.max(1) as usize - 1]);
    }
    code(ok)
}

fn current_app<T: Text + Default>(out: Ptr<T>, cap: i32) -> i32 {
    if out.is_null() {
        return BAD_ARGUMENT;
    }
    store(out, cap, &base());
    OK
}

/// A string setting; the buffer has `cap` characters.
fn get_string(hive: Hive, sub: Option<&str>, name: &str, out: Ptr<u16>, cap: i32) -> i32 {
    if out.is_null() {
        return BAD_ARGUMENT;
    }
    let key = read(hive).and_then(|k| match sub {
        Some(s) => k.sub(&u(s)),
        None => Some(k),
    });
    match key.and_then(|k| k.string(name, room(cap))) {
        Some(v) => {
            store(out, cap, &v);
            OK
        }
        None => FAILED,
    }
}

/// Looks for the installed 3DxWare 10 in the list of programs.
fn installed(caps: [i32; 2]) -> Option<[Vec<u16>; 2]> {
    [
        "SOFTWARE\\Wow6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall",
    ]
    .into_iter()
    .filter_map(|list| Key::read(Hive::Machine, &u(list)))
    .find_map(|list| {
        let wanted = u("3Dconnexion 3DxWare 10");
        let program = list
            .subkeys()
            .filter_map(|name| list.sub(&name))
            .find(|k| k.string("DisplayName", SMALL).as_ref() == Some(&wanted))?;
        let value = |name, cap, missing: &str| {
            let v = program.string(name, room(cap));
            v.unwrap_or_else(|| {
                u(&format!(
                    "3Dconnexion 3DxWare 10 {missing} missing from reg"
                ))
            })
        };
        Some([
            value("InstallLocation", caps[0], "InstallLocation"),
            value("DisplayVersion", caps[1], "Version"),
        ])
    })
}

fn is_3dx_path(path: Ptr<u16>) -> Option<Vec<u16>> {
    let path = path.string()?;
    let wanted = u("3Dconnexion");
    path.windows(wanted.len())
        .any(|w| w == wanted)
        .then_some(path)
}

/// Defines exported functions with the stock name; a panic becomes
/// [`FAILED`]. `system` functions are `__stdcall` on x86, `C` ones
/// `__cdecl`.
macro_rules! export {
    ($abi:literal; $(
        $(#[$meta:meta])*
        fn $name:ident($($arg:ident: $ty:ty),* $(,)?) -> i32 $body:block
    )*) => { $(
        $(#[$meta])*
        #[unsafe(no_mangle)]
        pub extern $abi fn $name($($arg: $ty),*) -> i32 {
            let run = std::panic::AssertUnwindSafe(move || -> i32 { $body });
            std::panic::catch_unwind(run).unwrap_or(FAILED)
        }
    )* };
}

/// Pairs of functions for a number in HKCU.
macro_rules! numbers {
    ($($set:ident $get:ident $name:literal)*) => {
        export! { "system"; $(
            fn $set(value: i32) -> i32 {
                put(Hive::User, $name, &u(&value.to_string()))
            }
            fn $get(value: Ptr<i32>) -> i32 {
                get_user($name, value, number)
            }
        )* }
    };
}

numbers! {
    UdInitSetKeepOnTop UdInitGetKeepOnTop "Keep On Top"
    UdInitSetDisplayAtStartup UdInitGetDisplayAtStartup "Display Window At Startup"
    UdInitSetLinear UdInitGetLinear "Linear SpaceMouse Data"
    UdInitSetDisableBeeps UdInitGetDisableBeeps "Disable Beeps"
    UdInitSetDisableLEDs UdInitGetDisableLEDs "Disable LEDs"
    UdInitSetSearchWarnOpt UdInitGetSearchWarnOpt "Search Warning Option"
    UdInitSetAutoSave UdInitGetAutoSave "AutoSave"
}

export! { "C";
    /// Opens the settings key for the caller, writable unless `read_only`.
    /// Returns whether that failed.
    fn UdInitOpenSpwKey(root: HKEY, key: Ptr<HKEY>, read_only: i32) -> i32 {
        if key.is_null() {
            return FAILED;
        }
        let root = Hive::App(root);
        let opened = if read_only != 0 {
            Key::read(root, &base())
        } else {
            Key::write(root, &base())
        };
        let ok = opened.is_some();
        key.set(opened.map_or(null_mut(), Key::into_raw));
        code(ok)
    }

    /// Creates or opens the settings key for the caller.
    fn UdInitCreateSpwKey(root: HKEY, key: Ptr<HKEY>) -> i32 {
        if key.is_null() {
            return FAILED;
        }
        let created = Key::create(Hive::App(root), &base());
        let ok = created.is_some();
        key.set(created.map_or(null_mut(), Key::into_raw));
        code(ok)
    }

    fn UdInitSetValue(key: HKEY, name: Ptr<u16>, value: Ptr<u16>) -> i32 {
        match (name.string(), value.string()) {
            (Some(n), Some(v)) => code(reg::set(key, &n, &v)),
            _ => FAILED,
        }
    }
}

export! { "system";
    /// Deletes every 3DxWare setting of the user and the machine.
    fn UdInitClean() -> i32 {
        let mut ok = true;
        for hive in [Hive::User, Hive::Machine] {
            for path in [
                "software\\3Dconnexion\\3DxWare",
                "software\\Wow6432Node\\3Dconnexion\\3DxWare",
            ] {
                ok &= reg::delete(hive, &u(path), false);
            }
        }
        code(ok)
    }

    /// Deletes a key whose path contains "3Dconnexion".
    fn UdInitClean3Dx(root: HKEY, path: Ptr<u16>) -> i32 {
        match is_3dx_path(path) {
            Some(p) => code(reg::delete(Hive::App(root), &p, true)),
            None => BAD_ARGUMENT,
        }
    }

    fn UdInitSetHomeDir(dir: Ptr<u16>) -> i32 {
        put_ptr(Hive::Machine, "Home Directory", dir)
    }

    fn UdInitSetVersion(version: Ptr<u16>) -> i32 {
        put_ptr(Hive::Machine, "Version", version)
    }

    fn UdInitGetHomeDir(dir: Ptr<u8>, dir_cap: i32, version: Ptr<u8>, version_cap: i32) -> i32 {
        home_dir(dir, dir_cap, version, version_cap)
    }

    fn UdInitGetHomeDirW(dir: Ptr<u16>, dir_cap: i32, version: Ptr<u16>, version_cap: i32) -> i32 {
        home_dir(dir, dir_cap, version, version_cap)
    }

    fn UdInitGet3DxSoftwareHomeDirVersionW(
        dir: Ptr<u16>, dir_cap: i32, version: Ptr<u16>, version_cap: i32
    ) -> i32 {
        let caps = [dir_cap, version_cap];
        store_pair([dir, version], caps, || installed(caps))
    }

    fn UdInitGetProductNameHomeDirW(
        path: Ptr<u16>, dir: Ptr<u16>, dir_cap: i32, version: Ptr<u16>, version_cap: i32
    ) -> i32 {
        let Some(path) = path.string() else {
            return BAD_ARGUMENT;
        };
        let caps = [dir_cap, version_cap];
        store_pair([dir, version], caps, || {
            pair(Key::read(Hive::Machine, &path), ["Home Directory", "Version"], caps)
        })
    }

    /// Any string value under HKLM; an empty name is the default value.
    fn UdInitGetProductNameValueW(
        path: Ptr<u16>, name: Ptr<u16>, value: Ptr<u16>, cap: i32
    ) -> i32 {
        let (Some(path), Some(name), false) = (path.string(), name.string(), value.is_null())
        else {
            return BAD_ARGUMENT;
        };
        let found = Key::read(Hive::Machine, &path)
            .and_then(|k| k.bytes(&name, (room(cap) * 2) as u32));
        store(value, cap, &reg::characters(found.as_deref().unwrap_or_default()));
        code(found.is_some())
    }

    fn UdInitGetCfgDirW(
        id: Ptr<u16>, name: Ptr<u16>, name_cap: i32, path: Ptr<u16>, path_cap: i32
    ) -> i32 {
        let caps = [name_cap, path_cap];
        store_pair([name, path], caps, || {
            let id = id.string()?;
            [Hive::Machine, Hive::User].into_iter().find_map(|h| {
                let key = read(h)?.sub(&u("CfgDirList"))?.sub(&id);
                pair(key, ["Name", "Path"], caps)
            })
        })
    }

    /// Adds a device under the first free number, which is returned; -1 on
    /// failure.
    fn UdInitAddDevice(port: Ptr<u16>, name: Ptr<u16>, kind: u32) -> i32 {
        let Some((port, name)) = device_args(port, name) else {
            return BAD_ARGUMENT;
        };
        let add = || {
            let key = write(Hive::User)?;
            let index = (1..100).find(|&i| key.sub_write(&device_key(i)).is_none())?;
            let ok = key.set(&u("NumDevices"), &u(&index.to_string()))
                && put_device(&key.sub_create(&device_key(index))?, &port, &name, kind);
            ok.then_some(index)
        };
        add().unwrap_or(-1)
    }

    /// Adds or replaces device `index`; returns the new device count, -1 on
    /// failure.
    fn UdInitAddDeviceEx(index: i32, port: Ptr<u16>, name: Ptr<u16>, kind: u32) -> i32 {
        let Some((port, name)) = device_args(port, name).filter(|_| index >= 1) else {
            return BAD_ARGUMENT;
        };
        let add = || {
            let key = write(Hive::User)?;
            let path = device_key(index);
            let device = match key.sub_write(&path) {
                Some(d) => d,
                None => {
                    let d = key.sub_create(&path)?;
                    d.set(&u("Priority"), &u("A")).then_some(d)?
                }
            };
            let count = key.string("NumDevices", SMALL).map_or(0, |n| number(&n));
            let count = count.wrapping_add(1);
            let ok = key.set(&u("NumDevices"), &u(&count.to_string()))
                && put_device(&device, &port, &name, kind);
            ok.then_some(count)
        };
        add().unwrap_or(-1)
    }

    fn UdInitGetNumDevices() -> i32 {
        get(Hive::User, "NumDevices", number)
            .or_else(|| get(Hive::Machine, "NumDevices", number))
            .unwrap_or(0)
    }

    fn UdInitSetDevInfo(index: i32, port: Ptr<u16>, name: Ptr<u16>, kind: u32) -> i32 {
        let Some((port, name)) = device_args(port, name).filter(|_| index >= 1) else {
            return BAD_ARGUMENT;
        };
        let key = write(Hive::User).and_then(|k| k.sub_create(&device_key(index)));
        code(key.is_some_and(|k| put_device(&k, &port, &name, kind)))
    }

    fn UdInitGetDevInfo(
        index: i32, port: Ptr<u8>, name: Ptr<u8>, cap: i32, kind: Ptr<u32>
    ) -> i32 {
        device_info(index, port, name, cap, kind)
    }

    fn UdInitGetDevInfoW(
        index: i32, port: Ptr<u16>, name: Ptr<u16>, cap: i32, kind: Ptr<u32>
    ) -> i32 {
        device_info(index, port, name, cap, kind)
    }

    /// Takes the ANSI struct of `UdInitGetCurrentLocale`; only its LCID
    /// counts.
    fn UdInitSetCurrentLocale(locale: Ptr<u8>) -> i32 {
        match locale.at::<i32>(0x208).get() {
            Some(id) => put(Hive::User, "CurrentLocale", &u(&id.to_string())),
            None => BAD_ARGUMENT,
        }
    }

    fn UdInitGetCurrentLocale(locale: Ptr<u8>) -> i32 {
        store_locale(locale)
    }

    fn UdInitGetCurrentLocaleW(locale: Ptr<u16>) -> i32 {
        store_locale(locale)
    }

    /// The second argument must not be 0; the stock DLL does not use it
    /// otherwise.
    fn UdInitSetCurrentConfig(config: Ptr<u16>, size: usize) -> i32 {
        if size == 0 {
            return BAD_ARGUMENT;
        }
        put_ptr(Hive::User, "Config", config)
    }

    fn UdInitGetCurrentConfig(config: Ptr<u8>, cap: i32) -> i32 {
        current_config(config, cap)
    }

    fn UdInitGetCurrentConfigW(config: Ptr<u16>, cap: i32) -> i32 {
        current_config(config, cap)
    }

    fn UdInitSetCurrentConfigEx(app: Ptr<u16>, config: Ptr<u16>, size: usize) -> i32 {
        if size == 0 {
            return BAD_ARGUMENT;
        }
        put_app("Applications", app, config)
    }

    /// The stock function looks up an uninitialised name instead of `app`
    /// [observed at x64 `0x180003950`]; this one does what was meant.
    fn UdInitGetCurrentConfigEx(app: Ptr<u8>, config: Ptr<u8>, cap: i32) -> i32 {
        let app: Vec<u16> = app.string().unwrap_or_default().into_iter().map(u16::from).collect();
        get_app("Applications", &app, config, cap)
    }

    fn UdInitGetCurrentConfigExW(app: Ptr<u16>, config: Ptr<u16>, cap: i32) -> i32 {
        get_app("Applications", &app.string().unwrap_or_default(), config, cap)
    }

    fn UdInitSetDisabledConfigsW(app: Ptr<u16>, configs: Ptr<u16>) -> i32 {
        put_app("Disabled Configurations", app, configs)
    }

    fn UdInitGetDisabledConfigsW(app: Ptr<u16>, configs: Ptr<u16>, cap: i32) -> i32 {
        get_app("Disabled Configurations", &app.string().unwrap_or_default(), configs, cap)
    }

    /// Lists the per-app configs: index 0 starts over, a negative one ends
    /// the listing. `size` is in bytes.
    fn UdInitEnumCurrentConfigsW(
        index: i32, app: Ptr<u16>, app_cap: i32, config: Ptr<u16>, size: i32
    ) -> i32 {
        if app.is_null() || config.is_null() || app_cap < 1 || size < 1 {
            return BAD_ARGUMENT;
        }
        let path = base();
        let mut s = state();
        if index < 1 {
            s.configs = None;
        }
        if index < 0 {
            return OK;
        }
        if s.configs.is_none() {
            s.configs = Key::read(Hive::User, &path).and_then(|k| k.sub(&u("Applications")));
        }
        let Some(key) = &s.configs else {
            return FAILED;
        };
        match key.value_at(index as u32, app_cap as u32, size as u32) {
            Ok((name, value)) => {
                store(app, app_cap, &name);
                store(config, size / 2, &reg::characters(&value));
                OK
            }
            Err(end) => {
                if end {
                    s.configs = None;
                }
                // The stock DLL reports only the end; a too small buffer
                // looks like success to its callers.
                code(!end)
            }
        }
    }

    /// Position of the driver's window: `kind` 1 tiny, 2 small, 3 large.
    fn UdInitSetWndCoordinate(kind: i32, x: i32, y: i32) -> i32 {
        let Some([nx, ny]) = window_values(kind) else {
            return BAD_ARGUMENT;
        };
        let ok = put(Hive::User, &nx, &u(&x.to_string())) == OK;
        code(ok && put(Hive::User, &ny, &u(&y.to_string())) == OK)
    }

    fn UdInitGetWndCoordinate(kind: i32, x: Ptr<i32>, y: Ptr<i32>) -> i32 {
        let (Some([nx, ny]), false, false) = (window_values(kind), x.is_null(), y.is_null())
        else {
            return BAD_ARGUMENT;
        };
        match get_user(&nx, x, number) {
            OK => get_user(&ny, y, number),
            e => e,
        }
    }

    fn UdInitGetCurrentUser(name: Ptr<u8>, cap: u32) -> i32 {
        user_name(name, cap)
    }

    fn UdInitGetCurrentUserW(name: Ptr<u16>, cap: u32) -> i32 {
        user_name(name, cap)
    }

    /// Makes the settings functions use a subkey: `suffix` is appended to
    /// the default key path, so it starts with a backslash.
    fn UdInitSetCurrentApp(suffix: Ptr<u16>) -> i32 {
        let Some(suffix) = suffix.string() else {
            return BAD_ARGUMENT;
        };
        let mut path = reg::base();
        path.extend(suffix);
        state().base = path;
        OK
    }

    fn UdInitGetCurrentApp(path: Ptr<u8>, cap: i32) -> i32 {
        current_app(path, cap)
    }

    fn UdInitGetCurrentAppW(path: Ptr<u16>, cap: i32) -> i32 {
        current_app(path, cap)
    }

    /// Always fails, as in the stock DLL.
    fn UdInitSetQuickTipEnabled(_value: i32) -> i32 {
        FAILED
    }

    /// Always fails, as in the stock DLL.
    fn UdInitGetQuickTipEnabled(_value: Ptr<i32>) -> i32 {
        FAILED
    }

    fn UdInitSetDeadBand(value: i32) -> i32 {
        put(Hive::User, "DeadBand", &u(&value.to_string()))
    }

    fn UdInitGetDeadBand(value: Ptr<i32>) -> i32 {
        get_either("DeadBand", value, false)
    }

    fn UdInitSetUSBDataRate(value: i32) -> i32 {
        put(Hive::User, "USBDataRate", &u(&value.to_string()))
    }

    fn UdInitGetUSBDataRate(value: Ptr<i32>) -> i32 {
        get_either("USBDataRate", value, false)
    }

    fn UdInitGetCatiaLocaleNumber(value: Ptr<i32>) -> i32 {
        get_either("CATIALocale", value, false)
    }

    fn UdInitSetDisableOnScreenDisplay(value: i32) -> i32 {
        put(Hive::User, "Disable OnScreenDisplay", &u(&value.to_string()))
    }

    fn UdInitGetDisableOnScreenDisplay(value: Ptr<i32>) -> i32 {
        get_either("Disable OnScreenDisplay", value, true)
    }

    fn UdInitSetDisableRadialMenus(value: i32) -> i32 {
        put(Hive::User, "Disable RadialMenus", &u(&value.to_string()))
    }

    fn UdInitGetDisableRadialMenus(value: Ptr<i32>) -> i32 {
        get_either("Disable RadialMenus", value, true)
    }

    fn UdInitGetDisableCATIASMProIsSPP(value: Ptr<i32>) -> i32 {
        get_either("Disable CATIA SMPro is SPP", value, true)
    }

    fn UdInitSetCapturedKeysEnabled(value: i32) -> i32 {
        put(Hive::User, "Captured Keys Enabled", &u(&value.to_string()))
    }

    fn UdInitGetCapturedKeysEnabled(value: Ptr<i32>) -> i32 {
        value.set(1);
        get_user("Captured Keys Enabled", value, number)
    }

    fn UdInitSetLogLevel(value: u32) -> i32 {
        put(Hive::User, "LogLevel", &u(&format!("{value:x}")))
    }

    fn UdInitGetLogLevel(value: Ptr<i32>) -> i32 {
        get_user("LogLevel", value, hex)
    }

    fn UdInitSetLCDLayout(value: u32) -> i32 {
        put(Hive::User, "LCD Layout", &u(&format!("{value:x}")))
    }

    fn UdInitGetLCDLayout(value: Ptr<i32>) -> i32 {
        get_user("LCD Layout", value, hex)
    }

    /// 3 if neither hive has the value, but only if both have the key.
    fn UdInitGetControlLCDMon(value: Ptr<i32>) -> i32 {
        if value.is_null() {
            return BAD_ARGUMENT;
        }
        for hive in [Hive::User, Hive::Machine] {
            let Some(key) = read(hive) else {
                return FAILED;
            };
            if let Some(v) = key.string("Control LCDMon", SMALL) {
                value.set(hex(&v));
                return OK;
            }
        }
        value.set(3);
        OK
    }

    fn UdInitSetNonlinearFactor(value: f32) -> i32 {
        put(Hive::User, "Nonlinear Factor", &u(&format!("{value:.6}")))
    }

    fn UdInitGetNonlinearFactor(value: Ptr<f32>) -> i32 {
        if value.is_null() {
            return BAD_ARGUMENT;
        }
        let text = read(Hive::User).and_then(|k| k.string("Nonlinear Factor", SMALL));
        let Some(text) = text else {
            return FAILED;
        };
        // Like scanf, text that is no number leaves the output alone.
        if let Ok(v) = String::from_utf16_lossy(&text).trim().parse() {
            value.set(v);
        }
        OK
    }

    fn UdInitSetLogFileW(path: Ptr<u16>) -> i32 {
        // Null is a failure here, not a bad argument.
        path.string().map_or(FAILED, |p| put(Hive::User, "LogFile", &p))
    }

    /// The buffer has room for 260 characters.
    fn UdInitGetLogFileW(path: Ptr<u16>) -> i32 {
        get_string(Hive::User, None, "LogFile", path, 0x104)
    }

    /// Progress of the 3DxTrainer, for the machine and the user.
    fn UdInitGetTrainerProgress(machine: Ptr<i32>, user: Ptr<i32>) -> i32 {
        for (hive, out) in [(Hive::Machine, machine), (Hive::User, user)] {
            let progress = Key::read(hive, &u("software\\3Dconnexion\\3DxTrainer"))
                .and_then(|k| k.string("Progress", SMALL));
            out.set(progress.map_or(0, |p| number(&p)));
        }
        OK
    }

    fn UdInitGetPersonalEditionDateW(date: Ptr<u16>, cap: i32) -> i32 {
        store(date, cap, &[]);
        get_string(Hive::Machine, Some("PersonalEdition"), "Date", date, cap)
    }

    fn UdInitSetPersonalEditionDateW(date: Ptr<u16>) -> i32 {
        set_edition(Hive::Machine, "Date", date)
    }

    fn UdInitGetPersonalEditionDateOverrideW(date: Ptr<u16>, cap: i32) -> i32 {
        store(date, cap, &[]);
        get_string(Hive::User, Some("PersonalEdition"), "DateOverride", date, cap)
    }

    fn UdInitSetPersonalEditionDateOverrideW(date: Ptr<u16>) -> i32 {
        set_edition(Hive::User, "DateOverride", date)
    }

    /// The `CleanSettings` marker the installer leaves, and its time.
    fn UdInitGetCleanSettingsInfo(value: Ptr<u8>, time: Ptr<FILETIME>) -> i32 {
        if value.is_null() && time.is_null() {
            return BAD_ARGUMENT;
        }
        let Some(key) = read(Hive::Machine).and_then(|k| k.sub(&u("CleanSettings"))) else {
            return FAILED;
        };
        let (v, t) = (key.bytes(&[], 4), key.last_write());
        if let Some(v) = &v {
            value.set_all(v);
        }
        if let Some(t) = t {
            time.set(t);
        }
        code(v.is_some() && t.is_some())
    }

    /// When `SOFTWARE\3Dconnexion` was last changed. The path must contain
    /// "3Dconnexion" but is not used otherwise, as in the stock DLL.
    fn UdInitGet3DxInfo(root: HKEY, path: Ptr<u16>, time: Ptr<FILETIME>) -> i32 {
        if (root.is_null() && time.is_null()) || is_3dx_path(path).is_none() {
            return BAD_ARGUMENT;
        }
        let t = Key::read(Hive::App(root), &u("SOFTWARE\\3Dconnexion"))
            .and_then(|k| k.last_write());
        if let Some(t) = t {
            time.set(t);
        }
        code(t.is_some())
    }

    fn UdInitGetAutoCheckForUpdates(value: Ptr<i32>, time: Ptr<FILETIME>) -> i32 {
        if value.is_null() {
            return BAD_ARGUMENT;
        }
        let Some(key) = read(Hive::Machine).and_then(|k| k.sub(&u("AutoCheckForUpdates"))) else {
            return FAILED;
        };
        let (v, t) = (key.string("", 0x82), key.last_write());
        if let Some(t) = t {
            time.set(t);
        }
        if let Some(v) = &v {
            value.set(number(v));
        }
        code(v.is_some() && t.is_some())
    }
}

/// Sets a value in `PersonalEdition`, which must exist.
fn set_edition(hive: Hive, name: &str, date: Ptr<u16>) -> i32 {
    let Some(date) = date.string() else {
        return BAD_ARGUMENT;
    };
    let key = Key::write(hive, &base()).and_then(|k| k.sub_write(&u("PersonalEdition")));
    code(key.is_some_and(|k| k.set(&u(name), &date)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        for (s, v) in [("12", 12), (" -7x", -7), ("", 0), ("abc", 0), ("+3", 3)] {
            assert_eq!(number(&u(s)), v, "{s:?}");
        }
        assert_eq!(hex(&u("0x1F")), 0x1F);
        assert_eq!(hex(&u("ffffffff")), -1);
    }
}
