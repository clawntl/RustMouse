//! The "Magellan3DController" RPC endpoint (`docs/spec/magellan.md` §8).
//!
//! CATIA asks here for the driver window before it uses the window messages.
//! In 3DxWare a resident service (`Mgl3DCtlrRPCService.exe`) owns the
//! endpoint and forwards each call to the driver of the caller's login
//! session; without the service the driver owns it. Here there is no service:
//! each server listens on its session's endpoint, one of them also on the
//! common one, and that one forwards calls from other sessions.
//!
//! This is a Windows-API boundary module, so `unsafe` is allowed here; every
//! block states its invariant.

use std::ffi::c_void;
use std::io;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tidy3dmouse_spw_proto::magellan_rpc::{
    INTERFACE, NDR, NO_USER_MAGIC, procedure, protection, session_endpoint, user_magic,
};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Rpc::{
    I_RpcBindingInqLocalClientPID, I_RpcFreeBuffer, I_RpcGetBuffer, I_RpcSendReceive,
    RPC_IF_ALLOW_LOCAL_ONLY, RPC_IF_AUTOLISTEN, RPC_MESSAGE, RpcBindingFree,
    RpcBindingFromStringBindingW, RpcBindingInqObject, RpcBindingSetObject, RpcServerRegisterIf2,
    RpcServerUnregisterIf, RpcServerUseProtseqEpW, RpcStringBindingComposeW, RpcStringFreeW,
};
use windows_sys::Win32::System::WindowsProgramming::GetUserNameA;
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;
use windows_sys::core::GUID;

use crate::win::wide;

/// Object UUID on calls one server forwards to another: answer them here,
/// whatever session they come from. Ours, not 3Dconnexion's.
const FORWARDED: GUID = GUID::from_u128(0x6f0d6d52_5f0e_4c37_9a55_1b7a3c2e9d41);

/// `RPC_FLAGS_VALID_BIT`, set by every client stub.
const VALID_FLAGS: u32 = 0x8000;
/// Little-endian integers, ASCII, IEEE floats.
const LITTLE_ENDIAN: u32 = 0x10;

/// `RPC_SYNTAX_IDENTIFIER`.
#[repr(C)]
struct Syntax {
    id: GUID,
    major: u16,
    minor: u16,
}

type Stub = unsafe extern "system" fn(*mut RPC_MESSAGE);

/// `RPC_DISPATCH_TABLE`.
#[repr(C)]
struct DispatchTable {
    count: u32,
    stubs: *const Stub,
    reserved: isize,
}

/// `RPC_SERVER_INTERFACE`, which `RPC_CLIENT_INTERFACE` matches field by
/// field (rpcdcep.h).
#[repr(C)]
struct Interface {
    length: u32,
    id: Syntax,
    transfer: Syntax,
    dispatch: *const DispatchTable,
    endpoints: u32,
    endpoint: *const c_void,
    manager: *const c_void,
    interpreter: *const c_void,
    flags: u32,
}

// SAFETY: these are constants; their pointers are null or point to other
// constants.
unsafe impl Sync for DispatchTable {}
// SAFETY: as above.
unsafe impl Sync for Interface {}

static STUBS: [Stub; procedure::COUNT as usize] = [dispatch; procedure::COUNT as usize];
static DISPATCH: DispatchTable = DispatchTable {
    count: procedure::COUNT,
    stubs: STUBS.as_ptr(),
    reserved: 0,
};

const fn interface(dispatch: *const DispatchTable) -> Interface {
    Interface {
        length: size_of::<Interface>() as u32,
        id: Syntax {
            id: GUID::from_u128(INTERFACE),
            major: 1,
            minor: 0,
        },
        transfer: Syntax {
            id: GUID::from_u128(NDR),
            major: 2,
            minor: 0,
        },
        dispatch,
        endpoints: 0,
        endpoint: null(),
        manager: null(),
        interpreter: null(),
        flags: 0,
    }
}

static SERVER: Interface = interface(&DISPATCH);
static CLIENT: Interface = interface(null());

/// What the callers are told. RPC runs calls on its own threads.
pub struct Driver {
    window: u32,
    /// Motion, button press, button release and command message ids.
    events: [u32; 4],
    motion: Mutex<[i16; 6]>,
    magic: u32,
    calls: AtomicU64,
}

impl Driver {
    /// `events`: motion, button press, button release, command.
    pub fn new(window: u32, events: [u32; 4]) -> Self {
        Self {
            window,
            events,
            motion: Mutex::default(),
            magic: own_magic(),
            calls: AtomicU64::new(0),
        }
    }

    /// Keeps the last sample sent to an app (mwmtrans `0x180006640`).
    pub fn set_motion(&self, m: [i32; 6]) {
        let m = [m[0], m[1], -m[2], m[3], m[4], -m[5]].map(|v| v as i16);
        *self.motion.lock().unwrap_or_else(PoisonError::into_inner) = m;
    }

