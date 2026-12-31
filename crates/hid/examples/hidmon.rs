//! Prints live 6-axis and button events from every connected 3D mouse.
//!
//! Phase 0 exit check: run `cargo run -p tidy3dmouse-hid --example hidmon`
//! while SolidCraft (or another hidapi reader) is running; both must see
//! input, since Tidy3DMouse opens devices in shared mode.
//!
//! `--raw` also prints every report as hex, for recording report formats.

#[cfg(windows)]
fn main() -> std::io::Result<()> {
    use std::time::Duration;
    use tidy3dmouse_hid::{Decoder, Event, button_to_vkey, win};

    let raw = std::env::args().any(|a| a == "--raw");
    let infos = win::enumerate()?;
    if infos.is_empty() {
        eprintln!("no 3D mouse found");
        return Ok(());
    }
    let mut threads = Vec::new();
    for info in infos {
        println!(
            "{:04X}:{:04X} v{:04X} {:?} ({}) in={} out={}\n  {}",
            info.vid,
            info.pid,
            info.version,
            info.product.as_deref().unwrap_or("?"),
            info.model.map_or("unknown model", |m| m.name),
            info.input_report_len,
            info.output_report_len,
            info.path.to_string_lossy(),
        );
        let mut dev = win::Device::open(&info)?;
        threads.push(std::thread::spawn(move || -> std::io::Result<()> {
            let tag = format!("{:04X}:{:04X}", info.vid, info.pid);
            let mut dec = Decoder::new();
            loop {
                let Some(r) = dev.read(Some(Duration::from_secs(1)))? else {
                    continue;
                };
                if raw {
                    let hex: Vec<String> = r.iter().map(|b| format!("{b:02X}")).collect();
                    println!("{tag} raw {}", hex.join(" "));
                }
                match dec.feed(r) {
                    Ok(Event::Motion(a)) => println!("{tag} axes {a:?}"),
                    Ok(ev @ Event::Buttons { .. }) => {
                        for (bit, down) in ev.button_changes() {
                            let vk = info.model.and_then(|m| button_to_vkey(m, bit));
                            println!(
                                "{tag} button bit {bit} {vk:?} {}",
                                if down { "down" } else { "up" }
                            );
                        }
                    }
                    Err(skip) => {
                        if !raw {
                            println!("{tag} skipped {skip:?}");
                        }
                    }
                }
            }
        }));
    }
    for t in threads {
        if let Ok(Err(e)) = t.join() {
            eprintln!("device error: {e}");
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("hidmon only runs on Windows");
}
