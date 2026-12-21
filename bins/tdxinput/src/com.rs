//! The library's interfaces as vtables, and what every object shares:
//! `IDispatch` through the type library, connection points, class info.
//!
//! The vtables follow the type library (`typelib.rs`): IDispatch's seven
//! methods, then each member in order, a property's get before its put.

#![allow(non_snake_case, clippy::too_many_arguments)]

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::c_void;
use std::mem::ManuallyDrop;
use std::sync::{Arc, Mutex, MutexGuard};

use windows::Win32::Foundation::{DISP_E_UNKNOWNINTERFACE, E_POINTER, S_FALSE, VARIANT_BOOL};
use windows::Win32::System::Com::{
    CONNECTDATA, DISPATCH_FLAGS, DISPATCH_METHOD, DISPPARAMS, EXCEPINFO, IConnectionPoint,
    IConnectionPoint_Impl, IConnectionPointContainer, IDispatch, IDispatch_Impl,
    IEnumConnectionPoints, IEnumConnectionPoints_Impl, IEnumConnections, IEnumConnections_Impl,
    ITypeInfo, ITypeLib, TKIND_DISPATCH,
};
use windows::Win32::System::Ole::{
    CONNECT_E_ADVISELIMIT, CONNECT_E_CANNOTCONNECT, CONNECT_E_NOCONNECTION, LoadTypeLibEx,
    REGKIND_NONE,
};
use windows::Win32::System::Variant::{VARENUM, VARIANT, VARIANT_0_0_0, VT_BOOL, VT_BSTR, VT_I4};
use windows::core::{
    BSTR, GUID, HRESULT, HSTRING, IUnknown, Interface, PCWSTR, Ref, Result, implement, interface,
};

/// `LOCALE_USER_DEFAULT`, which the stock library fires events with.
const LOCALE_USER_DEFAULT: u32 = 0x400;

#[interface("e1a1f616-b5cb-4fd9-b9af-33e5f7ccdb8d")]
pub unsafe trait IActionImage: IDispatch {
    pub fn get_Id(&self, value: *mut BSTR) -> HRESULT;
    pub fn put_Id(&self, value: *const u16) -> HRESULT;
    pub fn get_Type(&self, value: *mut i32) -> HRESULT;
    pub fn get_FilePath(&self, value: *mut BSTR) -> HRESULT;
    pub fn get_Index(&self, value: *mut i32) -> HRESULT;
    pub fn get_ResourceId(&self, value: *mut BSTR) -> HRESULT;
    pub fn get_ResourceType(&self, value: *mut BSTR) -> HRESULT;
    pub fn get_ImageArray(&self, value: *mut VARIANT) -> HRESULT;
    pub fn SetImageFile(&self, file: *const u16, index: i32) -> HRESULT;
    pub fn SetImageResource(
        &self,
        file: *const u16,
        id: *const u16,
        kind: *const u16,
        index: i32,
    ) -> HRESULT;
    pub fn SetImageData(&self, data: ManuallyDrop<VARIANT>, index: i32) -> HRESULT;
}

#[interface("d4c8448b-8c99-4512-b8e9-cd0c3a5967bc")]
pub unsafe trait IActionNode: IDispatch {
    pub fn get_Id(&self, value: *mut BSTR) -> HRESULT;
    pub fn put_Id(&self, value: *const u16) -> HRESULT;
    pub fn get_Label(&self, value: *mut BSTR) -> HRESULT;
    pub fn put_Label(&self, value: *const u16) -> HRESULT;
    pub fn get_Description(&self, value: *mut BSTR) -> HRESULT;
    pub fn put_Description(&self, value: *const u16) -> HRESULT;
}