    /// Number of calls answered so far.
    pub fn calls(&self) -> u64 {
        self.calls.load(Ordering::Relaxed)
    }

    fn call(&self, proc: u32, input: &[u8]) -> Vec<u8> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        let arg = |i: usize| {
            let b = input.get(4 * i..4 * i + 4);
            b.map_or(0, |b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
        };
        match proc {
            procedure::EVENT_TYPES => self.events.iter().flat_map(|v| v.to_le_bytes()).collect(),
            procedure::DRIVER_WINDOW => self.window.to_le_bytes().into(),
            procedure::INFO_WINDOW => {
                // SAFETY: a registered message without pointers, to this
                // process's own window.
                unsafe {
                    PostMessageW(
                        self.window as usize as HWND,
                        self.events[3],
                        arg(0) as usize,
                        arg(1) as isize,
                    )
                };
                Vec::new()
            }
            procedure::MOTION_DATA => {
                let m = *self.motion.lock().unwrap_or_else(PoisonError::into_inner);
                m.iter().flat_map(|v| v.to_le_bytes()).collect()
            }
            procedure::PROTECTION => protection(arg(0), arg(1), arg(2), self.magic)
                .to_le_bytes()
                .into(),
            _ => Vec::new(),
        }
    }
}

/// The number for the user this server runs as.
fn own_magic() -> u32 {
    // The stock server's buffer; a longer name fails there too.
    let mut name = [0u8; 0x40];
    let mut len = name.len() as u32;
    // SAFETY: `name` is writable for `len` bytes.
    if unsafe { GetUserNameA(name.as_mut_ptr(), &mut len) } == 0 {
        return NO_USER_MAGIC;
    }
    let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
    user_magic(&name[..end])
}

fn session_of(pid: u32) -> Option<u32> {
    let mut session = 0;
    // SAFETY: `session` is a valid out pointer.
    let ok = unsafe { ProcessIdToSessionId(pid, &mut session) };
    (ok != 0).then_some(session)
}

/// What the registered interface serves. RPC interfaces are per process.
struct Serving {
    driver: Arc<Driver>,
    base: String,
    session: u32,
}

static SERVING: Mutex<Option<Serving>> = Mutex::new(None);

/// Handles one call.
///
/// # Safety
/// Called by the RPC runtime with a valid message for [`SERVER`].
unsafe extern "system" fn dispatch(message: *mut RPC_MESSAGE) {
    // SAFETY: the runtime owns the message and lends it for this call.
    let message = unsafe { &mut *message };
    let proc = message.ProcNum & !VALID_FLAGS;
    let input = if message.Buffer.is_null() {
        Vec::new()
    } else {
        // SAFETY: the runtime set Buffer and BufferLength to the parameters.
        unsafe {
            std::slice::from_raw_parts(message.Buffer.cast::<u8>(), message.BufferLength as usize)
        }
        .to_vec()
    };
    let size = procedure::sizes(proc).map_or(0, |s| s.1);
    let answer = std::panic::catch_unwind(|| answer(message.Handle, proc, &input));
    let mut out = answer.unwrap_or_default();
    out.resize(size, 0);
    message.BufferLength = size as u32;
    // SAFETY: a valid server message; on success Buffer has room for `size`
    // bytes. The runtime frees both buffers.
    unsafe {
        if I_RpcGetBuffer(message) == 0 {
            if size > 0 {
                std::ptr::copy_nonoverlapping(out.as_ptr(), message.Buffer.cast(), size);
            }
        } else {
            message.BufferLength = 0;
        }
    }
}

/// The answer to one call, from here or from the caller's session.
fn answer(call: *mut c_void, proc: u32, input: &[u8]) -> Vec<u8> {
    let mut object = GUID::from_u128(0);
    let mut pid = 0;
    // SAFETY: `call` is the binding handle of the running call; the out
    // pointers are valid.
    let (forwarded, caller) = unsafe {
        let ok = RpcBindingInqObject(call, &mut object) == 0;
        let forwarded = ok && same(&object, &FORWARDED);
        let known = I_RpcBindingInqLocalClientPID(call, &mut pid) == 0;
        (forwarded, known.then(|| session_of(pid)).flatten())
    };
    let elsewhere = {
        let serving = SERVING.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(s) = serving.as_ref() else {
            return Vec::new();
        };
        match caller {
            Some(c) if c != s.session && !forwarded => session_endpoint(&s.base, c),
            _ => {
                let driver = s.driver.clone();
                drop(serving);
                return driver.call(proc, input);
            }
        }
    };
    tracing::debug!(proc, elsewhere, "forwarding");
    Client::connect(&elsewhere, true)
        .and_then(|c| c.call(proc, input))
        .unwrap_or_default()
}

fn same(a: &GUID, b: &GUID) -> bool {
    (a.data1, a.data2, a.data3, a.data4) == (b.data1, b.data2, b.data3, b.data4)
}

