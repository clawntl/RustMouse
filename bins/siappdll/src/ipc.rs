//! Shared-memory transport to the server (spec §1, §2 and §6).
//!
//! Provenance: siappdll x64 4.3.26171.3006 (SHA-256 `f15edf12…d362`):
//! connect `0x18001c8b0`, send `0x18001ce80`, receive `0x18001cfe0`, ring
//! read `0x18001d130`, event map open `0x18001cc60`.

use std::ptr::null_mut;
use std::sync::atomic::{AtomicU32, Ordering};

use tidy3dmouse_spw_proto::command::HandshakeReply;
use tidy3dmouse_spw_proto::ring::{self, Ring};
use tidy3dmouse_spw_proto::{Command, DecodeError, names};
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, GetLastError, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Memory::{
    FILE_MAP_WRITE, MEMORY_MAPPED_VIEW_ADDRESS, MapViewOfFile, OpenFileMappingW, UnmapViewOfFile,
};
use windows_sys::Win32::System::Threading::{
    OpenMutexW, OpenSemaphoreW, ReleaseMutex, ReleaseSemaphore, WaitForSingleObject,
};

use crate::wide;

/// Transport error codes, as the stock DLL numbers them.
pub mod code {
    pub const NO_MAP: i32 = -3;
    pub const NO_VIEW: i32 = -4;
    pub const NO_LOCK: i32 = -6;
    pub const NO_DVR_POKE: i32 = -7;
    pub const NO_APP_POKE: i32 = -8;
    /// The server is gone or was restarted.
    pub const SERVER_GONE: i32 = -9;
    pub const LOCK_TIMEOUT: i32 = -0xB;
    pub const REPLY_TIMEOUT: i32 = -0xC;
    pub const BAD_LENGTH: i32 = -0xD;
    /// Nothing in the ring.
    pub const EMPTY: i32 = -0x13;
    pub const ACCESS_DENIED: i32 = -0x14;
}

/// A failed exchange.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Failure {
    /// One of [`code`], or the negative status the server sent.
    pub code: i32,
    /// For [`code::BAD_LENGTH`]: the length of the reply.
    pub len: u32,
}

impl From<i32> for Failure {
    fn from(code: i32) -> Self {
        Self { code, len: 0 }
    }
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: a valid handle that nothing else closes.
        unsafe { CloseHandle(self.0) };
    }
}

/// A view of one of the server's mappings.
struct View {
    base: MEMORY_MAPPED_VIEW_ADDRESS,
    size: usize,
    _map: Handle,
}

// SAFETY: the view is plain shared memory, valid from any thread until it is
// dropped; every access goes through the bounds-checked methods below.
unsafe impl Send for View {}

impl View {
    fn open(name: &str, size: usize) -> Result<Self, i32> {
        let name = wide(name);
        // SAFETY: NUL-terminated name.
        let map = unsafe { OpenFileMappingW(FILE_MAP_WRITE, 0, name.as_ptr()) };
        if map.is_null() {
            // SAFETY: trivially safe.
            return Err(match unsafe { GetLastError() } {
                ERROR_ACCESS_DENIED => code::ACCESS_DENIED,
                _ => code::NO_MAP,
            });
        }
        let map = Handle(map);
        // SAFETY: valid mapping handle; fails if the mapping is smaller.
        let base = unsafe { MapViewOfFile(map.0, FILE_MAP_WRITE, 0, 0, size) };
        if base.Value.is_null() {
            return Err(code::NO_VIEW);
        }
        Ok(Self {
            base,
            size,
            _map: map,
        })
    }

    fn atomic(&self, offset: usize) -> &AtomicU32 {
        assert!(offset % 4 == 0 && offset + 4 <= self.size);
        // SAFETY: in bounds and aligned (views are page-aligned); the server
        // accesses the dword concurrently, which is what the atomic is for.
        unsafe { AtomicU32::from_ptr(self.base.Value.cast::<u8>().add(offset).cast()) }
    }

    fn load(&self, offset: usize) -> u32 {
        self.atomic(offset).load(Ordering::Acquire)
    }

    fn store(&self, offset: usize, v: u32) {
        self.atomic(offset).store(v, Ordering::Release);
    }

