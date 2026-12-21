//! Device, Sensor and Keyboard: the SpaceWare connection and its events.
//!
//! From the stock `3DxWinCore\Win64\TDxInput.dll` 1.3.26171.3006 (SHA-256
//! d46e2f94…dce4bb); addresses below are in that file, docs/spec/tdxinput.md
//! §4. Creating a Device opens an unnamed connection at once (on its hidden
//! window's WM_NCCREATE, `0x180016150`); `LoadPreferences` with another
//! name replaces it with a named one. Events reach the sinks only while
//! the device is connected (`Connect` count above 0).

#![allow(non_snake_case)]

use std::collections::HashMap;
use std::ffi::{CString, c_char, c_void};
use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, Weak};

use rustmouse_siapp::{Connection, Event};
use windows::Win32::Foundation::{
    E_FAIL, E_INVALIDARG, E_POINTER, E_UNEXPECTED, HWND, LPARAM, LRESULT, VARIANT_BOOL, WPARAM,
};
use windows::Win32::System::Com::{
    IConnectionPoint, IConnectionPointContainer, IConnectionPointContainer_Impl, IDispatch,
    IEnumConnectionPoints, ISupportErrorInfo, ITypeInfo, SAFEARRAY,
};
use windows::Win32::System::LibraryLoader::{
    GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, GET_MODULE_HANDLE_EX_FLAG_PIN, GetModuleHandleExW,
};
use windows::Win32::System::Ole::{
    IProvideClassInfo_Impl, IProvideClassInfo2, IProvideClassInfo2_Impl, SafeArrayAccessData,
    SafeArrayGetDim, SafeArrayGetLBound, SafeArrayGetUBound, SafeArrayUnaccessData,
};
use windows::Win32::System::Variant::{VARIANT, VT_ARRAY, VT_DISPATCH};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, RegisterClassW, RegisterWindowMessageW,
    WINDOW_EX_STYLE, WINDOW_STYLE, WNDCLASSW,
};
use windows::core::{
    BSTR, GUID, HRESULT, HSTRING, IUnknownImpl, Interface, PCWSTR, Result, implement,
};

use crate::com::{
    Apt, IActionImage, IActionNode, IAngleAxis, IID_DEVICE_EVENTS, IID_KEYBOARD_EVENTS,
    IID_SENSOR_EVENTS, IKeyboard, IKeyboard_Impl, ISensor, ISensor_Impl, ISimpleDevice,
    ISimpleDevice_Impl, Sinks, Source, Var, default_source, dispatch, enum_points, find_point,
    lock, out, out_iface, string, type_info, vbool,
};
use crate::objects::{AngleAxis, Vector3D, bytes_of, length};

/// CLSIDs of the classes with events.
pub const CLSID_DEVICE: GUID = GUID::from_u128(0x82c5ab54_c92c_4d52_aac5_27e25e22604c);
pub const CLSID_SENSOR: GUID = GUID::from_u128(0x85004b00_1aa7_4777_b1ce_8427301b942d);
pub const CLSID_KEYBOARD: GUID = GUID::from_u128(0x25bbe090_583a_4903_a61b_d0ec629ac4ec);

/// The boolean open hint the stock library sets (`SiOpenWinAddHintBoolEnum(
/// data, 8, 1)`, `0x180016150`); its meaning is unknown.
const HINTS: &[u32] = &[8];
/// The period before the first motion event (`0x4030ab851eb851ec`).
const DEFAULT_PERIOD: f64 = 16.67;
/// The action set `WriteActions` writes and activates.
const ACTION_SET: &str = "Default";

/// `ISupportErrorInfo` for the default interface.
macro_rules! support_errors {
    ($impl:ty, $iface:ty) => {
        impl windows::Win32::System::Com::ISupportErrorInfo_Impl for $impl {
            fn InterfaceSupportsErrorInfo(&self, iid: *const GUID) -> Result<()> {
                // SAFETY: the caller's IID, checked.
                if !iid.is_null() && unsafe { *iid } == <$iface>::IID {
                    Ok(())
                } else {
                    Err(windows::Win32::Foundation::S_FALSE.into())
                }
            }
        }
    };
}

