//! The client DLL on the Rust server, in one process and under a name
//! prefix of its own. One test, because the DLL's state is per process.
#![cfg(windows)]

use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicI32, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rmservice::device::Input;
use rmservice::server::Device;
use rmservice::win::{InputSender, Options, Service};
use siappdll::*;
use tidy3dmouse_hid::VirtualKey;
use tidy3dmouse_spw_proto::event::kind;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DispatchMessageW, MSG, PM_REMOVE, PeekMessageW, PostMessageW, WM_CLOSE,
};

const ANY: u32 = 0xFFFF_FFFF;

struct Server {
    input: InputSender,
    hwnd: usize,
    thread: JoinHandle<()>,
}

impl Server {
    fn start(prefix: &str) -> Self {
        let options = Options {
            prefix: prefix.to_owned(),
            stock_message: false,
            idle_exit: None,
            hid: false,
            foreground: None,
            settings: None,
            bridge: None,
            rpc: None,
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            let service = Service::new(options).unwrap();
            tx.send((service.sender(), service.hwnd() as usize))
                .unwrap();
            service.run().unwrap();
        });
        let (input, hwnd) = rx.recv().unwrap();
        input.send(Input::Added(Device {
            pid: 0xC62B,
            version: 0x0437,
            name: "SpaceMouse Pro".into(),
            buttons: 15,
            path: "fake".into(),
        }));
        Self {
            input,
            hwnd,
            thread,
        }
    }

    fn stop(self) {
        // SAFETY: a plain message to the server's window.
        unsafe { PostMessageW(self.hwnd as HWND, WM_CLOSE, 0, 0) };
        self.thread.join().unwrap();
    }
}

fn ptr<T, U>(v: &mut T) -> Ptr<U> {
    // SAFETY: every use passes a live local of the type the function takes
    // and uses the pointer only for that call.
    unsafe { Ptr::new(std::ptr::from_mut(v).cast()) }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// Top-level, so that it gets the server's broadcast; never shown.
fn window() -> HWND {
    // SAFETY: a system class; everything else may be null.
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            wide("STATIC").as_ptr(),
            null(),
            0,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            null_mut(),
            null(),
        )
    };
    assert!(!hwnd.is_null());
    hwnd
}

