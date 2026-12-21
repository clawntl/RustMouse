//! The TDxInput type library, built with `ICreateTypeLib2`.
//!
//! Names, GUIDs, dispids, flags and help strings are those of the library
//! embedded in the stock `3DxWinCore\Win64\TDxInput.dll` 1.3.26171.3006
//! (SHA-256 d46e2f94d19a989eb2f249a39ca1d4355b8c2aa206e728cb4d23613aa5dce4bb,
//! 3DxWare 10.9.14), read with `examples/tlbdump.rs`; docs/spec/tdxinput.md
//! §1. The build script writes it to a file that is linked in as resource
//! `TYPELIB 1`, so `LoadTypeLib` on the DLL and tlbimp find it; the DLL
//! itself builds it in memory when the resource is missing.
//!
//! This file is also compiled into the build script (`#[path]`), so it
//! may use nothing but `std` and `windows`.

#![allow(dead_code)]

use std::path::Path;

use windows::Win32::System::Com::{
    CALLCONV, CC_STDCALL, ELEMDESC, ELEMDESC_0, FUNC_DISPATCH, FUNC_PUREVIRTUAL, FUNCDESC,
    FUNCKIND, IMPLTYPEFLAGS, INVOKE_FUNC, INVOKE_PROPERTYGET, INVOKE_PROPERTYPUT, INVOKEKIND,
    ITypeInfo, ITypeLib, SYS_WIN32, SYS_WIN64, SYSKIND, TKIND_COCLASS, TKIND_DISPATCH,
    TKIND_INTERFACE, TYPEDESC, TYPEDESC_0, TYPEKIND,
};
use windows::Win32::System::Ole::{
    CreateTypeLib2, ICreateTypeInfo, ICreateTypeLib2, LoadRegTypeLib, PARAMDESC, PARAMFLAGS,
};
use windows::Win32::System::Variant::{
    VARENUM, VT_BOOL, VT_BSTR, VT_DISPATCH, VT_HRESULT, VT_I4, VT_INT, VT_PTR, VT_R8,
    VT_USERDEFINED, VT_VARIANT,
};
use windows::core::{GUID, HSTRING, Interface, PCWSTR, Result};

/// Library `TDxInput`.
pub const LIBID: GUID = GUID::from_u128(0x7858b9e0_5793_4be4_9b53_661d922790d2);
const LIB_DOC: &str = "3Dconnexion TDxInput 1.0 Type Library";
/// stdole2, for IDispatch.
const STDOLE: GUID = GUID::from_u128(0x00020430_0000_0000_c000_000000000046);

const PARAMFLAG_FIN: u16 = 1;
const PARAMFLAG_FOUT: u16 = 2;
const PARAMFLAG_FRETVAL: u16 = 8;
const TYPEFLAG_FCANCREATE: u32 = 2;
const TYPEFLAG_FDUAL: u32 = 0x40;
const TYPEFLAG_FOLEAUTOMATION: u32 = 0x100;
const TYPEFLAG_FAGGREGATABLE: u32 = 0x400;
const TYPEFLAG_FDISPATCHABLE: u32 = 0x1000;
const IMPLTYPEFLAG_FDEFAULT: i32 = 1;
const IMPLTYPEFLAG_FSOURCE: i32 = 2;
const LIBFLAG_FHASDISKIMAGE: u32 = 8;

/// A parameter or return type.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Ty {
    Bool,
    Long,
    Int,
    Double,
    Bstr,
    Variant,
    Dispatch,
    /// An interface of this library, by name.
    Iface(&'static str),
}

/// What a member is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Method,
    Get,
    Put,
}

/// One member: dispid, name, kind, in parameters, retval, help string.
pub struct Member {
    pub id: i32,
    pub name: &'static str,
    pub kind: Kind,
    pub params: &'static [(&'static str, Ty)],
    pub ret: Option<(&'static str, Ty)>,
    pub doc: &'static str,
}

const fn get(id: i32, name: &'static str, ty: Ty, doc: &'static str) -> Member {
    Member {
        id,
        name,
        kind: Kind::Get,
        params: &[],
        ret: Some(("pVal", ty)),
        doc,
    }
}

const fn put(id: i32, name: &'static str, ty: Ty, doc: &'static str) -> Member {
    let params: &'static [(&'static str, Ty)] = match ty {
        Ty::Bstr => &[("pVal", Ty::Bstr)],
        _ => &[("pVal", Ty::Double)],
    };
    Member {
        id,
        name,
        kind: Kind::Put,
        params,
        ret: None,
        doc,
    }
}

