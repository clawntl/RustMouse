//! Linux HID access through hidraw, which gives the same reports as Windows.
//!
//! Several programs can read a hidraw device at the same time, and each gets
//! every report. Opening one needs a udev rule (`packaging/linux`).

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use rustix::fs::OFlags;

use crate::descriptor::Layout;
use crate::devices::{self, Model};

/// Where the kernel shows its hidraw devices. Tests have their own.
#[derive(Debug, Clone)]
pub struct Places {
    /// One folder for each device, with what is known about it.
    pub class: PathBuf,
    /// The devices themselves.
    pub dev: PathBuf,
}

impl Default for Places {
    fn default() -> Self {
        Self {
            class: "/sys/class/hidraw".into(),
            dev: "/dev".into(),
        }
    }
}

/// A 3D mouse found by [`enumerate`].
#[derive(Debug, Clone)]
pub struct DeviceInfo {
    /// For [`Device::open`], such as `/dev/hidraw3`.
    pub path: PathBuf,
    /// USB vendor ID.
    pub vid: u16,
    /// USB product ID.
    pub pid: u16,
    /// What it calls itself.
    pub name: String,
    /// Known model, if the VID/PID is in [`devices::MODELS`].
    pub model: Option<&'static Model>,
    /// Its axes and buttons.
    pub layout: Layout,
}

/// Vendor, product and name from a `uevent` file:
/// `HID_ID=0003:0000046D:0000C62B`.
fn identity(uevent: &str) -> Option<(u16, u16, String)> {
    let value = |key: &str| {
        let line = uevent.lines().find_map(|l| l.strip_prefix(key));
        line.and_then(|l| l.strip_prefix('='))
    };
    let mut parts = value("HID_ID")?.split(':').skip(1);
    let mut id = || u32::from_str_radix(parts.next()?, 16).ok()?.try_into().ok();
    Some((id()?, id()?, value("HID_NAME").unwrap_or_default().into()))
}

/// The device of one folder of [`Places::class`], if it is a 3D mouse.
fn query(folder: &Path, places: &Places) -> Option<DeviceInfo> {
    let uevent = fs::read_to_string(folder.join("device/uevent")).ok()?;
    let (vid, pid, name) = identity(&uevent)?;
    if !devices::is_3d_mouse_vendor(vid) {
        return None;
    }
    let layout = Layout::parse(&fs::read(folder.join("device/report_descriptor")).ok()?)?;
    Some(DeviceInfo {
        path: places.dev.join(folder.file_name()?),
        vid,
        pid,
        name,
        model: devices::lookup(vid, pid),
        layout,
    })
}

/// Lists every 3D mouse that is connected. Opens none of them.
pub fn enumerate(places: &Places) -> io::Result<Vec<DeviceInfo>> {
    let folders = match fs::read_dir(&places.class) {
        Ok(folders) => folders,
        // The kernel makes it with the first device.
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut found: Vec<_> = folders
        .filter_map(|f| query(&f.ok()?.path(), places))
        .collect();
    found.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(found)
}

/// An open device. Reading never waits: poll its descriptor.
#[derive(Debug)]
pub struct Device {
    file: File,
    buf: [u8; 256],
}

impl Device {
    /// Opens a device; without the right to write if there is none, and then
    /// its light cannot be switched.
    pub fn open(path: &Path) -> io::Result<Self> {
        let open = |write| {
            let mut options = File::options();
            options.read(true).write(write);
            options.custom_flags(OFlags::NONBLOCK.bits() as i32);
            options.open(path)
        };
        Ok(Self {
            file: open(true).or_else(|_| open(false))?,
            buf: [0; 256],
        })
    }

    /// The next input report with its report ID, or `None` if there is none
    /// yet. An error means that the device is gone.
    pub fn read(&mut self) -> io::Result<Option<&[u8]>> {
        loop {
            match self.file.read(&mut self.buf) {
                Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
                Ok(n) => return Ok(Some(&self.buf[..n])),
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return Ok(None),
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
    }

    /// Sends an output report with its report ID.
    pub fn write(&mut self, report: &[u8]) -> io::Result<()> {
        self.file.write_all(report)
    }
}

impl AsFd for Device {
    fn as_fd(&self) -> BorrowedFd<'_> {
        self.file.as_fd()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uevent() {
        let text = "DRIVER=hid-generic\nHID_ID=0003:0000046D:0000C62B\n\
                    HID_NAME=3Dconnexion SpaceMouse Pro\nHID_PHYS=usb-1/input0\n";
        let name = "3Dconnexion SpaceMouse Pro".to_owned();
        assert_eq!(identity(text), Some((0x046D, 0xC62B, name)));
        assert_eq!(identity("HID_NAME=x"), None);
        assert_eq!(identity("HID_ID=0003:zz:1"), None);
    }

    #[test]
    fn no_devices() {
        let places = Places {
            class: "/nothing/here".into(),
            ..Default::default()
        };
        assert!(enumerate(&places).unwrap().is_empty());
    }
}