/// What Sensor and Keyboard know of their Device.
#[derive(Default)]
pub struct Link {
    /// The device, without a reference: cleared when it goes.
    device: Mutex<Option<Apt<ManuallyDrop<IDispatch>>>>,
    /// `Connect` minus `Disconnect` calls.
    connects: AtomicI32,
}

impl Link {
    fn device(&self) -> Option<IDispatch> {
        lock(&self.device).as_ref().map(|d| (*d.0).clone())
    }

    fn connected(&self) -> bool {
        self.connects.load(Ordering::Relaxed) > 0
    }
}

fn get_device(link: &Link, value: *mut *mut c_void) -> HRESULT {
    if value.is_null() {
        return E_FAIL;
    }
    match link.device() {
        Some(d) => out_iface(value, d),
        None => E_FAIL,
    }
}

/// The last motion: translation, rotation (as a vector), period.
#[derive(Clone, Copy)]
struct Motion {
    t: [f64; 3],
    r: [f64; 3],
    period: f64,
}

impl Default for Motion {
    fn default() -> Self {
        Self {
            t: [0.0; 3],
            r: [0.0; 3],
            period: DEFAULT_PERIOD,
        }
    }
}

pub struct SensorState {
    motion: Mutex<Motion>,
    source: Source,
    link: Arc<Link>,
}

#[implement(
    ISensor,
    IProvideClassInfo2,
    ISupportErrorInfo,
    IConnectionPointContainer,
    Agile = false
)]
pub struct Sensor(Arc<SensorState>);

impl Sensor {
    fn create(link: Arc<Link>) -> (ISensor, Arc<SensorState>) {
        let state = Arc::new(SensorState {
            motion: Mutex::default(),
            source: Source {
                iid: IID_SENSOR_EVENTS,
                sinks: Arc::new(Sinks::default()),
            },
            link,
        });
        (Self(state.clone()).into(), state)
    }

    /// A Sensor of no device, as `CoCreateInstance` makes one.
    pub fn standalone() -> ISensor {
        Self::create(Arc::default()).0
    }
}

dispatch!(Sensor_Impl, ISensor);
support_errors!(Sensor_Impl, ISensor);

impl ISensor_Impl for Sensor_Impl {
    /// A new Vector3D each time (`0x180016ad0`).
    unsafe fn get_Translation(&self, value: *mut *mut c_void) -> HRESULT {
        if value.is_null() {
            return E_POINTER;
        }
        out_iface(value, Vector3D::create(lock(&self.0.motion).t))
    }

    /// A new AngleAxis: the rotation vector's length as the angle and its
    /// direction as the axis, or all zero (`0x180016ba0`).
    unsafe fn get_Rotation(&self, value: *mut *mut c_void) -> HRESULT {
        if value.is_null() {
            return E_POINTER;
        }
        let r = lock(&self.0.motion).r;
        let angle = length(&r);
        let v = if angle > 0.0 {
            [r[0] / angle, r[1] / angle, r[2] / angle, angle]
        } else {
            [0.0; 4]
        };
        out_iface::<IAngleAxis>(value, AngleAxis::create(v))
    }

    unsafe fn get_Device(&self, value: *mut *mut c_void) -> HRESULT {
        get_device(&self.0.link, value)
    }

    unsafe fn get_Period(&self, value: *mut f64) -> HRESULT {
        out(value, lock(&self.0.motion).period)
    }
}

pub struct KeyboardState {
    /// Key n is siapp button n; its name is `SiGetButtonName(n)`.
    names: Mutex<Vec<String>>,
    /// Bit n-1: key n is down.
    down: AtomicU64,
    source: Source,
    link: Arc<Link>,
}

impl KeyboardState {
    /// Key `n` went down or up (`0x1800169c0`): the state always changes,
    /// the event fires only while connected, with the code as VT_I4.
    fn key(&self, n: u32, pressed: bool) {
        let bit = 1u64 << ((n - 1) & 63);
        if pressed {
            self.down.fetch_or(bit, Ordering::Relaxed);
        } else {
            self.down.fetch_and(!bit, Ordering::Relaxed);
        }
        if self.link.connected() {
            self.source
                .sinks
                .fire(if pressed { 1 } else { 2 }, &[Var::i4(n as i32)]);
        }
    }