const fn method(
    id: i32,
    name: &'static str,
    params: &'static [(&'static str, Ty)],
    ret: Option<(&'static str, Ty)>,
    doc: &'static str,
) -> Member {
    Member {
        id,
        name,
        kind: Kind::Method,
        params,
        ret,
        doc,
    }
}

/// One type of the library.
pub enum TypeDef {
    /// A dual interface.
    Dual {
        name: &'static str,
        iid: GUID,
        doc: &'static str,
        members: &'static [Member],
    },
    /// An outgoing dispinterface.
    Events {
        name: &'static str,
        iid: GUID,
        doc: &'static str,
        members: &'static [Member],
    },
    /// A coclass: default interface, source interface.
    Class {
        name: &'static str,
        clsid: GUID,
        doc: &'static str,
        flags: u32,
        default: &'static str,
        source: Option<&'static str>,
    },
}

impl TypeDef {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Dual { name, .. } | Self::Events { name, .. } | Self::Class { name, .. } => name,
        }
    }
}

const AGG: u32 = TYPEFLAG_FCANCREATE | TYPEFLAG_FAGGREGATABLE;

/// The types in the stock library's order.
pub static TYPES: &[TypeDef] = &[
    TypeDef::Class {
        name: "ActionImage",
        clsid: GUID::from_u128(0x80215dfa_2b8e_4e4e_aad5_ac2be751b61b),
        doc: "ActionImage Class",
        flags: AGG,
        default: "IActionImage",
        source: None,
    },
    TypeDef::Dual {
        name: "IActionImage",
        iid: GUID::from_u128(0xe1a1f616_b5cb_4fd9_b9af_33e5f7ccdb8d),
        doc: "IActionImage Interface",
        members: &[
            get(
                1,
                "Id",
                Ty::Bstr,
                "String identifier for the action image. Matches the corresponding action identifier.",
            ),
            put(
                1,
                "Id",
                Ty::Bstr,
                "String identifier for the action image. Matches the corresponding action identifier.",
            ),
            get(
                2,
                "Type",
                Ty::Long,
                "Type of action image: 1 file, 2 resource, 3 data.",
            ),
            get(3, "FilePath", Ty::Bstr, "Full path to file with image."),
            get(4, "Index", Ty::Long, "Index in a multi-image bitmap."),
            get(
                5,
                "ResourceId",
                Ty::Bstr,
                "Resource identifier in a unmanaged assembly file.",
            ),
            get(
                6,
                "ResourceType",
                Ty::Bstr,
                "Resource type in a  unmanaged assembly file.",
            ),
            get(
                7,
                "ImageArray",
                Ty::Variant,
                "Byte array with raw image data.",
            ),
            method(
                8,
                "SetImageFile",
                &[("fileName", Ty::Bstr), ("Index", Ty::Long)],
                None,
                "Reference action image in image file.",
            ),
            method(
                9,
                "SetImageResource",
                &[
                    ("fileName", Ty::Bstr),
                    ("resId", Ty::Bstr),
                    ("resType", Ty::Bstr),
                    ("Index", Ty::Long),
                ],
                None,
                "Reference action image in a unmanaged assembly file.",
            ),
            method(
                10,
                "SetImageData",
                &[("ImageArray", Ty::Variant), ("Index", Ty::Long)],
                None,
                "Export action image in a byte array.",
            ),
        ],
    },
    TypeDef::Class {
        name: "ActionNode",
        clsid: GUID::from_u128(0x82361188_13a6_4a86_b5a5_e69c44234b28),
        doc: "ActionNode Class",
        flags: AGG,
        default: "IActionNode",
        source: None,
    },
    TypeDef::Dual {
        name: "IActionNode",
        iid: GUID::from_u128(0xd4c8448b_8c99_4512_b8e9_cd0c3a5967bc),
        doc: "IActionNode Interface",
        members: &[
            get(1, "Id", Ty::Bstr, "Action string identifier"),
            put(1, "Id", Ty::Bstr, "Action string identifier"),
            get(2, "Label", Ty::Bstr, "Name of action"),
            put(2, "Label", Ty::Bstr, "Name of action"),
            get(3, "Description", Ty::Bstr, "Description of action"),
            put(3, "Description", Ty::Bstr, "Description of action"),
        ],
    },
    TypeDef::Class {
        name: "AngleAxis",
        clsid: GUID::from_u128(0x512a6c3e_3010_401b_8623_e413e2acc138),
        doc: "AngleAxis Class",
        flags: AGG,
        default: "IAngleAxis",
        source: None,
    },
    TypeDef::Dual {
        name: "IAngleAxis",
        iid: GUID::from_u128(0x1ef2baff_54e9_4706_9f61_078f7134fd35),
        doc: "IAngleAxis Interface",
        members: &[
            get(1, "X", Ty::Double, " x axis"),
            put(1, "X", Ty::Double, " x axis"),
            get(2, "Y", Ty::Double, " y axis"),
            put(2, "Y", Ty::Double, " y axis"),
            get(3, "Z", Ty::Double, " z axis"),
            put(3, "Z", Ty::Double, " z axis"),
            get(
                4,
                "Angle",
                Ty::Double,
                " rotation angle around the unit vector [X,Y,Z]",
            ),
            put(
                4,
                "Angle",
                Ty::Double,
                " rotation angle around the unit vector [X,Y,Z]",
            ),
        ],
    },
    TypeDef::Class {
        name: "Vector3D",
        clsid: GUID::from_u128(0x740a7479_c7c1_44da_8a84_b5de63c78b32),
        doc: "Vector3D Class",
        flags: AGG,
        default: "IVector3D",
        source: None,
    },
    TypeDef::Dual {
        name: "IVector3D",
        iid: GUID::from_u128(0x8c2aa71d_2b23_43f5_a6ed_4df57e9cd8d5),
        doc: "IVector3D Interface",
        members: &[
            get(1, "X", Ty::Double, " x value"),
            put(1, "X", Ty::Double, " x value"),
            get(2, "Y", Ty::Double, " y value"),
            put(2, "Y", Ty::Double, " y value"),
            get(3, "Z", Ty::Double, " z value"),
            put(3, "Z", Ty::Double, " z value"),
            get(4, "Length", Ty::Double, "property Length"),
            put(4, "Length", Ty::Double, "property Length"),
        ],
    },
    TypeDef::Events {
        name: "_ISensorEvents",
        iid: GUID::from_u128(0xe6929a4a_6f41_46c6_9252_a8cc53472cb1),
        doc: "_ISensorEvents Interface",
        members: &[method(
            1,
            "SensorInput",
            &[],
            None,
            "method SensorInput is fired when new input data is available",
        )],
    },
    TypeDef::Class {
        name: "Sensor",
        clsid: GUID::from_u128(0x85004b00_1aa7_4777_b1ce_8427301b942d),
        doc: "Sensor Class",
        flags: AGG,
        default: "ISensor",
        source: Some("_ISensorEvents"),
    },
    TypeDef::Dual {
        name: "ISensor",
        iid: GUID::from_u128(0xf3a6775e_6fa1_4829_bf32_5b045c29078f),
        doc: "ISensor Interface",
        members: &[
            get(
                1,
                "Translation",
                Ty::Iface("IVector3D"),
                "translation vector",
            ),
            get(
                2,
                "Rotation",
                Ty::Iface("IAngleAxis"),
                "rotation angle axis",
            ),
            get(3, "Device", Ty::Dispatch, "the parent device"),
            get(4, "Period", Ty::Double, "normalized event period in ms"),
        ],
    },
    TypeDef::Events {
        name: "_IKeyboardEvents",
        iid: GUID::from_u128(0x6b6bb0a8_4491_40cf_b1a9_c15a801fe151),
        doc: "_IKeyboardEvents Interface",
        members: &[
            method(
                1,
                "KeyDown",
                &[("keyCode", Ty::Int)],
                None,
                "method KeyDown is fired when a button is pressed",
            ),
            method(
                2,
                "KeyUp",
                &[("keyCode", Ty::Int)],
                None,
                "method KeyUp is fired when a button is released",
            ),
        ],
    },
    TypeDef::Class {
        name: "Keyboard",
        clsid: GUID::from_u128(0x25bbe090_583a_4903_a61b_d0ec629ac4ec),
        doc: "Keyboard Class",
        flags: AGG,
        default: "IKeyboard",
        source: Some("_IKeyboardEvents"),
    },
    TypeDef::Dual {
        name: "IKeyboard",
        iid: GUID::from_u128(0xd6f968e7_2993_48d7_af24_8b602d925b2c),
        doc: "IKeyboard Interface",
        members: &[
            get(1, "Keys", Ty::Long, "the number of keys on the keyboard"),
            get(
                2,
                "ProgrammableKeys",
                Ty::Long,
                "the number of keys that can be reprogrammed",
            ),
            method(
                3,
                "GetKeyLabel",
                &[("key", Ty::Long)],
                Some(("Label", Ty::Bstr)),
                "the key label",
            ),
            method(
                4,
                "GetKeyName",
                &[("key", Ty::Long)],
                Some(("name", Ty::Bstr)),
                "the key name",
            ),
            get(5, "Device", Ty::Dispatch, "the parent device"),
            method(
                6,
                "IsKeyDown",
                &[("key", Ty::Long)],
                Some(("isDown", Ty::Bool)),
                "returns whether the key is pressed",
            ),
            method(
                7,
                "IsKeyUp",
                &[("key", Ty::Long)],
                Some(("isUp", Ty::Bool)),
                "returns up state of the key",
            ),
        ],
    },
    TypeDef::Events {
        name: "_ISimpleDeviceEvents",
        iid: GUID::from_u128(0x8fe3a216_e235_49a6_9136_f9d81fdadef5),
        doc: "_ISimpleDeviceEvents Interface",
        members: &[
            method(
                1,
                "DeviceChange",
                &[("reserved", Ty::Long)],
                None,
                "method DeviceChange is fired when the input device has changed",
            ),
            method(
                2,
                "ActionExecute",
                &[("Id", Ty::Bstr), ("pressed", Ty::Bool)],
                None,
                "method ActionExecute is fired when the an application action is to be executed",
            ),
        ],
    },
    TypeDef::Class {
        name: "Device",
        clsid: GUID::from_u128(0x82c5ab54_c92c_4d52_aac5_27e25e22604c),
        doc: "Device Class",
        flags: TYPEFLAG_FCANCREATE,
        default: "ISimpleDevice",
        source: Some("_ISimpleDeviceEvents"),
    },
    TypeDef::Dual {
        name: "ISimpleDevice",
        iid: GUID::from_u128(0xcb3bf65e_0816_482a_bb11_64af1e837812),
        doc: "ISimpleDevice Interface",
        members: &[
            method(
                1,
                "Connect",
                &[],
                None,
                "method Connect creates a connection to the 3Dconnexion device",
            ),
            method(
                2,
                "Disconnect",
                &[],
                None,
                "method Disconnect disconnects from the 3dconnexion device",
            ),
            get(
                3,
                "Sensor",
                Ty::Iface("ISensor"),
                "property this device's Sensor",
            ),
            get(
                4,
                "Keyboard",
                Ty::Iface("IKeyboard"),
                "property this device's Keyboard",
            ),
            get(5, "Type", Ty::Long, "property 3Dconnexion device type"),
            get(
                6,
                "IsConnected",
                Ty::Bool,
                "property 3Dconnexion device connected",
            ),
            method(
                7,
                "LoadPreferences",
                &[("PreferencesName", Ty::Bstr)],
                None,
                "method LoadPreferences associates a configuration with this device",
            ),
            method(
                8,
                "WriteActions",
                &[("varActions", Ty::Variant)],
                None,
                "Export array of application actions",
            ),
            method(
                9,
                "WriteImages",
                &[("varImages", Ty::Variant)],
                None,
                "Export array of application action images",
            ),
        ],
    },
    TypeDef::Class {
        name: "TDxInfo",
        clsid: GUID::from_u128(0x1a960ece_0e57_4a68_b694_8373114f1ff4),
        doc: "TDxInfo Class",
        flags: TYPEFLAG_FCANCREATE,
        default: "ITDxInfo",
        source: None,
    },
    TypeDef::Dual {
        name: "ITDxInfo",
        iid: GUID::from_u128(0x00612962_8fb6_47b2_bf98_4e8c0ff5f559),
        doc: "ITDxInfo Interface",
        members: &[method(
            1,
            "RevisionNumber",
            &[],
            Some(("revision", Ty::Bstr)),
            "method returns the TDxInput revision number as x.y.z.r",
        )],
    },
];