    fn copy_in(&self, offset: usize, data: &[u8]) {
        assert!(offset <= self.size && data.len() <= self.size - offset);
        // SAFETY: in bounds; the protocol gives this side the region while
        // it writes (AppLock held).
        unsafe {
            std::ptr::copy(
                data.as_ptr(),
                self.base.Value.cast::<u8>().add(offset),
                data.len(),
            );
        }
    }

    fn copy_out(&self, offset: usize, len: usize) -> Vec<u8> {
        assert!(offset <= self.size && len <= self.size - offset);
        let mut out = vec![0; len];
        // SAFETY: in bounds; the other side is done writing this region.
        unsafe {
            std::ptr::copy(
                self.base.Value.cast::<u8>().add(offset),
                out.as_mut_ptr(),
                len,
            );
        }
        out
    }
}

impl Drop for View {
    fn drop(&mut self) {
        // SAFETY: mapped in `open`, unmapped only here.
        unsafe { UnmapViewOfFile(self.base) };
    }
}

/// A connection to the server's request buffer.
pub struct Ipc {
    prefix: String,
    view: View,
    lock: Handle,
    dvr_poke: Handle,
    app_poke: Handle,
    token: u64,
    max_payload: usize,
}

// SAFETY: kernel handles may be used from any thread; `View` is `Send`.
unsafe impl Send for Ipc {}

/// Releases AppLock.
struct Locked<'a>(&'a Handle);

impl Drop for Locked<'_> {
    fn drop(&mut self) {
        // SAFETY: this thread owns the mutex.
        unsafe { ReleaseMutex(self.0.0) };
    }
}

impl Ipc {
    /// Opens the server's kernel objects and does the handshake.
    pub fn connect(prefix: &str) -> Result<Self, Failure> {
        let name = |n: &str| format!("{prefix}{n}");
        let view = View::open(&name(names::MEM_MAP), names::MEM_MAP_SIZE)?;
        let object = |n: &str, mutex: bool, error: i32| {
            let n = wide(&name(n));
            // SAFETY: NUL-terminated name; the access masks are the stock
            // DLL's (MUTEX_ALL_ACCESS, SEMAPHORE_ALL_ACCESS).
            let h = unsafe {
                if mutex {
                    OpenMutexW(0x1F_0001, 0, n.as_ptr())
                } else {
                    OpenSemaphoreW(0x1F_0003, 0, n.as_ptr())
                }
            };
            if h.is_null() {
                Err(error)
            } else {
                Ok(Handle(h))
            }
        };
        let lock = object(names::APP_LOCK, true, code::NO_LOCK)?;
        let dvr_poke = object(names::DVR_POKE, false, code::NO_DVR_POKE)?;
        let app_poke = object(names::APP_POKE, false, code::NO_APP_POKE)?;
        let mut ipc = Self {
            prefix: prefix.to_owned(),
            view,
            lock,
            dvr_poke,
            app_poke,
            token: 0,
            max_payload: 0,
        };
        ipc.token = ipc.server_token();
        if ipc.token == 0 {
            return Err(code::SERVER_GONE.into());
        }
        let reply = ipc.call(Command::Handshake as u32, &[], 8)?;
        let reply = HandshakeReply::decode(&reply).map_err(|_| code::BAD_LENGTH)?;
        ipc.max_payload = (reply.max_payload as usize).min(names::MEM_MAP_SIZE - names::HDR_DATA);
        // The ring size is part of the mapping's layout; no server uses
        // another one.
        if reply.ring_size != names::RING_SIZE {
            return Err(code::BAD_LENGTH.into());
        }
        Ok(ipc)
    }

    fn server_token(&self) -> u64 {
        u64::from(self.view.load(names::HDR_TOKEN))
            | u64::from(self.view.load(names::HDR_TOKEN + 4)) << 32
    }

    /// Whether the server this connection was made to is gone.
    pub fn server_gone(&self) -> bool {
        self.server_token() != self.token
    }