    fn name(&self, key: i32, value: *mut BSTR) -> HRESULT {
        if value.is_null() {
            return E_FAIL;
        }
        let names = lock(&self.names);
        match usize::try_from(key)
            .ok()
            .filter(|&k| k >= 1)
            .and_then(|k| names.get(k - 1))
        {
            Some(name) => out(value, BSTR::from(name.as_str())),
            None => {
                let _ = out(value, BSTR::new());
                E_FAIL
            }
        }
    }

    /// Keys 1 to 31 only (`0x1800165e0`).
    fn is_down(&self, key: i32) -> std::result::Result<bool, HRESULT> {
        if !(1..=31).contains(&key) {
            return Err(E_INVALIDARG);
        }
        Ok(self.down.load(Ordering::Relaxed) & (1 << (key - 1)) != 0)
    }
}

#[implement(
    IKeyboard,
    IProvideClassInfo2,
    ISupportErrorInfo,
    IConnectionPointContainer,
    Agile = false
)]
pub struct Keyboard(Arc<KeyboardState>);

impl Keyboard {
    fn create(link: Arc<Link>) -> (IKeyboard, Arc<KeyboardState>) {
        let state = Arc::new(KeyboardState {
            names: Mutex::default(),
            down: AtomicU64::new(0),
            source: Source {
                iid: IID_KEYBOARD_EVENTS,
                sinks: Arc::new(Sinks::default()),
            },
            link,
        });
        (Self(state.clone()).into(), state)
    }

    /// A Keyboard of no device, as `CoCreateInstance` makes one.
    pub fn standalone() -> IKeyboard {
        Self::create(Arc::default()).0
    }
}

dispatch!(Keyboard_Impl, IKeyboard);
support_errors!(Keyboard_Impl, IKeyboard);

impl IKeyboard_Impl for Keyboard_Impl {
    unsafe fn get_Keys(&self, value: *mut i32) -> HRESULT {
        out(value, lock(&self.0.names).len() as i32)
    }

    unsafe fn get_ProgrammableKeys(&self, value: *mut i32) -> HRESULT {
        out(value, lock(&self.0.names).len() as i32)
    }

    unsafe fn GetKeyLabel(&self, key: i32, value: *mut BSTR) -> HRESULT {
        self.0.name(key, value)
    }

    unsafe fn GetKeyName(&self, key: i32, value: *mut BSTR) -> HRESULT {
        self.0.name(key, value)
    }

    unsafe fn get_Device(&self, value: *mut *mut c_void) -> HRESULT {
        get_device(&self.0.link, value)
    }

    unsafe fn IsKeyDown(&self, key: i32, value: *mut VARIANT_BOOL) -> HRESULT {
        match self.0.is_down(key) {
            Ok(down) => out(value, vbool(down)),
            Err(e) => e,
        }
    }

    unsafe fn IsKeyUp(&self, key: i32, value: *mut VARIANT_BOOL) -> HRESULT {
        match self.0.is_down(key) {
            Ok(down) => out(value, vbool(!down)),
            Err(e) => e,
        }
    }
}

/// `IConnectionPointContainer` and `IProvideClassInfo2` for a class with
/// one source.
macro_rules! events {
    ($impl:ty, $clsid:expr, |$s:ident| $source:expr) => {
        impl IConnectionPointContainer_Impl for $impl {
            fn EnumConnectionPoints(&self) -> Result<IEnumConnectionPoints> {
                let $s = self;
                Ok(enum_points(self.to_interface(), &[$source]))
            }
            fn FindConnectionPoint(&self, iid: *const GUID) -> Result<IConnectionPoint> {
                let $s = self;
                find_point(self.to_interface(), &[$source], iid)
            }
        }
        impl IProvideClassInfo_Impl for $impl {
            fn GetClassInfo(&self) -> Result<ITypeInfo> {
                type_info(&$clsid)
            }
        }
        impl IProvideClassInfo2_Impl for $impl {
            fn GetGUID(&self, kind: u32) -> Result<GUID> {
                let $s = self;
                default_source(kind, Some($source.iid))
            }
        }
    };
}

events!(Sensor_Impl, CLSID_SENSOR, |s| &s.0.source);
events!(Keyboard_Impl, CLSID_KEYBOARD, |s| &s.0.source);
events!(Device_Impl, CLSID_DEVICE, |s| &s.0.source);