/// The syskind of a target architecture (`CARGO_CFG_TARGET_ARCH` values).
pub fn syskind(arch: &str) -> SYSKIND {
    if arch == "x86" { SYS_WIN32 } else { SYS_WIN64 }
}

/// Owns the type descriptions a `FUNCDESC` points into. Boxed, so that
/// they stay where they are when the vector grows.
#[allow(clippy::vec_box)]
struct Descs {
    nodes: Vec<Box<TYPEDESC>>,
}

impl Descs {
    fn base(&mut self, ty: Ty, refs: &dyn Fn(&str) -> u32) -> TYPEDESC {
        let vt = |vt: VARENUM| TYPEDESC {
            Anonymous: TYPEDESC_0 { hreftype: 0 },
            vt,
        };
        match ty {
            Ty::Bool => vt(VT_BOOL),
            Ty::Long => vt(VT_I4),
            Ty::Int => vt(VT_INT),
            Ty::Double => vt(VT_R8),
            Ty::Bstr => vt(VT_BSTR),
            Ty::Variant => vt(VT_VARIANT),
            Ty::Dispatch => vt(VT_DISPATCH),
            Ty::Iface(name) => {
                let inner = Box::new(TYPEDESC {
                    Anonymous: TYPEDESC_0 {
                        hreftype: refs(name),
                    },
                    vt: VT_USERDEFINED,
                });
                let p: *const TYPEDESC = &*inner;
                self.nodes.push(inner);
                TYPEDESC {
                    Anonymous: TYPEDESC_0 {
                        lptdesc: p.cast_mut(),
                    },
                    vt: VT_PTR,
                }
            }
        }
    }

