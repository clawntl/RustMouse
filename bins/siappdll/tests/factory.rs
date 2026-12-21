//! `GetFactory` as a C++ caller sees it: method tables, virtual base tables
//! and `dynamic_cast` with Microsoft's own `__RTDynamicCast`, in the order
//! CATIA.dll does it. No server is needed.
#![cfg(windows)]

use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use siappdll::{GetFactory, Ptr};
use windows_sys::Win32::System::LibraryLoader::{
    GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};

const PTR: usize = size_of::<usize>();

type Object = *mut c_void;

/// Calls method `slot` of an object.
macro_rules! call {
    ($object:expr, $slot:expr, fn($($arg:ty),*) $(-> $ret:ty)?, $($value:expr),*) => {{
        let object: Object = $object;
        // SAFETY: an object from the factory, called the way the C++ header
        // declares the method.
        unsafe {
            let entry = object.cast::<*const usize>().read().add($slot).read();
            #[cfg(target_arch = "x86")]
            type Method = unsafe extern "thiscall" fn(Object $(, $arg)*) $(-> $ret)?;
            #[cfg(not(target_arch = "x86"))]
            type Method = unsafe extern "C" fn(Object $(, $arg)*) $(-> $ret)?;
            let f: Method = std::mem::transmute(entry);
            f(object $(, $value)*)
        }
    }};
}

/// The virtual base `IInterface`; `at` is where the base table pointer is.
fn interface(object: Object, at: usize) -> Object {
    // SAFETY: an object from the factory.
    unsafe {
        let table = object.byte_add(at).cast::<*const i32>().read();
        object.byte_offset(at as isize + table.add(1).read() as isize)
    }
}

fn add_ref(interface: Object) {
    call!(interface, 0, fn(),);
}

fn release(interface: Object) {
    call!(interface, 1, fn(),);
}

/// `TypeDescriptor`, as in the caller's binary.
#[repr(C)]
struct Type(usize, usize, [u8; 32]);

fn type_of(name: &str) -> Type {
    let mut n = [0; 32];
    n[..name.len()].copy_from_slice(name.as_bytes());
    Type(0, 0, n)
}