/// What a Device holds; its window reaches it through `WINDOWS`.
pub struct Core {
    link: Arc<Link>,
    sensor: (Apt<ISensor>, Arc<SensorState>),
    keyboard: (Apt<IKeyboard>, Arc<KeyboardState>),
    source: Source,
    /// The preferences name, which names the connection.
    name: Mutex<String>,
    window: Mutex<Option<isize>>,
    connection: Mutex<Option<Connection>>,
    /// `SiDevInfo.type`: the USB product id.
    kind: AtomicI32,
    /// `WriteActions` succeeded: `ActionExecute` fires.
    actions: AtomicBool,
    /// The last sensor event was a zero one.
    resting: AtomicBool,
    /// The Device keeps itself alive while connected (`0x18000f050`).
    keepalive: Mutex<Option<Apt<ISimpleDevice>>>,
}

static WINDOWS: LazyLock<Mutex<HashMap<isize, Weak<Core>>>> = LazyLock::new(Default::default);

impl Core {
    /// Creates the window and opens the connection under the current name.
    fn open(self: &Arc<Self>) {
        let Some(hwnd) = create_window() else { return };
        lock(&WINDOWS).insert(hwnd, Arc::downgrade(self));
        *lock(&self.window) = Some(hwnd);
        let name = lock(&self.name).clone();
        let connection = Connection::open(&name, hwnd as usize, HINTS);
        let changed = connection.as_ref().map(|c| self.read_device(c));
        *lock(&self.connection) = connection;
        if changed == Some(true) {
            self.device_changed();
        }
    }

    /// Closes the connection and destroys the window.
    fn close(&self) {
        *lock(&self.connection) = None;
        if let Some(hwnd) = lock(&self.window).take() {
            lock(&WINDOWS).remove(&hwnd);
            // SAFETY: our window, destroyed on its thread (the apartment's).
            unsafe {
                let _ = DestroyWindow(HWND(hwnd as *mut c_void));
            }
        }
    }

    /// Reads the device type and key names. Returns whether they need
    /// announcing: a new type, or none (`0x180016330`).
    fn read_device(&self, c: &Connection) -> bool {
        let Some(info) = c.device_info() else {
            return false;
        };
        let before = self.kind.swap(info.kind, Ordering::Relaxed);
        let names = (1..=info.buttons.max(0) as u32)
            .map(|n| c.button_name(n).unwrap_or_default())
            .collect();
        *lock(&self.keyboard.1.names) = names;
        before != info.kind || info.kind == 0
    }

    /// Fires `DeviceChange` with the low half of the SiApp handle, while
    /// connected (`0x180014d40`).
    fn device_changed(&self) {
        let handle = lock(&self.connection)
            .as_ref()
            .map_or(0, Connection::handle);
        if self.link.connected() {
            self.source.sinks.fire(1, &[Var::i4(handle as i32)]);
        }
    }

    /// A message to the window; true if it was the connection's.
    fn message(self: &Arc<Self>, message: u32, wparam: usize, lparam: isize) -> bool {
        if message == announcement() && lock(&self.connection).is_none() {
            // The server started after the Device: connect now.
            let name = lock(&self.name).clone();
            let hwnd = *lock(&self.window);
            if let Some(hwnd) = hwnd {
                let c = Connection::open(&name, hwnd as usize, HINTS);
                let changed = c.as_ref().map(|c| self.read_device(c));
                *lock(&self.connection) = c;
                if changed == Some(true) {
                    self.device_changed();
                }
            }
            return true;
        }
        let event = lock(&self.connection)
            .as_ref()
            .and_then(|c| c.event(message, wparam, lparam));
        let Some(event) = event else { return false };
        match event {
            Event::Motion(m, period) if m != [0; 6] => {
                let f = |i: usize| f64::from(m[i]);
                self.sensor_event(Motion {
                    t: [f(0), f(1), -f(2)],
                    r: [f(3), f(4), -f(5)],
                    period: f64::from(period),
                });
            }
            // A motion event with all axes zero counts as a zero event.
            Event::Motion(_, period) | Event::Zero(period) => {
                if !self.resting.swap(true, Ordering::Relaxed) {
                    self.sensor_event(Motion {
                        period: f64::from(period),
                        ..Motion::default()
                    });
                }
            }
            // Bits 1 to 31 are keys 1 to 31. The stock loop shifts the
            // masks arithmetically, so bit 31 also reports key 32
            // (`0x180014f90`).
            Event::Buttons { pressed, released } => {
                for n in 1..=32u32 {
                    let bit = |mask: u32| ((mask as i32) >> n.min(31)) & 1 != 0;
                    if bit(pressed) {
                        self.keyboard.1.key(n, true);
                    }
                    if bit(released) {
                        self.keyboard.1.key(n, false);
                    }
                }
            }
            Event::App(id, pressed) => {
                if self.actions.load(Ordering::Relaxed) {
                    let args = [Var::bstr(&id), Var::bool_bits(i16::from(pressed))];
                    self.source.sinks.fire(2, &args);
                }
            }
            Event::DeviceChange => {
                let changed = lock(&self.connection).as_ref().map(|c| self.read_device(c));
                if changed == Some(true) {
                    self.device_changed();
                }
            }
            Event::Command(..) | Event::Reconnected | Event::Settings => {}
        }
        true
    }

