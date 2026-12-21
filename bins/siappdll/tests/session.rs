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
use rustmouse_hid::VirtualKey;
use rustmouse_spw_proto::event::kind;
use siappdll::*;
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
    assert_eq!(SiSyncSetAxesState(h, 0x40), 4);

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
    assert_eq!(SiClose(h), 0);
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
