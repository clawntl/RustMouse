//! A type library as text, one line per fact, for comparing two libraries
//! (`examples/tlbdump.rs`, `tests/typelib.rs`).

use windows::Win32::System::Com::{
    FUNCDESC, ITypeInfo, ITypeLib, TKIND_COCLASS, TKIND_DISPATCH, TKIND_INTERFACE, TYPEATTR,
    TYPEDESC, VARDESC,
};
use windows::Win32::System::Ole::{LoadTypeLibEx, REGKIND_NONE};
use windows::Win32::System::Variant::{VT_PTR, VT_SAFEARRAY, VT_USERDEFINED};
use windows::core::{BSTR, HSTRING};

fn s(b: &BSTR) -> String {
    String::from_utf16_lossy(b)
}

fn docs(lib: &ITypeLib, index: i32) -> String {
    let (mut name, mut doc, mut file) = (BSTR::new(), BSTR::new(), BSTR::new());
    let mut ctx = 0;
    // SAFETY: valid out pointers.
    let _ = unsafe {
        lib.GetDocumentation(
            index,
            Some(&mut name),
            Some(&mut doc),
            &mut ctx,
            Some(&mut file),
        )
    };
    format!("name={} doc={:?} helpctx={ctx}", s(&name), s(&doc))
}

fn info_docs(info: &ITypeInfo, memid: i32) -> (String, String) {
    let (mut name, mut doc, mut file) = (BSTR::new(), BSTR::new(), BSTR::new());
    let mut ctx = 0;
    // SAFETY: valid out pointers.
    let _ = unsafe {
        info.GetDocumentation(
            memid,
            Some(&mut name),
            Some(&mut doc),
            &mut ctx,
            Some(&mut file),
        )
    };
    (s(&name), s(&doc))
}

fn type_name(info: &ITypeInfo, t: &TYPEDESC) -> String {
    // SAFETY: the union member read is the one `vt` selects.
    unsafe {
        match t.vt {
            VT_PTR => format!("{}*", type_name(info, &*t.Anonymous.lptdesc)),
            VT_SAFEARRAY => format!("SAFEARRAY({})", type_name(info, &*t.Anonymous.lptdesc)),
            VT_USERDEFINED => match info.GetRefTypeInfo(t.Anonymous.hreftype) {
                Ok(r) => info_docs(&r, -1).0,
                Err(_) => "?".into(),
            },
            vt => format!("vt{}", vt.0),
        }
    }
}

fn funcs(info: &ITypeInfo, attr: &TYPEATTR, out: &mut Vec<String>, owner: &str) {
    for i in 0..attr.cFuncs {
        // SAFETY: an index below cFuncs; the desc is released below.
        let Ok(fd) = (unsafe { info.GetFuncDesc(i as u32) }) else {
            continue;
        };
        // SAFETY: a FUNCDESC from GetFuncDesc, read before release.
        let f: &FUNCDESC = unsafe { &*fd };
        let mut names = vec![BSTR::new(); f.cParams as usize + 1];
        let mut got = 0;
        // SAFETY: the buffer holds cParams + 1 names.
        let _ = unsafe { info.GetNames(f.memid, &mut names, &mut got) };
        let (_, doc) = info_docs(info, f.memid);
        let mut params = Vec::new();
        for p in 0..f.cParams as usize {
            // SAFETY: lprgelemdescParam has cParams entries.
            let e = unsafe { &*f.lprgelemdescParam.add(p) };
            // SAFETY: paramdesc is the union member for parameters.
            let flags = unsafe { e.Anonymous.paramdesc.wParamFlags.0 };
            let name = names.get(p + 1).map(s).unwrap_or_default();
            params.push(format!(
                "{} {name} flags={flags:#x}",
                type_name(info, &e.tdesc)
            ));
        }
        out.push(format!(
            "{owner} func memid={} name={} invkind={} funckind={} callconv={} vtbl={} flags={:#x} ret={} opt={} doc={doc:?} params=[{}]",
            f.memid,
            s(&names[0]),
            f.invkind.0,
            f.funckind.0,
            f.callconv.0,
            f.oVft,
            f.wFuncFlags.0,
            type_name(info, &f.elemdescFunc.tdesc),
            f.cParamsOpt,
            params.join(", ")
        ));
        // SAFETY: from GetFuncDesc on this info.
        unsafe { info.ReleaseFuncDesc(fd) };
    }
    for i in 0..attr.cVars {
        // SAFETY: an index below cVars.
        let Ok(vd) = (unsafe { info.GetVarDesc(i as u32) }) else {
            continue;
        };
        // SAFETY: a VARDESC from GetVarDesc.
        let v: &VARDESC = unsafe { &*vd };
        let (name, doc) = info_docs(info, v.memid);
        out.push(format!(
            "{owner} var memid={} name={name} type={} doc={doc:?}",
            v.memid,
            type_name(info, &v.elemdescVar.tdesc)
        ));
        // SAFETY: from GetVarDesc on this info.
        unsafe { info.ReleaseVarDesc(vd) };
    }
}