    /// Stores a sensor state and fires `SensorInput` while connected
    /// (`0x180016000`, `0x180016d70`).
    fn sensor_event(&self, motion: Motion) {
        if motion.t != [0.0; 3] || motion.r != [0.0; 3] {
            self.resting.store(false, Ordering::Relaxed);
        }
        *lock(&self.sensor.1.motion) = motion;
        if self.link.connected() {
            self.sensor.1.source.sinks.fire(1, &[]);
        }
    }
}

/// `SiAppCmdWriteActions`' node, `SiActionNodeEx`.
#[repr(C)]
struct ActionNodeEx {
    size: u32,
    kind: u32,
    next: *const ActionNodeEx,
    children: *const ActionNodeEx,
    id: *const c_char,
    label: *const c_char,
    description: *const c_char,
}

/// `SiAppCmdWriteActionImages`' entry, `SiImage`: 0x30 bytes on x64,
/// 0x2C on x86.
#[repr(C)]
struct SiImage {
    size: u32,
    kind: i32,
    id: *const c_char,
    union: [usize; 32 / size_of::<usize>()],
}

/// The objects of a `VT_ARRAY | VT_DISPATCH` with one dimension.
fn dispatch_array(v: &VARIANT) -> Option<Vec<IDispatch>> {
    // SAFETY: the caller's VARIANT, read by its tag; the array is only
    // read, between AccessData and UnaccessData, and every object it holds
    // gets its own reference.
    unsafe {
        let v = &v.Anonymous.Anonymous;
        if v.vt != VT_ARRAY | VT_DISPATCH {
            return None;
        }
        let array: *mut SAFEARRAY = v.Anonymous.parray;
        if array.is_null() || SafeArrayGetDim(array) != 1 {
            return None;
        }
        let low = SafeArrayGetLBound(array, 1).ok()?;
        let high = SafeArrayGetUBound(array, 1).ok()?;
        let n = (high - low + 1).max(0) as usize;
        let mut data = std::ptr::null_mut();
        SafeArrayAccessData(array, &mut data).ok()?;
        if data.is_null() {
            return None;
        }
        let items = std::slice::from_raw_parts(data.cast::<Option<IDispatch>>(), n);
        let objects = items.iter().flatten().cloned().collect();
        let _ = SafeArrayUnaccessData(array);
        Some(objects)
    }
}

fn utf8(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap_or_default()
}

#[implement(
    ISimpleDevice,
    IProvideClassInfo2,
    ISupportErrorInfo,
    IConnectionPointContainer,
    Agile = false
)]
pub struct Device(Arc<Core>);

impl Device {
    pub fn create() -> ISimpleDevice {
        let link = Arc::new(Link::default());
        let (sensor, sensor_state) = Sensor::create(link.clone());
        let (keyboard, keyboard_state) = Keyboard::create(link.clone());
        let core = Arc::new(Core {
            link: link.clone(),
            sensor: (Apt(sensor), sensor_state),
            keyboard: (Apt(keyboard), keyboard_state),
            source: Source {
                iid: IID_DEVICE_EVENTS,
                sinks: Arc::new(Sinks::default()),
            },
            name: Mutex::default(),
            window: Mutex::default(),
            connection: Mutex::default(),
            kind: AtomicI32::new(0),
            actions: AtomicBool::new(false),
            resting: AtomicBool::new(true),
            keepalive: Mutex::default(),
        });
        let device: ISimpleDevice = Self(core.clone()).into();
        let raw = device.cast::<IDispatch>().expect("IDispatch").as_raw();
        // SAFETY: the pointer stays valid while `device`'s object lives,
        // and the link drops it (without a Release) before that ends.
        let weak = ManuallyDrop::new(unsafe { IDispatch::from_raw(raw) });
        *lock(&link.device) = Some(Apt(weak));
        core.open();
        device
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        *lock(&self.0.link.device) = None;
        self.0.close();
    }
}