#[interface("1ef2baff-54e9-4706-9f61-078f7134fd35")]
pub unsafe trait IAngleAxis: IDispatch {
    pub fn get_X(&self, value: *mut f64) -> HRESULT;
    pub fn put_X(&self, value: f64) -> HRESULT;
    pub fn get_Y(&self, value: *mut f64) -> HRESULT;
    pub fn put_Y(&self, value: f64) -> HRESULT;
    pub fn get_Z(&self, value: *mut f64) -> HRESULT;
    pub fn put_Z(&self, value: f64) -> HRESULT;
    pub fn get_Angle(&self, value: *mut f64) -> HRESULT;
    pub fn put_Angle(&self, value: f64) -> HRESULT;
}

#[interface("8c2aa71d-2b23-43f5-a6ed-4df57e9cd8d5")]
pub unsafe trait IVector3D: IDispatch {
    pub fn get_X(&self, value: *mut f64) -> HRESULT;
    pub fn put_X(&self, value: f64) -> HRESULT;
    pub fn get_Y(&self, value: *mut f64) -> HRESULT;
    pub fn put_Y(&self, value: f64) -> HRESULT;
    pub fn get_Z(&self, value: *mut f64) -> HRESULT;
    pub fn put_Z(&self, value: f64) -> HRESULT;
    pub fn get_Length(&self, value: *mut f64) -> HRESULT;
    pub fn put_Length(&self, value: f64) -> HRESULT;
}

#[interface("f3a6775e-6fa1-4829-bf32-5b045c29078f")]
pub unsafe trait ISensor: IDispatch {
    pub fn get_Translation(&self, value: *mut *mut c_void) -> HRESULT;
    pub fn get_Rotation(&self, value: *mut *mut c_void) -> HRESULT;
    pub fn get_Device(&self, value: *mut *mut c_void) -> HRESULT;
    pub fn get_Period(&self, value: *mut f64) -> HRESULT;
}

#[interface("d6f968e7-2993-48d7-af24-8b602d925b2c")]
pub unsafe trait IKeyboard: IDispatch {
    pub fn get_Keys(&self, value: *mut i32) -> HRESULT;
    pub fn get_ProgrammableKeys(&self, value: *mut i32) -> HRESULT;
    pub fn GetKeyLabel(&self, key: i32, value: *mut BSTR) -> HRESULT;
    pub fn GetKeyName(&self, key: i32, value: *mut BSTR) -> HRESULT;
    pub fn get_Device(&self, value: *mut *mut c_void) -> HRESULT;
    pub fn IsKeyDown(&self, key: i32, value: *mut VARIANT_BOOL) -> HRESULT;
    pub fn IsKeyUp(&self, key: i32, value: *mut VARIANT_BOOL) -> HRESULT;
}

#[interface("cb3bf65e-0816-482a-bb11-64af1e837812")]
pub unsafe trait ISimpleDevice: IDispatch {
    pub fn Connect(&self) -> HRESULT;
    pub fn Disconnect(&self) -> HRESULT;
    pub fn get_Sensor(&self, value: *mut *mut c_void) -> HRESULT;
    pub fn get_Keyboard(&self, value: *mut *mut c_void) -> HRESULT;
    pub fn get_Type(&self, value: *mut i32) -> HRESULT;
    pub fn get_IsConnected(&self, value: *mut VARIANT_BOOL) -> HRESULT;
    pub fn LoadPreferences(&self, name: *const u16) -> HRESULT;
    pub fn WriteActions(&self, actions: ManuallyDrop<VARIANT>) -> HRESULT;
    pub fn WriteImages(&self, images: ManuallyDrop<VARIANT>) -> HRESULT;
}

#[interface("00612962-8fb6-47b2-bf98-4e8c0ff5f559")]
pub unsafe trait ITDxInfo: IDispatch {
    pub fn RevisionNumber(&self, value: *mut BSTR) -> HRESULT;
}

/// The outgoing dispinterfaces.
pub const IID_SENSOR_EVENTS: GUID = GUID::from_u128(0xe6929a4a_6f41_46c6_9252_a8cc53472cb1);
pub const IID_KEYBOARD_EVENTS: GUID = GUID::from_u128(0x6b6bb0a8_4491_40cf_b1a9_c15a801fe151);
pub const IID_DEVICE_EVENTS: GUID = GUID::from_u128(0x8fe3a216_e235_49a6_9136_f9d81fdadef5);

