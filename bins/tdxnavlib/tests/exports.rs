//! The built DLL has the stock names and ordinals.
#![cfg(windows)]

#[test]
fn names_and_ordinals() {
    let built = tidy3dmouse_dllexports::read_built("TDxNavLib.dll");
    let stock: Vec<_> = tidy3dmouse_dllexports::parse(include_str!("../exports.txt"))
        .into_iter()
        .map(|e| (e.ordinal, e.name))
        .collect();
    assert_eq!(built, stock);
}
