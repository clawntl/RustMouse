//! HID reader threads.
//!
//! One thread looks for devices and starts a reader thread per device. They
//! run only while the server runs, and the server runs only while clients
//! need it, so polling for new devices is not a resident cost.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use rustmouse_hid::devices::ButtonMap;
use rustmouse_hid::win::{Device as HidDevice, DeviceInfo, enumerate};
use rustmouse_hid::{Axes, Decoder, Event, VirtualKey, button_to_vkey};

use crate::server::Device;
use crate::win::InputSender;

/// How often to look for new devices.
const SCAN_INTERVAL: Duration = Duration::from_secs(2);
/// How often a reader checks whether it should stop.
const READ_TIMEOUT: Duration = Duration::from_millis(500);

/// Input from the device layer to the server loop.
#[derive(Debug, Clone)]
pub enum Input {
    /// A device arrived.
    Added(Device),
    /// The device with this path went away.
    Removed(String),
    /// New axis values, HID frame.
    Motion(Axes),
    /// A key changed.
    Button(VirtualKey, bool),
    /// The radial menu with this number closed, with the chosen item.
    Menu(u32, Option<usize>),
    /// SolidCraft connected or went away.
    Bridge(crate::bridge::News),
    /// An event for the client that has the device, made by an action.
    Event(rustmouse_spw_proto::event::Event),
    /// The user has chosen Quit.
    Quit,
}

/// Running device threads; stops them on drop.
pub struct Monitor {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Monitor {
    /// Starts looking for devices.
    pub fn start(sender: InputSender) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let thread = thread::spawn(move || scan(&sender, &flag));
        Self {
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for Monitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            t.thread().unpark();
            let _ = t.join();
        }
    }
}

fn scan(sender: &InputSender, stop: &Arc<AtomicBool>) {
    let mut readers: HashMap<String, JoinHandle<()>> = HashMap::new();
    while !stop.load(Ordering::Relaxed) {
        readers.retain(|_, t| !t.is_finished());
        match enumerate() {
            Ok(found) => {
                for info in found {
                    let path = info.path.to_string_lossy().into_owned();
                    if readers.contains_key(&path) {
                        continue;
                    }
                    let (sender, stop) = (sender.clone(), stop.clone());
                    let name = path.clone();
                    let reader = thread::spawn(move || read(&info, &name, &sender, &stop));
                    readers.insert(path, reader);
                }
            }
            Err(e) => tracing::warn!(%e, "device enumeration failed"),
        }
        thread::park_timeout(SCAN_INTERVAL);
    }
    for (_, t) in readers {
        let _ = t.join();
    }
}

fn read(info: &DeviceInfo, path: &str, sender: &InputSender, stop: &AtomicBool) {
    let mut device = match HidDevice::open(info) {
        Ok(d) => d,
        Err(e) => {
            tracing::warn!(path, %e, "cannot open device");
            return;
        }
    };
    sender.send(Input::Added(describe(info, path)));
    let mut decoder = Decoder::new();
    while !stop.load(Ordering::Relaxed) {
        let report = match device.read(Some(READ_TIMEOUT)) {
            Ok(Some(r)) => r,
            Ok(None) => continue,
            Err(e) => {
                tracing::info!(path, %e, "device read ended");
                break;
            }
        };
        let event = match decoder.feed(report) {
            Ok(e) => e,
            Err(skip) => {
                tracing::trace!(?skip, "report skipped");
                continue;
            }
        };
        if let Event::Motion(axes) = event {
            sender.send(Input::Motion(axes));
        }
        for (bit, pressed) in event.button_changes() {
            match info.model.and_then(|m| button_to_vkey(m, bit)) {
                Some(key) => sender.send(Input::Button(key, pressed)),
                None => tracing::debug!(bit, pressed, "button without a known key"),
            }
        }
    }
    sender.send(Input::Removed(path.to_owned()));
}

/// What clients are told about a device.
fn describe(info: &DeviceInfo, path: &str) -> Device {
    let name = info
        .model
        .map(|m| m.name.to_owned())
        .or_else(|| info.product.clone())
        .unwrap_or_else(|| "3D mouse".to_owned());
    // 15 is what the stock server reports for the SpaceMouse Pro (oracle
    // traces); other layouts are not known yet and get the two buttons every
    // model has.
    let buttons = match info.model.map(|m| m.buttons) {
        Some(ButtonMap::VirtualKeyPlusOne) => 15,
        _ => 2,
    };
    Device {
        pid: info.pid,
        version: info.version,
        name,
        buttons,
        path: path.to_owned(),
    }
}
