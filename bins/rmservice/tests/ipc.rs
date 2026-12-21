//! End to end over real kernel objects: a minimal SpaceWare client, written
//! after the exchange in `docs/spec/spaceware-ipc.md` §2.1, §5.1 and §6,
//! talks to the server under a name prefix of its own.
#![cfg(windows)]

use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use rmservice::device::Input;
use rmservice::server::Device;
use rmservice::win::{Error, InputSender, Options, Service};
use rustmouse_hid::VirtualKey;
use rustmouse_spw_proto::command::{ANY_DEVICE, HandshakeReply, OpenReply, OpenRequest};
use rustmouse_spw_proto::event::{Event, kind};
use rustmouse_spw_proto::ring::{self, Notification, NotifyKind, Ring};
use rustmouse_spw_proto::{Command, HandleWidth, OpenTarget, names};
use windows_sys::Win32::Foundation::{HANDLE, HWND, WAIT_OBJECT_0};
use windows_sys::Win32::System::Memory::{
    FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile,
};
use windows_sys::Win32::System::Threading::{
    OpenMutexW, OpenSemaphoreW, ReleaseMutex, ReleaseSemaphore, WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, HWND_MESSAGE, MSG, PM_REMOVE, PeekMessageW,
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn map(name: &str, size: usize) -> (HANDLE, MEMORY_MAPPED_VIEW_ADDRESS) {
    // SAFETY: NUL-terminated name; a failed open is asserted on.
    unsafe {
        let h = OpenFileMappingW(FILE_MAP_WRITE, 0, wide(name).as_ptr());
        assert!(!h.is_null(), "{name}");
        let v = MapViewOfFile(h, FILE_MAP_WRITE, 0, 0, size);
        assert!(!v.Value.is_null());
        (h, v)
    }
}

struct Client {
    prefix: String,
    map: (HANDLE, MEMORY_MAPPED_VIEW_ADDRESS),
    lock: HANDLE,
    dvr: HANDLE,
    app: HANDLE,
}

impl Client {
    fn connect(prefix: &str) -> Self {
        let n = |s: &str| wide(&format!("{prefix}{s}"));
        // SAFETY: NUL-terminated names; the access masks are siappdll's.
        let (lock, dvr, app) = unsafe {
            (
                OpenMutexW(0x1F_0001, 0, n(names::APP_LOCK).as_ptr()),
                OpenSemaphoreW(0x1F_0003, 0, n(names::DVR_POKE).as_ptr()),
                OpenSemaphoreW(0x1F_0003, 0, n(names::APP_POKE).as_ptr()),
            )
        };
        assert!(!lock.is_null() && !dvr.is_null() && !app.is_null());
        let map = map(&format!("{prefix}{}", names::MEM_MAP), names::MEM_MAP_SIZE);
        Self {
            prefix: prefix.to_owned(),
            map,
            lock,
            dvr,
            app,
        }
    }

    fn call(&self, cmd: u32, payload: &[u8], wants: bool) -> (i32, Vec<u8>) {
        // SAFETY: the view is large enough for the header and any payload
        // used here, and APP_LOCK gives this thread exclusive use of it.
        unsafe {
            assert_eq!(WaitForSingleObject(self.lock, 5000), WAIT_OBJECT_0);
            let base = self.map.1.Value.cast::<u8>();
            assert_ne!(base.cast::<u64>().read_volatile(), 0, "server token");
            let header = [cmd, u32::from(wants), payload.len() as u32];
            for (i, v) in header.into_iter().enumerate() {
                base.add(8 + 4 * i).cast::<u32>().write_volatile(v);
            }
            std::ptr::copy(payload.as_ptr(), base.add(names::HDR_DATA), payload.len());
            ReleaseSemaphore(self.dvr, 1, null_mut());
            assert_eq!(WaitForSingleObject(self.app, 5000), WAIT_OBJECT_0);
            let status = base.add(8).cast::<i32>().read_volatile();
            let len = base.add(0x10).cast::<u32>().read_volatile() as usize;
            let mut out = vec![0; if wants { len } else { 0 }];
            std::ptr::copy(base.add(names::HDR_DATA), out.as_mut_ptr(), out.len());
            ReleaseMutex(self.lock);
            (status, out)
        }
    }

    fn open(&self, hwnd: HWND) -> OpenReply {
        let request = OpenRequest {
            app_name: "ipc test".into(),
            target: OpenTarget::Device(ANY_DEVICE),
            client_ptr: 1,
            open_flags: 1,
            hwnd: hwnd as usize as u64,
            trans_ctl: 0,
            lib_flag: 0,
            hints_header: [0; 16],
            hints: Vec::new(),
        };
        let (status, d) = self.call(
            Command::Open as u32,
            &request.encode(HandleWidth::Eight),
            true,
        );
        assert_eq!(status, 1);
        OpenReply::decode(&d, HandleWidth::Eight).unwrap()
    }

    fn with_handle(&self, cmd: Command, h: u64, args: &[u32]) -> (i32, Vec<u8>) {
        let payload = rustmouse_spw_proto::command::handle_args(HandleWidth::Eight, h, args);
        self.call(cmd as u32, &payload, cmd.wants_reply())
    }
}

/// A client's event ring.
struct Events {
    base: *mut u8,
    message: u32,
    map_num: u32,
}

impl Events {
    fn new(client: &Client, open: &OpenReply) -> Self {
        let name = client.prefix.clone() + &names::event_map_name(open.map_num);
        Self {
            base: map(&name, names::EVENT_MAP_SIZE).1.Value.cast(),
            message: open.message,
            map_num: open.map_num,
        }
    }

    /// Waits for the next notification and reads its record.
    fn next(&self) -> Event {
        let deadline = Instant::now() + Duration::from_secs(5);
        let mut msg = MSG::default();
        // SAFETY: `msg` is valid; the ring view is EVENT_MAP_SIZE bytes, and
        // this is its only reader.
        unsafe {
            while PeekMessageW(&mut msg, null_mut(), self.message, self.message, PM_REMOVE) == 0 {
                assert!(Instant::now() < deadline, "no event");
                std::thread::sleep(Duration::from_millis(1));
            }
            let n = Notification::from_params(msg.wParam, msg.lParam);
            assert_eq!(u32::from(n.map_num), self.map_num);
            let mut data = vec![0; names::RING_SIZE as usize];
            std::ptr::copy(self.base.add(ring::DATA), data.as_mut_ptr(), data.len());
            let head = self.base.add(ring::HEAD).cast::<u32>().read_volatile();
            let tail = self.base.add(ring::TAIL).cast::<u32>();
            let (record, next) = Ring::new(&mut data)
                .unwrap()
                .pop(head, tail.read_volatile())
                .unwrap()
                .expect("record");
            tail.write_volatile(next);
            assert_eq!(n.meaning(), NotifyKind::Ring(record.seq));
            Event::decode(&record.data).unwrap()
        }
    }
}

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
            HWND_MESSAGE,
            null_mut(),
            null_mut(),
            null(),
        )
    };
    assert!(!hwnd.is_null());
    hwnd
}