/// Something only ever touched on its apartment's thread.
///
/// Every TDxInput class is registered `ThreadingModel=Apartment`, as the
/// stock ones are, and none is agile (`Agile = false`: no free-threaded
/// marshaler, like stock): COM calls an object only on the thread that made
/// it and gives other apartments a proxy. The interface pointers an object keeps
/// are therefore used on that one thread, which is what makes these
/// impls sound.
pub struct Apt<T>(pub T);
// SAFETY: see above.
unsafe impl<T> Send for Apt<T> {}
// SAFETY: see above.
unsafe impl<T> Sync for Apt<T> {}

/// Locks, ignoring poisoning (a panic was already turned into an error).
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Writes an out value, or E_POINTER.
pub fn out<T>(p: *mut T, value: T) -> HRESULT {
    if p.is_null() {
        return E_POINTER;
    }
    // SAFETY: the caller's out pointer, checked.
    unsafe { p.write(value) };
    HRESULT(0)
}

/// Hands out a reference to `i` through an `*mut *mut c_void` out pointer.
pub fn out_iface<I: Interface>(p: *mut *mut c_void, i: I) -> HRESULT {
    out(p, i.into_raw())
}

/// A BSTR argument as a string; null is empty.
pub fn string(p: *const u16) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: a BSTR argument; its length is in front of it.
    let b = ManuallyDrop::new(unsafe { BSTR::from_raw(p) });
    String::from_utf16_lossy(&b)
}

/// The module this code is in.
pub fn module() -> windows::Win32::Foundation::HMODULE {
    use windows::Win32::System::LibraryLoader::{
        GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
        GetModuleHandleExW,
    };
    let mut m = Default::default();
    // SAFETY: an address in this module.
    unsafe {
        let _ = GetModuleHandleExW(
            GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT,
            PCWSTR(module as *const () as *const u16),
            &mut m,
        );
    }
    m
}

/// This module's file name.
pub fn module_path() -> String {
    use windows::Win32::System::LibraryLoader::GetModuleFileNameW;
    let mut buffer = vec![0u16; 32768];
    // SAFETY: a buffer with its length.
    let n = unsafe { GetModuleFileNameW(Some(module()), &mut buffer) } as usize;
    String::from_utf16_lossy(&buffer[..n])
}

thread_local! {
    static LIBRARY: RefCell<Option<ITypeLib>> = const { RefCell::new(None) };
    static INFOS: RefCell<HashMap<GUID, ITypeInfo>> = RefCell::new(HashMap::new());
}

/// The type library: this DLL's resource, else built in memory.
pub fn library() -> Result<ITypeLib> {
    if let Some(lib) = LIBRARY.with_borrow(Clone::clone) {
        return Ok(lib);
    }
    // SAFETY: a valid path; REGKIND_NONE registers nothing.
    let lib =
        unsafe { LoadTypeLibEx(&HSTRING::from(module_path()), REGKIND_NONE) }.or_else(|_| {
            let syskind = crate::typelib::syskind(std::env::consts::ARCH);
            crate::typelib::build(syskind, std::path::Path::new("TDxInput.tlb"), false)
        })?;
    LIBRARY.set(Some(lib.clone()));
    Ok(lib)
}

/// The type information of `guid`; for a dual interface, its vtable half
/// (as ATL's `CComTypeInfoHolder` does), which `ITypeInfo::Invoke` needs.
pub fn type_info(guid: &GUID) -> Result<ITypeInfo> {
    if let Some(info) = INFOS.with_borrow(|m| m.get(guid).cloned()) {
        return Ok(info);
    }
    // SAFETY: plain calls on a live library.
    let info = unsafe {
        let info = library()?.GetTypeInfoOfGuid(guid)?;
        let attr = info.GetTypeAttr()?;
        let dispatch = (*attr).typekind == TKIND_DISPATCH;
        info.ReleaseTypeAttr(attr);
        match dispatch.then(|| info.GetRefTypeOfImplType(u32::MAX)) {
            Some(Ok(href)) => info.GetRefTypeInfo(href)?,
            _ => info,
        }
    };
    INFOS.with_borrow_mut(|m| m.insert(*guid, info.clone()));
    Ok(info)
}

