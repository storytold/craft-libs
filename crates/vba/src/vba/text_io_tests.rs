use super::{builtins, parser, value::Value};
#[test]
fn strconv_case_and_ansi_conversion_are_defined() {
    let mut seed = 1;
    let conv = |args: &[Value], seed: &mut u64| builtins::call("StrConv", args, 0, false, seed).expect("defined intrinsic").expect("valid conversion");
    assert_eq!(conv(&[Value::str("olá"), Value::Int(1)], &mut seed), Value::str("OLÁ"));
    assert_eq!(conv(&[Value::str("hELLO wORLD"), Value::Int(3)], &mut seed), Value::str("Hello World"));
}
#[test]
fn sequential_file_statements_parse_as_language_instructions() {
    let source = "Sub Main()\nDim s As String\nOpen \"x\" For Output As #1\nPrint #1, \"hello\"; Tab(10); 42\nClose #1\nOpen \"x\" For Input As #1\nLine Input #1, s\nClose #1\nOpen \"x\" For Append As #1\nPrint #1, Spc(2); s;\nClose #1\nEnd Sub";
    assert!(parser::parse_module("M", source).is_ok());
}
fn convert(args: &[Value]) -> Value {
    super::strconv::convert(args).unwrap()
}
#[test]
fn ansi_conversion_remains_string_and_preserves_even_and_odd_byte_images() {
    let mut seed = 1;
    for text in ["café", "abc", ""] {
        let encoded = convert(&[Value::str(text), Value::Int(128), Value::Long(1033)]);
        assert_eq!(builtins::call("VarType", std::slice::from_ref(&encoded), 0, false, &mut seed).unwrap().unwrap(), Value::Int(8));
        assert_eq!(builtins::call("TypeName", std::slice::from_ref(&encoded), 0, false, &mut seed).unwrap().unwrap(), Value::str("String"));
        assert_eq!(builtins::call("LenB", std::slice::from_ref(&encoded), 0, false, &mut seed).unwrap().unwrap(), Value::Long(text.chars().count() as i32));
        let copy = builtins::call("CStr", std::slice::from_ref(&encoded), 0, false, &mut seed).unwrap().unwrap();
        assert_eq!(super::strconv::bytes(&copy).unwrap(), super::strconv::bytes(&encoded).unwrap());
        assert_eq!(convert(&[encoded, Value::Int(64), Value::Long(1033)]), Value::str(text));
    }
    assert_eq!(super::strconv::bytes(&convert(&[Value::str("café"), Value::Int(128), Value::Long(1033)])).unwrap(), [99, 97, 102, 233]);
}
#[test]
fn strconv_byte_arrays_and_explicit_codepages_roundtrip() {
    use super::value::Array;
    use std::{cell::RefCell, rc::Rc};
    let mut array = Array::from_vec(vec![Value::Byte(99), Value::Byte(97), Value::Byte(102), Value::Byte(233)], 0);
    array.element = Some("Byte".into());
    assert_eq!(convert(&[Value::Array(Rc::new(RefCell::new(array))), Value::Int(64), Value::Long(1033)]), Value::str("café"));
    for (lcid, text) in [(1049, "Привет"), (1055, "ışık"), (1041, "日本語"), (2052, "中文"), (1028, "繁體"), (1042, "한국어")] {
        let encoded = convert(&[Value::str(text), Value::Int(128), Value::Long(lcid)]);
        assert_eq!(convert(&[encoded, Value::Int(64), Value::Long(lcid)]), Value::str(text));
    }
}
#[test]
fn strconv_locale_case_width_and_kana_combinations() {
    assert_eq!(convert(&[Value::str("i ı"), Value::Int(1), Value::Long(1055)]), Value::str("İ I"));
    assert_eq!(convert(&[Value::str("I İ"), Value::Int(2), Value::Long(1055)]), Value::str("ı i"));
    assert_eq!(convert(&[Value::str("HELLO-WORLD\tNEW\0WORD"), Value::Int(3)]), Value::str("Hello-world\tNew\0Word"));
    assert_eq!(convert(&[Value::str("abc ｶﾞ"), Value::Int(5), Value::Long(1041)]), Value::str("ＡＢＣ　ガ"));
    assert_eq!(convert(&[Value::str("ＡＢＣ　ガ"), Value::Int(8), Value::Long(1041)]), Value::str("ABC ｶﾞ"));
    assert_eq!(convert(&[Value::str("ひらがな"), Value::Int(16), Value::Long(1041)]), Value::str("ヒラガナ"));
    assert_eq!(convert(&[Value::str("ヒラガナ"), Value::Int(32), Value::Long(1041)]), Value::str("ひらがな"));
}
#[test]
fn strconv_errors_do_not_silently_accept_conflicting_modes_or_unrepresentable_data() {
    for flags in [12, 48, 192, 256, -1] {
        assert_eq!(super::strconv::convert(&[Value::str("x"), Value::Int(flags), Value::Long(1033)]).unwrap_err().number, 5);
    }
    for flags in [4, 8, 16, 32] {
        assert_eq!(super::strconv::convert(&[Value::str("x"), Value::Int(flags), Value::Long(1033)]).unwrap_err().number, 5);
    }
    assert_eq!(super::strconv::convert(&[Value::str("x"), Value::Int(1), Value::Long(123456)]).unwrap_err().number, 5);
    assert_eq!(super::strconv::convert(&[Value::str("日本"), Value::Int(128), Value::Long(1033)]).unwrap_err().number, 5);
    assert_eq!(super::strconv::convert(&[Value::Error(2001), Value::Int(1)]).unwrap_err().number, 13);
    assert_eq!(convert(&[Value::Null, Value::Int(1)]), Value::Null);
    assert_eq!(super::strconv::convert(&[]).unwrap_err().number, 449);
}

