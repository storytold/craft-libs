//! Original UTF-16, BSTR-byte and Date-literal regressions, MIT OR Apache-2.0.
use super::{
    ast::BinOp,
    builtins,
    lexer::{self, Tok},
    value::{Value, VbaError},
};
fn call(name: &str, args: &[Value]) -> Result<Value, VbaError> {
    builtins::call(name, args, 0, false, &mut 1).unwrap()
}
fn get(name: &str, args: &[Value]) -> Value {
    call(name, args).unwrap()
}
fn fail(name: &str, args: &[Value], number: i32) {
    assert_eq!(call(name, args).unwrap_err().number, number);
}
fn book(source: &str) -> crate::fakehost::Book {
    let source = source.to_owned();
    crate::tests::big_stack(move || {
        let p = super::Program::new(&[("M".into(), source)]);
        assert!(p.broken.is_empty(), "{:?}", p.broken);
        let mut h = crate::tests::FakeHost(crate::fakehost::Book::default());
        let mut i = super::Interp::new(&p, &mut h);
        let (m, n) = i.find("Main").unwrap();
        i.run(m, n).unwrap();
        drop(i);
        h.0
    })
}
#[test]
fn v63_character_slices_search_and_signed_words_use_utf16_positions() {
    let s = Value::str("A😀B");
    assert_eq!(get("Len", std::slice::from_ref(&s)), Value::Long(4));
    let left = get("Left", &[s.clone(), Value::Int(3)]);
    assert_eq!(left, Value::str("A😀"));
    assert_eq!(get("Len", &[left]), Value::Long(3));
    assert_eq!(get("Mid", &[s.clone(), Value::Int(4), Value::Int(1)]), Value::str("B"));
    assert_eq!(get("InStr", &[s.clone(), Value::str("B")]), Value::Long(4));
    assert_eq!(get("InStr", &[Value::Int(3), s.clone(), Value::str("B"), Value::Int(0)]), Value::Long(4));
    assert_eq!(get("InStr", &[Value::Int(1), Value::str("A😀B"), Value::str("b"), Value::Int(1)]), Value::Long(4));
    assert_eq!(get("InStr", &[Value::Int(1), Value::str("ΟΣ"), Value::str("ος"), Value::Int(1)]), Value::Long(1));
    assert_eq!(get("StrComp", &[Value::str("ΟΣ"), Value::str("ος"), Value::Int(1)]), Value::Int(0));
    let hi = get("Mid", &[s.clone(), Value::Int(2), Value::Int(1)]);
    let lo = get("Mid", &[s.clone(), Value::Int(3), Value::Int(1)]);
    assert_eq!(get("AscW", std::slice::from_ref(&hi)), Value::Int(0xd83du16 as i16));
    assert_eq!(get("AscW", std::slice::from_ref(&lo)), Value::Int(0xde00u16 as i16));
    assert_eq!(get("ChrW", &[Value::Int(-1)]), get("ChrW", &[Value::Long(65535)]));
    let pair = super::ops::binary(BinOp::Concat, &hi, &lo, false).unwrap();
    assert_eq!(pair, Value::str("😀"));
    let a = get("Left", &[s.clone(), Value::Int(2)]);
    let b = get("Right", &[s.clone(), Value::Int(2)]);
    assert_eq!(super::ops::binary(BinOp::Add, &a, &b, false).unwrap(), s);
    assert_eq!(get("StrComp", &[hi, get("ChrW", &[Value::Long(0xd83e)]), Value::Int(0)]), Value::Int(-1));
}
#[test]
fn v63_byte_operations_keep_odd_lengths_and_roundtrip_binary_data() {
    let a = get("ChrB", &[Value::Int(0)]);
    let b = get("ChrB", &[Value::Int(255)]);
    let c = get("ChrB", &[Value::Int(65)]);
    let t = super::ops::binary(BinOp::Concat, &super::ops::binary(BinOp::Concat, &a, &b, false).unwrap(), &c, false).unwrap();
    assert_eq!(get("LenB", std::slice::from_ref(&t)), Value::Long(3));
    assert_eq!(get("Len", std::slice::from_ref(&t)), Value::Long(1));
    assert_eq!(get("AscB", &[get("MidB", &[t.clone(), Value::Int(2), Value::Int(1)])]), Value::Int(255));
    let l = get("LeftB", &[t.clone(), Value::Int(2)]);
    let r = get("RightB", &[t.clone(), Value::Int(1)]);
    assert_eq!(super::ops::binary(BinOp::Concat, &l, &r, false).unwrap(), t);
    assert_eq!(get("InStrB", &[t.clone(), b]), Value::Long(2));
    assert_eq!(get("InStrB", &[Value::str("ABC"), Value::str("B")]), Value::Long(3));
    assert_eq!(get("LeftB$", &[t.clone(), Value::Int(1)]), a);
    assert_eq!(get("RightB$", &[t, Value::Int(1)]), c);
}
#[test]
fn v63_string_intrinsics_check_null_arity_domains_and_work_bounds() {
    for name in ["Left", "Right", "LeftB", "RightB"] {
        assert_eq!(get(name, &[Value::Null, Value::Int(1)]), Value::Null);
        fail(&format!("{name}$"), &[Value::Null, Value::Int(1)], 94);
        fail(name, &[Value::str("x"), Value::Int(-1)], 5);
        fail(name, &[Value::str("x")], 449);
        fail(name, &[Value::str("x"), Value::Double(2147483648.0)], 6);
    }
    for name in ["Mid", "MidB"] {
        fail(name, &[Value::str("abc"), Value::Int(0)], 5);
    }
    for name in ["ChrW", "ChrW$"] {
        for n in [-32769, 65536] {
            fail(name, &[Value::Long(n)], 5);
        }
    }
    fail("ChrB", &[Value::Int(256)], 5);
    fail("AscW", &[Value::str("")], 5);
    fail("InStrB", &[Value::Int(1), Value::str("A"), Value::str("a"), Value::Int(1)], 5);
    let hay = Value::str("a".repeat(6000));
    let needle = Value::str(format!("{}b", "a".repeat(3000)));
    fail("InStr", &[hay, needle], 7);
}
#[test]
fn v63_date_literals_preserve_type_constants_defaults_and_calendar_values() {
    let b = book(
        r#"Const Day As Date = #12/22/2026#
Function Stamp(Optional d As Date=#12/22/2026 8:30 PM#) As Date
Stamp=d
End Function
Sub Main()
Range("A1").Value=TypeName(Day)
Range("A2").Value=VarType(#2026-12-22#)
Range("A3").Value=Day=#2026/12/22#
Range("A4").Value=Hour(Stamp())
Range("A5").Value=Hour(#12:00 AM#)
Range("A6").Value=Hour(#12:00 PM#)
Range("A7").Value=Year(#1/1/29#)
Range("A8").Value=Year(#1/1/30#)
Range("A9").Value=Month(#February 12, 1969#)
Range("A10").Value=CDbl(#12/29/1899 6:00 AM#)
Range("A11").Value=TypeName(1#)
Range("A12").Value=Day(#12/22/2026#+1)
End Sub"#,
    );
    assert_eq!(b.get("Sheet1", "A1"), serde_json::json!("Date"));
    assert_eq!(b.get("Sheet1", "A3"), serde_json::json!(true));
    for (cell, n) in [("A2", 7.0), ("A4", 20.0), ("A5", 0.0), ("A6", 12.0), ("A7", 2029.0), ("A8", 1930.0), ("A9", 2.0), ("A10", -1.25), ("A12", 23.0)] {
        assert_eq!(b.get("Sheet1", cell).as_f64(), Some(n), "{cell}");
    }
    assert_eq!(b.get("Sheet1", "A11"), serde_json::json!("Double"));
}
#[test]
fn v63_date_literals_do_not_steal_file_numbers_or_accept_bad_dates() {
    let t = lexer::lex("Print #1, #12/22/2026#\nGet #2,, n\nx=1#").unwrap();
    assert_eq!(t.iter().filter(|t| matches!(t.tok, Tok::Hash)).count(), 2);
    assert_eq!(t.iter().filter(|t| matches!(t.tok, Tok::Date(_))).count(), 1);
    for text in ["#2/30/2026#", "#13/40/2026#", "#12:60#", "#23:59:60#", "#12/22/2026", "#12/31/0099#", "#1/1/10000#"] {
        let p = super::Program::new(&[("M".into(), format!("Sub Main()\nx={text}\nEnd Sub"))]);
        assert!(!p.broken.is_empty(), "{text}");
    }
}
#[test]
fn v63_named_byte_functions_and_qbcolor_are_language_intrinsics() {
    let b = book(
        "Sub Main()\nRange(\"A1\").Value=AscB(LeftB$(String:=ChrB(200),Length:=1))\nRange(\"A2\").Value=QBColor(Color:=12)=RGB(255,0,0)\nRange(\"A3\").Value=QBColor(15)=RGB(255,255,255)\nRange(\"A4\").Value=AscW(ChrW(-1))\nEnd Sub",
    );
    assert_eq!(b.get("Sheet1", "A1").as_f64(), Some(200.0));
    assert_eq!(b.get("Sheet1", "A2"), serde_json::json!(true));
    assert_eq!(b.get("Sheet1", "A3"), serde_json::json!(true));
    assert_eq!(b.get("Sheet1", "A4").as_f64(), Some(-1.0));
    for n in [-1, 16] {
        fail("QBColor", &[Value::Int(n)], 5);
    }
}