dispatch!(Device_Impl, ISimpleDevice);
support_errors!(Device_Impl, ISimpleDevice);

impl ISimpleDevice_Impl for Device_Impl {
    unsafe fn Connect(&self) -> HRESULT {
        let core = &self.0;
        if core.link.connects.fetch_add(1, Ordering::Relaxed) == 0 {
            *lock(&core.keepalive) = Some(Apt(self.to_interface()));
            if lock(&core.window).is_none() {
                core.open();
            }
            let changed = lock(&core.connection).as_ref().map(|c| core.read_device(c));
            if changed.is_some() {
                core.device_changed();
            }
        }
        HRESULT(0)
    }

    unsafe fn Disconnect(&self) -> HRESULT {
        let core = &self.0;
        let n = core.link.connects.fetch_sub(1, Ordering::Relaxed) - 1;
        if n == 0 {
            // May be the last reference: nothing of `self` after this.
            let keepalive = lock(&core.keepalive).take();
            drop(keepalive);
        } else if n < 0 {
            core.link.connects.store(0, Ordering::Relaxed);
            return E_FAIL;
        }
        HRESULT(0)
    }

    unsafe fn get_Sensor(&self, value: *mut *mut c_void) -> HRESULT {
        if value.is_null() {
            return E_POINTER;
        }
        out_iface(value, self.0.sensor.0.0.clone())
    }

    unsafe fn get_Keyboard(&self, value: *mut *mut c_void) -> HRESULT {
        if value.is_null() {
            return E_POINTER;
        }
        out_iface(value, self.0.keyboard.0.0.clone())
    }

    unsafe fn get_Type(&self, value: *mut i32) -> HRESULT {
        out(value, self.0.kind.load(Ordering::Relaxed))
    }

    /// 1 when connected, not VARIANT_TRUE (-1), as the stock library
    /// answers (`0x18000f190`, docs/spec/tdxinput.md §3).
    unsafe fn get_IsConnected(&self, value: *mut VARIANT_BOOL) -> HRESULT {
        out(value, VARIANT_BOOL(i16::from(self.0.link.connected())))
    }

    /// A new name (case ignored) reopens the connection under it
    /// (`0x18000f1b0`).
    unsafe fn LoadPreferences(&self, name: *const u16) -> HRESULT {
        let name = string(name).trim().to_owned();
        let core = &self.0;
        if lock(&core.name).to_lowercase() == name.to_lowercase() {
            return HRESULT(0);
        }
        *lock(&core.name) = name;
        core.close();
        core.open();
        HRESULT(0)
    }

    /// Publishes the actions under one set, "Default", labelled with the
    /// preferences name, and activates it (`0x18000f480`).
    unsafe fn WriteActions(&self, actions: ManuallyDrop<VARIANT>) -> HRESULT {
        let Some(objects) = dispatch_array(&actions) else {
            return E_INVALIDARG;
        };
        let mut strings: Vec<CString> = Vec::new();
        let mut keep = |s: CString| {
            strings.push(s);
            strings.last().map_or(std::ptr::null(), |s| s.as_ptr())
        };
        let mut nodes: Vec<ActionNodeEx> = Vec::new();
        for object in &objects {
            let Ok(node) = object.cast::<IActionNode>() else {
                continue;
            };
            let mut field = |f: unsafe fn(&IActionNode, *mut BSTR) -> HRESULT| {
                let mut b = BSTR::new();
                // SAFETY: a live object and a valid out pointer.
                let _ = unsafe { f(&node, &mut b) };
                keep(utf8(&String::from_utf16_lossy(&b)))
            };
            let id = field(IActionNode::get_Id);
            let label = field(IActionNode::get_Label);
            let description = field(IActionNode::get_Description);
            nodes.push(ActionNodeEx {
                size: size_of::<ActionNodeEx>() as u32,
                kind: 2,
                next: std::ptr::null(),
                children: std::ptr::null(),
                id,
                label,
                description,
            });
        }
        // Link them once the vector no longer moves.
        let base = nodes.as_ptr();
        let count = nodes.len();
        for (i, node) in nodes.iter_mut().enumerate() {
            if i + 1 < count {
                // SAFETY: an element of the same vector.
                node.next = unsafe { base.add(i + 1) };
            }
        }
        let set = utf8(ACTION_SET);
        let label = utf8(&lock(&self.0.name));
        let root = ActionNodeEx {
            size: size_of::<ActionNodeEx>() as u32,
            kind: 0,
            next: std::ptr::null(),
            children: if count > 0 { base } else { std::ptr::null() },
            id: set.as_ptr(),
            label: label.as_ptr(),
            description: std::ptr::null(),
        };
        let ok = lock(&self.0.connection).as_ref().is_some_and(|c| {
            // SAFETY: a well-formed tree that lives until the call returns.
            let written = unsafe { c.write_actions((&raw const root).cast()) };
            written && c.activate_set(ACTION_SET)
        });
        if !ok {
            return E_FAIL;
        }
        self.0.actions.store(true, Ordering::Relaxed);
        HRESULT(0)
    }