/// `dynamic_cast<target*>(IObject*)`, as MSVC compiles it.
fn cast(object: Object, target: &str) -> Object {
    type Cast = unsafe extern "C" fn(Object, i32, *const Type, *const Type, i32) -> Object;
    let name: Vec<u16> = "vcruntime140.dll\0".encode_utf16().collect();
    // SAFETY: a system library and the documented signature of its export.
    let f: Cast = unsafe {
        let m = LoadLibraryExW(name.as_ptr(), null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
        std::mem::transmute(GetProcAddress(m, c"__RTDynamicCast".as_ptr().cast()).unwrap())
    };
    let base = interface(object, 0);
    let delta = base as isize - object as isize;
    let (from, to) = (type_of(".?AVIObject@tdx@@"), type_of(target));
    // SAFETY: a polymorphic base and two type descriptors.
    unsafe { f(base, delta as i32, &from, &to, 0) }
}

/// `boost::function<void()>`.
#[repr(C)]
struct Function {
    table: *const [usize; 2],
    #[cfg(target_arch = "x86")]
    pad: usize,
    functor: [usize; if PTR == 8 { 4 } else { 6 }],
}

static CALLS: AtomicU32 = AtomicU32::new(0);
static DESTROYED: AtomicU32 = AtomicU32::new(0);
static BACK: AtomicUsize = AtomicUsize::new(0);

unsafe extern "C" fn manage(from: *const usize, _to: *mut usize, op: i32) {
    assert_eq!(op, 2, "destroy");
    // SAFETY: the functor below.
    assert_eq!(unsafe { *from }, 0x1234);
    DESTROYED.fetch_add(1, Ordering::SeqCst);
}

unsafe extern "C" fn invoke(functor: *mut usize) {
    // SAFETY: the functor below.
    assert_eq!(unsafe { *functor }, 0x1234);
    // A handler may use the interface.
    let object = BACK.load(Ordering::SeqCst) as Object;
    assert_eq!(get(object, "Color", 32), (true, 5, "blue".into()));
    CALLS.fetch_add(1, Ordering::SeqCst);
}

fn key(s: &str) -> Vec<u8> {
    [s.as_bytes(), b"\0"].concat()
}

fn set(object: Object, name: &str, value: &str) -> bool {
    let (name, value) = (key(name), key(value));
    call!(
        object,
        6,
        fn(*const u8, *const u8) -> bool,
        name.as_ptr(),
        value.as_ptr()
    )
}

fn get(object: Object, name: &str, room: usize) -> (bool, usize, String) {
    let (name, mut buffer, mut size) = (key(name), [0u8; 32], room);
    let ok = call!(
        object,
        5,
        fn(*const u8, *mut u8, *mut usize) -> bool,
        name.as_ptr(),
        buffer.as_mut_ptr(),
        &mut size
    );
    let text = buffer.split(|b| *b == 0).next().unwrap();
    (ok, size, String::from_utf8_lossy(text).into_owned())
}

fn files(sync_id: u32) -> Vec<String> {
    let base = std::env::var("LOCALAPPDATA").unwrap();
    let dir = format!(r"{base}\3Dconnexion\3DxWare\Cfg\Ext");
    ["commands", "images", "settings"]
        .iter()
        .filter_map(|kind| {
            let name = format!(r"{dir}\{}.{sync_id}.{kind}.xml", std::process::id());
            std::fs::read_to_string(name).ok()
        })
        .collect()
}

/// `SiActionNodeEx_t`.
#[repr(C)]
struct Node {
    size: u32,
    kind: i32,
    next: *const Node,
    children: *const Node,
    id: *const u8,
    label: *const u8,
    description: *const u8,
}

/// `SiImage_t` of type 1, a file.
#[repr(C)]
struct Image {
    size: u32,
    kind: i32,
    id: *const u8,
    file: *const u8,
    index: usize,
    rest: [u8; 32 - 2 * PTR],
}

fn create(class: &str) -> *mut u8 {
    // SAFETY: a NUL-terminated string that outlives the call.
    GetFactory(unsafe { Ptr::new(key(class).as_mut_ptr()) })
}

#[test]
fn appext() {
    assert!(create("CID_SIAPPDLL_Appext").is_null());
    assert!(GetFactory(Ptr::NULL).is_null());
    let factory: Object = create("CID_SIAPPDLL_Factory").cast();
    let make = |class: &str| {
        let class = key(class);
        call!(factory, 0, fn(*const u8) -> Object, class.as_ptr())
    };
    assert!(make("CID_Other").is_null());
    let object = make("CID_SIAPPDLL_Appext");
    let appext = cast(object, ".?AVIAppext@siappdll@@");
    assert!(!appext.is_null(), "dynamic_cast<IAppext*> failed");
    assert!(cast(object, ".?AVISlot@tdx@@").is_null());
    // Both views share the one base.
    let base = interface(appext, PTR);
    assert_eq!(base, interface(object, 0));
    add_ref(base);
    release(base);
    release(interface(factory, PTR));

    // Nothing to do before the app has a sync id.
    assert_eq!(get(appext, "Color", 32), (false, 0, String::new()));
    let start = |slot: usize, id: usize, transport: *const u8| {
        call!(appext, slot, fn(usize, *const u8) -> bool, id, transport)
    };
    assert!(!start(0, 0, null()));
    assert!(start(0, 4711, null()));
    assert!(!start(0, 4712, null()), "started already");

    // Settings and a handler for their changes.
    BACK.store(appext as usize, Ordering::SeqCst);
    let table = [manage as *const () as usize, invoke as *const () as usize];
    let mut functor = [0; if PTR == 8 { 4 } else { 6 }];
    functor[0] = 0x1234;
    let function = Function {
        table: &table,
        #[cfg(target_arch = "x86")]
        pad: 0,
        functor,
    };
    let slot = call!(appext, 7, fn(Function) -> Object, function);
    assert!(set(appext, "Color", "blue"));
    let end = Instant::now() + Duration::from_secs(5);
    while CALLS.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < end, "the handler was not called");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(get(appext, "Color", 4), (false, 5, String::new()));
    assert_eq!(DESTROYED.load(Ordering::SeqCst), 0);
    call!(slot, 0, fn(),);
    let end = Instant::now() + Duration::from_secs(5);
    while DESTROYED.load(Ordering::SeqCst) == 0 {
        assert!(Instant::now() < end, "the handler was not destroyed");
        std::thread::sleep(Duration::from_millis(5));
    }
    release(interface(slot, PTR));

    // Commands and images.
    let node = |kind, children: *const Node, id: &'static [u8], label: &'static [u8]| Node {
        size: size_of::<Node>() as u32,
        kind,
        next: null(),
        children,
        id: id.as_ptr(),
        label: label.as_ptr(),
        description: null(),
    };
    let action = node(2, null(), b"ID_A\0", b"First\0");
    let category = node(1, &action, b"CAT\0", b"Category\0");
    let tree = node(0, &category, b"MAIN\0", b"Main\0");
    let write = |n: *const Node| call!(appext, 3, fn(*const Node) -> bool, n);
    assert!(write(&tree));
    assert!(!write(&action), "not a set");
    assert!(!write(null()));
    let main = key("MAIN");
    assert!(call!(appext, 4, fn(*const u8) -> bool, main.as_ptr()));
    let image = Image {
        size: size_of::<Image>() as u32,
        kind: 1,
        id: action.id,
        file: c"icons.dll".as_ptr().cast(),
        index: 3,
        rest: [0; 32 - 2 * PTR],
    };
    assert!(call!(appext, 8, fn(*const Image, usize) -> bool, &image, 1));
    let check = |f: &[String], id: &str, transport: &str| {
        assert_eq!(f.len(), 3, "{f:?}");
        for f in f {
            assert!(f.contains(&format!("<SyncID>{id}</SyncID>")), "{f}");
            assert!(
                f.contains(&format!("<Transport>{transport}</Transport>")),
                "{f}"
            );
        }
        assert!(f[0].contains("<AppCmdID>ID_A</AppCmdID>"), "{}", f[0]);
        assert!(
            f[1].contains("<File>icons.dll</File><Index>3</Index>"),
            "{}",
            f[1]
        );
        assert!(
            f[2].contains("<Setting ID=\"ActionSet\"><Value>MAIN</Value>"),
            "{}",
            f[2]
        );
    };
    check(&files(4711), "4711", "MWM");

    // Another sync id takes everything along.
    assert!(start(1, 4712, c"S80".as_ptr().cast()));
    assert_eq!(files(4711).len(), 0);
    check(&files(4712), "4712", "S80");
    assert_eq!(get(appext, "Color", 32), (true, 5, "blue".into()));

    // A reset removes it all, and the object can start again.
    call!(appext, 2, fn(),);
    assert_eq!(files(4712).len(), 0);
    assert!(!get(appext, "Color", 32).0);
    assert!(start(1, 4713, null()));
    assert!(set(appext, "Color", "red"));
    assert_eq!(files(4713).len(), 1);
    // So does the last release.
    release(base);
    assert_eq!(files(4713).len(), 0);
    assert_eq!(CALLS.load(Ordering::SeqCst), 1);
    assert_eq!(DESTROYED.load(Ordering::SeqCst), 1);
}