    fn exchange<R>(
        &self,
        cmd: u32,
        payload: &[u8],
        wants_reply: bool,
        finish: impl FnOnce() -> Result<R, Failure>,
    ) -> Result<R, Failure> {
        if self.server_gone() {
            return Err(code::SERVER_GONE.into());
        }
        if payload.len() > self.max_payload {
            return Err(code::BAD_LENGTH.into());
        }
        // SAFETY: valid mutex handle.
        let wait = unsafe { WaitForSingleObject(self.lock.0, names::LOCK_TIMEOUT_MS) };
        if wait != WAIT_OBJECT_0 && wait != WAIT_ABANDONED {
            return Err(code::LOCK_TIMEOUT.into());
        }
        let _locked = Locked(&self.lock);
        self.view.store(names::HDR_CMD, cmd);
        self.view
            .store(names::HDR_WANTS_REPLY, u32::from(wants_reply));
        self.view.store(names::HDR_LEN, payload.len() as u32);
        self.view.copy_in(names::HDR_DATA, payload);
        // SAFETY: valid semaphore handles; a null previous count is allowed.
        let wait = unsafe {
            ReleaseSemaphore(self.dvr_poke.0, 1, null_mut());
            WaitForSingleObject(self.app_poke.0, names::REPLY_TIMEOUT_MS)
        };
        if wait != WAIT_OBJECT_0 {
            return Err(code::REPLY_TIMEOUT.into());
        }
        finish()
    }

    /// Sends a request that has no reply.
    pub fn send(&self, cmd: u32, payload: &[u8]) -> Result<(), Failure> {
        self.exchange(cmd, payload, false, || Ok(()))
    }

    /// Sends a request and returns the reply, at most `cap` bytes.
    pub fn call(&self, cmd: u32, payload: &[u8], cap: usize) -> Result<Vec<u8>, Failure> {
        self.exchange(cmd, payload, true, || {
            let status = self.view.load(names::HDR_CMD) as i32;
            if status < 0 {
                return Err(status.into());
            }
            let len = self.view.load(names::HDR_LEN);
            let fits = cap.min(names::MEM_MAP_SIZE - names::HDR_DATA);
            if len as usize > fits {
                return Err(Failure {
                    code: code::BAD_LENGTH,
                    len,
                });
            }
            Ok(self.view.copy_out(names::HDR_DATA, len as usize))
        })
    }

    /// Opens the event ring of a connection.
    pub fn events(&self, map_num: u32) -> Option<EventRing> {
        let name = self.prefix.clone() + &names::event_map_name(map_num);
        let view = View::open(&name, names::EVENT_MAP_SIZE).ok()?;
        Some(EventRing { view, map_num })
    }
}

/// The event ring of one connection.
pub struct EventRing {
    view: View,
    /// Number of the mapping, the low byte of the notifications' wParam.
    pub map_num: u32,
}

impl EventRing {
    /// Reads the record with sequence `seq`, skipping older ones. With
    /// `peek` the ring is left as it is.
    ///
    /// Fails with [`code::EMPTY`], [`ring::ERR_STALE`] if the ring is
    /// already past `seq`, or [`ring::ERR_CORRUPT`].
    pub fn read(&self, seq: u16, peek: bool) -> Result<Vec<u8>, i32> {
        let head = self.view.load(ring::HEAD);
        let mut tail = self.view.load(ring::TAIL);
        if head >= names::RING_SIZE || tail >= names::RING_SIZE {
            return Err(ring::ERR_CORRUPT);
        }
        let mut data = self.view.copy_out(ring::DATA, names::RING_SIZE as usize);
        let corrupt = |_: DecodeError| ring::ERR_CORRUPT;
        let ring = Ring::new(&mut data).map_err(corrupt)?;
        let mut first = true;
        let result = loop {
            let Some((record, next)) = ring.pop(head, tail).map_err(corrupt)? else {
                break Err(if first {
                    code::EMPTY
                } else {
                    ring::ERR_CORRUPT
                });
            };
            if record.seq != seq && first && record.seq.wrapping_sub(seq) < 0x8000 {
                break Err(ring::ERR_STALE);
            }
            tail = next;
            if record.seq == seq {
                break Ok(record.data);
            }
            first = false;
        };
        if !peek {
            self.view.store(ring::TAIL, tail);
        }
        result
    }
}
