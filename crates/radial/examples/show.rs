//! Opens a menu on the screen and says what was chosen, `-` if nothing:
//! `show [items]`. For trying it out, and for the tests on a virtual screen.

#[cfg(any(windows, target_os = "linux"))]
fn main() {
    use tidy3dmouse_radial::{Item, Menu, open};

    let count = std::env::args().nth(1).and_then(|n| n.parse().ok());
    let icon = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path
        d="M4 4H20V20H4Z" fill="#8fbfec" stroke="#333" stroke-width="1.5"/></svg>"##;
    let item = |i| Item {
        label: format!("Item {i}"),
        icon: Some(icon.to_vec()),
    };
    let menu = Menu {
        title: "Example".into(),
        items: (0..count.unwrap_or(8)).map(item).collect(),
    };
    let (tell, hear) = std::sync::mpsc::channel();
    let _control = open(move || menu, move |choice| tell.send(choice).expect("wait"));
    match hear.recv() {
        Ok(Some(i)) => println!("{i}"),
        _ => println!("-"),
    }
    // It fades out.
    std::thread::sleep(std::time::Duration::from_millis(200));
}

#[cfg(not(any(windows, target_os = "linux")))]
fn main() {}
