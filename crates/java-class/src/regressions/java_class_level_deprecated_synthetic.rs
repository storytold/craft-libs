use crate::java_class;

fn u16b(out: &mut Vec<u8>, n: u16) {
    out.extend_from_slice(&n.to_be_bytes());
}

fn u32b(out: &mut Vec<u8>, n: u32) {
    out.extend_from_slice(&n.to_be_bytes());
}

fn utf8(out: &mut Vec<u8>, text: &str) {
    out.push(1);
    u16b(out, text.len() as u16);
    out.extend_from_slice(text.as_bytes());
}

fn attr(name: u16, info: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    u16b(&mut out, name);
    u32b(&mut out, info.len() as u32);
    out.extend_from_slice(info);
    out
}

fn fixture(with_deprecated: bool, with_synthetic: bool) -> Vec<u8> {
    let mut out = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 52];
    // constant pool count = 7 (indices 1..6)
    u16b(&mut out, 7);
    utf8(&mut out, "X"); // 1
    out.push(7);
    u16b(&mut out, 1); // 2 this class
    utf8(&mut out, "java/lang/Object"); // 3
    out.push(7);
    u16b(&mut out, 3); // 4 superclass
    utf8(&mut out, "Deprecated"); // 5
    utf8(&mut out, "Synthetic"); // 6

    u16b(&mut out, 0x0021); // access
    u16b(&mut out, 2); // this
    u16b(&mut out, 4); // super
    u16b(&mut out, 0); // interfaces
    u16b(&mut out, 0); // fields
    u16b(&mut out, 0); // methods

    let mut known = Vec::new();
    if with_deprecated {
        known.push(attr(5, &[]));
    }
    if with_synthetic {
        known.push(attr(6, &[]));
    }
    u16b(&mut out, known.len() as u16);
    for a in &known {
        out.extend_from_slice(a);
    }
    out
}

#[test]
fn class_level_deprecated_and_synthetic_attributes_are_retained() {
    let parsed = java_class::parse(&fixture(true, true)).unwrap();
    assert!(parsed.warnings.is_empty(), "{:?}", parsed.warnings);
    assert!(parsed.deprecated, "Deprecated class attribute was dropped");
    assert!(parsed.synthetic_attr, "Synthetic class attribute was dropped");

    let parsed = java_class::parse(&fixture(false, false)).unwrap();
    assert!(!parsed.deprecated);
    assert!(!parsed.synthetic_attr);
}

#[test]
fn class_level_deprecated_and_synthetic_do_not_affect_members() {
    let parsed = java_class::parse(&fixture(true, true)).unwrap();
    assert!(parsed.fields.is_empty());
    assert!(parsed.methods.is_empty());
}