/// Loads the library in `path` (a .tlb, or a module with it as resource 1)
/// without registering it, and dumps it.
pub fn dump(path: &str) -> windows::core::Result<Vec<String>> {
    // SAFETY: a valid path; REGKIND_NONE only reads the file.
    let lib = unsafe { LoadTypeLibEx(&HSTRING::from(path), REGKIND_NONE)? };
    dump_lib(&lib)
}

/// One line per fact of `lib`.
pub fn dump_lib(lib: &ITypeLib) -> windows::core::Result<Vec<String>> {
    let mut out = Vec::new();
    // SAFETY: the attr is released below.
    unsafe {
        let a = lib.GetLibAttr()?;
        let l = &*a;
        out.push(format!(
            "library guid={:?} lcid={} syskind={} version={}.{} flags={:#x} {}",
            l.guid,
            l.lcid,
            l.syskind.0,
            l.wMajorVerNum,
            l.wMinorVerNum,
            l.wLibFlags,
            docs(lib, -1)
        ));
        lib.ReleaseTLibAttr(a);
    }
    // SAFETY: plain COM calls on a loaded library.
    let count = unsafe { lib.GetTypeInfoCount() };
    for i in 0..count {
        // SAFETY: an index below the count.
        let info = unsafe { lib.GetTypeInfo(i)? };
        // SAFETY: the attr is released at the end of the iteration.
        let a = unsafe { info.GetTypeAttr()? };
        // SAFETY: from GetTypeAttr.
        let t = unsafe { &*a };
        let (name, doc) = info_docs(&info, -1);
        out.push(format!(
            "type {name} kind={} guid={:?} flags={:#x} version={}.{} align={} size={} vtbl={} funcs={} vars={} impls={} doc={doc:?}",
            t.typekind.0,
            t.guid,
            t.wTypeFlags,
            t.wMajorVerNum,
            t.wMinorVerNum,
            t.cbAlignment,
            t.cbSizeInstance,
            t.cbSizeVft,
            t.cFuncs,
            t.cVars,
            t.cImplTypes,
        ));
        for j in 0..t.cImplTypes as u32 {
            // SAFETY: an index below cImplTypes.
            unsafe {
                let href = info.GetRefTypeOfImplType(j)?;
                let r = info.GetRefTypeInfo(href)?;
                let flags = info.GetImplTypeFlags(j)?;
                out.push(format!(
                    "{name} impl {} flags={:#x}",
                    info_docs(&r, -1).0,
                    flags.0
                ));
            }
        }
        if [TKIND_INTERFACE, TKIND_DISPATCH, TKIND_COCLASS].contains(&t.typekind) {
            funcs(&info, t, &mut out, &name);
        }
        // A dual interface: the vtable half as well.
        if t.typekind == TKIND_DISPATCH {
            // SAFETY: -1 asks for the interface half of a dual.
            if let Ok(href) = unsafe { info.GetRefTypeOfImplType(u32::MAX) } {
                // SAFETY: plain COM calls.
                unsafe {
                    let v = info.GetRefTypeInfo(href)?;
                    let va = v.GetTypeAttr()?;
                    out.push(format!(
                        "{name} vtable kind={} vtbl={} funcs={}",
                        (*va).typekind.0,
                        (*va).cbSizeVft,
                        (*va).cFuncs
                    ));
                    funcs(&v, &*va, &mut out, &format!("{name}(vtable)"));
                    v.ReleaseTypeAttr(va);
                }
            }
        }
        // SAFETY: from GetTypeAttr on this info.
        unsafe { info.ReleaseTypeAttr(a) };
    }
    Ok(out)
}
