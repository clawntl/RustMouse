//! End to end over real kernel objects: a minimal SpaceWare client, written
//! after the exchange in `docs/spec/spaceware-ipc.md` §2.1, §5.1 and §6,
//! talks to the server under a name prefix of its own.
#![cfg(windows)]

use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};

use rmservice::device::Input;
use rmservice::rpc::Client as RpcClient;
use rmservice::server::Device;
use rmservice::win::{Error, InputSender, Options, Service};
use tidy3dmouse_hid::VirtualKey;
use tidy3dmouse_spw_proto::command::{ANY_DEVICE, HandshakeReply, OpenReply, OpenRequest};
use tidy3dmouse_spw_proto::event::{Event, kind};
use tidy3dmouse_spw_proto::magellan::{self, Motion, command, message};
use tidy3dmouse_spw_proto::magellan_rpc::{procedure, protection, session_endpoint, user_magic};
use tidy3dmouse_spw_proto::ring::{self, Notification, NotifyKind, Ring};
use tidy3dmouse_spw_proto::{Command, HandleWidth, OpenTarget, names};
use windows_sys::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WAIT_OBJECT_0, WPARAM};
use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
use windows_sys::Win32::System::Memory::{
    FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile,
};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::{
    OpenMutexW, OpenSemaphoreW, ReleaseMutex, ReleaseSemaphore, WaitForSingleObject,
};
use windows_sys::Win32::System::WindowsProgramming::GetUserNameA;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, FindWindowW, HWND_MESSAGE,
    MSG, PM_REMOVE, PeekMessageW, PostMessageW, RegisterClassW, RegisterWindowMessageW,
    SendMessageW, WNDCLASSW,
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
        let payload = tidy3dmouse_spw_proto::command::handle_args(HandleWidth::Eight, h, args);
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
        settings: None,
        bridge: None,
        rpc: None,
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

#[test]
fn the_installer_ends_it() {
    use rmservice::win::quit;

    let prefix = format!("rmtest-q-{}-", std::process::id());
    assert!(quit(&prefix, Duration::ZERO), "none is running");
    let (_input, thread) = start(&prefix, Duration::from_secs(60));
    assert!(quit(&prefix, Duration::from_secs(10)));
    thread.join().unwrap();
}

thread_local! {
    /// `WM_COPYDATA` the Magellan test window got: dwData and data.
    static COPIES: std::cell::RefCell<Vec<(usize, Vec<u8>)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// # Safety
/// Called by Windows with a valid window and message.
unsafe extern "system" fn app_proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    if m == magellan::WM_COPYDATA {
        // SAFETY: Windows passes a COPYDATASTRUCT with cbData bytes.
        let copy = unsafe {
            let c = &*(l as *const COPYDATASTRUCT);
            let d = std::slice::from_raw_parts(c.lpData.cast::<u8>(), c.cbData as usize);
            (c.dwData, d.to_vec())
        };
        COPIES.with_borrow_mut(|v| v.push(copy));
        return 1;
    }
    // SAFETY: forwards the arguments Windows passed in.
    unsafe { DefWindowProcW(h, m, w, l) }
}

