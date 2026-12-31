//! Interactive check of which axis each cap movement drives, and its sign.
//!
//! Run `cargo run -p tidy3dmouse-hid --example axischeck` and follow the
//! prompts. For each movement it records the peak of every axis while the
//! cap is deflected, then reports the dominant axis and its sign. The final
//! table can be pasted into FINDINGS §9.1.

#[cfg(windows)]
fn main() -> std::io::Result<()> {
    use std::time::{Duration, Instant};
    use tidy3dmouse_hid::{Decoder, Event, win};

    /// Deflection that counts as "moving".
    const START: i32 = 60;
    /// Every axis must be below this for the cap to count as released.
    const REST: i32 = 8;
    const NAMES: [&str; 6] = ["TX", "TY", "TZ", "RX", "RY", "RZ"];
    const STEPS: [&str; 6] = [
        "Slide the cap RIGHT",
        "Pull the cap TOWARD YOU",
        "LIFT the cap up",
        "TILT the cap FORWARD (top away from you)",
        "TILT the cap RIGHT (top to the right)",
        "TWIST the cap CLOCKWISE (seen from above)",
    ];

    let info = win::enumerate()?
        .into_iter()
        .next()
        .ok_or_else(|| std::io::Error::other("no 3D mouse found; is it plugged in?"))?;
    println!(
        "Using {:04X}:{:04X} {}",
        info.vid,
        info.pid,
        info.model.map_or("unknown model", |m| m.name)
    );
    let mut dev = win::Device::open(&info)?;
    let mut dec = Decoder::new();

    // Reads reports for up to `wait`, returning the latest axis state.
    let mut poll = |wait: Duration| -> std::io::Result<[i32; 6]> {
        if let Some(r) = dev.read(Some(wait))? {
            let _: Result<Event, _> = dec.feed(r);
        }
        Ok(dec.axes().map(i32::from))
    };
    let at_rest = |a: &[i32; 6]| a.iter().all(|v| v.abs() < REST);

    let mut results = Vec::new();
    for (n, step) in STEPS.iter().enumerate() {
        // Make sure we start from rest. The device goes quiet once at rest,
        // so a read timeout also means "released".
        let mut quiet_since = Instant::now();
        loop {
            let a = poll(Duration::from_millis(100))?;
            if !at_rest(&a) {
                quiet_since = Instant::now();
            } else if quiet_since.elapsed() > Duration::from_millis(300) {
                break;
            }
        }
        println!("\n{}/6  {step}, hold about a second, then let go.", n + 1);

        // Wait for clear movement.
        let mut peak = [0i32; 6];
        loop {
            let a = poll(Duration::from_millis(100))?;
            if a.iter().any(|v| v.abs() >= START) {
                break;
            }
        }
        // Track signed peaks (largest magnitude) until released.
        loop {
            let a = poll(Duration::from_millis(100))?;
            for (p, v) in peak.iter_mut().zip(a) {
                if v.abs() > p.abs() {
                    *p = v;
                }
            }
            if at_rest(&a) {
                break;
            }
        }
        let mut order: Vec<usize> = (0..6).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(peak[i].abs()));
        let (top, second) = (order[0], order[1]);
        let clean = peak[second].abs() * 2 < peak[top].abs();
        let sign = if peak[top] > 0 { '+' } else { '-' };
        println!(
            "    -> {} ({}) {sign}   peaks {peak:?}{}",
            NAMES[top],
            top + 1,
            if clean {
                ""
            } else {
                "   (second axis also large: normal for tilts, which also slide the cap; re-run if unsure)"
            }
        );
        results.push((step, top, sign, peak, clean));
    }

    println!("\nAxis-direction results (movement -> number 1-6, sign):");
    for (n, (step, top, sign, peak, clean)) in results.iter().enumerate() {
        println!(
            "{}. {step}: {} ({}) {sign}  peaks {peak:?}{}",
            n + 1,
            NAMES[*top],
            top + 1,
            if *clean { "" } else { "  [not clean]" }
        );
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("axischeck only runs on Windows");
}