#[test]
fn regional_ansi_bytes_match_windows_pages() {
    for (lcid, text, byte) in [
        (1046, "ç", 0xe7),
        (2070, "ã", 0xe3),
        (2058, "ñ", 0xf1),
        (1045, "Ł", 0xa3),
        (1058, "Я", 0xdf),
        (1032, "Ω", 0xd9),
        (1037, "א", 0xe0),
        (1025, "ا", 0xc7),
        (1062, "Ā", 0xc2),
        (1066, "Đ", 0xd0),
        (1054, "ก", 0xa1),
    ] {
        let encoded = convert(&[Value::str(text), Value::Int(128), Value::Long(lcid)]);
        assert_eq!(super::strconv::bytes(&encoded).unwrap(), [byte], "LCID {lcid}");
        assert_eq!(convert(&[encoded, Value::Int(64), Value::Long(lcid)]), Value::str(text));
    }
}

#[test]
fn regional_ansi_bom_is_data_and_invalid_sequences_fail() {
    let packed = |v: &[u8]| Value::Str(super::text::Text::packed(v.to_vec()));
    assert_eq!(convert(&[packed(&[0xef, 0xbb, 0xbf, 0, 0xe7]), Value::Int(64), Value::Long(1046)]), Value::str("ï»¿\0ç"));
    assert_eq!(super::strconv::convert(&[packed(&[0x82]), Value::Int(64), Value::Long(1041)]).unwrap_err().number, 5);
    assert_eq!(super::strconv::convert(&[Value::str("Ω"), Value::Int(128), Value::Long(1046)]).unwrap_err().number, 5);
}

#[test]
fn regional_case_and_kana_preserve_context() {
    let map = |s: &str, flags, id| convert(&[Value::str(s), Value::Int(flags), Value::Long(id)]);
    assert_eq!(map("ΟΣ ΚΟΣΜΟΣ", 2, 1032), Value::str("ος κοσμος"));
    assert_eq!(map("ΟΣ ΚΟΣΜΟΣ", 3, 1032), Value::str("Ος Κοσμος"));
    assert_eq!(map("istanbul izmir", 3, 1055), Value::str("İstanbul İzmir"));
    assert_eq!(map("iı", 1, 1068), Value::str("İI"));
    assert_eq!(map("｡ｶﾞ､", 32, 1041), Value::str("｡が､"));
    assert_eq!(map("a ｶﾞｯﾂﾎﾟｰｽﾞ", 32, 1041), Value::str("a がっつぽーず"));
    assert_eq!(map("São JOÃO\tD'ÁGUA", 3, 1046), Value::str("São João\tD'água"));
}

#[test]
fn omitted_locale_matches_default_marker() {
    let s = Value::str("i teste");
    assert_eq!(convert(&[s.clone(), Value::Int(1)]), convert(&[s, Value::Int(1), Value::Long(0x400)]));
}