/// Starts up the way CATIA does (`CATVisFoundation.dll` `0x18014b1a0`,
/// SHA-256 `32d7cc63…d75`): RPC first, then the window messages.
#[test]
fn catia_session() {
    let prefix = format!("rmtest-m-{}-", std::process::id());
    let endpoint = format!("{prefix}rpc");
    let options = Options {
        prefix: prefix.clone(),
        idle_exit: Some(Duration::from_millis(1500)),
        hid: false,
        foreground: Some(std::process::id()),
        rpc: Some(endpoint.clone()),
        ..Options::default()
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        let service = Service::new(options).unwrap();
        tx.send((service.sender(), service.magellan_hwnd() as usize))
            .unwrap();
        service.run().unwrap();
    });
    let (input, hidden) = rx.recv().unwrap();

    let u32_at = |b: &[u8], i: usize| u32::from_le_bytes(b[4 * i..4 * i + 4].try_into().unwrap());
    // Also with the calls marked as forwarded by another session's server,
    // and on the endpoint such a server would call.
    let mut session = 0;
    let mut name = [0u8; 257];
    let mut len = name.len() as u32;
    // SAFETY: valid out pointers; `name` has `len` bytes.
    unsafe {
        assert_ne!(ProcessIdToSessionId(std::process::id(), &mut session), 0);
        assert_ne!(GetUserNameA(name.as_mut_ptr(), &mut len), 0);
    }
    let magic = user_magic(&name[..len as usize - 1]);
    for (to, forward) in [
        (endpoint.clone(), false),
        (endpoint.clone(), true),
        (session_endpoint(&endpoint, session), true),
    ] {
        let rpc = RpcClient::connect(&to, forward).unwrap();
        let window = rpc.call(procedure::DRIVER_WINDOW, &[]).unwrap();
        assert_eq!(window, (hidden as u32).to_le_bytes());
        let (x, y, z) = (0x2343_279Au32, 0x1234_5678, 0x9ABC_DEF0);
        let challenge: Vec<u8> = [x, y, z].iter().flat_map(|v| v.to_le_bytes()).collect();
        let answer = rpc.call(procedure::PROTECTION, &challenge).unwrap();
        assert_eq!(answer, protection(x, y, z, magic).to_le_bytes());
    }
    let rpc = RpcClient::connect(&endpoint, false).unwrap();
    assert!(rpc.call(procedure::COUNT, &[]).is_err());

    // SAFETY: NUL-terminated names.
    let id = |n: &str| unsafe { RegisterWindowMessageW(wide(&format!("{prefix}{n}")).as_ptr()) };
    let events = rpc.call(procedure::EVENT_TYPES, &[]).unwrap();
    let names = [
        message::MOTION,
        message::BUTTON_PRESS,
        message::BUTTON_RELEASE,
        message::COMMAND,
    ];
    for (i, n) in names.into_iter().enumerate() {
        assert_eq!(u32_at(&events, i), id(n));
    }

    let class = wide(&format!("{prefix}app"));
    let wc = WNDCLASSW {
        lpfnWndProc: Some(app_proc),
        lpszClassName: class.as_ptr(),
        ..Default::default()
    };
    let server_class = wide(&format!("{prefix}{}", magellan::WINDOW_CLASS));
    // SAFETY: NUL-terminated names; everything else may be null.
    let hwnd = unsafe {
        assert_eq!(FindWindowW(server_class.as_ptr(), null()) as usize, hidden);
        assert_ne!(RegisterClassW(&wc), 0);
        let (none, zero) = (null_mut(), null_mut());
        let c = class.as_ptr();
        CreateWindowExW(
            0,
            c,
            null(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            none,
            zero,
            null(),
        )
    };
    assert!(!hwnd.is_null());

    // Next message to our window with this name.
    let next = |name: &str| {
        let (want, deadline) = (id(name), Instant::now() + Duration::from_secs(5));
        let mut msg = MSG::default();
        loop {
            assert!(Instant::now() < deadline, "no {name}");
            // SAFETY: `msg` is valid.
            if unsafe { PeekMessageW(&mut msg, hwnd, 0, 0, PM_REMOVE) } == 0 {
                std::thread::sleep(Duration::from_millis(1));
            } else if msg.message == want {
                return (msg.wParam as u32, msg.lParam as u32);
            } else {
                // SAFETY: a message PeekMessageW returned.
                unsafe { DispatchMessageW(&msg) };
            }
        }
    };
    // Register by RPC, ask for the device type by message.
    let args = [command::REGISTER_WINDOW, hwnd as usize as u32];
    let args: Vec<u8> = args.iter().flat_map(|v| v.to_le_bytes()).collect();
    assert!(rpc.call(procedure::INFO_WINDOW, &args).unwrap().is_empty());
    let (query, _) = next(message::SYNC_COMMAND);
    // SAFETY: a registered message without pointers.
    unsafe {
        PostMessageW(
            hidden as HWND,
            id(message::COMMAND),
            command::GET_DEVICE_TYPE as usize,
            hwnd as LPARAM,
        )
    };
    assert_eq!(next(message::COMMAND), (command::DEVICE_TYPE, 1));

    // Motion: as a message, and by RPC with Tz and Rz negated.
    input.send(Input::Motion([10, 20, 30, 1, 2, 3]));
    let (w, l) = next(message::MOTION);
    let sample = [10, -30, -20, 1, -3, -2];
    assert_eq!(Motion::decode(w, l), Motion::from_device(sample));
    let data = rpc.call(procedure::MOTION_DATA, &[]).unwrap();
    let data: Vec<i16> = data
        .chunks(2)
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect();
    assert_eq!(data, [10, -30, 20, 1, -3, 2]);
    input.send(Input::Motion([0; 6]));
    while next(message::MOTION) != (0, 0) {}
    input.send(Input::Button(VirtualKey::Top, true));
    assert_eq!(next(message::BUTTON_PRESS), (3, 4));

    // Turn the rotations off with a packet, then read that back.
    let packet = tidy3dmouse_spw_proto::sync::SyncPacket {
        hash_code: query >> 16,
        opcode: tidy3dmouse_spw_proto::sync::Opcode::Set,
        item: tidy3dmouse_spw_proto::sync::item::FILTER,
        args: [2u32, 0].iter().flat_map(|v| v.to_le_bytes()).collect(),
    }
    .encode();
    let copy = COPYDATASTRUCT {
        dwData: magellan::COPYDATA_TAG as usize,
        cbData: packet.len() as u32,
        lpData: packet.as_ptr().cast_mut().cast(),
    };
    let filter = query & 0xFFFF_0000 | tidy3dmouse_spw_proto::sync::item::FILTER;
    // SAFETY: `copy` and its data live during the call.
    unsafe {
        let l = &raw const copy as LPARAM;
        let to = hidden as HWND;
        assert_eq!(SendMessageW(to, magellan::WM_COPYDATA, hwnd as usize, l), 1);
        PostMessageW(to, id(message::SYNC_GET), filter as usize, 2);
    }
    assert_eq!(next(message::SYNC_SET), (filter, 2));

    // An action goes out as WM_COPYDATA.
    input.send(Input::Event(Event::App {
        pressed: 1,
        action_id: "Undo".into(),
    }));
    let deadline = Instant::now() + Duration::from_secs(5);
    while COPIES.with_borrow(Vec::is_empty) {
        assert!(Instant::now() < deadline, "no WM_COPYDATA");
        let mut msg = MSG::default();
        // SAFETY: `msg` is valid; sent messages arrive during the call.
        unsafe { PeekMessageW(&mut msg, hwnd, 0, 0, PM_REMOVE) };
        std::thread::sleep(Duration::from_millis(1));
    }
    let undo = b"\x01\0\0\0Undo\0".to_vec();
    assert_eq!(
        COPIES.take(),
        [(magellan::COPYDATA_APP_ACTION as usize, undo)]
    );

    // The app keeps the server alive; when its window goes, it exits, and
    // the endpoint stops answering.
    std::thread::sleep(Duration::from_millis(3500));
    assert!(!thread.is_finished());
    // SAFETY: this thread's window.
    unsafe { DestroyWindow(hwnd) };
    thread.join().unwrap();
    assert!(rpc.call(procedure::DRIVER_WINDOW, &[]).is_err());
}

