//! `GetFactory`: the C++ interface `siappdll::IAppext`.
//!
//! It publishes commands, images and settings like `SiAppCmd*` and
//! `SiAppCfg*`, but for apps without a siappdll connection: the app names the
//! sync id and transport itself, and nothing goes to the server except
//! through the files. SolidWorks (`CATVisFoundation.dll`) and 3Dconnexion's
//! own add-ins use it.
//!
//! The objects have to look like MSVC's to callers compiled against the C++
//! classes: method tables (`thiscall` on x86), virtual base tables, and run
//! time type information, because callers `dynamic_cast` the factory's
//! `IObject*` to `IAppext*`. The type information sits in one block of our
//! own, whose start serves as the "image base" its x64 offsets count from;
//! `__RTDynamicCast` works that base out from the locator itself.
//!
//! Provenance (siappdll x64 4.3.26171.3006): `GetFactory` `0x180044700`,
//! create `0x180044a00`, `IAppext` `0x18003cc70`–`0x18003d7e0` (table
//! `0x1800c5418`), `ISlot` `0x18003c460`; x86 argument sizes from the `ret`s
//! of `0x10037360`–`0x10037a20`; the caller's side from CATIA.dll x64
//! (SHA-256 `9aa631b8…493d`) `0x1800126f0`.

use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering, fence};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError, Weak};

use tidy3dmouse_appext::ACTION_SET;

use crate::appext::{App, NODE_EX, Seen, image_list, nodes, text};
use crate::types::Ptr;

const PTR: usize = size_of::<usize>();

