//! The built DLL has the stock names and ordinals.
#![cfg(windows)]

#[test]
fn names_and_ordinals() {
    let built = rustmouse_dllexports::read_built("TDxNavLib.dll");
    let stock: Vec<_> = rustmouse_dllexports::parse(include_str!("../exports.txt"))
        .into_iter()
        .map(|e| (e.ordinal, e.name))
        .collect();
    assert_eq!(built, stock);
}
