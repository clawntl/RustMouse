//! Windows HID access: enumeration and shared-mode, overlapped reads.
//!
//! This is a Windows-API boundary module, so `unsafe` is allowed here; every
//! block states its invariant. The rest of the crate is safe.
//!
//! Devices are opened with `FILE_SHARE_READ | FILE_SHARE_WRITE` and never
//! exclusively, so other HID readers (for example SolidCraft through hidapi)
//! keep receiving the same reports.

use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::ptr::{null, null_mut};
use std::time::Duration;

use windows_sys::Win32::Devices::DeviceAndDriverInstallation::{
    DIGCF_DEVICEINTERFACE, DIGCF_PRESENT, HDEVINFO, SP_DEVICE_INTERFACE_DATA,
    SP_DEVICE_INTERFACE_DETAIL_DATA_W, SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInterfaces,
    SetupDiGetClassDevsW, SetupDiGetDeviceInterfaceDetailW,
};
use windows_sys::Win32::Devices::HumanInterfaceDevice::{
    HIDD_ATTRIBUTES, HIDP_CAPS, HIDP_STATUS_SUCCESS, HidD_FreePreparsedData, HidD_GetAttributes,
    HidD_GetHidGuid, HidD_GetPreparsedData, HidD_GetProductString, HidD_SetOutputReport,
    HidP_GetCaps,
};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_INSUFFICIENT_BUFFER, ERROR_IO_INCOMPLETE, ERROR_IO_PENDING,
    ERROR_NO_MORE_ITEMS, GENERIC_READ, GENERIC_WRITE, GetLastError, HANDLE, INVALID_HANDLE_VALUE,
    WAIT_TIMEOUT,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_OVERLAPPED, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING, ReadFile,
    WriteFile,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResultEx, OVERLAPPED};
use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE};
use windows_sys::core::GUID;

use crate::devices::{self, Model, USAGE_MULTI_AXIS_CONTROLLER, USAGE_PAGE_GENERIC_DESKTOP};

/// A HID interface of a 3D mouse found by [`enumerate`].
#[derive(Debug, Clone)]
pub struct DeviceInfo {
    /// Device interface path, for [`Device::open`].
    pub path: OsString,
    /// USB vendor ID.
    pub vid: u16,
    /// USB product ID.
    pub pid: u16,
    /// Device release number (bcdDevice).
    pub version: u16,
    /// Product string reported by the device, if any.
    pub product: Option<String>,
    /// Known model, if the VID/PID is in [`devices::MODELS`].
    pub model: Option<&'static Model>,
    /// Top-level collection usage page.
    pub usage_page: u16,
    /// Top-level collection usage.
    pub usage: u16,
    /// Input report length including the report-ID byte.
    pub input_report_len: u16,
    /// Output report length including the report-ID byte.
    pub output_report_len: u16,
}

/// Owned Win32 handle, closed on drop.
struct Handle(HANDLE);

