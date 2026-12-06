use crate::java_class::parse;
use crate::java_ops;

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

/// An `int` value loaded with `ldc` and a `long` one loaded with `ldc2_w`, each also named by a
/// field's `ConstantValue`. Both are `Dynamic` constants over two bootstrap methods.
fn class() -> Vec<u8> {
    let mut pool = Vec::new();
    // 1..=4: this class and its superclass.
    utf8(&mut pool, "p/Condy");
    pool.extend([7, 0, 1]);
    utf8(&mut pool, "java/lang/Object");
    pool.extend([7, 0, 3]);
    // 5..=17: the bootstrap method, a static `Integer.valueOf`.
    utf8(&mut pool, "bs");
    utf8(&mut pool, "(Ljava/lang/invoke/MethodHandles$Lookup;Ljava/lang/String;Ljava/lang/Class;)Ljava/lang/Object;");
    utf8(&mut pool, "java/lang/Integer");
    pool.extend([7, 0, 7]);
    utf8(&mut pool, "valueOf");
    utf8(&mut pool, "(I)Ljava/lang/Integer;");
    pool.extend([12, 0, 9, 0, 10]);
    pool.extend([10, 0, 8, 0, 11]);
    utf8(&mut pool, "get");
    utf8(&mut pool, "()I");
    pool.extend([12, 0, 5, 0, 6]);
    pool.extend([10, 0, 2, 0, 15]);
    pool.extend([15, 6, 0, 16]);
    // 18..=21: the int value `answer:I` over bootstrap 0.
    utf8(&mut pool, "answer");
    utf8(&mut pool, "I");
    pool.extend([12, 0, 18, 0, 19]);
    pool.extend([17, 0, 0, 0, 20]);
    // 22..=25: attributes and the field name.
    utf8(&mut pool, "Code");
    utf8(&mut pool, "ConstantValue");
    utf8(&mut pool, "BootstrapMethods");
    utf8(&mut pool, "ANSWER");
    // 26..=32: the long value `count:J` over bootstrap 1 and its field and method.
    utf8(&mut pool, "count");
    utf8(&mut pool, "J");
    pool.extend([12, 0, 26, 0, 27]);
    pool.extend([17, 0, 1, 0, 28]);
    utf8(&mut pool, "COUNT");
    utf8(&mut pool, "getCount");
    utf8(&mut pool, "()J");

    let mut bytes = vec![0xca, 0xfe, 0xba, 0xbe, 0, 0, 0, 55, 0, 33];
    bytes.extend(pool);
    // public super; this, super, no interfaces.
    for word in [0x0021u16, 2, 4, 0] {
        u16b(&mut bytes, word);
    }
    // Two static final fields, each with a Dynamic `ConstantValue`.
    u16b(&mut bytes, 2);
    for (name, descriptor, value) in [(25u16, 19u16, 21u16), (30, 27, 29)] {
        for word in [0x0019, name, descriptor, 1, 23] {
            u16b(&mut bytes, word);
        }
        u32b(&mut bytes, 2);
        u16b(&mut bytes, value);
    }
    // `bs` returns 0, `get` loads the int constant and `getCount` the long one.
    let methods = [(5u16, 6u16, vec![0x03, 0xb8, 0, 12, 0xb0], 3u16), (13, 14, vec![0x12, 21, 0xac], 0), (31, 32, vec![0x14, 0, 29, 0xad], 0)];
    u16b(&mut bytes, methods.len() as u16);
    for (name, descriptor, code, locals) in methods {
        for word in [0x0009, name, descriptor, 1, 22] {
            u16b(&mut bytes, word);
        }
        u32b(&mut bytes, 12 + code.len() as u32);
        u16b(&mut bytes, 1);
        u16b(&mut bytes, locals);
        u32b(&mut bytes, code.len() as u32);
        bytes.extend(code);
        u16b(&mut bytes, 0);
        u16b(&mut bytes, 0);
    }
    // One `BootstrapMethods` attribute with the two entries the constants name.
    u16b(&mut bytes, 1);
    u16b(&mut bytes, 24);
    u32b(&mut bytes, 10);
    u16b(&mut bytes, 2);
    for _ in 0..2 {
        u16b(&mut bytes, 17);
        u16b(&mut bytes, 0);
    }
    bytes
}

fn loaded(cf: &crate::java_class::ClassFile, method: &str) -> String {
    let method = cf.methods.iter().find(|m| m.name == method).unwrap();
    let (insns, complete) = java_ops::decode(&method.code.as_ref().unwrap().bytecode, 10);
    assert!(complete);
    cf.format_insn(&insns[0])
}

fn constant_value(cf: &crate::java_class::ClassFile, field: &str) -> String {
    cf.fields.iter().find(|f| f.name == field).unwrap().constant_value.clone().unwrap()
}

#[test]
fn dynamic_constants_are_rendered_with_their_bootstrap_name_and_descriptor() {
    let cf = parse(&class()).unwrap();
    assert!(cf.warnings.is_empty(), "{:?}", cf.warnings);
    let int = loaded(&cf, "get");
    let long = loaded(&cf, "getCount");
    assert!(int.contains(":answer:I"), "{int}");
    assert!(int.contains("#0"), "{int}");
    assert!(long.contains(":count:J"), "{long}");
    assert!(long.contains("#1"), "{long}");
    assert_ne!(int, long);
    // A field's `ConstantValue` names the same constant as the instruction that loads it.
    assert!(int.ends_with(&constant_value(&cf, "ANSWER")), "{int}");
    assert!(long.ends_with(&constant_value(&cf, "COUNT")), "{long}");
}
