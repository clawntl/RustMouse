//! The program itself, with a pipe as the device and a client on the socket.
#![cfg(target_os = "linux")]

use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::thread::sleep;
use std::time::{Duration, Instant};

use tidy3dmouse_options::Speed;
use tidy3dmouse_options::driver::Driver;
use tidy3dmouse_spnavd::client::Client;
use tidy3dmouse_spnavd::proto::{self, CHANGE_PROTO, Message, TAG, event, request};

/// A multi-axis controller with relative axes and 27 buttons.
const DESCRIPTOR: &[u8] = &[
    0x05, 0x01, 0x09, 0x08, 0xA1, 0x01, 0x85, 0x01, 0x16, 0xA2, 0xFE, 0x26, 0x5E, 0x01, 0x09, 0x30,
    0x09, 0x31, 0x09, 0x32, 0x75, 0x10, 0x95, 0x03, 0x81, 0x06, 0x85, 0x03, 0x05, 0x09, 0x19, 0x01,
    0x29, 0x1B, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x20, 0x81, 0x02, 0xC0,
];

struct Setup {
    folder: PathBuf,
    server: Child,
}

impl Drop for Setup {
    fn drop(&mut self) {
        let _ = self.server.kill();
        let _ = self.server.wait();
        let _ = fs::remove_dir_all(&self.folder);
    }
}

/// Puts a device into `folder`. What is written into the file is what it sends.
fn plug_in(folder: &Path) -> File {
    let about = folder.join("sys/hidraw0/device");
    fs::create_dir_all(&about).unwrap();
    fs::create_dir_all(folder.join("dev")).unwrap();
    let pipe = folder.join("dev/hidraw0");
    assert!(
        Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap()
            .success()
    );
    let file = File::options().read(true).write(true).open(&pipe).unwrap();
    let uevent = "HID_ID=0003:0000046D:0000C62B\nHID_NAME=3Dconnexion SpaceMouse Pro\n";
    fs::write(about.join("report_descriptor"), DESCRIPTOR).unwrap();
    fs::write(about.join("uevent"), uevent).unwrap();
    file
}

