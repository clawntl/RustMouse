//! The SDK's structs (`si.h`, `spwdata.h`).

use std::ffi::c_int;

pub use tidy3dmouse_capi::Ptr;

/// `SiGetEventData`: the window message to translate. Packed to 4 in the
/// SDK (x64: 20 bytes, x86: 12).
#[repr(C, packed(4))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SiGetEventData {
    pub msg: u32,
    pub wparam: usize,
    pub lparam: isize,
}

/// `SiOpenData` with the fields `SiOpenWinInitEx` added. `SiOpen` and
/// `SiOpenPort` read only `hwnd`, because older apps have a shorter struct.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct OpenData {
    pub hwnd: usize,
    pub trans_ctl: usize,
    pub process_id: u32,
    pub exe_file: [u16; 260],
    pub lib_flag: i32,
    pub hints_kind: u32,
    pub hints_len: u32,
    pub hints: *mut u8,
}

/// The common start of `SiSpwEvent`: type, button data, motion, period.
/// Other event types use the space after `kind` differently and can be
/// longer; an app's buffer has room for its SDK's largest.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SiSpwEvent {
    pub kind: u32,
    /// `bData`: last, current, pressed, released.
    pub buttons: [u32; 4],
    /// `mData`: tx, ty, tz, rx, ry, rz.
    pub motion: [i32; 6],
    /// Milliseconds since the previous event.
    pub period: i32,
}

/// One `SiEventHandler`: `int func(SiOpenData*, SiGetEventData*,
/// SiSpwEvent*, void* data)`, `__cdecl` (x86 `0x100426c0` cleans the stack
/// itself).
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Handler {
    pub func: Option<
        unsafe extern "C" fn(*mut OpenData, *mut SiGetEventData, *mut SiSpwEvent, *mut u8) -> c_int,
    >,
    pub data: *mut u8,
}

/// `SiSpwHandlers`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct Handlers {
    pub button: Handler,
    pub motion: Handler,
    pub combo: Handler,
    pub zero: Handler,
    pub exception: Handler,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::offset_of;

    #[test]
    fn layouts() {
        let p = size_of::<usize>();
        assert_eq!(size_of::<SiGetEventData>(), 4 + 2 * p);
        assert_eq!(size_of::<SiSpwEvent>(), 0x30);
        assert_eq!(offset_of!(SiSpwEvent, motion), 0x14);
        assert_eq!(offset_of!(OpenData, exe_file), 2 * p + 4);
        assert_eq!(offset_of!(OpenData, lib_flag), 2 * p + 0x20C);
        assert_eq!(offset_of!(OpenData, hints_len), 2 * p + 0x214);
        assert_eq!(offset_of!(OpenData, hints), 2 * p + 0x218);
        assert_eq!(size_of::<Handlers>(), 10 * p);
    }
}