/// SolidCraft's side of its navigation bridge, on a port of its own.
#[test]
fn solidcraft() {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpStream;

    let options = Options {
        prefix: format!("rmtest-s-{}-", std::process::id()),
        idle_exit: Some(Duration::from_millis(1000)),
        hid: false,
        foreground: Some(std::process::id()),
        bridge: Some(0),
        ..Options::default()
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || {
        let service = Service::new(options).unwrap();
        tx.send((service.sender(), service.bridge_port().unwrap()))
            .unwrap();
        service.run().unwrap();
    });
    let (input, port) = rx.recv().unwrap();
    let connect = || {
        let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let wait = Some(Duration::from_secs(5));
        stream.set_read_timeout(wait).unwrap();
        stream
    };
    // Anyone else is turned away.
    let mut other = connect();
    other.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
    let mut answer = String::new();
    let _ = BufReader::new(&other).read_line(&mut answer);
    assert_eq!(answer, "");

    let mut stream = connect();
    let hello = "{\"t\":\"hello\",\"app\":\"solidcraft\",\"version\":\"0.69.1\"}\n";
    stream.write_all(hello.as_bytes()).unwrap();
    let lines = BufReader::new(stream.try_clone().unwrap()).lines();
    let mut lines = lines.map(|l| serde_json::from_str::<serde_json::Value>(&l.unwrap()).unwrap());
    assert_eq!(lines.next().unwrap()["server"], "Tidy3DMouse");
    assert_eq!(lines.next().unwrap()["t"], "rest");
    // It is known as the process in front, so it gets the motion, again and
    // again: SolidCraft takes half a second without news for rest.
    input.send(Input::Motion([0, 0, 0, 0, 0, 175]));
    let mut moved = lines.by_ref().filter(|l| l["t"] == "motion");
    for _ in 0..5 {
        assert_eq!(moved.next().unwrap()["rz"], 0.5);
    }
    input.send(Input::Motion([0; 6]));
    assert!(lines.any(|l| l["t"] == "rest"));
    // The server goes when SolidCraft has gone.
    drop(lines);
    drop(stream);
    thread.join().unwrap();
}