#[track_caller]
/// Pumps messages like an app and returns the first `SiGetEvent` result
/// that `wanted` accepts.
fn pump(h: usize, wanted: impl Fn(i32, &SiSpwEvent) -> bool) -> (i32, SiSpwEvent) {
    let end = Instant::now() + Duration::from_secs(5);
    let mut event = [SiSpwEvent::default(); 0x80];
    while Instant::now() < end {
        let mut msg = MSG::default();
        // SAFETY: `msg` is valid; the messages belong to this thread.
        while unsafe { PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) } != 0 {
            let mut data = SiGetEventData {
                msg: 0,
                wparam: 0,
                lparam: 0,
            };
            SiGetEventWinInit(ptr(&mut data), msg.message, msg.wParam, msg.lParam);
            let code = SiGetEvent(h, 0, ptr(&mut data), ptr(&mut event));
            if wanted(code, &event[0]) {
                return (code, event[0]);
            }
            // SAFETY: a message just retrieved.
            unsafe { DispatchMessageW(&msg) };
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    panic!("nothing arrived");
}

#[track_caller]
fn next(h: usize, k: u32) -> SiSpwEvent {
    pump(h, |code, e| code == 5 && e.kind == k).1
}

static HANDLED: AtomicI32 = AtomicI32::new(0);

unsafe extern "C" fn on_motion(
    _: *mut OpenData,
    _: *mut SiGetEventData,
    e: *mut SiSpwEvent,
    _: *mut u8,
) -> i32 {
    // SAFETY: SiDispatch passes the event on.
    HANDLED.store(unsafe { (*e).motion[0] }, Ordering::Relaxed);
    42
}

fn open(hwnd: HWND, mode: i32) -> usize {
    let mut data = std::mem::MaybeUninit::<OpenData>::uninit();
    SiOpenWinInitEx(ptr(&mut data), hwnd as usize);
    SiOpenWinAddHintFloat(ptr(&mut data), ptr(&mut wide("a name")[0]), 1.0);
    SiOpenWinAddHintIntEnum(ptr(&mut data), 8, 1);
    SiOpenEx(
        ptr(&mut wide("session test")[0]),
        ANY,
        Ptr::NULL,
        mode,
        ptr(&mut data),
    )
}

#[test]
fn session() {
    let error = || SpwErrorVal.load(Ordering::Relaxed);
    let prefix = format!("siapptest-{}-", std::process::id());
    set_prefix(&prefix);
    assert_eq!(SiGetNumDevices(), 0);
    assert_eq!(error(), 11);
    assert_eq!(SiInitialize(), 8, "no server, and none is started");

    let server = Server::start(&prefix);
    assert_eq!((SiInitialize(), SiInitialize()), (0, 0));
    let hwnd = window();
    assert_eq!((open(hwnd, 0), error()), (0, 10));
    let h = open(hwnd, 1);
    assert_ne!(h, 0);
    assert_eq!(open(hwnd, 1), h, "same window and device");
    let mut name = [0u8; 128];
    assert_eq!(SiGetDeviceName(h, ptr(&mut name)), 0);
    assert!(name.starts_with(b"SpaceMouse Pro\0"));
    assert_eq!(SiGrabDevice(h, 1), 0);

    // Settings: a value written is read back.
    let mut scale = 0f32;
    assert_eq!(SiSyncSetScaleTx(h, 0.5), 0);
    assert_eq!(SiSyncGetScaleTx(h, ptr(&mut scale)), 0);
    assert_eq!(scale, 0.5);
    assert_eq!(SiSyncSetScaleTx(h, 1.0), 0);
    assert_eq!(SiSyncSetCurrentButtonBank(h, ptr(&mut wide("Bank")[0])), 0);
    let (mut bank, mut cap) = ([0u16; 32], 32u32);
    assert_eq!(
        SiSyncGetCurrentButtonBank(h, ptr(&mut bank), ptr(&mut cap)),
        0
    );
    assert_eq!(bank[..5], wide("Bank"));
    banks(h);
    assert_eq!(SiSyncSetAxesState(h, 0x40), 4);

    app_settings(h);

    // Events from the message loop.
    server.input.send(Input::Motion([10, 0, 0, 0, 0, 0]));
    let mut e = next(h, kind::MOTION);
    assert_eq!((e.motion, e.period), ([10, 0, 0, 0, 0, 0], 16));
    let mut handlers = motion_handler(on_motion);
    let mut data = SiGetEventData {
        msg: 0,
        wparam: 0,
        lparam: 0,
    };
    let r = SiDispatch(h, ptr(&mut data), ptr(&mut e), ptr(&mut handlers));
    assert_eq!((r, HANDLED.load(Ordering::Relaxed)), (42, 10));
    server.input.send(Input::Motion([0; 6]));
    next(h, kind::ZERO);
    server.input.send(Input::Button(VirtualKey::Menu, true));
    let mut e = next(h, kind::BUTTON);
    assert!(SiButtonPressed(ptr(&mut e)) >= 0);
    assert_eq!(SiButtonReleased(ptr(&mut e)), -1);
    server.input.send(Input::Button(VirtualKey::Menu, false));
    let mut e = next(h, kind::BUTTON);
    assert!(SiButtonReleased(ptr(&mut e)) >= 0);

    // Without a message, queued motion comes back as one average event.
    for v in [10, 20, 30] {
        server.input.send(Input::Motion([v, 0, 0, 0, 0, 0]));
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut e = SiSpwEvent::default();
    let mut buffer = [e; 0x80];
    assert_eq!(SiGetEvent(h, 0, Ptr::NULL, ptr(&mut buffer)), 5);
    e = buffer[0];
    assert_eq!((e.kind, e.period), (kind::MOTION, 16));
    // The server repeats held motion, so the weights vary.
    assert!((11..=29).contains(&e.motion[0]), "{e:?}");
    server.input.send(Input::Motion([0; 6]));
    next(h, kind::ZERO);
    assert_eq!(SiGetEvent(h, 0, Ptr::NULL, ptr(&mut buffer)), 7);

    // The server goes away and a new one comes: the handle keeps working.
    server.stop();
    pump(h, |code, _| code == 8);
    assert_eq!(SiRezero(h), 8);
    let server = Server::start(&prefix);
    pump(h, |code, _| code == 6);
    next(h, kind::RECONNECT);
    assert_eq!(SiGetDeviceName(h, ptr(&mut name)), 0);
    assert_eq!(SiGrabDevice(h, 1), 0);
    server.input.send(Input::Motion([7, 0, 0, 0, 0, 0]));
    assert_eq!(next(h, kind::MOTION).motion[0], 7);

    // Polling mode reports the current state instead of events.
    assert_eq!(app_files().len(), 2);
    assert_eq!(SiClose(h), 0);
    assert_eq!(app_files().len(), 0);
    assert_eq!(SiGetDeviceID(h), -1);
    assert_eq!(error(), 2);
    let h = open(hwnd, 2);
    assert_ne!(h, 0, "error {}", error());
    assert_eq!(SiGrabDevice(h, 1), 0);
    server.input.send(Input::Button(VirtualKey::Menu, true));
    let end = Instant::now() + Duration::from_secs(5);
    loop {
        assert!(Instant::now() < end, "no button");
        let mut msg = MSG::default();
        // SAFETY: `msg` is valid; the messages belong to this thread.
        unsafe {
            while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
                DispatchMessageW(&msg);
            }
        }
        assert_eq!(SiGetEvent(h, 0, Ptr::NULL, ptr(&mut buffer)), 5);
        assert_eq!(buffer[0].kind, kind::COMBO);
        if SiButtonPressed(ptr(&mut buffer)) >= 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    SiTerminate();
    assert_eq!(SiRezero(h), 11);
    server.stop();
}

/// Handlers with only a motion function.
/// Creates, steps through and deletes button banks, and reads back the
/// LED and LCD intensity.
fn banks(h: usize) {
    let current = || {
        let (mut bank, mut cap) = ([0u16; 64], 64u32);
        assert_eq!(
            SiSyncGetCurrentButtonBank(h, ptr(&mut bank), ptr(&mut cap)),
            0
        );
        let n = bank.iter().position(|&c| c == 0).unwrap();
        String::from_utf16(&bank[..n]).unwrap()
    };
    for name in ["One", "Two", "Three", "Two"] {
        assert_eq!(SiSyncCreateButtonBank(h, ptr(&mut wide(name)[0])), 0);
    }
    assert_eq!(current(), "Bank", "creating does not switch");
    assert_eq!(SiSyncNextButtonBank(h), 0);
    assert_eq!(current(), "One");
    assert_eq!(SiSyncPreviousButtonBank(h), 0);
    assert_eq!(current(), "Three", "wraps around");
    assert_eq!(SiSyncDeleteButtonBank(h, ptr(&mut wide("Three")[0])), 0);
    assert_eq!(current(), "");
    assert_eq!(SiSyncNextButtonBank(h), 0);
    assert_eq!(SiSyncNextButtonBank(h), 0);
    assert_eq!(current(), "Two");
    assert_eq!(
        SiSyncSetCurrentButtonBankGroup(
            h,
            ptr(&mut wide("Group")[0]),
            ptr(&mut wide("Grouped")[0])
        ),
        0
    );
    assert_eq!(current(), "Grouped");
    let mut v = 0f32;
    assert_eq!(SiSyncGetLEDIntensityOverall(h, ptr(&mut v)), 0);
    assert_eq!(v, 1.0);
    assert_eq!(SiSyncSetLEDIntensityOverall(h, 0.25), 0);
    assert_eq!(SiSyncSetLCDBacklightIntensityOverall(h, 0.5), 0);
    assert_eq!(SiSyncGetLEDIntensityOverall(h, ptr(&mut v)), 0);
    assert_eq!(v, 0.25);
    assert_eq!(SiSyncGetLCDBacklightIntensityOverall(h, ptr(&mut v)), 0);
    assert_eq!(v, 0.5);
    assert_eq!(SiSetLEDs(h, 0), 0);
    assert_eq!(SiGrabSet_GrabType(h, 6), 0);
    assert_eq!(SiGrabRemove_GrabType(h, 6), 0);
    let attached = SiGrabAttach_ProcessID(h, std::process::id());
    assert_ne!(attached, 0, "error {}", SpwErrorVal.load(Ordering::Relaxed));
    assert_ne!(attached, h);
    assert_eq!(SiClose(attached), 0);
    // A filter response with nothing held is accepted and ignored.
    let data = SiGetEventData {
        msg: 0,
        wparam: 0,
        lparam: 0,
    };
    let mut event = SiSpwEvent::default();
    assert_eq!(SiGrabFilterResponse(h, data, 1, ptr(&mut event)), 0);
    assert_eq!(SiSyncSetCurrentButtonBank(h, ptr(&mut wide("Bank")[0])), 0);
}

fn motion_handler(
    f: unsafe extern "C" fn(*mut OpenData, *mut SiGetEventData, *mut SiSpwEvent, *mut u8) -> i32,
) -> Handlers {
    let none = Handler {
        func: None,
        data: null_mut(),
    };
    Handlers {
        button: none,
        motion: Handler {
            func: Some(f),
            data: null_mut(),
        },
        combo: none,
        zero: none,
        exception: none,
    }
}

/// This process's files with an app's commands and settings.
fn app_files() -> Vec<String> {
    let base = std::env::var("LOCALAPPDATA").unwrap();
    let own = format!("{}.65", std::process::id());
    let dir = std::fs::read_dir(format!(r"{base}\3Dconnexion\3DxWare\Cfg\Ext"));
    let mut list: Vec<String> = dir
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with(&own))
        .map(|e| std::fs::read_to_string(e.path()).unwrap())
        .collect();
    list.sort();
    list
}

static CHANGES: AtomicI32 = AtomicI32::new(0);

unsafe extern "system" fn on_change(_: usize, data: usize) {
    CHANGES.fetch_add(data as i32, Ordering::Relaxed);
}

/// `SiActionNodeEx`.
#[repr(C)]
struct Node {
    size: u32,
    kind: i32,
    next: *const Node,
    children: *const Node,
    id: *const u8,
    label: *const u8,
    description: *const u8,
}

fn app_settings(h: usize) {
    let key = |s: &str| [s.as_bytes(), b"\0"].concat();
    let get = |name: &str, room: u32| {
        let (mut buffer, mut size) = ([0u8; 32], room);
        let r = SiAppCfgGetValue(h, ptr(&mut key(name)[0]), ptr(&mut buffer), ptr(&mut size));
        let text = buffer.split(|b| *b == 0).next().unwrap();
        (r, size, String::from_utf8_lossy(text).into_owned())
    };
    let set = |name: &str, value: &str| {
        SiAppCfgSetValue(h, ptr(&mut key(name)[0]), ptr(&mut key(value)[0]))
    };
    assert_eq!(get("Color", 32).0, 20, "nothing set up yet");
    assert_eq!(SiAppCfgAddValueChangedHandler(h, Some(on_change), 1), 0);
    assert_eq!(set("Color", "blue"), 0);
    let end = Instant::now() + Duration::from_secs(5);
    while CHANGES.load(Ordering::Relaxed) == 0 {
        assert!(Instant::now() < end, "the handler was not called");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(get("Color", 32), (0, 5, "blue".into()));
    assert_eq!(get("Color", 4), (20, 5, String::new()));
    assert_eq!(get("Shape", 32), (18, 0, String::new()));
    assert_eq!(get("3DxDominant", 32), (0, 6, "false".into()));
    assert_eq!(SiAppCfgRemoveValueChangedHandler(h, Some(on_change)), 0);
    assert_eq!(SiAppCfgSetValue(h, Ptr::NULL, Ptr::NULL), 4);
    assert_eq!(SiAppCfgSetValue(h + 1, Ptr::NULL, Ptr::NULL), 2);

    let node = |kind, children: *const Node, id: &'static [u8], label: &'static [u8]| Node {
        size: size_of::<Node>() as u32,
        kind,
        next: null(),
        children,
        id: id.as_ptr(),
        label: label.as_ptr(),
        description: null(),
    };
    let action = node(2, null(), b"ID_A\0", b"First\0");
    let category = node(1, &action, b"CAT\0", b"Category\0");
    let mut tree = node(0, &category, b"MAIN\0", b"Main\0");
    assert_eq!(SiAppCmdWriteActions(h, ptr(&mut tree)), 0);
    let mut main = key("MAIN");
    assert_eq!(SiAppCmdActivateActionSet(h, ptr(&mut main[0])), 0);
    let files = app_files();
    assert_eq!(files.len(), 2);
    assert!(files[0].contains("<AppCmdID>ID_A</AppCmdID>"), "{files:?}");
    let active = "<Setting ID=\"ActionSet\"><Value>MAIN</Value></Setting>";
    assert!(files[1].contains(active), "{files:?}");
}