    fn pointer(&mut self, ty: Ty, refs: &dyn Fn(&str) -> u32) -> TYPEDESC {
        let inner = Box::new(self.base(ty, refs));
        let p: *const TYPEDESC = &*inner;
        self.nodes.push(inner);
        TYPEDESC {
            Anonymous: TYPEDESC_0 {
                lptdesc: p.cast_mut(),
            },
            vt: VT_PTR,
        }
    }
}

fn elem(tdesc: TYPEDESC, flags: u16) -> ELEMDESC {
    ELEMDESC {
        tdesc,
        Anonymous: ELEMDESC_0 {
            paramdesc: PARAMDESC {
                pparamdescex: std::ptr::null_mut(),
                wParamFlags: PARAMFLAGS(flags),
            },
        },
    }
}

fn add_member(
    info: &ICreateTypeInfo,
    index: u32,
    m: &Member,
    funckind: FUNCKIND,
    refs: &dyn Fn(&str) -> u32,
) -> Result<()> {
    let mut descs = Descs { nodes: Vec::new() };
    let mut params: Vec<ELEMDESC> = m
        .params
        .iter()
        .map(|&(_, ty)| elem(descs.base(ty, refs), PARAMFLAG_FIN))
        .collect();
    if let Some((_, ty)) = m.ret {
        params.push(elem(
            descs.pointer(ty, refs),
            PARAMFLAG_FOUT | PARAMFLAG_FRETVAL,
        ));
    }
    let invkind: INVOKEKIND = match m.kind {
        Kind::Method => INVOKE_FUNC,
        Kind::Get => INVOKE_PROPERTYGET,
        Kind::Put => INVOKE_PROPERTYPUT,
    };
    let desc = FUNCDESC {
        memid: m.id,
        lprgscode: std::ptr::null_mut(),
        lprgelemdescParam: params.as_mut_ptr(),
        funckind,
        invkind,
        callconv: CALLCONV(CC_STDCALL.0),
        cParams: params.len() as i16,
        cParamsOpt: 0,
        oVft: 0,
        cScodes: 0,
        elemdescFunc: elem(
            TYPEDESC {
                Anonymous: TYPEDESC_0 { hreftype: 0 },
                vt: VT_HRESULT,
            },
            0,
        ),
        wFuncFlags: Default::default(),
    };
    // SAFETY: `desc` and everything it points to live until the call
    // returns; the library copies them.
    unsafe { info.AddFuncDesc(index, &desc)? };
    // A put's value parameter has no name of its own in a library.
    let mut names = vec![HSTRING::from(m.name)];
    if m.kind != Kind::Put {
        names.extend(m.params.iter().map(|&(n, _)| HSTRING::from(n)));
        names.extend(m.ret.iter().map(|&(n, _)| HSTRING::from(n)));
    }
    let names: Vec<PCWSTR> = names.iter().map(|n| PCWSTR(n.as_ptr())).collect();
    // SAFETY: the names live until the calls return.
    unsafe {
        info.SetFuncAndParamNames(index, &names)?;
        info.SetFuncDocString(index, &HSTRING::from(m.doc))?;
    }
    Ok(())
}