fn start(prefix: &str, idle: Duration) -> (InputSender, std::thread::JoinHandle<()>) {
    let options = Options {
        prefix: prefix.to_owned(),
        stock_message: false,
        idle_exit: Some(idle),
        hid: false,
        foreground: None,
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        let service = Service::new(options).unwrap();
        tx.send(service.sender()).unwrap();
        service.run().unwrap();
    });
    (rx.recv().unwrap(), thread)
}

#[test]
fn session() {
    let prefix = format!("rmtest-a-{}-", std::process::id());
    let (input, thread) = start(&prefix, Duration::from_millis(1500));
    // A second server refuses to start.
    let second = Service::new(Options {
        prefix: prefix.clone(),
        ..Options::default()
    });
    assert!(matches!(second, Err(Error::AlreadyRunning)));

    input.send(Input::Added(Device {
        pid: 0xC62B,
        version: 0x0437,
        name: "SpaceMouse Pro".into(),
        buttons: 15,
        path: "fake".into(),
    }));

    let c = Client::connect(&prefix);
    let (status, d) = c.call(Command::Handshake as u32, &[], true);
    assert_eq!(status, 1);
    assert_eq!(HandshakeReply::decode(&d).unwrap(), HandshakeReply::STOCK);
    assert_eq!(c.call(0x6D, &[], true).0, -0xE);
    // A connected client keeps the server alive, even without OPEN.
    std::thread::sleep(Duration::from_millis(3500));
    assert_eq!(
        c.call(Command::Init as u32, &[1, 0, 0, 0, 0, 0, 0, 0], true)
            .0,
        1
    );

    assert_ne!(c.open(null_mut()).status, 0);
    let hwnd = window();
    let open = c.open(hwnd);
    assert_eq!((open.status, open.dev_id), (0, ANY_DEVICE));
    let events = Events::new(&c, &open);
    assert_eq!(c.with_handle(Command::Grab, open.handle, &[1]).1, [0; 4]);
    assert!(matches!(events.next(), Event::Sync(_)));

    // Enough to wrap the ring several times.
    for i in 1..=200i16 {
        input.send(Input::Motion([i, 2, 3, 4, 5, 6]));
        match events.next() {
            Event::Spw(e) => {
                assert_eq!(
                    (e.kind, e.motion),
                    (kind::MOTION, [i.into(), -3, -2, 4, -6, -5])
                );
            }
            e => panic!("{e:?}"),
        }
        input.send(Input::Motion([0; 6]));
        assert!(matches!(events.next(), Event::Spw(e) if e.kind == kind::ZERO));
    }
    input.send(Input::Button(VirtualKey::Menu, true));
    assert!(matches!(events.next(), Event::Spw(e) if e.buttons == [0, 1 << 31, 1 << 31, 0]));

    // CLOSE has no reply, but the exchange still completes.
    c.with_handle(Command::Close, open.handle, &[]);
    assert_eq!(
        c.with_handle(Command::Grab, open.handle, &[1]).1,
        [2, 0, 0, 0]
    );

    // The client's window goes away without CLOSE, then the client itself:
    // the server notices both and exits.
    let open = c.open(hwnd);
    assert_eq!(open.status, 0);
    // SAFETY: the window, views and handles are this test's own and unused
    // from here on.
    unsafe {
        DestroyWindow(hwnd);
        UnmapViewOfFile(c.map.1);
        for h in [c.map.0, c.lock, c.dvr, c.app] {
            windows_sys::Win32::Foundation::CloseHandle(h);
        }
    }
    let t = Instant::now();
    thread.join().unwrap();
    assert!(t.elapsed() < Duration::from_secs(6));
}

#[test]
fn quit_command() {
    let prefix = format!("rmtest-b-{}-", std::process::id());
    let (_input, thread) = start(&prefix, Duration::from_secs(60));
    let c = Client::connect(&prefix);
    assert_eq!(c.call(4, &[0; 4], true), (1, vec![0; 4]));
    thread.join().unwrap();
}
