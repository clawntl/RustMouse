//! How late movements reach an application while other programs want the
//! whole processor.
//!
//! `cargo run --release -p rmservice --example busy`
//!
//! It runs a server of its own, with a pretend SolidCraft on its bridge, on
//! one core together with four threads that only count, at the priority that
//! Windows gives the threads of the program in front (10 instead of 8). The
//! other cores, the device and the installed server are left alone.

#[cfg(windows)]
fn main() {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpStream;
    use std::time::{Duration, Instant};

    use rmservice::device::Input;
    use rmservice::win::{Options, Service};
    use windows_sys::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentThread, SetProcessAffinityMask, SetThreadPriority,
        THREAD_PRIORITY_HIGHEST, THREAD_PRIORITY_TIME_CRITICAL,
    };

    const MOVES: usize = 400;
    let set = |priority| {
        // SAFETY: the pseudo handle is this thread's own.
        let done = unsafe { SetThreadPriority(GetCurrentThread(), priority) };
        assert_ne!(done, 0);
    };
    // SAFETY: the pseudo handle is this process's own; core 2 is one of its
    // cores, or the call fails.
    assert_ne!(unsafe { SetProcessAffinityMask(GetCurrentProcess(), 4) }, 0);

    let options = Options {
        prefix: format!("rmbusy-{}-", std::process::id()),
        idle_exit: Some(Duration::from_millis(500)),
        hid: false,
        foreground: Some(std::process::id()),
        bridge: Some(0),
        ..Options::default()
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let server = std::thread::spawn(move || {
        let service = Service::new(options).unwrap();
        tx.send((service.sender(), service.bridge_port().unwrap()))
            .unwrap();
        service.run().unwrap();
    });
    let (input, port) = rx.recv().unwrap();
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .write_all(b"{\"t\":\"hello\",\"app\":\"solidcraft\"}\n")
        .unwrap();
    let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
    for _ in 0..2 {
        lines.next().unwrap().unwrap();
    }

    for busy in [false, true] {
        let end = Instant::now() + Duration::from_millis(MOVES as u64 * 8 + 300);
        if busy {
            for _ in 0..4 {
                std::thread::spawn(move || {
                    set(THREAD_PRIORITY_HIGHEST);
                    while Instant::now() < end {
                        std::hint::spin_loop();
                    }
                });
            }
        }
        // Each movement has a value of its own, so a line tells which one it
        // is. The device and the application are never late themselves.
        let sender = input.clone();
        let device = std::thread::spawn(move || {
            set(THREAD_PRIORITY_TIME_CRITICAL);
            let mut sent = Vec::new();
            for i in 1..=MOVES {
                sent.push(Instant::now());
                sender.send(Input::Motion([0, 0, 0, 0, 0, i as i16 % 349 + 1]));
                std::thread::sleep(Duration::from_millis(8));
            }
            sender.send(Input::Motion([0; 6]));
            sent
        });
        set(THREAD_PRIORITY_TIME_CRITICAL);
        let mut came = Vec::new();
        for line in lines.by_ref() {
            let now = Instant::now();
            let line: serde_json::Value = serde_json::from_str(&line.unwrap()).unwrap();
            if line["t"] == "rest" {
                break;
            }
            came.push((now, (line["rz"].as_f64().unwrap() * 350.0).round() as usize));
        }
        let sent = device.join().unwrap();
        // How old what the application has is, whenever something comes.
        let mut ages: Vec<f64> = came
            .iter()
            .filter_map(|&(now, value)| {
                let of = |i: &usize| i % 349 + 1 == value && sent[i - 1] <= now;
                let i = (1..=MOVES).rev().find(of)?;
                Some((now - sent[i - 1]).as_secs_f64() * 1e3)
            })
            .collect();
        ages.sort_by(f64::total_cmp);
        let gaps = came.windows(2).map(|w| w[1].0 - w[0].0);
        println!(
            "busy: {busy:5}  lines: {}  age: median {:.1} ms, longest {:.1} ms  longest gap: {:.1} ms",
            came.len(),
            ages[ages.len() / 2],
            ages[ages.len() - 1],
            gaps.max().unwrap_or_default().as_secs_f64() * 1e3,
        );
    }
    drop(lines);
    drop(stream);
    server.join().unwrap();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("this example runs on Windows only");
}