fn check(status: i32) -> io::Result<()> {
    match status {
        0 => Ok(()),
        e => Err(io::Error::from_raw_os_error(e)),
    }
}

/// Listens on an endpoint for the rest of the process's life.
fn listen(endpoint: &str) -> io::Result<()> {
    // SAFETY: NUL-terminated strings; null means the default security, which
    // is what the stock driver uses.
    check(unsafe {
        RpcServerUseProtseqEpW(
            wide("ncalrpc").as_ptr(),
            10,
            wide(endpoint).as_ptr(),
            null(),
        )
    })
}

/// The endpoint while the server runs. At most one per process.
pub struct Endpoint {
    base: String,
    /// Whether this server has the common endpoint.
    common: bool,
}

impl Endpoint {
    /// Starts answering calls with `driver`. `base` is the endpoint name
    /// ([`ENDPOINT`](tidy3dmouse_spw_proto::magellan_rpc::ENDPOINT), except in
    /// tests).
    pub fn start(base: &str, driver: Arc<Driver>) -> io::Result<Self> {
        let session = session_of(std::process::id()).unwrap_or(0);
        *SERVING.lock().unwrap_or_else(PoisonError::into_inner) = Some(Serving {
            driver,
            base: base.to_owned(),
            session,
        });
        // SAFETY: SERVER is a static interface description whose stubs match
        // the runtime's calling convention.
        check(unsafe {
            RpcServerRegisterIf2(
                (&raw const SERVER).cast(),
                null(),
                null(),
                RPC_IF_AUTOLISTEN | RPC_IF_ALLOW_LOCAL_ONLY,
                10,
                64,
                None,
            )
        })?;
        let mut endpoint = Self {
            base: base.to_owned(),
            common: false,
        };
        listen(&session_endpoint(base, session))?;
        endpoint.claim();
        Ok(endpoint)
    }

    /// Takes the common endpoint if no other session's server (or 3DxWare)
    /// has it. Worth repeating: the owner may have exited.
    pub fn claim(&mut self) {
        if !self.common && listen(&self.base).is_ok() {
            tracing::info!(endpoint = self.base, "listening for RPC");
            self.common = true;
        }
    }
}

impl Drop for Endpoint {
    fn drop(&mut self) {
        // SAFETY: SERVER was registered by `start`. Waits for running calls.
        unsafe { RpcServerUnregisterIf((&raw const SERVER).cast(), null(), 1) };
        SERVING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
    }
}

/// A caller of the interface, as in CATIA.
pub struct Client {
    binding: *mut c_void,
}

impl Client {
    /// Prepares calls to `endpoint`; nothing is sent yet. `forward` marks
    /// them as coming from another session's server.
    pub fn connect(endpoint: &str, forward: bool) -> io::Result<Self> {
        let mut text = null_mut();
        let mut binding = null_mut();
        // SAFETY: NUL-terminated strings and valid out pointers; the string
        // binding is freed once it has been used.
        unsafe {
            check(RpcStringBindingComposeW(
                null(),
                wide("ncalrpc").as_ptr(),
                null(),
                wide(endpoint).as_ptr(),
                null(),
                &mut text,
            ))?;
            let status = RpcBindingFromStringBindingW(text, &mut binding);
            RpcStringFreeW(&mut text);
            check(status)?;
        }
        let client = Self { binding };
        if forward {
            // SAFETY: a valid binding and UUID.
            check(unsafe { RpcBindingSetObject(client.binding, &FORWARDED) })?;
        }
        Ok(client)
    }

    /// Calls a procedure.
    pub fn call(&self, proc: u32, input: &[u8]) -> io::Result<Vec<u8>> {
        let mut message = RPC_MESSAGE {
            Handle: self.binding,
            DataRepresentation: LITTLE_ENDIAN,
            BufferLength: input.len() as u32,
            ProcNum: proc | VALID_FLAGS,
            RpcInterfaceInformation: (&raw const CLIENT).cast_mut().cast(),
            ..Default::default()
        };
        // SAFETY: the message names a valid binding and interface. After
        // I_RpcGetBuffer, Buffer has room for the input; after
        // I_RpcSendReceive it holds BufferLength bytes of reply, until it is
        // freed.
        unsafe {
            check(I_RpcGetBuffer(&mut message))?;
            std::ptr::copy_nonoverlapping(input.as_ptr(), message.Buffer.cast(), input.len());
            check(I_RpcSendReceive(&mut message))?;
            let reply = if message.Buffer.is_null() {
                Vec::new()
            } else {
                let len = message.BufferLength as usize;
                std::slice::from_raw_parts(message.Buffer.cast::<u8>(), len).to_vec()
            };
            I_RpcFreeBuffer(&mut message);
            Ok(reply)
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        // SAFETY: a valid binding, not used afterwards.
        unsafe { RpcBindingFree(&mut self.binding) };
    }
}