/// `IDispatch` for an object whose default interface is `$iface`.
macro_rules! dispatch {
    ($impl:ty, $iface:ty) => {
        impl ::windows::Win32::System::Com::IDispatch_Impl for $impl {
            fn GetTypeInfoCount(&self) -> ::windows::core::Result<u32> {
                Ok(1)
            }
            fn GetTypeInfo(
                &self,
                index: u32,
                _lcid: u32,
            ) -> ::windows::core::Result<::windows::Win32::System::Com::ITypeInfo> {
                if index != 0 {
                    return Err(::windows::Win32::Foundation::DISP_E_BADINDEX.into());
                }
                $crate::com::type_info(&<$iface as ::windows::core::Interface>::IID)
            }
            fn GetIDsOfNames(
                &self,
                _riid: *const ::windows::core::GUID,
                names: *const ::windows::core::PCWSTR,
                count: u32,
                _lcid: u32,
                ids: *mut i32,
            ) -> ::windows::core::Result<()> {
                let info = $crate::com::type_info(&<$iface as ::windows::core::Interface>::IID)?;
                // SAFETY: the caller's arrays, `count` long.
                unsafe { info.GetIDsOfNames(names, count, ids) }
            }
            fn Invoke(
                &self,
                dispid: i32,
                riid: *const ::windows::core::GUID,
                _lcid: u32,
                flags: ::windows::Win32::System::Com::DISPATCH_FLAGS,
                params: *const ::windows::Win32::System::Com::DISPPARAMS,
                result: *mut ::windows::Win32::System::Variant::VARIANT,
                excepinfo: *mut ::windows::Win32::System::Com::EXCEPINFO,
                argerr: *mut u32,
            ) -> ::windows::core::Result<()> {
                use ::windows::core::Interface as _;
                let this = ::windows::core::IUnknownImpl::as_interface::<$iface>(self);
                $crate::com::invoke(
                    &<$iface>::IID,
                    this.as_raw(),
                    dispid,
                    riid,
                    flags,
                    params,
                    result,
                    excepinfo,
                    argerr,
                )
            }
        }
    };
}
pub(crate) use dispatch;

/// `IDispatch::Invoke` through the type information, on `this`, a pointer
/// to the dual interface `iid`.
pub fn invoke(
    iid: &GUID,
    this: *mut c_void,
    dispid: i32,
    riid: *const GUID,
    flags: DISPATCH_FLAGS,
    params: *const DISPPARAMS,
    result: *mut VARIANT,
    excepinfo: *mut EXCEPINFO,
    argerr: *mut u32,
) -> Result<()> {
    // SAFETY: the caller's pointer, which may be null.
    if !riid.is_null() && unsafe { *riid } != GUID::zeroed() {
        return Err(DISP_E_UNKNOWNINTERFACE.into());
    }
    let info = type_info(iid)?;
    // SAFETY: `this` is the interface the information describes; the
    // rest are the caller's.
    unsafe {
        info.Invoke(
            this,
            dispid,
            flags,
            params.cast_mut(),
            result,
            excepinfo,
            argerr,
        )
    }
}

/// An argument for [`Sinks::fire`]. The windows crate's `VARIANT` frees
/// what it holds when dropped, so the copies handed to COM are
/// `ManuallyDrop` (a VARIANT a method gets by value belongs to the caller).
pub struct Var(pub VARIANT);

impl Var {
    fn with(vt: VARENUM, set: impl FnOnce(&mut VARIANT_0_0_0)) -> Self {
        let mut v = VARIANT::default();
        // SAFETY: a fresh VARIANT gets a tag and the matching field.
        unsafe {
            let inner = &mut v.Anonymous.Anonymous;
            inner.vt = vt;
            set(&mut inner.Anonymous);
        }
        Self(v)
    }

