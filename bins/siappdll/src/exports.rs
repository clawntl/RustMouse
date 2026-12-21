//! The exported functions, except `SiSync*` (see [`crate::sync`]).
//!
//! Every function catches panics and returns an error instead, and leaves
//! its result in `SpwErrorVal` where the stock DLL does.

use std::ffi::{CStr, c_int};
use std::ptr::null_mut;
use std::sync::Mutex;
use std::sync::atomic::{AtomicI32, Ordering};

use rustmouse_spw_proto::command::{DevPort, DeviceInfoReply, DevicePortReply, DriverInfoReply};
use rustmouse_spw_proto::event::kind;
use rustmouse_spw_proto::{Command, OpenTarget, Reader, Writer};
use windows_sys::Win32::Globalization::{CP_ACP, MultiByteToWideChar, WideCharToMultiByte};
use windows_sys::Win32::UI::Shell::ExtractIconW;
use windows_sys::Win32::UI::WindowsAndMessaging::HICON;

use crate::client::{OpenParams, err, lock};
use crate::hints::{self, Key, Value};
use crate::types::{Handler, Handlers, OpenData, Ptr, SiGetEventData, SiSpwEvent};
use crate::{events, poll, registry};

/// The error of the last call (`SpwErrorString` explains it). Apps import
/// this variable.
#[unsafe(no_mangle)]
pub static SpwErrorVal: AtomicI32 = AtomicI32::new(0);