/// Defines C++ methods: the object comes first, in `ecx` on x86. A panic
/// ends in the value after `else`.
macro_rules! methods {
    ($(
        $(#[$meta:meta])*
        fn $name:ident($($arg:ident: $ty:ty),* $(,)?) -> $ret:ty, else $failed:expr; $body:block
    )*) => { $(
        $(#[$meta])*
        #[cfg(target_arch = "x86")]
        unsafe extern "thiscall" fn $name($($arg: $ty),*) -> $ret {
            let run = std::panic::AssertUnwindSafe(move || -> $ret { $body });
            std::panic::catch_unwind(run).unwrap_or($failed)
        }

        $(#[$meta])*
        #[cfg(not(target_arch = "x86"))]
        unsafe extern "C" fn $name($($arg: $ty),*) -> $ret {
            let run = std::panic::AssertUnwindSafe(move || -> $ret { $body });
            std::panic::catch_unwind(run).unwrap_or($failed)
        }
    )* };
}

type Entry = *const c_void;

/// A `boost::function<void()>`: a table pointer, whose lowest bit marks
/// functors that need neither copying nor destroying, and 32 (x64) or 24
/// (x86) bytes for the functor, on an 8-byte boundary in the struct. The
/// caller passes it by value and leaves destroying it to us. We move it as
/// plain bytes, which small functors allow; larger ones are on the heap.
///
/// The gap on x86 is a field and not an alignment attribute, because such a
/// type would be passed by reference there.
#[repr(C)]
pub struct Function {
    table: usize,
    #[cfg(target_arch = "x86")]
    gap: usize,
    functor: UnsafeCell<[usize; if PTR == 8 { 4 } else { 6 }]>,
}

// SAFETY: like in the stock DLL, the functor is called on the thread that
// watches the settings and may be destroyed on any thread; apps that register
// one have to allow for that.
unsafe impl Send for Function {}
// SAFETY: see above; calls come from the watching thread only.
unsafe impl Sync for Function {}

impl Function {
    /// Entry `i` of the table: 0 manages the functor, 1 calls it.
    fn entry(&self, i: usize) -> usize {
        // SAFETY: a non-empty function's table is static data of the app.
        unsafe { ((self.table & !1) as *const usize).add(i).read() }
    }

    fn call(&self) {
        if self.table == 0 {
            return;
        }
        // SAFETY: the table's second entry, `void (*)(functor&)`, with the
        // functor it belongs to.
        unsafe {
            let f: unsafe extern "C" fn(*mut c_void) = std::mem::transmute(self.entry(1));
            f(self.functor.get().cast());
        }
    }
}

impl Drop for Function {
    fn drop(&mut self) {
        /// `boost::detail::function::destroy_functor_tag`.
        const DESTROY: i32 = 2;
        if self.table == 0 || self.table & 1 != 0 || self.entry(0) == 0 {
            return;
        }
        // SAFETY: the table's first entry, `void (*)(const functor&,
        // functor&, operation)`; this is the functor's only owner.
        unsafe {
            let f: unsafe extern "C" fn(*const c_void, *mut c_void, i32) =
                std::mem::transmute(self.entry(0));
            let functor = self.functor.get().cast();
            f(functor, functor, DESTROY);
        }
    }
}

type Slots = Vec<(u64, Arc<Function>)>;

/// What an `IAppext` object stands for.
#[derive(Default)]
struct Shared {
    /// Nothing before the app has named its sync id.
    app: Mutex<Option<App>>,
    slots: Mutex<Slots>,
}

impl Shared {
    fn app(&self) -> MutexGuard<'_, Option<App>> {
        self.app.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn slots(&self) -> MutexGuard<'_, Slots> {
        self.slots.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs `f` on the published data; `None` if there is none yet.
    fn with<R>(&self, f: impl FnOnce(&mut App) -> R) -> Option<R> {
        self.app().as_mut().map(f)
    }

    /// Publishes `app`, and the settings from then on both ways.
    fn publish(self: &Arc<Self>, mut app: App) -> bool {
        let mut current = self.app();
        if current.is_some() {
            return false;
        }
        let me = Arc::downgrade(self);
        if app.watch(move || changed(&me)).is_err() {
            return false;
        }
        *current = Some(app);
        true
    }

    fn start(self: &Arc<Self>, sync_id: u32, transport: &str) -> bool {
        if sync_id == 0 || self.app().is_some() {
            return false;
        }
        App::new(sync_id, transport).is_ok_and(|app| self.publish(app))
    }

    fn reset(&self) {
        // Not locked while a handler may still be running.
        let app = self.app().take();
        if let Some(app) = app {
            app.finish();
        }
    }
}

/// The settings file has a new time stamp.
fn changed(shared: &Weak<Shared>) -> Seen {
    let Some(shared) = shared.upgrade() else {
        return Seen::Gone;
    };
    match shared.with(App::load_settings) {
        None => return Seen::Gone,
        Some(false) => return Seen::HalfWritten,
        Some(true) => {}
    }
    // Handlers may call back into the interface.
    let slots: Vec<_> = shared.slots().iter().map(|(_, f)| f.clone()).collect();
    for f in slots {
        f.call();
    }
    Seen::Told
}

/// `tdx::IInterface`, the virtual base that counts references.
#[repr(C)]
struct Interface {
    table: *const Entry,
    refs: AtomicU32,
    /// The object this is part of, and how to free it.
    whole: *mut c_void,
    free: unsafe fn(*mut c_void),
}

/// Tables of the C++ classes. The displacement in a virtual base table
/// counts from the pointer to that table.
#[repr(C)]
struct Tables {
    interface: [Entry; 2],
    factory: [Entry; 1],
    slot: [Entry; 1],
    /// From a second member to `IInterface`, which comes right after it.
    base_near: [i32; 2],
    /// The same with an `IObject` in between.
    base_far: [i32; 2],
}

// SAFETY: constant addresses of functions.
unsafe impl Sync for Tables {}

static TABLES: Tables = Tables {
    interface: [add_ref as Entry, release as Entry],
    factory: [create_instance as Entry],
    slot: [disconnect as Entry],
    base_near: [-(PTR as i32), PTR as i32],
    base_far: [-(PTR as i32), 2 * PTR as i32],
};

/// `tdx::IObject` has no methods of its own, so it starts with the base table.
static OBJECT_BASE: [i32; 2] = [0, PTR as i32];

#[repr(C)]
struct Factory {
    table: *const Entry,
    base: *const i32,
    interface: Interface,
}

#[repr(C)]
struct Slot {
    table: *const Entry,
    base: *const i32,
    interface: Interface,
    shared: Weak<Shared>,
    id: u64,
}

#[repr(C)]
struct Appext {
    table: *const Entry,
    base: *const i32,
    /// `IObject`, which is what the factory returns.
    object: *const i32,
    interface: Interface,
    shared: Arc<Shared>,
}

/// Moves an object to the heap and gives the app the first reference.
fn give<T>(object: T, interface: impl FnOnce(&mut T) -> &mut Interface) -> *mut T {
    unsafe fn free<T>(p: *mut c_void) {
        // SAFETY: `release` calls this once, with the pointer from below.
        drop(unsafe { Box::from_raw(p.cast::<T>()) });
    }
    let p = Box::into_raw(Box::new(object));
    // SAFETY: just allocated, and nobody else knows it yet.
    let i = interface(unsafe { &mut *p });
    (i.whole, i.free) = (p.cast(), free::<T>);
    p
}

fn interface(table: *const Entry) -> Interface {
    unsafe fn nothing(_: *mut c_void) {}
    Interface {
        table,
        refs: AtomicU32::new(1),
        whole: std::ptr::null_mut(),
        free: nothing,
    }
}

/// The object behind an `IAppext*`.
///
/// # Safety
/// `this` must come from the factory and not have been released.
unsafe fn shared(this: *const Appext) -> Arc<Shared> {
    // SAFETY: the caller's contract. The copy keeps the data alive even if a
    // handler releases the object during the call.
    unsafe { Arc::clone(&(*this).shared) }
}

// Every method relies on the C++ contract: `this` is an object of ours that
// the caller holds a reference to, and pointers are valid for the call.
methods! {
    fn add_ref(this: *const Interface) -> (), else (); {
        // SAFETY: see above.
        unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) };
    }

    fn release(this: *const Interface) -> (), else (); {
        // SAFETY: see above. The last reference frees the object, which
        // `whole` and `free` belong to.
        unsafe {
            if (*this).refs.fetch_sub(1, Ordering::Release) == 1 {
                fence(Ordering::Acquire);
                let (whole, free) = ((*this).whole, (*this).free);
                free(whole);
            }
        }
    }

    /// `IObject* IFactory::CreateInstance(const char* class)`.
    fn create_instance(_this: *const Factory, class: Ptr<u8>) -> *const c_void,
        else std::ptr::null();
    {
        if class.string().is_none_or(|c| c != b"CID_SIAPPDLL_Appext") {
            return std::ptr::null();
        }
        let types = types();
        let p = give(
            Appext {
                table: types.appext,
                base: TABLES.base_far.as_ptr(),
                object: OBJECT_BASE.as_ptr(),
                interface: interface(types.interface),
                shared: Arc::default(),
            },
            |a| &mut a.interface,
        );
        // SAFETY: a field of the new object.
        unsafe { (&raw const (*p).object).cast() }
    }

    /// `void ISlot::disconnect()`.
    fn disconnect(this: *const Slot) -> (), else (); {
        // SAFETY: see above.
        let (shared, id) = unsafe { ((*this).shared.upgrade(), (*this).id) };
        if let Some(shared) = shared {
            let gone = {
                let mut slots = shared.slots();
                let i = slots.iter().position(|(n, _)| *n == id);
                i.map(|i| slots.remove(i))
            };
            // Destroying a functor runs the app's code: not while locked.
            drop(gone);
        }
    }

    /// `bool (unsigned syncId, const char* transport)`: starts publishing.
    /// Refused if it has started already.
    fn start(this: *const Appext, sync_id: usize, transport: Ptr<u8>) -> bool, else false; {
        let transport = text(transport).unwrap_or_else(|| "MWM".into());
        // SAFETY: see above.
        unsafe { shared(this) }.start(sync_id as u32, &transport)
    }

    /// Goes on under another sync id, or starts.
    fn change_id(this: *const Appext, sync_id: usize, transport: Ptr<u8>) -> bool, else false; {
        if sync_id == 0 {
            return false;
        }
        let transport = text(transport).unwrap_or_else(|| "MWM".into());
        // SAFETY: see above.
        let shared = unsafe { shared(this) };
        let old = shared.app().take();
        match old {
            None => shared.start(sync_id as u32, &transport),
            Some(old) => old
                .renamed(sync_id as u32, &transport)
                .is_ok_and(|app| shared.publish(app)),
        }
    }

    /// Withdraws everything and deletes the files.
    fn reset(this: *const Appext) -> (), else (); {
        // SAFETY: see above.
        unsafe { shared(this) }.reset();
    }

    /// `bool (const SiActionNodeEx_t*)`. False if it is not a tree.
    fn write_actions(this: *const Appext, tree: Ptr<u8>) -> bool, else false; {
        let Some(sets) = nodes(tree, &NODE_EX, true).filter(|s| !s.is_empty()) else {
            return false;
        };
        // SAFETY: see above. The stock DLL ignores write errors too.
        let _ = unsafe { shared(this) }.with(|app| app.write_commands(&sets));
        true
    }

    fn activate(this: *const Appext, id: Ptr<u8>) -> bool, else false; {
        let Some(id) = text(id) else {
            return false;
        };
        // SAFETY: see above.
        let _ = unsafe { shared(this) }.with(|app| app.set(ACTION_SET, &id));
        true
    }

    /// `bool (const char* key, char* value, size_t* size)`. False if there
    /// is no such setting (size 0) or no room (the size it takes).
    fn get_value(this: *const Appext, key: Ptr<u8>, value: Ptr<u8>, size: Ptr<usize>) -> bool,
        else false;
    {
        let (Some(key), Some(room)) = (text(key), size.get()) else {
            return false;
        };
        // SAFETY: see above.
        let found = unsafe { shared(this) }.with(|app| app.get(&key).map(str::to_owned));
        let Some(found) = found.flatten() else {
            size.set(0);
            return false;
        };
        let needed = found.len() + 1;
        size.set(needed);
        if value.is_null() || room < needed {
            return false;
        }
        value.set_all(found.as_bytes());
        value.at::<u8>(found.len()).set(0);
        true
    }

    fn set_value(this: *const Appext, key: Ptr<u8>, value: Ptr<u8>) -> bool, else false; {
        let (Some(key), Some(value)) = (text(key), text(value)) else {
            return false;
        };
        // SAFETY: see above.
        let _ = unsafe { shared(this) }.with(|app| app.set(&key, &value));
        true
    }

    /// `ISlot* (boost::function<void()>)`: calls the function whenever a
    /// setting has changed.
    fn add_handler(this: *const Appext, function: Function) -> *const Slot,
        else std::ptr::null();
    {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        // SAFETY: see above.
        let shared = unsafe { shared(this) };
        shared.slots().push((id, Arc::new(function)));
        give(
            Slot {
                table: TABLES.slot.as_ptr(),
                base: TABLES.base_near.as_ptr(),
                interface: interface(TABLES.interface.as_ptr()),
                shared: Arc::downgrade(&shared),
                id,
            },
            |s| &mut s.interface,
        )
    }

    /// `bool (const SiImage_t*, size_t)`.
    fn write_images(this: *const Appext, images: Ptr<u8>, count: usize) -> bool, else false; {
        let list = image_list(images, count);
        if !list.is_empty() {
            // SAFETY: see above.
            let _ = unsafe { shared(this) }.with(|app| app.write_images(list));
        }
        true
    }
}

impl Drop for Appext {
    fn drop(&mut self) {
        self.shared.reset();
        // Slot objects that are left refer to nothing now.
        let slots = std::mem::take(&mut *self.shared.slots());
        drop(slots);
    }
}

/// The method tables of the `Appext` class, preceded by type information.
struct Types {
    appext: *const Entry,
    interface: *const Entry,
}

// SAFETY: they point to a block that is never changed or freed.
unsafe impl Send for Types {}
// SAFETY: see above.
unsafe impl Sync for Types {}

fn types() -> &'static Types {
    static TYPES: OnceLock<Types> = OnceLock::new();
    TYPES.get_or_init(build_types)
}