impl Handle {
    fn new(h: HANDLE) -> io::Result<Self> {
        if h.is_null() || h == INVALID_HANDLE_VALUE {
            Err(io::Error::last_os_error())
        } else {
            Ok(Self(h))
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: `self.0` is a valid handle owned exclusively by this value.
        unsafe { CloseHandle(self.0) };
    }
}

// SAFETY: Win32 file and event handles may be used from any thread.
unsafe impl Send for Handle {}

/// Owned device information set.
struct DevInfoSet(HDEVINFO);

impl Drop for DevInfoSet {
    fn drop(&mut self) {
        // SAFETY: `self.0` came from a successful SetupDiGetClassDevsW call.
        unsafe { SetupDiDestroyDeviceInfoList(self.0) };
    }
}

fn wide(s: &OsString) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn open_path(path: &OsString, access: u32, overlapped: bool) -> io::Result<Handle> {
    let p = wide(path);
    let flags = if overlapped { FILE_FLAG_OVERLAPPED } else { 0 };
    // SAFETY: `p` is NUL-terminated and outlives the call; the other pointer
    // arguments are null, which CreateFileW accepts.
    let h = unsafe {
        CreateFileW(
            p.as_ptr(),
            access,
            FILE_SHARE_READ | FILE_SHARE_WRITE,
            null(),
            OPEN_EXISTING,
            flags,
            null_mut(),
        )
    };
    Handle::new(h)
}

/// Writes one output report (including its report-ID byte) to the device at
/// `path` through the interrupt pipe, as the stock driver sets the LED
/// (`WriteFile` in HIDDev.dll 10.8.26171.3006 `0x180033ab0`, SHA-256
/// `d7b4c561…8c58`). Opens its own handle, so it works while a reader holds
/// the device; blocks until the device takes the report.
pub fn write_output_report(path: &OsString, report: &[u8]) -> io::Result<()> {
    let handle = open_path(path, GENERIC_WRITE, false)?;
    let mut written = 0u32;
    // SAFETY: `report` is readable for its length, `written` is a valid out
    // pointer and the handle was opened without FILE_FLAG_OVERLAPPED, so a
    // null OVERLAPPED is allowed.
    let ok = unsafe {
        WriteFile(
            handle.0,
            report.as_ptr(),
            report.len() as u32,
            &mut written,
            null_mut(),
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

/// Lists the device interface paths of every present HID interface.
fn hid_paths() -> io::Result<Vec<OsString>> {
    let mut guid: GUID = GUID::from_u128(0);
    // SAFETY: `guid` is a valid out pointer.
    unsafe { HidD_GetHidGuid(&mut guid) };
    // SAFETY: `guid` is valid; a null enumerator and window are allowed.
    let set = unsafe {
        SetupDiGetClassDevsW(
            &guid,
            null(),
            null_mut(),
            DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
        )
    };
    if set == INVALID_HANDLE_VALUE as HDEVINFO {
        return Err(io::Error::last_os_error());
    }
    let set = DevInfoSet(set);
    let mut out = Vec::new();
    for index in 0.. {
        let mut iface = SP_DEVICE_INTERFACE_DATA {
            cbSize: size_of::<SP_DEVICE_INTERFACE_DATA>() as u32,
            ..Default::default()
        };
        // SAFETY: `set.0` is valid, `iface.cbSize` is initialised.
        if unsafe { SetupDiEnumDeviceInterfaces(set.0, null(), &guid, index, &mut iface) } == 0 {
            // SAFETY: trivially safe.
            match unsafe { GetLastError() } {
                ERROR_NO_MORE_ITEMS => break,
                e => return Err(io::Error::from_raw_os_error(e as i32)),
            }
        }
        let mut needed = 0u32;
        // SAFETY: size query; a null detail buffer with size 0 is allowed.
        unsafe {
            SetupDiGetDeviceInterfaceDetailW(set.0, &iface, null_mut(), 0, &mut needed, null_mut())
        };
        // SAFETY: trivially safe.
        if needed == 0 || unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        // u32-aligned buffer large enough for the variable-length struct.
        let mut buf = vec![0u32; (needed as usize).div_ceil(4)];
        let detail = buf.as_mut_ptr().cast::<SP_DEVICE_INTERFACE_DETAIL_DATA_W>();
        // cbSize is the size of the fixed part: 8 on 64-bit, 6 on 32-bit
        // (setupapi packs it to 1 byte on x86).
        let cb = if cfg!(target_pointer_width = "64") {
            8
        } else {
            6
        };
        // SAFETY: `buf` is at least `needed` >= 6 bytes and u32-aligned.
        unsafe { (*detail).cbSize = cb };
        // SAFETY: `detail` points to `needed` writable bytes with cbSize set.
        let ok = unsafe {
            SetupDiGetDeviceInterfaceDetailW(set.0, &iface, detail, needed, null_mut(), null_mut())
        };
        if ok == 0 {
            continue;
        }
        let path_off = 4; // DevicePath follows cbSize
        let max_chars = (needed as usize - path_off) / 2;
        // SAFETY: the path lies inside `buf` at byte offset 4 (2-aligned) and
        // spans at most `max_chars` u16s, NUL-terminated.
        let chars = unsafe {
            std::slice::from_raw_parts(
                buf.as_ptr().cast::<u8>().add(path_off).cast::<u16>(),
                max_chars,
            )
        };
        let len = chars.iter().position(|&c| c == 0).unwrap_or(chars.len());
        out.push(OsString::from_wide(&chars[..len]));
    }
    Ok(out)
}

/// Queries attributes and caps of one HID interface. Opened with no access
/// rights, which works even while another process holds the device.
fn query(path: OsString) -> Option<DeviceInfo> {
    let h = open_path(&path, 0, false).ok()?;
    let mut attr = HIDD_ATTRIBUTES {
        Size: size_of::<HIDD_ATTRIBUTES>() as u32,
        ..Default::default()
    };
    // SAFETY: `h` is a valid HID handle, `attr.Size` is set.
    if unsafe { HidD_GetAttributes(h.0, &mut attr) } == 0
        || !devices::is_3d_mouse_vendor(attr.VendorID)
    {
        return None;
    }
    let mut pp = 0;
    // SAFETY: `h` is valid; `pp` receives an owned preparsed-data pointer.
    if unsafe { HidD_GetPreparsedData(h.0, &mut pp) } == 0 {
        return None;
    }
    let mut caps = HIDP_CAPS::default();
    // SAFETY: `pp` is valid until freed just below.
    let status = unsafe { HidP_GetCaps(pp, &mut caps) };
    // SAFETY: `pp` came from HidD_GetPreparsedData and is freed once.
    unsafe { HidD_FreePreparsedData(pp) };
    if status != HIDP_STATUS_SUCCESS
        || caps.UsagePage != USAGE_PAGE_GENERIC_DESKTOP
        || caps.Usage != USAGE_MULTI_AXIS_CONTROLLER
    {
        return None;
    }
    let mut name = [0u16; 128];
    // SAFETY: `name` is a writable buffer of the given byte length.
    let product = (unsafe {
        HidD_GetProductString(h.0, name.as_mut_ptr().cast(), size_of_val(&name) as u32)
    } != 0)
        .then(|| {
            let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
            String::from_utf16_lossy(&name[..len])
        });
    Some(DeviceInfo {
        path,
        vid: attr.VendorID,
        pid: attr.ProductID,
        version: attr.VersionNumber,
        product,
        model: devices::lookup(attr.VendorID, attr.ProductID),
        usage_page: caps.UsagePage,
        usage: caps.Usage,
        input_report_len: caps.InputReportByteLength,
        output_report_len: caps.OutputReportByteLength,
    })
}

/// Lists every present 3D-mouse HID interface (Generic Desktop /
/// Multi-axis Controller from a 3D-mouse vendor).
pub fn enumerate() -> io::Result<Vec<DeviceInfo>> {
    Ok(hid_paths()?.into_iter().filter_map(query).collect())
}

/// The models that are connected, also those without a cap. Opens none of them.
pub fn connected() -> io::Result<Vec<&'static devices::Model>> {
    let mut found: Vec<&'static devices::Model> = Vec::new();
    for path in hid_paths()? {
        let model = path.to_str().and_then(devices::of_path);
        // One device has several paths.
        if let Some(m) = model.filter(|&m| !found.contains(&m)) {
            found.push(m);
        }
    }
    Ok(found)
}

/// An open device, read with overlapped I/O.
///
/// A read that times out stays pending and is completed by the next call to
/// [`Device::read`], so no report is lost to a timeout.
pub struct Device {
    info: DeviceInfo,
    handle: Handle,
    _event: Handle,
    // Boxed so their addresses stay fixed while a read is pending.
    overlapped: Box<OVERLAPPED>,
    buf: Box<[u8]>,
    pending: bool,
}

// SAFETY: the pending read only refers to heap memory owned by `Device`, and
// overlapped I/O may be completed from any thread.
unsafe impl Send for Device {}

impl Device {
    /// Opens a device in shared mode.
    pub fn open(info: &DeviceInfo) -> io::Result<Self> {
        let handle = open_path(&info.path, GENERIC_READ | GENERIC_WRITE, true)
            .or_else(|_| open_path(&info.path, GENERIC_READ, true))?;
        // SAFETY: null attributes/name are allowed; manual-reset, unsignalled.
        let event = Handle::new(unsafe { CreateEventW(null(), 1, 0, null()) })?;
        let mut overlapped: Box<OVERLAPPED> = Box::default();
        overlapped.hEvent = event.0;
        let len = usize::from(info.input_report_len.max(64));
        Ok(Self {
            info: info.clone(),
            handle,
            _event: event,
            overlapped,
            buf: vec![0; len].into_boxed_slice(),
            pending: false,
        })
    }

    /// The interface this device was opened from.
    pub fn info(&self) -> &DeviceInfo {
        &self.info
    }

    /// Reads one input report (including its report-ID byte).
    ///
    /// Returns `Ok(None)` on timeout; `None` as the timeout waits forever.
    pub fn read(&mut self, timeout: Option<Duration>) -> io::Result<Option<&[u8]>> {
        if !self.pending {
            // SAFETY: `buf` and `overlapped` are heap-allocated, owned by
            // `self`, and outlive the I/O: Drop cancels and waits for it.
            let ok = unsafe {
                ReadFile(
                    self.handle.0,
                    self.buf.as_mut_ptr(),
                    self.buf.len() as u32,
                    null_mut(),
                    &mut *self.overlapped,
                )
            };
            // SAFETY: trivially safe.
            if ok == 0 && unsafe { GetLastError() } != ERROR_IO_PENDING {
                return Err(io::Error::last_os_error());
            }
            self.pending = true;
        }
        let ms = timeout.map_or(INFINITE, |t| {
            t.as_millis().min(u128::from(INFINITE - 1)) as u32
        });
        let mut n = 0u32;
        // SAFETY: `overlapped` belongs to the read issued on `handle`.
        let ok = unsafe { GetOverlappedResultEx(self.handle.0, &*self.overlapped, &mut n, ms, 0) };
        if ok == 0 {
            // SAFETY: trivially safe.
            return match unsafe { GetLastError() } {
                WAIT_TIMEOUT | ERROR_IO_INCOMPLETE => Ok(None),
                e => {
                    self.pending = false;
                    Err(io::Error::from_raw_os_error(e as i32))
                }
            };
        }
        self.pending = false;
        Ok(Some(&self.buf[..n as usize]))
    }

    /// Sends an output report (including its report-ID byte), for LEDs and
    /// similar. Report formats are not known yet.
    pub fn set_output_report(&self, report: &[u8]) -> io::Result<()> {
        // SAFETY: `report` is a readable buffer of the given length.
        let ok = unsafe {
            HidD_SetOutputReport(self.handle.0, report.as_ptr().cast(), report.len() as u32)
        };
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        if self.pending {
            let mut n = 0;
            // SAFETY: cancel the read we issued, then wait until the kernel
            // has stopped using `buf`/`overlapped` before they are freed.
            unsafe {
                CancelIoEx(self.handle.0, &*self.overlapped);
                GetOverlappedResultEx(self.handle.0, &*self.overlapped, &mut n, INFINITE, 0);
            }
        }
    }
}