    pub fn i4(n: i32) -> Self {
        Self::with(VT_I4, |u| u.lVal = n)
    }

    pub fn bstr(s: &str) -> Self {
        Self::with(VT_BSTR, |u| u.bstrVal = ManuallyDrop::new(BSTR::from(s)))
    }

    /// A VT_BOOL with these bits; the stock library sends 1 for true in
    /// `ActionExecute` (`0x180012930`).
    pub fn bool_bits(b: i16) -> Self {
        Self::with(VT_BOOL, |u| u.boolVal = VARIANT_BOOL(b))
    }
}

/// The sinks of one connection point; cookies are slot numbers from 1, as
/// ATL's `CComDynamicUnkArray` gives them.
#[derive(Default)]
pub struct Sinks {
    slots: Mutex<Vec<Option<Apt<IDispatch>>>>,
}

impl Sinks {
    fn add(&self, sink: IDispatch) -> u32 {
        let mut slots = lock(&self.slots);
        let i = match slots.iter().position(Option::is_none) {
            Some(i) => i,
            None => {
                slots.push(None);
                slots.len() - 1
            }
        };
        slots[i] = Some(Apt(sink));
        i as u32 + 1
    }

    fn remove(&self, cookie: u32) -> bool {
        let mut slots = lock(&self.slots);
        let slot = cookie
            .checked_sub(1)
            .and_then(|i| slots.get_mut(i as usize));
        slot.and_then(Option::take).is_some()
    }

    fn all(&self) -> Vec<(u32, IDispatch)> {
        lock(&self.slots)
            .iter()
            .enumerate()
            .filter_map(|(i, s)| s.as_ref().map(|s| (i as u32 + 1, s.0.clone())))
            .collect()
    }

    /// Calls method `dispid` on every sink, with `args` in natural order.
    /// Failures are ignored, as the stock library's callers ignore them.
    pub fn fire(&self, dispid: i32, args: &[Var]) {
        // The sinks may call back, so nothing is locked during the calls.
        let sinks = self.all();
        // SAFETY: shallow copies, never dropped: `args` keeps what they
        // hold alive and frees it.
        let mut reversed: Vec<ManuallyDrop<VARIANT>> = args
            .iter()
            .rev()
            .map(|a| ManuallyDrop::new(unsafe { std::ptr::read(&a.0) }))
            .collect();
        let params = DISPPARAMS {
            // `ManuallyDrop` is `repr(transparent)`.
            rgvarg: reversed.as_mut_ptr().cast(),
            cArgs: reversed.len() as u32,
            ..Default::default()
        };
        for (_, sink) in sinks {
            let mut ret = Var(VARIANT::default());
            let mut excepinfo = EXCEPINFO::default();
            let mut argerr = u32::MAX;
            // SAFETY: a live sink and valid arguments.
            let _ = unsafe {
                sink.Invoke(
                    dispid,
                    &GUID::zeroed(),
                    LOCALE_USER_DEFAULT,
                    DISPATCH_METHOD,
                    &params,
                    Some(&mut ret.0),
                    Some(&mut excepinfo),
                    Some(&mut argerr),
                )
            };
        }
    }
}

/// One outgoing interface of an object.
pub struct Source {
    pub iid: GUID,
    pub sinks: Arc<Sinks>,
}

/// A connection point. Made on each `FindConnectionPoint`; it keeps its
/// container alive, and the sinks live in the container.
#[implement(IConnectionPoint, Agile = false)]
pub struct Point {
    container: Apt<IConnectionPointContainer>,
    iid: GUID,
    sinks: Arc<Sinks>,
}

impl Point {
    pub fn create(container: IConnectionPointContainer, source: &Source) -> IConnectionPoint {
        Self {
            container: Apt(container),
            iid: source.iid,
            sinks: source.sinks.clone(),
        }
        .into()
    }
}

impl IConnectionPoint_Impl for Point_Impl {
    fn GetConnectionInterface(&self) -> Result<GUID> {
        Ok(self.iid)
    }