fn start(name: &str, more: &[&str]) -> Setup {
    let folder = std::env::temp_dir().join(format!("tidy3dmouse-{}-{name}", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let server = Command::new(env!("CARGO_BIN_EXE_tidy3dmouse-spnavd"))
        .args(["--socket", "socket", "--settings", "settings"])
        .args(["--sys", "sys", "--dev", "dev"])
        .args(more)
        .current_dir(&folder)
        .spawn()
        .unwrap();
    Setup { folder, server }
}

fn connect(setup: &Setup) -> UnixStream {
    let end = Instant::now() + Duration::from_secs(10);
    let stream = loop {
        match UnixStream::connect(setup.folder.join("socket")) {
            Ok(s) => break s,
            Err(e) => assert!(Instant::now() < end, "{e}"),
        }
        sleep(Duration::from_millis(10));
    };
    let wait = Some(Duration::from_secs(10));
    stream.set_read_timeout(wait).unwrap();
    stream
}

fn next(stream: &mut UnixStream) -> Message {
    let mut buf = [0; proto::SIZE];
    stream.read_exact(&mut buf).unwrap();
    proto::message(&buf)
}

/// One report at a time, as a device does it: a pipe does not keep them apart.
fn report(device: &mut File, bytes: &[u8]) {
    device.write_all(bytes).unwrap();
    sleep(Duration::from_millis(50));
}

#[test]
fn movements_and_buttons() {
    let folder = std::env::temp_dir().join(format!("tidy3dmouse-{}-whole", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let mut device = plug_in(&folder);
    let setup = start("whole", &[]);
    let mut old = connect(&setup);
    let mut new = connect(&setup);
    let ask = CHANGE_PROTO | 1;
    new.write_all(&ask.to_ne_bytes()).unwrap();
    let mut answer = [0; 4];
    new.read_exact(&mut answer).unwrap();
    assert_eq!(i32::from_ne_bytes(answer), ask);
    let mut m = [0; 8];
    m[0] = TAG | request::DEVICE_BUTTONS;
    new.write_all(&proto::bytes(&m)).unwrap();
    assert_eq!(next(&mut new)[1], 15);

    sleep(Duration::from_millis(50));
    report(&mut device, &[1, 10, 0, 20, 0, 0xE2, 0xFF]);
    report(&mut device, &[2, 0, 0, 0, 0, 100, 0]);
    report(&mut device, &[3, 0, 0x10, 0, 0]);
    report(&mut device, &[3, 0, 0, 0, 0]);
    for client in [&mut old, &mut new] {
        assert_eq!(next(client)[..7], [event::MOTION, 10, 30, -20, 0, 0, 0]);
        assert_eq!(next(client)[..7], [event::MOTION, 10, 30, -20, 0, -100, 0]);
        assert_eq!(next(client)[..2], [event::PRESS, 0]);
        assert_eq!(next(client)[..2], [event::RELEASE, 0]);
    }
}

/// As the settings window does it. This test is the application, too.
#[test]
fn settings_from_the_window() {
    let folder = std::env::temp_dir().join(format!("tidy3dmouse-{}-window", std::process::id()));
    fs::create_dir_all(&folder).unwrap();
    let mut device = plug_in(&folder);
    let setup = start("window", &[]);
    let mut window = Client::over(connect(&setup), "Tidy3DMouse Settings").unwrap();
    let mut app = connect(&setup);
    let programs = window.programs().unwrap();
    assert_eq!(programs.len(), 1, "{programs:?}");
    let speed = |overall| Speed {
        overall,
        ..Speed::default()
    };
    // So many that they need several messages.
    let others = (0..50).map(|i| (format!("program {i}"), speed(3.0)));
    let name = tidy3dmouse_options::driver::app_name(&programs[0]);
    let settings = Driver {
        speed: speed(0.5),
        apps: others.chain([(name, speed(2.0))]).collect(),
        dark: true,
    };
    window.settings(&settings).unwrap();
    // The light goes off, which this pipe would mix with the next report.
    sleep(Duration::from_millis(50));
    report(&mut device, &[1, 10, 0, 20, 0, 0xE2, 0xFF]);
    assert_eq!(next(&mut app)[..4], [event::MOTION, 20, 60, -40]);
    let wait = Duration::from_secs(5);
    let got = window.next(wait).unwrap().unwrap();
    assert_eq!(got[..4], [event::MOTION, 20, 60, -40]);
    assert_eq!(window.next(Duration::from_millis(50)).unwrap(), None);
}

#[test]
fn a_device_that_comes_later() {
    let setup = start("later", &[]);
    let mut client = connect(&setup);
    client.write_all(&(CHANGE_PROTO | 1).to_ne_bytes()).unwrap();
    client.read_exact(&mut [0; 4]).unwrap();
    let _device = plug_in(&setup.folder);
    let got = next(&mut client);
    assert_eq!(got[..6], [event::DEVICE, 0, 0, 0x20A, 0x046D, 0xC62B]);
}

#[test]
fn ends_when_nobody_uses_it() {
    let mut setup = start("idle", &["--idle", "1"]);
    let client = connect(&setup);
    sleep(Duration::from_millis(1500));
    assert!(setup.server.try_wait().unwrap().is_none(), "it is used");
    drop(client);
    let began = Instant::now();
    assert!(setup.server.wait().unwrap().success());
    assert!(began.elapsed() < Duration::from_secs(5));
}

#[test]
fn ends_when_asked() {
    let mut setup = start("term", &[]);
    let _client = connect(&setup);
    let pid = setup.server.id().to_string();
    assert!(Command::new("kill").arg(pid).status().unwrap().success());
    assert!(setup.server.wait().unwrap().success());
}
