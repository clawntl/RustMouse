//! Which interfaces each TDxInput object answers.
//!
//! Usage: `qiprobe [path\to\TDxInput.dll [path\to\siappdll.dll]]`. With a
//! path the objects come from that DLL's `DllGetClassObject`, without the
//! registry; without one, from `CoCreateInstance` (the registered DLL). A
//! siappdll given is loaded first, so TDxInput uses it; a debug build of
//! ours, with `TIDY3DMOUSE_PREFIX` set here, never starts a server. Prints one line per object:
//! `qi <class> <interface>...`, and the class factory's interfaces.

#[cfg(not(windows))]
fn main() {
    eprintln!("qiprobe: Windows only");
}

#[cfg(windows)]
fn main() -> windows_core::Result<()> {
    probe::run()
}

#[cfg(windows)]
mod probe {
    use std::ffi::c_void;

    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
        DISPATCH_PROPERTYGET, DISPPARAMS, IClassFactory, IDispatch,
    };
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::Win32::System::Variant::{VARIANT, VT_DISPATCH};
    use windows_core::{GUID, HRESULT, HSTRING, IUnknown, Interface, s};

    const CLASSES: &[(&str, u128)] = &[
        ("TDxInfo", 0x1a960ece_0e57_4a68_b694_8373114f1ff4),
        ("Vector3D", 0x740a7479_c7c1_44da_8a84_b5de63c78b32),
        ("AngleAxis", 0x512a6c3e_3010_401b_8623_e413e2acc138),
        ("ActionNode", 0x82361188_13a6_4a86_b5a5_e69c44234b28),
        ("ActionImage", 0x80215dfa_2b8e_4e4e_aad5_ac2be751b61b),
        ("Sensor", 0x85004b00_1aa7_4777_b1ce_8427301b942d),
        ("Keyboard", 0x25bbe090_583a_4903_a61b_d0ec629ac4ec),
        ("Device", 0x82c5ab54_c92c_4d52_aac5_27e25e22604c),
    ];

    /// Every interface worth asking for: the library's own, then the
    /// standard ones an ATL object may have.
    const IIDS: &[(&str, u128)] = &[
        ("IActionImage", 0xe1a1f616_b5cb_4fd9_b9af_33e5f7ccdb8d),
        ("IActionNode", 0xd4c8448b_8c99_4512_b8e9_cd0c3a5967bc),
        ("IAngleAxis", 0x1ef2baff_54e9_4706_9f61_078f7134fd35),
        ("IVector3D", 0x8c2aa71d_2b23_43f5_a6ed_4df57e9cd8d5),
        ("ISensor", 0xf3a6775e_6fa1_4829_bf32_5b045c29078f),
        ("IKeyboard", 0xd6f968e7_2993_48d7_af24_8b602d925b2c),
        ("ISimpleDevice", 0xcb3bf65e_0816_482a_bb11_64af1e837812),
        ("ITDxInfo", 0x00612962_8fb6_47b2_bf98_4e8c0ff5f559),
        ("_ISensorEvents", 0xe6929a4a_6f41_46c6_9252_a8cc53472cb1),
        ("_IKeyboardEvents", 0x6b6bb0a8_4491_40cf_b1a9_c15a801fe151),
        (
            "_ISimpleDeviceEvents",
            0x8fe3a216_e235_49a6_9136_f9d81fdadef5,
        ),
        ("IDispatch", 0x00020400_0000_0000_c000_000000000046),
        ("IDispatchEx", 0xa6ef9860_c720_11d0_9337_00a0c90dcaa9),
        ("IProvideClassInfo", 0xb196b283_bab4_101a_b69c_00aa00341d07),
        ("IProvideClassInfo2", 0xa6bc3ac0_dbaa_11ce_9de3_00aa004bb851),
        ("ISupportErrorInfo", 0xdf0b3d60_548f_101b_8e65_08002b2bd119),
        (
            "IConnectionPointContainer",
            0xb196b284_bab4_101a_b69c_00aa00341d07,
        ),
        ("IConnectionPoint", 0xb196b286_bab4_101a_b69c_00aa00341d07),
        ("IMarshal", 0x00000003_0000_0000_c000_000000000046),
        ("IAgileObject", 0x94ea2b94_e9cc_49e0_c0ff_ee64ca8f5b90),
        ("IObjectSafety", 0xcb5bdc81_93c1_11cf_8f20_00805f2cd064),
        ("IObjectWithSite", 0xfc4801a3_2ba9_11cf_a229_00aa003d7352),
        ("IPersist", 0x0000010c_0000_0000_c000_000000000046),
        (
            "IExternalConnection",
            0x00000019_0000_0000_c000_000000000046,
        ),
        ("IClassFactory", 0x00000001_0000_0000_c000_000000000046),
        ("IClassFactory2", 0xb196b28f_bab4_101a_b69c_00aa00341d07),
    ];

    type GetClassObject =
        unsafe extern "system" fn(*const GUID, *const GUID, *mut *mut c_void) -> HRESULT;

    fn answers(object: &IUnknown) -> Vec<&'static str> {
        IIDS.iter()
            .filter(|&&(_, iid)| {
                let mut p = std::ptr::null_mut();
                // SAFETY: a live object and a valid out pointer.
                let ok = unsafe { object.query(&GUID::from_u128(iid), &mut p) }.is_ok();
                if ok {
                    // SAFETY: QueryInterface gave us one reference.
                    drop(unsafe { IUnknown::from_raw(p) });
                }
                ok
            })
            .map(|&(name, _)| name)
            .collect()
    }

    fn property(device: &IDispatch, dispid: i32) -> Option<IUnknown> {
        let mut result = VARIANT::default();
        // SAFETY: a live object, no arguments and a valid result.
        unsafe {
            device
                .Invoke(
                    dispid,
                    &GUID::zeroed(),
                    0x400,
                    DISPATCH_PROPERTYGET,
                    &DISPPARAMS::default(),
                    Some(&mut result),
                    None,
                    None,
                )
                .ok()?;
            if result.Anonymous.Anonymous.vt != VT_DISPATCH {
                return None;
            }
            let d = &*result.Anonymous.Anonymous.Anonymous.pdispVal;
            d.as_ref().map(|d| d.cast().expect("IUnknown"))
        }
    }

    pub fn run() -> windows_core::Result<()> {
        // SAFETY: once, on this thread.
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        // A debug siappdll then never starts an installed 3DxService: with
        // no server under this prefix, opening simply fails.
        // SAFETY: before any other thread exists.
        unsafe {
            std::env::set_var(
                "TIDY3DMOUSE_PREFIX",
                format!("qiprobe{}", std::process::id()),
            )
        };
        let dll = std::env::args().nth(1);
        if let Some(siapp) = std::env::args().nth(2) {
            // SAFETY: a valid path.
            unsafe { LoadLibraryW(&HSTRING::from(siapp))? };
        }
        let factory_of = |clsid: &GUID| -> windows_core::Result<IClassFactory> {
            let path = dll.as_deref().expect("a DLL path");
            // SAFETY: a valid path; the export has the documented type.
            unsafe {
                let module = LoadLibraryW(&HSTRING::from(path))?;
                let f = GetProcAddress(module, s!("DllGetClassObject")).expect("DllGetClassObject");
                let f: GetClassObject = std::mem::transmute(f);
                let mut p = std::ptr::null_mut();
                f(clsid, &IClassFactory::IID, &mut p).ok()?;
                Ok(IClassFactory::from_raw(p))
            }
        };
        for &(name, clsid) in CLASSES {
            let clsid = GUID::from_u128(clsid);
            let object: windows_core::Result<IUnknown> = if dll.is_some() {
                let factory = match factory_of(&clsid) {
                    Ok(f) => f,
                    Err(e) => {
                        println!("factory {name} error={:#x}", e.code().0);
                        continue;
                    }
                };
                println!("factory {name} {}", answers(&factory.cast()?).join(" "));
                // SAFETY: a live factory.
                unsafe { factory.CreateInstance(None) }
            } else {
                // SAFETY: a valid CLSID.
                unsafe { CoCreateInstance(&clsid, None, CLSCTX_INPROC_SERVER) }
            };
            match object {
                Ok(o) => {
                    println!("qi {name} {}", answers(&o).join(" "));
                    if name == "Device" {
                        let d: IDispatch = o.cast()?;
                        for (dispid, part) in [(3, "Device.Sensor"), (4, "Device.Keyboard")] {
                            if let Some(p) = property(&d, dispid) {
                                println!("qi {part} {}", answers(&p).join(" "));
                            }
                        }
                    }
                }
                Err(e) => println!("qi {name} error={:#x}", e.code().0),
            }
        }
        Ok(())
    }
}