    fn GetConnectionPointContainer(&self) -> Result<IConnectionPointContainer> {
        Ok(self.container.0.clone())
    }

    fn Advise(&self, sink: Ref<IUnknown>) -> Result<u32> {
        let sink = sink
            .ok()
            .map_err(|_| windows::core::Error::from(E_POINTER))?;
        let mut p = std::ptr::null_mut();
        // SAFETY: a live sink and a valid out pointer.
        unsafe { sink.query(&self.iid, &mut p) }
            .ok()
            .map_err(|_| windows::core::Error::from(CONNECT_E_CANNOTCONNECT))?;
        // SAFETY: the event interfaces are dispinterfaces, so the pointer
        // QueryInterface gave (with its reference) is an IDispatch.
        let sink = unsafe { IDispatch::from_raw(p) };
        let cookie = self.sinks.add(sink);
        if cookie == 0 {
            return Err(CONNECT_E_ADVISELIMIT.into());
        }
        Ok(cookie)
    }

    fn Unadvise(&self, cookie: u32) -> Result<()> {
        if self.sinks.remove(cookie) {
            Ok(())
        } else {
            Err(CONNECT_E_NOCONNECTION.into())
        }
    }

    fn EnumConnections(&self) -> Result<IEnumConnections> {
        let list = self
            .sinks
            .all()
            .into_iter()
            .map(|(c, s)| (c, Apt(s)))
            .collect();
        Ok(Connections {
            list,
            next: Mutex::new(0),
        }
        .into())
    }
}

/// `IConnectionPointContainer` for an object with these sources.
pub fn find_point(
    this: IConnectionPointContainer,
    sources: &[&Source],
    iid: *const GUID,
) -> Result<IConnectionPoint> {
    if iid.is_null() {
        return Err(E_POINTER.into());
    }
    // SAFETY: the caller's IID, checked.
    let iid = unsafe { *iid };
    sources
        .iter()
        .find(|s| s.iid == iid)
        .map(|s| Point::create(this, s))
        .ok_or_else(|| CONNECT_E_NOCONNECTION.into())
}

/// Enumerates an object's connection points.
pub fn enum_points(this: IConnectionPointContainer, sources: &[&Source]) -> IEnumConnectionPoints {
    let list = sources
        .iter()
        .map(|s| Apt(Point::create(this.clone(), s)))
        .collect();
    Points {
        list,
        next: Mutex::new(0),
    }
    .into()
}

#[implement(IEnumConnections, Agile = false)]
struct Connections {
    list: Vec<(u32, Apt<IDispatch>)>,
    next: Mutex<usize>,
}

impl IEnumConnections_Impl for Connections_Impl {
    fn Next(&self, count: u32, out: *mut CONNECTDATA, fetched: *mut u32) -> HRESULT {
        if out.is_null() || (count != 1 && fetched.is_null()) {
            return E_POINTER;
        }
        let mut next = lock(&self.next);
        let mut n = 0;
        while n < count as usize && *next < self.list.len() {
            let (cookie, sink) = &self.list[*next];
            let unknown: IUnknown = sink.0.clone().into();
            // SAFETY: room for `count` entries, as the caller promises.
            unsafe {
                out.add(n).write(CONNECTDATA {
                    pUnk: ManuallyDrop::new(Some(unknown)),
                    dwCookie: *cookie,
                })
            };
            n += 1;
            *next += 1;
        }
        if !fetched.is_null() {
            // SAFETY: checked.
            unsafe { *fetched = n as u32 };
        }
        if n == count as usize {
            HRESULT(0)
        } else {
            S_FALSE
        }
    }

    fn Skip(&self, count: u32) -> Result<()> {
        let mut next = lock(&self.next);
        *next = (*next + count as usize).min(self.list.len());
        Ok(())
    }

    fn Reset(&self) -> Result<()> {
        *lock(&self.next) = 0;
        Ok(())
    }