    /// Publishes the images: file (1), resource (2) or data (3); others
    /// are left out (`0x18000fa10`, `0x180012cf0`, `0x180013250`).
    unsafe fn WriteImages(&self, images: ManuallyDrop<VARIANT>) -> HRESULT {
        let Some(objects) = dispatch_array(&images) else {
            return E_INVALIDARG;
        };
        let mut strings: Vec<CString> = Vec::new();
        let mut data: Vec<Vec<u8>> = Vec::new();
        let mut entries: Vec<SiImage> = Vec::new();
        for object in &objects {
            let Ok(image) = object.cast::<IActionImage>() else {
                continue;
            };
            let text = |f: unsafe fn(&IActionImage, *mut BSTR) -> HRESULT| {
                let mut b = BSTR::new();
                // SAFETY: a live object and a valid out pointer.
                let _ = unsafe { f(&image, &mut b) };
                utf8(&String::from_utf16_lossy(&b))
            };
            let (mut kind, mut index) = (0, 0);
            // SAFETY: a live object and valid out pointers.
            unsafe {
                let _ = image.get_Type(&mut kind);
                let _ = image.get_Index(&mut index);
            }
            let mut union = [0usize; 32 / size_of::<usize>()];
            let mut keep = |s: CString| {
                strings.push(s);
                strings.last().map_or(0, |s| s.as_ptr() as usize)
            };
            match kind {
                1 => {
                    union[0] = keep(text(IActionImage::get_FilePath));
                    union[1] = index as u32 as usize;
                }
                // The stock library leaves the index of a resource 0.
                2 => {
                    union[0] = keep(text(IActionImage::get_FilePath));
                    union[1] = keep(text(IActionImage::get_ResourceId));
                    union[2] = keep(text(IActionImage::get_ResourceType));
                }
                3 => {
                    let mut v = crate::com::Var(VARIANT::default());
                    // SAFETY: a live object and a valid out pointer.
                    let _ = unsafe { image.get_ImageArray(&mut v.0) };
                    let Some(bytes) = bytes_of(&v.0) else {
                        continue;
                    };
                    union[0] = bytes.as_ptr() as usize;
                    union[1] = bytes.len();
                    union[2] = index as u32 as usize;
                    data.push(bytes);
                }
                _ => continue,
            }
            let id = keep(text(IActionImage::get_Id)) as *const c_char;
            entries.push(SiImage {
                size: size_of::<SiImage>() as u32,
                kind,
                id,
                union,
            });
        }
        let ok = lock(&self.0.connection).as_ref().is_some_and(|c| {
            // SAFETY: the entries and what they point to live until the
            // call returns.
            unsafe { c.write_images(entries.as_ptr().cast(), entries.len() as u32) }
        });
        if ok { HRESULT(0) } else { E_UNEXPECTED }
    }
}

/// "SpaceWareMessage00": the server announces itself with it.
fn announcement() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    // SAFETY: a valid name.
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(&HSTRING::from("SpaceWareMessage00")) })
}

const CLASS: &str = "RustMouse TDxInput";

