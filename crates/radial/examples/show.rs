//! Shows a menu at the mouse pointer: `show [close after this many ms]`

#[cfg(windows)]
fn main() {
    use std::time::{Duration, Instant};

    let ms = std::env::args().nth(1).and_then(|a| a.parse().ok());
    let menu = rustmouse_radial::Menu {
        title: "Example".into(),
        items: (1..=8)
            .map(|i| rustmouse_radial::Item {
                label: format!("Item {i}"),
                icon: None,
            })
            .collect(),
    };
    let (tx, rx) = std::sync::mpsc::channel();
    let start = Instant::now();
    let control = rustmouse_radial::open(
        || menu,
        move |choice| {
            let _ = tx.send(choice);
        },
    );
    if let Some(ms) = ms {
        std::thread::sleep(Duration::from_millis(ms));
        control.close();
    }
    println!("{:?} after {:?}", rx.recv(), start.elapsed());
}

#[cfg(not(windows))]
fn main() {}
