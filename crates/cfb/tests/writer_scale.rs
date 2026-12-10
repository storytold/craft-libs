//! The duplicate-name rules that the writer's keyed duplicate check keeps.

use craft_cfb::{Version, Writer};

/// The faster duplicate check still means what sibling comparison means: case-insensitive, also beyond ASCII,
/// per storage (the same name in another storage is fine), and a name that differs only in length is distinct.
#[test]
fn duplicate_names_are_still_rejected() {
    let mut w = Writer::new(Version::V3);
    let a = w.storage(Writer::ROOT, "Alpha", [0; 16]).unwrap();
    assert!(w.stream(Writer::ROOT, "ALPHA", vec![]).is_err(), "case-insensitive");
    assert!(w.stream(Writer::ROOT, "alpha", vec![]).is_err());
    assert!(w.stream(Writer::ROOT, "Alph", vec![]).is_ok());
    assert!(w.stream(Writer::ROOT, "Alpha2", vec![]).is_ok());
    assert!(w.stream(a, "Alpha", vec![]).is_ok(), "same name in another storage");
    assert!(w.stream(a, "Alpha", vec![]).is_err());
    w.stream(Writer::ROOT, "Ünï", vec![]).unwrap();
    assert!(w.stream(Writer::ROOT, "ÜNÏ", vec![]).is_err(), "non-ASCII case");
}