/// One base class as `__RTDynamicCast` wants it: name, number of its own
/// bases that follow it in the list, displacement in the object, and place of
/// the virtual base table (-1: not a virtual base) and entry in it.
type Base = (&'static str, u32, [i32; 3]);

/// `_s_RTTI*` structures (MSVC's `rttidata.h`) for the class `Appext`.
fn build_types() -> Types {
    /// Virtual base of the complete object; has a class descriptor.
    const VIRTUAL: u32 = 0x10;
    const HAS_CLASS: u32 = 0x40;
    /// Multiple and virtual inheritance.
    const CLASS_ATTRIBUTES: u32 = 3;
    const NAMES: [&str; 4] = [
        ".?AVCAppextImpl@detail@siappdll@@",
        ".?AVIAppext@siappdll@@",
        ".?AVIInterface@tdx@@",
        ".?AVIObject@tdx@@",
    ];
    let at_base = std::mem::offset_of!(Appext, base) as i32;
    let at_object = std::mem::offset_of!(Appext, object) as i32;
    let bases: [Base; 5] = [
        (NAMES[0], 4, [0, -1, 0]),
        (NAMES[1], 1, [0, -1, 0]),
        (NAMES[2], 0, [0, at_base, 4]),
        (NAMES[3], 1, [at_object, -1, 0]),
        (NAMES[2], 0, [0, at_base, 4]),
    ];

    // Laid out in 8-byte words first, so that everything is aligned.
    const DESCRIPTOR: usize = 64;
    const BASE: usize = 32;
    const CLASS: usize = 16;
    const LIST: usize = 5 * 4;
    const LOCATOR: usize = 24;
    let descriptors = 0;
    let classes = descriptors + NAMES.len() * DESCRIPTOR;
    let base_at = classes + bases.len() * CLASS;
    let list = base_at + bases.len() * BASE;
    let locators = (list + LIST).next_multiple_of(8);
    let tables = locators + 2 * LOCATOR;
    let methods: [Entry; 9] = [
        start as Entry,
        change_id as Entry,
        reset as Entry,
        write_actions as Entry,
        activate as Entry,
        get_value as Entry,
        set_value as Entry,
        add_handler as Entry,
        write_images as Entry,
    ];
    let words = tables / 8 + 1 + methods.len() + 1 + TABLES.interface.len();
    let block = Box::leak(vec![0u64; words].into_boxed_slice());
    let start_of = block.as_mut_ptr().cast::<u8>();
    let word = |at: usize, v: u32| {
        assert!(at + 4 <= words * 8);
        // SAFETY: inside the block, and aligned.
        unsafe { start_of.add(at).cast::<u32>().write(v) }
    };
    let pointer = |at: usize, v: usize| {
        assert!(at + PTR <= words * 8);
        // SAFETY: inside the block, and aligned.
        unsafe { start_of.add(at).cast::<usize>().write(v) }
    };
    // References are offsets from the block's start on x64, addresses on x86.
    let refer = |at: usize| {
        if PTR == 8 {
            at as u32
        } else {
            start_of as usize as u32 + at as u32
        }
    };

    for (i, name) in NAMES.iter().enumerate() {
        // A pointer to `type_info`'s method table, which casts do not use, a
        // pointer for the undecorated name, and the name.
        let at = descriptors + i * DESCRIPTOR + 2 * PTR;
        assert!(2 * PTR + name.len() < DESCRIPTOR);
        // SAFETY: inside the block (just checked); zeroes follow.
        unsafe { start_of.add(at).copy_from(name.as_ptr(), name.len()) };
    }
    for (i, (name, contained, place)) in bases.iter().enumerate() {
        let descriptor = NAMES.iter().position(|n| n == name).unwrap_or(0) * DESCRIPTOR;
        let own = classes + i * CLASS;
        let is_virtual = if place[1] >= 0 { VIRTUAL } else { 0 };
        let b = base_at + i * BASE;
        word(b, refer(descriptors + descriptor));
        word(b + 4, *contained);
        for (k, v) in place.iter().enumerate() {
            word(b + 8 + 4 * k, *v as u32);
        }
        word(b + 20, HAS_CLASS | is_virtual);
        word(b + 24, refer(own));
        word(list + 4 * i, refer(b));
        // The class's own list is the part of the list that starts with it.
        word(own + 4, if i == 0 { CLASS_ATTRIBUTES } else { 0 });
        word(own + 8, contained + 1);
        word(own + 12, refer(list + 4 * i));
    }
    let locate = |i: usize, offset: usize| {
        let at = locators + i * LOCATOR;
        word(at, u32::from(PTR == 8));
        word(at + 4, offset as u32);
        word(at + 12, refer(descriptors));
        word(at + 16, refer(classes));
        word(at + 20, refer(at));
        start_of as usize + at
    };
    let fill = |at: usize, locator: usize, methods: &[Entry]| {
        pointer(at, locator);
        for (i, m) in methods.iter().enumerate() {
            pointer(at + (i + 1) * PTR, *m as usize);
        }
        // SAFETY: inside the block, as `pointer` has checked.
        unsafe { start_of.add(at + PTR).cast_const().cast::<Entry>() }
    };
    Types {
        appext: fill(tables, locate(0, 0), &methods),
        interface: fill(
            tables + (methods.len() + 1) * PTR,
            locate(1, std::mem::offset_of!(Appext, interface)),
            &TABLES.interface,
        ),
    }
}

/// `IFactory* GetFactory(const char* class)`. Null: no such class.
#[unsafe(no_mangle)]
pub extern "C" fn GetFactory(class: Ptr<u8>) -> *mut u8 {
    let run = std::panic::AssertUnwindSafe(|| {
        if class.string().is_none_or(|c| c != b"CID_SIAPPDLL_Factory") {
            return std::ptr::null_mut();
        }
        give(
            Factory {
                table: TABLES.factory.as_ptr(),
                base: TABLES.base_near.as_ptr(),
                interface: interface(TABLES.interface.as_ptr()),
            },
            |f| &mut f.interface,
        )
        .cast()
    });
    std::panic::catch_unwind(run).unwrap_or(std::ptr::null_mut())
}