fn add_ref(info: &ICreateTypeInfo, target: &ITypeInfo) -> Result<u32> {
    let mut href = 0;
    // SAFETY: a valid out pointer (the binding declares it `*const`).
    unsafe { info.AddRefTypeInfo(target, &raw mut href)? };
    Ok(href)
}

/// Builds the library; `file`, when given, is where `save` writes it.
pub fn build(syskind: SYSKIND, file: &Path, save: bool) -> Result<ITypeLib> {
    // SAFETY: plain COM calls with valid arguments throughout; COM must be
    // initialized on this thread, which both callers do.
    unsafe {
        let lib: ICreateTypeLib2 = CreateTypeLib2(syskind, &HSTRING::from(file.as_os_str()))?;
        lib.SetGuid(&LIBID)?;
        lib.SetName(&HSTRING::from("TDxInput"))?;
        lib.SetDocString(&HSTRING::from(LIB_DOC))?;
        lib.SetVersion(1, 0)?;
        lib.SetLcid(0)?;
        lib.SetLibFlags(LIBFLAG_FHASDISKIMAGE)?;
        let stdole: ITypeLib = LoadRegTypeLib(&STDOLE, 2, 0, 0)?;
        let idispatch = stdole.GetTypeInfoOfGuid(&IDispatchIid)?;

        // Create every type first, so coclasses and properties can refer to
        // interfaces that come later.
        let mut infos: Vec<ICreateTypeInfo> = Vec::new();
        for t in TYPES {
            let kind: TYPEKIND = match t {
                TypeDef::Dual { .. } => TKIND_INTERFACE,
                TypeDef::Events { .. } => TKIND_DISPATCH,
                TypeDef::Class { .. } => TKIND_COCLASS,
            };
            infos.push(lib.CreateTypeInfo(&HSTRING::from(t.name()), kind)?);
        }
        let find = |name: &str| -> ITypeInfo {
            let i = TYPES
                .iter()
                .position(|t| t.name() == name)
                .expect("known type");
            infos[i].cast().expect("ITypeInfo")
        };
        // MIDL aligns coclasses and interfaces to the pointer size, as the
        // stock library has it (8 on x64, 4 on x86); dispinterfaces stay 4.
        let align = if syskind == SYS_WIN32 { 4 } else { 8 };
        for (t, info) in TYPES.iter().zip(&infos) {
            if !matches!(t, TypeDef::Events { .. }) {
                info.SetAlignment(align)?;
            }
            let refs = |name: &str| add_ref(info, &find(name)).unwrap_or(0);
            match t {
                TypeDef::Dual {
                    iid, doc, members, ..
                } => {
                    info.SetGuid(iid)?;
                    info.SetDocString(&HSTRING::from(*doc))?;
                    info.SetTypeFlags(TYPEFLAG_FDUAL | TYPEFLAG_FOLEAUTOMATION)?;
                    let base = add_ref(info, &idispatch)?;
                    info.AddImplType(0, base)?;
                    for (i, m) in members.iter().enumerate() {
                        add_member(info, i as u32, m, FUNC_PUREVIRTUAL, &refs)?;
                    }
                }
                TypeDef::Events {
                    iid, doc, members, ..
                } => {
                    info.SetGuid(iid)?;
                    info.SetDocString(&HSTRING::from(*doc))?;
                    let base = add_ref(info, &idispatch)?;
                    info.AddImplType(0, base)?;
                    for (i, m) in members.iter().enumerate() {
                        add_member(info, i as u32, m, FUNC_DISPATCH, &refs)?;
                    }
                }
                TypeDef::Class {
                    clsid,
                    doc,
                    flags,
                    default,
                    source,
                    ..
                } => {
                    info.SetGuid(clsid)?;
                    info.SetDocString(&HSTRING::from(*doc))?;
                    info.SetTypeFlags(*flags)?;
                    info.SetVersion(1, 0)?;
                    info.AddImplType(0, refs(default))?;
                    info.SetImplTypeFlags(0, IMPLTYPEFLAGS(IMPLTYPEFLAG_FDEFAULT))?;
                    if let Some(source) = source {
                        info.AddImplType(1, refs(source))?;
                        info.SetImplTypeFlags(
                            1,
                            IMPLTYPEFLAGS(IMPLTYPEFLAG_FDEFAULT | IMPLTYPEFLAG_FSOURCE),
                        )?;
                    }
                }
            }
        }
        for info in &infos {
            info.LayOut()?;
        }
        if save {
            lib.SaveAllChanges()?;
        }
        lib.cast()
    }
}

/// IID_IDispatch.
#[allow(non_upper_case_globals)]
const IDispatchIid: GUID = GUID::from_u128(0x00020400_0000_0000_c000_000000000046);
