//! The hint blob of `SiOpenData` (`SiOpenWinAddHint*`, `0x180049bd0`,
//! `0x180049c00` and neighbours).
//!
//! Entries are dword-aligned: `1, id, type, value` or `2, name bytes, name,
//! type, value`; a string value is `bytes, UTF-16`. String sizes count the
//! NUL and the padding.
//!
//! The blob belongs to the caller's struct until an open function takes it.
//! It lives on the process heap; an app never frees it itself.

use std::ptr::{addr_of, addr_of_mut, null_mut};

use tidy3dmouse_spw_proto::Writer;
use windows_sys::Win32::System::Memory::{GetProcessHeap, HeapAlloc, HeapFree, HeapReAlloc};

use crate::types::{OpenData, Ptr};

/// A hint's key.
pub enum Key {
    Id(u32),
    Name(Vec<u16>),
}

/// A hint's value.
pub enum Value {
    Bool(i32),
    Int(i32),
    Float(f32),
    String(Vec<u16>),
}

fn string(w: &mut Writer, s: &[u16]) {
    let bytes = (s.len() * 2 + 5) & !3;
    w.u32(bytes as u32);
    for c in s {
        w.u16(*c);
    }
    w.bytes(&vec![0; bytes - s.len() * 2]);
}

fn encode(key: &Key, value: &Value) -> Vec<u8> {
    let mut w = Writer::new();
    match key {
        Key::Id(id) => {
            w.u32(1).u32(*id);
        }
        Key::Name(name) => {
            w.u32(2);
            string(&mut w, name);
        }
    }
    match value {
        Value::Bool(v) => {
            w.u32(1).i32(*v);
        }
        Value::Int(v) => {
            w.u32(2).i32(*v);
        }
        Value::Float(v) => {
            w.u32(3).u32(v.to_bits());
        }
        Value::String(s) => {
            w.u32(4);
            string(&mut w, s);
        }
    }
    w.into_bytes()
}

/// Appends a hint to the caller's struct.
pub fn add(data: Ptr<OpenData>, key: &Key, value: &Value) {
    let Some(d) = data.get() else { return };
    let entry = encode(key, value);
    let used = d.hints_len as usize & !3;
    let used = if d.hints.is_null() { 0 } else { used };
    let size = used + entry.len();
    // SAFETY: the pointer is null or came from this function, because
    // SiOpenWinInitEx clears it; `size` covers the old entries and the new
    // one.
    let blob = unsafe {
        let heap = GetProcessHeap();
        let blob = if d.hints.is_null() {
            HeapAlloc(heap, 0, size)
        } else {
            HeapReAlloc(heap, 0, d.hints.cast(), size)
        };
        let blob = blob.cast::<u8>();
        if blob.is_null() {
            return;
        }
        std::ptr::copy_nonoverlapping(entry.as_ptr(), blob.add(used), entry.len());
        blob
    };
    let raw = data.raw();
    // SAFETY: the app's struct, just read above; no reference is formed.
    unsafe {
        addr_of_mut!((*raw).hints).write_unaligned(blob);
        addr_of_mut!((*raw).hints_len).write_unaligned(size as u32);
    }
}

/// Takes the hints out of the caller's struct, like the stock open
/// functions, which free the blob and clear the pointer.
pub fn take(data: Ptr<OpenData>) -> Vec<u8> {
    let raw = data.raw();
    if raw.is_null() {
        return Vec::new();
    }
    // SAFETY: the app's struct, initialised by SiOpenWinInitEx; the blob is
    // null or comes from `add` and has `hints_len` bytes.
    unsafe {
        let blob = addr_of!((*raw).hints).read_unaligned();
        if blob.is_null() {
            return Vec::new();
        }
        let len = addr_of!((*raw).hints_len).read_unaligned() as usize;
        let out = std::slice::from_raw_parts(blob, len).to_vec();
        HeapFree(GetProcessHeap(), 0, blob.cast());
        addr_of_mut!((*raw).hints).write_unaligned(null_mut());
        addr_of_mut!((*raw).hints_len).write_unaligned(0);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries() {
        let w = |s: &str| s.encode_utf16().collect::<Vec<_>>();
        // The captured library version hint: id 1, "3.4.4".
        assert_eq!(
            encode(&Key::Id(1), &Value::String(w("3.4.4"))),
            b"\x01\0\0\0\x01\0\0\0\x04\0\0\0\x0C\0\0\x003\0.\x004\0.\x004\0\0\0"
        );
        assert_eq!(
            encode(&Key::Name(w("ab")), &Value::Float(1.0)),
            b"\x02\0\0\0\x08\0\0\0a\0b\0\0\0\0\0\x03\0\0\0\0\0\x80\x3F"
        );
    }
}