    fn Clone(&self) -> Result<IEnumConnections> {
        let list = self
            .list
            .iter()
            .map(|(c, s)| (*c, Apt(s.0.clone())))
            .collect();
        Ok(Connections {
            list,
            next: Mutex::new(*lock(&self.next)),
        }
        .into())
    }
}

#[implement(IEnumConnectionPoints, Agile = false)]
struct Points {
    list: Vec<Apt<IConnectionPoint>>,
    next: Mutex<usize>,
}

impl IEnumConnectionPoints_Impl for Points_Impl {
    fn Next(&self, count: u32, out: *mut Option<IConnectionPoint>, fetched: *mut u32) -> HRESULT {
        if out.is_null() || (count != 1 && fetched.is_null()) {
            return E_POINTER;
        }
        let mut next = lock(&self.next);
        let mut n = 0;
        while n < count as usize && *next < self.list.len() {
            // SAFETY: room for `count` entries, as the caller promises.
            unsafe { out.add(n).write(Some(self.list[*next].0.clone())) };
            n += 1;
            *next += 1;
        }
        if !fetched.is_null() {
            // SAFETY: checked.
            unsafe { *fetched = n as u32 };
        }
        if n == count as usize {
            HRESULT(0)
        } else {
            S_FALSE
        }
    }

    fn Skip(&self, count: u32) -> Result<()> {
        let mut next = lock(&self.next);
        *next = (*next + count as usize).min(self.list.len());
        Ok(())
    }

    fn Reset(&self) -> Result<()> {
        *lock(&self.next) = 0;
        Ok(())
    }

    fn Clone(&self) -> Result<IEnumConnectionPoints> {
        let list = self.list.iter().map(|p| Apt(p.0.clone())).collect();
        Ok(Points {
            list,
            next: Mutex::new(*lock(&self.next)),
        }
        .into())
    }
}

/// `IProvideClassInfo2::GetGUID`'s one kind, `GUIDKIND_DEFAULT_SOURCE_DISP_IID`.
pub fn default_source(kind: u32, source: Option<GUID>) -> Result<GUID> {
    match (kind, source) {
        (1, Some(iid)) => Ok(iid),
        _ => Err(windows::Win32::Foundation::E_INVALIDARG.into()),
    }
}

/// A VARIANT_BOOL.
pub fn vbool(b: bool) -> VARIANT_BOOL {
    if b {
        windows::Win32::Foundation::VARIANT_TRUE
    } else {
        windows::Win32::Foundation::VARIANT_FALSE
    }
}

/// The CLSID of a class of the library.
pub fn clsid(name: &str) -> GUID {
    crate::typelib::TYPES
        .iter()
        .find_map(|t| match t {
            crate::typelib::TypeDef::Class { name: n, clsid, .. } if *n == name => Some(*clsid),
            _ => None,
        })
        .expect("a class of the library")
}

/// `IProvideClassInfo` for class `$class`, and `ISupportErrorInfo` for its
/// default interface `$iface` (ATL's `ISupportErrorInfoImpl`).
macro_rules! class_info {
    ($impl:ty, $class:literal) => {
        impl ::windows::Win32::System::Ole::IProvideClassInfo_Impl for $impl {
            fn GetClassInfo(
                &self,
            ) -> ::windows::core::Result<::windows::Win32::System::Com::ITypeInfo> {
                $crate::com::type_info(&$crate::com::clsid($class))
            }
        }
    };
    ($impl:ty, $class:literal, $iface:ty) => {
        $crate::com::class_info!($impl, $class);
        impl ::windows::Win32::System::Com::ISupportErrorInfo_Impl for $impl {
            fn InterfaceSupportsErrorInfo(
                &self,
                iid: *const ::windows::core::GUID,
            ) -> ::windows::core::Result<()> {
                // SAFETY: the caller's IID, checked.
                if !iid.is_null() && unsafe { *iid } == <$iface as ::windows::core::Interface>::IID
                {
                    Ok(())
                } else {
                    Err(::windows::Win32::Foundation::S_FALSE.into())
                }
            }
        }
    };
}
pub(crate) use class_info;