/// Defines exported functions: `extern "system"`, stock name, panics
/// caught. A function that fails that way returns [`err::INTERNAL`], or the
/// value given after `else`.
macro_rules! export {
    ($(
        $(#[$meta:meta])*
        fn $name:ident($($arg:ident: $ty:ty),* $(,)?) -> $ret:ty $(, else $default:expr;)? $body:block
    )*) => { $(
        $(#[$meta])*
        #[unsafe(no_mangle)]
        #[allow(clippy::too_many_arguments)]
        pub extern "system" fn $name($($arg: $ty),*) -> $ret {
            let run = std::panic::AssertUnwindSafe(move || -> $ret { $body });
            std::panic::catch_unwind(run).unwrap_or_else(|_| {
                $crate::exports::done(Err($crate::client::err::INTERNAL));
                #[allow(unused_variables)]
                let failed = $crate::client::err::INTERNAL;
                $(let failed = $default;)?
                failed
            })
        }
    )* };
}
pub(crate) use export;

/// Stores a result in `SpwErrorVal` and returns its code.
pub(crate) fn done(r: Result<(), i32>) -> i32 {
    let code = r.err().unwrap_or(err::OK);
    SpwErrorVal.store(code, Ordering::Relaxed);
    code
}

/// Like [`done`], for functions that return a handle, count or index.
fn value<T>(r: Result<T, i32>, failed: T) -> T {
    match r {
        Ok(v) => {
            done(Ok(()));
            v
        }
        Err(e) => {
            done(Err(e));
            failed
        }
    }
}

/// A handler registered with `RegisterCallback`: `int f(SiSpwEvent*, void*
/// data)`, `__stdcall` (x86 `0x100428f0` leaves the stack to it).
type Callback = unsafe extern "system" fn(*mut SiSpwEvent, *mut u8) -> c_int;

#[derive(Clone, Copy)]
struct Registered {
    func: Option<Callback>,
    data: *mut u8,
}

// SAFETY: the data pointer is only handed back to the app's callback.
unsafe impl Send for Registered {}

static CALLBACK: Mutex<Registered> = Mutex::new(Registered {
    func: None,
    data: null_mut(),
});

fn callback() -> std::sync::MutexGuard<'static, Registered> {
    CALLBACK.lock().unwrap_or_else(|e| e.into_inner())
}

/// A string in the ANSI code page as UTF-16.
fn from_ansi(s: &[u8]) -> Vec<u16> {
    let mut out = vec![0u16; s.len()];
    let len = s.len() as i32;
    // SAFETY: both buffers have the lengths passed; UTF-16 never needs more
    // units than the ANSI string has bytes. Fails on an empty string.
    let n = unsafe { MultiByteToWideChar(CP_ACP, 0, s.as_ptr(), len, out.as_mut_ptr(), len) };
    out.truncate(n.max(0) as usize);
    out
}

fn to_ansi(s: &[u16]) -> Vec<u8> {
    let mut out = vec![0u8; s.len() * 4];
    // SAFETY: both buffers have the lengths passed; the default character
    // arguments may be null.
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

/// What the four open functions share.
fn open(target: OpenTarget, name: Vec<u16>, mode: i32, data: Ptr<OpenData>, ex: bool) -> usize {
    let mode = mode as u32;
    let result = (|| {
        lock().ready()?;
        // Only the Ex functions may look beyond the window handle: older
        // apps have a shorter struct.
        let hwnd = data.cast::<usize>().get().ok_or(err::BAD_VALUE)?;
        let hints = if ex { hints::take(data) } else { Vec::new() };
        let full = if ex { data.get() } else { None };
        if mode == 0 || mode > 0xF {
            return Err(err::UNSUPPORTED);
        }
        let id = {
            let mut s = lock();
            if let Some(id) = s.reusable(hwnd, &target) {
                return Ok(id);
            }
            s.new_id()
        };
        let params = OpenParams {
            name,
            target,
            mode,
            hwnd,
            trans_ctl: full.map_or(0, |d| d.trans_ctl),
            process_id: full.map_or(0, |d| d.process_id),
            exe_file: full.map_or([0; 260], |d| d.exe_file),
            lib_flag: full.map_or(0, |d| d.lib_flag),
            hints_kind: full.map_or(0, |d| d.hints_kind),
            hints,
        };
        let polled = mode & 3 == 2;
        let notify = if polled {
            poll::create(id, hwnd).ok_or(err::FAILED)?
        } else {
            hwnd
        };
        let opened = lock().open(params, id, notify);
        if opened.is_err() && polled {
            lock().poll = None;
            poll::destroy(notify);
        }
        opened
    })();
    value(result, 0)
}

fn port(p: Ptr<u8>) -> Result<DevPort, i32> {
    let bytes = p.get_n(DevPort::SIZE);
    DevPort::read(&mut Reader::new(&bytes)).map_err(|_| err::BAD_VALUE)
}

fn open_port(name: Vec<u16>, p: Ptr<u8>, mode: i32, data: Ptr<OpenData>, ex: bool) -> usize {
    let id = match port(p) {
        Ok(target) => open(OpenTarget::Port(target), name, mode, data, ex),
        Err(e) => return value(Err(e), 0),
    };
    // The caller gets the port as the server sees it.
    let s = lock();
    if let Some(OpenTarget::Port(port)) = s
        .conns
        .iter()
        .find(|c| c.id == id)
        .map(|c| &c.params.target)
    {
        let mut w = Writer::new();
        port.write(&mut w);
        p.set_all(&w.into_bytes());
    }
    id
}

/// Sends a request and copies the fixed-size reply behind its status to
/// `out`.
fn fetch(h: usize, cmd: Command, args: &[u32], size: usize, out: Ptr<u8>) -> i32 {
    let args: Vec<u8> = args.iter().flat_map(|a| a.to_le_bytes()).collect();
    let reply = lock().call(h, cmd, &args, size);
    done(reply.and_then(|d| {
        let (status, data) = d.split_first_chunk().ok_or(err::INTERNAL)?;
        match i32::from_le_bytes(*status) {
            // A failed request may be answered with the status alone.
            s if s != 0 && d.len() < size => Err(s),
            _ if d.len() < size => Err(err::INTERNAL),
            s => {
                out.set_all(data);
                if s == 0 { Ok(()) } else { Err(s) }
            }
        }
    }))
}

fn send(h: usize, cmd: Command, args: &[u32]) -> i32 {
    let args: Vec<u8> = args.iter().flat_map(|a| a.to_le_bytes()).collect();
    done(lock().send(h, cmd, &args))
}

/// Sends to one connection, or to all for a null handle.
fn broadcast(h: usize, cmd: Command, arg: u32) -> i32 {
    if h != 0 {
        return send(h, cmd, &[arg]);
    }
    let s = lock();
    done(s.ready().map(drop).and_then(|()| {
        if s.conns.is_empty() {
            return Err(err::BAD_HANDLE);
        }
        s.conns
            .iter()
            .try_for_each(|c| s.send(c.id, cmd, &arg.to_le_bytes()))
    }))
}

/// The number of the lowest set bit at `offset` of a button or combo event.
fn button(event: Ptr<SiSpwEvent>, bits: fn(&SiSpwEvent) -> u32) -> i32 {
    let r = match event.cast::<u32>().get() {
        Some(kind::BUTTON | kind::COMBO) => event.get().ok_or(err::FAILED),
        _ => Err(err::FAILED),
    };
    value(
        r.map(|e| match bits(&e) {
            0 => -1,
            b => b.trailing_zeros() as i32,
        }),
        -1,
    )
}

fn hint(data: Ptr<OpenData>, key: Option<Key>, value: Option<Value>) {
    if let (Some(k), Some(v)) = (key, value) {
        hints::add(data, &k, &v);
    }
}

/// Size of an `SiImage`, which the stock DLLs send as it is in memory: 0x28
/// bytes and a pointer to the data (x64 `0x180049cb0`, x86 `0x10022860`).
const IMAGE_HEADER: usize = 0x28 + size_of::<usize>();

export! {
    fn SiInitialize() -> i32 {
        done(lock().initialize())
    }

    fn SiTerminate() -> (), else (); {
        let window = lock().terminate();
        poll::destroy(window);
    }

    fn SiGetNumDevices() -> i32, else 0; {
        let count = lock().ready().and_then(|ipc| {
            let d = ipc
                .call(Command::NumDevices as u32, &[], 4)
                .map_err(crate::client::spw_error)?;
            d.first_chunk().map(|n| i32::from_le_bytes(*n)).ok_or(err::INTERNAL)
        });
        value(count, 0)
    }

    fn SiDeviceIndex(device: i32) -> i32, else -1; {
        let count = lock().devices.unwrap_or(0) as i32;
        value((0..count).contains(&device).then_some(device).ok_or(err::FAILED), -1)
    }

    fn SiGetDevicePort(h: usize, port: Ptr<u8>) -> i32 {
        fetch(h, Command::GetDevicePort, &[], DevicePortReply::SIZE, port)
    }

    fn SiGetDriverInfo(info: Ptr<u8>) -> i32 {
        let reply = lock().ready().and_then(|ipc| {
            ipc.call(Command::GetDriverInfo as u32, &[], DriverInfoReply::SIZE)
                .map_err(crate::client::spw_error)
        });
        done(reply.and_then(|d| {
            if d.len() < DriverInfoReply::SIZE {
                return Err(err::INTERNAL);
            }
            info.set_all(&d[4..]);
            match i32::from_le_bytes([d[0], d[1], d[2], d[3]]) {
                0 => Ok(()),
                e => Err(e),
            }
        }))
    }

    /// `SiVerInfo` of the library: 10.1.0, as the stock DLL has it.
    fn SiGetLibraryInfo(info: Ptr<u8>) -> i32 {
        let mut w = Writer::new();
        w.u32(10).u32(1).u32(0).cstr("3DxWare Library", 128).cstr("December 6, 2017", 128);
        info.set_all(&w.into_bytes());
        done(Ok(()))
    }

    fn SiOpen(
        name: Ptr<u8>, device: u32, _mask: Ptr<u8>, mode: i32, data: Ptr<OpenData>
    ) -> usize, else 0; {
        let name = from_ansi(&name.string().unwrap_or_default());
        open(OpenTarget::Device(device), name, mode, data, false)
    }

    fn SiOpenEx(
        name: Ptr<u16>, device: u32, _mask: Ptr<u8>, mode: i32, data: Ptr<OpenData>
    ) -> usize, else 0; {
        let name = name.string().unwrap_or_default();
        open(OpenTarget::Device(device), name, mode, data, true)
    }

    fn SiOpenPort(name: Ptr<u8>, port: Ptr<u8>, mode: i32, data: Ptr<OpenData>) -> usize, else 0; {
        let name = from_ansi(&name.string().unwrap_or_default());
        open_port(name, port, mode, data, false)
    }

    fn SiOpenPortEx(name: Ptr<u16>, port: Ptr<u8>, mode: i32, data: Ptr<OpenData>) -> usize, else 0; {
        open_port(name.string().unwrap_or_default(), port, mode, data, true)
    }

    fn SiClose(h: usize) -> i32 {
        let window = lock().close(h);
        done(window.map(poll::destroy))
    }

    fn SiGetEvent(h: usize, flags: i32, data: Ptr<SiGetEventData>, event: Ptr<SiSpwEvent>) -> i32 {
        if event.is_null() {
            return err::BAD_VALUE;
        }
        let mut code = events::get(h, flags as u32, data, event, false);
        let registered = *callback();
        if let (err::IS_EVENT, Some(func)) = (code, registered.func) {
            // A connection with a sync id of its own keeps its button and
            // command events to itself.
            let private = lock().conns.iter().any(|c| c.id == h && c.sync_id != 0)
                && matches!(
                    event.cast::<u32>().get(),
                    Some(
                        kind::BUTTON
                            | kind::APP
                            | kind::BUTTON_PRESS
                            | kind::BUTTON_RELEASE
                            | kind::CMD
                            | kind::SETTING_CHANGED
                    )
                );
            // SAFETY: the function and data the app registered; the event is
            // the app's own buffer. No lock is held.
            if !private && unsafe { func(event.raw(), registered.data) } == 0 {
                code = err::SKIP_EVENT;
            }
        }
        done(Err(code))
    }

    fn SiPeekEvent(h: usize, flags: i32, data: Ptr<SiGetEventData>, event: Ptr<SiSpwEvent>) -> i32 {
        if event.is_null() {
            return err::BAD_VALUE;
        }
        done(Err(events::get(h, flags as u32, data, event, true)))
    }

    /// Calls the handler for the event's type.
    fn SiDispatch(
        h: usize, data: Ptr<SiGetEventData>, event: Ptr<SiSpwEvent>, handlers: Ptr<Handlers>
    ) -> i32, else 0; {
        let params = {
            let s = lock();
            match s.find(h) {
                Ok(i) => s.conns[i].params.clone(),
                Err(e) => {
                    done(Err(e));
                    return 0;
                }
            }
        };
        done(Ok(()));
        let (Some(k), Some(all)) = (event.cast::<u32>().get(), handlers.get()) else {
            return 0;
        };
        let Handler { func, data: user } = match k {
            kind::BUTTON => all.button,
            k if events::is_motion(k) => all.motion,
            kind::COMBO => all.combo,
            kind::ZERO => all.zero,
            kind::EXCEPTION => all.exception,
            _ => return 0,
        };
        let mut open = OpenData {
            hwnd: params.hwnd,
            trans_ctl: params.trans_ctl,
            process_id: params.process_id,
            exe_file: params.exe_file,
            lib_flag: params.lib_flag,
            hints_kind: 0,
            hints_len: 0,
            hints: null_mut(),
        };
        // SAFETY: the app's own handler and data; the pointers are the
        // app's or a live local. No lock is held.
        func.map_or(0, |f| unsafe { f(&mut open, data.raw(), event.raw(), user) })
    }

    fn SiGetDeviceID(h: usize) -> i32, else -1; {
        let s = lock();
        value(s.find(h).map(|i| s.conns[i].dev_id as i32), -1)
    }

    /// Plays a sequence of up to 14 characters.
    fn SiBeep(h: usize, sequence: Ptr<u8>) -> i32 {
        let Some(s) = sequence.string() else {
            return err::BAD_VALUE;
        };
        let mut args = [0u8; 15];
        let n = s.len().min(14);
        args[..n].copy_from_slice(&s[..n]);
        done(lock().send(h, Command::Beep, &args))
    }

    fn SiRezero(h: usize) -> i32 {
        send(h, Command::Rezero, &[])
    }

    fn SiGrabDevice(h: usize, exclusive: i32) -> i32 {
        fetch(h, Command::Grab, &[exclusive as u32], 4, Ptr::NULL)
    }

    fn SiReleaseDevice(h: usize) -> i32 {
        send(h, Command::Release, &[])
    }

    /// `SiDevInfo`: firmware, type, buttons, degrees, beep, version.
    fn SiGetDeviceInfo(h: usize, info: Ptr<u8>) -> i32 {
        let mut reply = [0u8; DeviceInfoReply::SIZE - 4];
        // SAFETY: a live local as large as the data `fetch` writes.
        let out = unsafe { Ptr::new(reply.as_mut_ptr()) };
        let code = fetch(h, Command::GetDeviceInfo, &[], DeviceInfoReply::SIZE, out);
        // On the wire the firmware string comes last.
        let (numbers, firmware) = reply.split_at(24);
        if reply != [0; DeviceInfoReply::SIZE - 4] {
            info.set_all(firmware);
            info.at::<u8>(firmware.len()).set_all(numbers);
        }
        code
    }

    fn SiSetUiMode(h: usize, mode: u32) -> i32 {
        broadcast(h, Command::SetUiMode, mode)
    }

    fn SiSetLEDs(h: usize, mask: u32) -> i32 {
        broadcast(h, Command::SetLeds, mask)
    }

    fn SiIsSpaceWareEvent(data: Ptr<SiGetEventData>, h: Ptr<usize>) -> i32, else 0; {
        let owner = data.get().and_then(|m| lock().owner(&m).map(|c| c.id));
        h.set(owner.unwrap_or(0));
        owner.is_some().into()
    }

    fn SiButtonPressed(event: Ptr<SiSpwEvent>) -> i32, else -1; {
        button(event, |e| e.buttons[2])
    }

    fn SiButtonReleased(event: Ptr<SiSpwEvent>) -> i32, else -1; {
        button(event, |e| e.buttons[3])
    }

    fn SiOpenWinInit(data: Ptr<OpenData>, hwnd: usize) -> i32 {
        data.cast::<usize>().set_all(&[hwnd, 0]);
        done(Ok(()))
    }

    fn SiOpenWinInitEx(data: Ptr<OpenData>, hwnd: usize) -> i32 {
        data.set(OpenData {
            hwnd,
            trans_ctl: 0,
            process_id: 0,
            exe_file: [0; 260],
            lib_flag: 0,
            hints_kind: 0,
            hints_len: 0,
            hints: null_mut(),
        });
        done(Ok(()))
    }

    fn SiGetEventWinInit(data: Ptr<SiGetEventData>, msg: u32, wparam: usize, lparam: isize) -> i32 {
        data.set(SiGetEventData { msg, wparam, lparam });
        done(Ok(()))
    }

    /// The text for a `SpwErrorVal`, a static string.
    fn SpwErrorString(code: i32) -> *const u8, else c"".as_ptr().cast(); {
        const TEXTS: [&CStr; 0x17] = [
            c"No error",
            c"Error -- function failed",
            c"Invalid 3DxWinCore handle",
            c"Invalid device ID",
            c"Invalid argument value",
            c"Event is a 3DxWinCore event",
            c"Event is a 3DxWinCore event but it should be skipped",
            c"Event is not a 3DxWinCore event",
            c"3DxService is not running or has been restarted",
            c"3DxService is not responding",
            c"The function is unsupported by this version of the library",
            c"3DxWinCore input library has not been initialized",
            c"3DxService is incorrect for this 3DxWare version",
            c"Internal 3DxWinCore error",
            c"The transport protocol is unknown",
            c"Unable to malloc space required",
            c"Could not load siapp dlls",
            c"3Dx device not open",
            c"Item not found",
            c"The device is not supported",
            c"Not enough memory (but not a malloc problem)",
            c"Wrong hash code sent to a Sync function",
            c"Attempt to mix MWM and S80 protocol in invalid way",
        ];
        let text = usize::try_from(code).ok().and_then(|i| TEXTS.get(i));
        text.map_or(c"", |t| *t).as_ptr().cast()
    }

    fn SiGetDeviceName(h: usize, name: Ptr<u8>) -> i32 {
        fetch(h, Command::GetDeviceName, &[], 0x84, name)
    }

    fn SiGetButtonName(h: usize, button: u32, name: Ptr<u8>) -> i32 {
        fetch(h, Command::GetButtonName, &[button], 0x84, name)
    }

    fn SiGetButtonV3DK(h: usize, button: u32, key: Ptr<u32>) -> i32 {
        fetch(h, Command::GetButtonV3dk, &[button], 8, key.cast())
    }

    fn SiGetButtonNameV3DK(h: usize, key: u32, name: Ptr<u8>) -> i32 {
        fetch(h, Command::GetButtonNameV3dk, &[key], 0x84, name)
    }

    fn SiGetDeviceImageFileName(h: usize, name: Ptr<u8>, len: Ptr<u32>) -> i32 {
        let Some(room) = len.get() else {
            return err::BAD_VALUE;
        };
        let too_small = |need: u32| {
            len.set(need);
            Err(err::TOO_SMALL)
        };
        let result = (|| {
            let s = lock();
            let request = s.payload(s.find(h)?, &room.to_le_bytes());
            let cap = (room as usize).saturating_add(8);
            let d = match s.ready()?.call(Command::GetDeviceImageFileName as u32, &request, cap) {
                Ok(d) => d,
                Err(f) if f.code == crate::ipc::code::BAD_LENGTH && f.len > 4 => {
                    return too_small(f.len - 4);
                }
                Err(f) => return Err(crate::client::spw_error(f)),
            };
            let mut r = Reader::new(&d);
            let internal = |_| err::INTERNAL;
            match r.i32().map_err(internal)? {
                0 => {
                    let n = r.u32().map_err(internal)?;
                    if n > room {
                        return too_small(n);
                    }
                    name.set_all(r.bytes(n as usize).map_err(internal)?);
                    len.set(n);
                    Ok(())
                }
                err::TOO_SMALL => too_small(r.u32().map_err(internal)?),
                e => Err(e),
            }
        })();
        done(result)
    }

    /// The icon of the server's executable.
    fn SiGetCompanyIcon() -> HICON, else null_mut(); {
        use std::os::windows::ffi::OsStrExt;
        let Some(home) = registry::home_dir() else {
            return null_mut();
        };
        let exe: Vec<u16> =
            home.join("3DxService.exe").as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: NUL-terminated path; the instance is not used on current
        // Windows versions.
        let icon = unsafe { ExtractIconW(null_mut(), exe.as_ptr(), 0) };
        // 1 = not an executable or icon file.
        if icon as usize == 1 { null_mut() } else { icon }
    }

    fn SiGetCompanyLogoFileName(name: Ptr<u8>, len: Ptr<u32>) -> i32 {
        use std::os::windows::ffi::OsStrExt;
        let Some(room) = len.get() else {
            return err::BAD_VALUE;
        };
        let logo = registry::home_dir().map(|h| h.join("Images").join("3DxLogo.bmp"));
        let Some(logo) = logo.filter(|p| p.is_file()) else {
            return done(Err(err::FAILED));
        };
        let mut path = to_ansi(&logo.as_os_str().encode_wide().collect::<Vec<_>>());
        path.push(0);
        if path.len() > room as usize || name.is_null() {
            len.set(path.len() as u32);
            return done(Err(err::TOO_SMALL));
        }
        name.set_all(&path);
        len.set(path.len() as u32 - 1);
        done(Ok(()))
    }

    /// Registers a function that sees every event before the app does.
    fn RegisterCallback(func: Option<Callback>, data: *mut u8) -> i32, else -1; {
        *callback() = Registered { func, data };
        if func.is_some() { 0 } else { -1 }
    }

    fn UnregisterCallback() -> i32, else -1; {
        let mut c = callback();
        let known = c.func.is_some() || !c.data.is_null();
        *c = Registered { func: None, data: null_mut() };
        if known { 0 } else { -1 }
    }

    /// The server's handle for a connection, 0 on failure.
    fn SiGetConnectionID(h: usize) -> usize, else 0; {
        let s = lock();
        value(s.find(h).map(|i| s.conns[i].server as usize), 0)
    }

    fn SiOpenWinAddHintBoolEnum(data: Ptr<OpenData>, id: u32, v: i32) -> (), else (); {
        hint(data, Some(Key::Id(id)), Some(Value::Bool(v)))
    }

    fn SiOpenWinAddHintIntEnum(data: Ptr<OpenData>, id: u32, v: i32) -> (), else (); {
        hint(data, Some(Key::Id(id)), Some(Value::Int(v)))
    }

    fn SiOpenWinAddHintFloatEnum(data: Ptr<OpenData>, id: u32, v: f32) -> (), else (); {
        hint(data, Some(Key::Id(id)), Some(Value::Float(v)))
    }

    fn SiOpenWinAddHintStringEnum(data: Ptr<OpenData>, id: u32, v: Ptr<u16>) -> (), else (); {
        hint(data, Some(Key::Id(id)), v.string().map(Value::String))
    }

    fn SiOpenWinAddHintBool(data: Ptr<OpenData>, name: Ptr<u16>, v: i32) -> (), else (); {
        hint(data, name.string().map(Key::Name), Some(Value::Bool(v)))
    }

    fn SiOpenWinAddHintInt(data: Ptr<OpenData>, name: Ptr<u16>, v: i32) -> (), else (); {
        hint(data, name.string().map(Key::Name), Some(Value::Int(v)))
    }

    fn SiOpenWinAddHintFloat(data: Ptr<OpenData>, name: Ptr<u16>, v: f32) -> (), else (); {
        hint(data, name.string().map(Key::Name), Some(Value::Float(v)))
    }

    fn SiOpenWinAddHintString(data: Ptr<OpenData>, name: Ptr<u16>, v: Ptr<u16>) -> (), else (); {
        hint(data, name.string().map(Key::Name), v.string().map(Value::String))
    }

    /// Attaches to another process's connection to see its events.
    fn SiGrabAttach_ProcessID(h: usize, pid: u32) -> usize, else 0; {
        value(lock().attach(h, pid), 0)
    }

    fn SiGrabSet_GrabType(h: usize, kind: u32) -> i32 {
        done(lock().grab_type(h, kind, true))
    }

    fn SiGrabRemove_GrabType(h: usize, kind: u32) -> i32 {
        done(lock().grab_type(h, kind, false))
    }

    /// Hands a grabbed event back to the server, changed or not.
    fn SiGrabFilterResponse(
        h: usize, data: SiGetEventData, response: u32, event: Ptr<SiSpwEvent>
    ) -> i32 {
        if h == 0 || event.is_null() {
            return err::BAD_VALUE;
        }
        let mut w = Writer::new();
        w.u32(data.msg)
            .u64(data.wparam as u64)
            .u64(data.lparam as u64)
            .u32(response);
        // The stock DLL sends 0x1404 bytes, the size of its own event
        // struct; the app's may be smaller, so only what is mapped goes out.
        let bytes = readable(event.cast(), 0x1404);
        w.u32(bytes.len() as u32).bytes(&bytes);
        done(lock().send(h, Command::GrabFilterResponse, &w.into_bytes()))
    }

    /// Shows an image on a device with a display.
    fn SiSetImage(h: usize, count: u32, image: Ptr<u8>) -> i32 {
        if count > 1 || (count == 1 && image.is_null()) {
            return err::BAD_VALUE;
        }
        let mut w = Writer::new();
        w.u32(count);
        if count == 1 {
            w.bytes(&image.get_n(0x28)).bytes(&[0; IMAGE_HEADER - 0x28]);
            let len = image.at::<u32>(0x24).get().unwrap_or(0) as usize;
            let data = image.at::<Ptr<u8>>(0x28).get().unwrap_or(Ptr::NULL);
            w.bytes(&data.get_n(len));
        }
        done(lock().send(h, Command::SetImage, &w.into_bytes()))
    }

    fn SiMoveImage(h: usize, a: u32, b: u32) -> i32 {
        send(h, Command::MoveImage, &[a, b])
    }

    fn SiSlideImage(h: usize, a: u32, b: u32) -> i32 {
        send(h, Command::SlideImage, &[a, b])
    }
}

/// Up to `max` bytes from `p`, as far as the memory is readable.
fn readable(p: Ptr<u8>, max: usize) -> Vec<u8> {
    use windows_sys::Win32::System::Memory::{
        MEM_COMMIT, MEMORY_BASIC_INFORMATION, PAGE_GUARD, PAGE_NOACCESS, VirtualQuery,
    };
    let start = p.raw() as usize;
    let mut end = start;
    while end < start + max {
        let mut info = MEMORY_BASIC_INFORMATION::default();
        // SAFETY: only queries the address; `info` is a valid out pointer.
        let ok = unsafe { VirtualQuery(end as *const _, &mut info, size_of_val(&info)) } != 0;
        let next = info.BaseAddress as usize + info.RegionSize;
        if !ok
            || info.State != MEM_COMMIT
            || info.Protect & (PAGE_GUARD | PAGE_NOACCESS) != 0
            || next <= end
        {
            break;
        }
        end = next;
    }
    p.get_n(end.min(start + max) - start)
}

// Phase 6: extended app commands and settings, `IAppext`.
export! {
    fn SiAppCmdWriteActionSet(_h: usize, _set: Ptr<u8>) -> i32 {
        done(Err(err::UNSUPPORTED))
    }

    fn SiAppCmdActivateActionSet(_h: usize, _id: Ptr<u8>) -> i32 {
        done(Err(err::UNSUPPORTED))
    }

    fn SiAppCmdWriteActionImages(_h: usize, _images: Ptr<u8>, _count: u32) -> i32 {
        done(Err(err::UNSUPPORTED))
    }

    fn SiAppCmdWriteActions(_h: usize, _actions: Ptr<u8>) -> i32 {
        done(Err(err::UNSUPPORTED))
    }

    fn SiAppCfgGetValue(_h: usize, _key: Ptr<u8>, _value: Ptr<u8>, _len: Ptr<u8>) -> i32 {
        done(Err(err::UNSUPPORTED))
    }

    fn SiAppCfgSetValue(_h: usize, _key: Ptr<u8>, _value: Ptr<u8>) -> i32 {
        done(Err(err::UNSUPPORTED))
    }

    fn SiAppCfgAddValueChangedHandler(_h: usize, _func: Ptr<u8>, _data: Ptr<u8>) -> i32 {
        done(Err(err::UNSUPPORTED))
    }

    fn SiAppCfgRemoveValueChangedHandler(_h: usize, _func: Ptr<u8>) -> i32 {
        done(Err(err::UNSUPPORTED))
    }

    fn SiMessageBox(_a: usize, _b: usize, _c: usize, _d: usize) -> i32 {
        done(Err(err::UNSUPPORTED))
    }

    fn SiAppCleanUp() -> i32, else 0; {
        0
    }
}

/// Phase 6. Null: no such class.
#[unsafe(no_mangle)]
pub extern "C" fn GetFactory(_class: Ptr<u8>) -> *mut u8 {
    null_mut()
}