/// A hidden top-level window, so the server's broadcast reaches it. The
/// module is pinned with the class, as its procedure must outlive it.
fn create_window() -> Option<isize> {
    static CLASS_NAME: OnceLock<HSTRING> = OnceLock::new();
    let class = CLASS_NAME.get_or_init(|| {
        let name = HSTRING::from(CLASS);
        let mut module = Default::default();
        // SAFETY: an address in this module, and a complete class. If the
        // class exists already, creating windows works anyway.
        unsafe {
            let _ = GetModuleHandleExW(
                GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
                PCWSTR(procedure as *const () as *const u16),
                &mut module,
            );
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(procedure),
                hInstance: module.into(),
                lpszClassName: PCWSTR(name.as_ptr()),
                ..Default::default()
            });
        }
        name
    });
    // SAFETY: a registered class; everything else may be null.
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class.as_ptr()),
            PCWSTR::null(),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            None,
            None,
            None,
            None,
        )
    }
    .ok()?;
    Some(hwnd.0 as isize)
}

unsafe extern "system" fn procedure(
    hwnd: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    // A sink may panic in Rust code of ours: never across the boundary.
    let handled = std::panic::catch_unwind(|| {
        let core = lock(&WINDOWS)
            .get(&(hwnd.0 as isize))
            .and_then(Weak::upgrade);
        core.is_some_and(|c| c.message(message, wparam.0, lparam.0))
    })
    .unwrap_or(true);
    if handled {
        return LRESULT(0);
    }
    // SAFETY: the arguments of this call.
    unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::objects::{ActionImage, ActionNode, byte_array};
    use windows::Win32::System::Com::{
        COINIT_APARTMENTTHREADED, CoInitializeEx, DISPATCH_METHOD, DISPPARAMS,
    };
    use windows::Win32::System::Memory::{GetProcessHeap, HEAP_FLAGS, HeapValidate};
    use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayPutElement};
    use windows::Win32::System::Variant::VT_I4;

    fn heap_ok() -> bool {
        // SAFETY: plain calls.
        unsafe { HeapValidate(GetProcessHeap().unwrap(), HEAP_FLAGS(0), None).as_bool() }
    }

    /// A VARIANT argument stays the caller's: through the vtable and
    /// through `Invoke`, the caller frees it once, and nothing else does.
    #[test]
    fn variant_arguments_are_borrowed() {
        // SAFETY: plain COM calls on this thread.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let image: IActionImage = ActionImage::default().into();
            let d: IDispatch = image.cast().unwrap();
            for _ in 0..100 {
                let v = byte_array(&[1, 2, 3]);
                let copy = ManuallyDrop::new(std::ptr::read(&v));
                assert_eq!(image.SetImageData(copy, 7).0, 0);
                drop(v);
                // Reversed: index, then data.
                let mut args = [VARIANT::default(), byte_array(&[4, 5])];
                (*args[0].Anonymous.Anonymous).vt = VT_I4;
                (*args[0].Anonymous.Anonymous).Anonymous.lVal = 9;
                let params = DISPPARAMS {
                    rgvarg: args.as_mut_ptr(),
                    cArgs: 2,
                    ..Default::default()
                };
                d.Invoke(
                    10,
                    &GUID::zeroed(),
                    0,
                    DISPATCH_METHOD,
                    &params,
                    None,
                    None,
                    None,
                )
                .unwrap();
                drop(args);
                assert!(heap_ok());
            }
            let mut index = 0;
            assert_eq!(image.get_Index(&mut index).0, 0);
            assert_eq!(index, 9);
        }
    }

    #[test]
    fn dispatch_arrays() {
        // SAFETY: plain COM calls on this thread.
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let node: IActionNode = ActionNode::default().into();
            let d: IDispatch = node.cast().unwrap();
            let array = SafeArrayCreateVector(VT_DISPATCH, 0, 1);
            SafeArrayPutElement(array, &0, d.as_raw()).unwrap();
            let mut v = VARIANT::default();
            (*v.Anonymous.Anonymous).vt = VT_ARRAY | VT_DISPATCH;
            (*v.Anonymous.Anonymous).Anonymous.parray = array;
            for _ in 0..100 {
                assert_eq!(dispatch_array(&v).unwrap().len(), 1);
            }
            drop(v);
            assert!(heap_ok());
        }
    }
}
