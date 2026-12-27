//! Byte is its own VBA subtype: 0..255, error 6 outside, Byte op Byte stays Byte.
use super::*;
use crate::{
    fakehost::Book,
    tests::{FakeHost, big_stack},
};
fn run(it: &mut Interp<'_>, name: &str) -> Result<(), Failure> {
    let (m, f) = it.find(name).unwrap();
    it.run(m, f)
}
fn book(source: &str) -> Book {
    let source = source.to_owned();
    big_stack(move || {
        let p = Program::new(&[("M".into(), source)]);
        assert!(p.broken.is_empty(), "{:?}", p.broken);
        let mut h = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut h);
        run(&mut it, "Main").unwrap();
        drop(it);
        h.0
    })
}
fn check(b: &Book, expected: &[(&str, serde_json::Value)]) {
    for (a, v) in expected {
        assert_eq!(&b.get("Sheet1", a), v, "{a}");
    }
}
#[test]
fn byte_identity_and_effective_operator_types() {
    let b = book(
        r#"
Sub Main()
 Dim x As Byte, boxed As Variant
 x=200
 boxed=x
 Range("A1").Value=TypeName(boxed)
 Range("A2").Value=VarType(boxed)
 Range("A3").Value=TypeName(CByte(1)+CByte(1))
 Range("A4").Value=TypeName(CByte(1)+1)
 Range("A5").Value=TypeName(CByte(1)+CLng(1))
 Range("A6").Value=TypeName(CByte(1)+1!)
 Range("A7").Value=TypeName(CByte(1)*2#)
 Range("A8").Value=TypeName(CByte(7)\CByte(2))
 Range("A9").Value=TypeName(CByte(7) Mod CByte(2))
 Range("B1").Value=TypeName(CByte(1)/CByte(2))
 Range("B2").Value=TypeName(-CByte(1))
 Range("B3").Value=TypeName(Not CByte(1))
 Range("B4").Value=Not CByte(5)
 Range("B5").Value=TypeName(CByte(1) And CByte(3))
 Range("B6").Value=TypeName(CByte(1) And 3)
 Range("B7").Value=TypeName(Abs(CByte(3)))
 Range("B8").Value=TypeName(Int(CByte(3)))
 Range("B9").Value=TypeName(Fix(CByte(3)))
 Range("C1").Value=TypeName(CByte(1)+CCur(1))
 Range("C2").Value=TypeName(CByte(1)+CDec(1))
 Range("C3").Value=TypeName(CByte(1)+CLngLng(1))
 Range("C4").Value=CStr(x)
 Range("C5").Value=Hex(x)
 Range("C6").Value=x-CLng(100)
 Range("C7").Value=CByte(200) And CByte(15)
 Range("C8").Value=CByte(3) < CByte(200)
 Range("C9").Value=CByte(7) ^ 2
 Range("D1").Value=TypeName(CByte(7) ^ 2)
End Sub
"#,
    );
    check(
        &b,
        &[
            ("A1", json!("Byte")),
            ("A2", json!(17)),
            ("A3", json!("Byte")),
            ("A4", json!("Integer")),
            ("A5", json!("Long")),
            ("A6", json!("Single")),
            ("A7", json!("Double")),
            ("A8", json!("Byte")),
            ("A9", json!("Byte")),
            ("B1", json!("Double")),
            ("B2", json!("Integer")),
            ("B3", json!("Byte")),
            ("B4", json!(250)),
            ("B5", json!("Byte")),
            ("B6", json!("Integer")),
            ("B7", json!("Byte")),
            ("B8", json!("Byte")),
            ("B9", json!("Byte")),
            ("C1", json!("Currency")),
            ("C2", json!("Decimal")),
            ("C3", json!("LongLong")),
            ("C4", json!("200")),
            ("C5", json!("C8")),
            ("C6", json!(100)),
            ("C7", json!(8)),
            ("C8", json!(true)),
            ("C9", json!(49.0)),
            ("D1", json!("Double")),
        ],
    );
}
#[test]
fn byte_conversions_round_half_even_and_reject_out_of_range() {
    let b = book(
        r#"
Sub Main()
 Dim n As Long
 Range("A1").Value=CByte(2.5)
 Range("A2").Value=CByte(3.5)
 Range("A3").Value=CByte("7")
 Range("A4").Value=CByte(Empty)
 Range("A5").Value=CByte(CCur(255))
 Range("A6").Value=CByte(CDec("254.4"))
 Range("A7").Value=CByte(CSng(1.5))
 Range("A8").Value=TypeName(CByte("12"))
 On Error Resume Next
 n=0: n=CByte(256): Range("B1").Value=Err.Number: Err.Clear
 n=0: n=CByte(-1): Range("B2").Value=Err.Number: Err.Clear
 n=0: n=CByte(255.5): Range("B3").Value=Err.Number: Err.Clear
 n=0: n=CByte(True): Range("B4").Value=Err.Number: Range("B8").Value=n: Err.Clear
 n=0: n=CByte("x"): Range("B5").Value=Err.Number: Err.Clear
 n=0: n=CByte(Null): Range("B6").Value=Err.Number: Err.Clear
 n=0: n=CByte(1E+300): Range("B7").Value=Err.Number: Err.Clear
End Sub
"#,
    );
    check(
        &b,
        &[
            ("A1", json!(2)),
            ("A2", json!(4)),
            ("A3", json!(7)),
            ("A4", json!(0)),
            ("A5", json!(255)),
            ("A6", json!(254)),
            ("A7", json!(2)),
            ("A8", json!("Byte")),
            ("B1", json!(6)),
            ("B2", json!(6)),
            ("B3", json!(6)),
            ("B4", json!(0)),
            ("B8", json!(255)),
            ("B5", json!(13)),
            ("B6", json!(94)),
            ("B7", json!(6)),
        ],
    );
}
#[test]
fn byte_variable_stores_range_check_and_byte_arithmetic_overflows() {
    let b = book(
        r#"
Sub Main()
 Dim x As Byte
 x=255
 On Error Resume Next
 x=x+1: Range("A1").Value=Err.Number: Range("A2").Value=x: Err.Clear
 x=-1: Range("A3").Value=Err.Number: Range("A4").Value=x: Err.Clear
 x=256: Range("A5").Value=Err.Number: Err.Clear
 x=CByte(200)+CByte(100): Range("A6").Value=Err.Number: Range("A7").Value=x: Err.Clear
 x=CByte(3)-CByte(5): Range("A8").Value=Err.Number: Err.Clear
 x=CByte(16)*CByte(16): Range("A9").Value=Err.Number: Err.Clear
 x=2.5: Range("B1").Value=Err.Number: Range("B2").Value=x: Err.Clear
 x="9": Range("B3").Value=Err.Number: Range("B4").Value=x: Range("B5").Value=TypeName(x): Err.Clear
 x=CByte(100)+50: Range("B6").Value=Err.Number: Range("B7").Value=x: Err.Clear
 Range("B8").Value=CByte(255)+1
 Range("B9").Value=CByte(255)+CLng(1)
End Sub
"#,
    );
    check(
        &b,
        &[
            ("A1", json!(6)),
            ("A2", json!(255)),
            ("A3", json!(6)),
            ("A4", json!(255)),
            ("A5", json!(6)),
            ("A6", json!(6)),
            ("A7", json!(255)),
            ("A8", json!(6)),
            ("A9", json!(6)),
            ("B1", json!(0)),
            ("B2", json!(2)),
            ("B3", json!(0)),
            ("B4", json!(9)),
            ("B5", json!("Byte")),
            ("B6", json!(0)),
            ("B7", json!(150)),
            ("B8", json!(256)),
            ("B9", json!(256)),
        ],
    );
}
#[test]
fn byte_arrays_udt_fields_byref_and_function_results_keep_byte() {
    let b = book(
        r#"
Type Pixel
 R As Byte
 G As Byte
End Type
Sub Bump(ByRef v As Byte)
 v = v + 1
End Sub
Function Half(ByVal v As Byte) As Byte
 Half = v \ 2
End Function
Function Bad() As Byte
 Bad = 300
End Function
Sub Main()
 Dim a(1 To 3) As Byte, d() As Byte, p As Pixel, x As Byte, i As Integer, v As Variant
 a(1)=200
 Range("A1").Value=TypeName(a(1))
 Range("A2").Value=TypeName(a(3))
 Range("A3").Value=TypeName(a)
 Range("A4").Value=VarType(a)
 ReDim d(0 To 1)
 d(1)=7
 Range("A5").Value=TypeName(d(0))
 Range("A6").Value=d(1)
 p.R=250
 Range("A7").Value=TypeName(p.G)
 Range("A8").Value=p.R
 x=254
 Bump x
 Range("A9").Value=x
 Range("B1").Value=TypeName(Half(9))
 Range("B2").Value=Half(9)
 v=CByte(5)
 Range("B3").Value=TypeName(v)
 v=v+CByte(1)
 Range("B4").Value=TypeName(v)
 On Error Resume Next
 a(2)=256: Range("B5").Value=Err.Number: Err.Clear
 p.G=-1: Range("B6").Value=Err.Number: Err.Clear
 x=255
 Bump x: Range("B7").Value=Err.Number: Range("B8").Value=x: Err.Clear
 i=Bad(): Range("B9").Value=Err.Number: Err.Clear
 Bump i: Range("C1").Value=Err.Number: Err.Clear
End Sub
"#,
    );
    check(
        &b,
        &[
            ("A1", json!("Byte")),
            ("A2", json!("Byte")),
            ("A3", json!("Byte()")),
            ("A4", json!(8209)),
            ("A5", json!("Byte")),
            ("A6", json!(7)),
            ("A7", json!("Byte")),
            ("A8", json!(250)),
            ("A9", json!(255)),
            ("B1", json!("Byte")),
            ("B2", json!(4)),
            ("B3", json!("Byte")),
            ("B4", json!("Byte")),
            ("B5", json!(6)),
            ("B6", json!(6)),
            ("B7", json!(6)),
            ("B8", json!(255)),
            ("B9", json!(6)),
            ("C1", json!(13)),
        ],
    );
}
#[test]
fn byte_state_survives_export_import() {
    let source = r#"
Dim kept As Byte
Dim many(1 To 2) As Byte
Dim loose As Variant
Sub Main()
 kept = 201
 many(2) = 77
 loose = CByte(9)
End Sub
"#;
    let state = big_stack(move || {
        let p = Program::new(&[("M".into(), source.into())]);
        assert!(p.broken.is_empty(), "{:?}", p.broken);
        let mut h = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut h);
        run(&mut it, "Main").unwrap();
        it.export_state().unwrap()
    });
    let text = state.to_string();
    assert!(text.contains("byte"), "{text}");
    let check_source = r#"
Dim kept As Byte
Dim many(1 To 2) As Byte
Dim loose As Variant
Sub Main()
 Range("A1").Value = kept
 Range("A2").Value = TypeName(kept)
 Range("A3").Value = many(2)
 Range("A4").Value = TypeName(many(2))
 Range("A5").Value = TypeName(loose)
End Sub
"#;
    let b = big_stack(move || {
        let p = Program::new(&[("M".into(), check_source.into())]);
        assert!(p.broken.is_empty(), "{:?}", p.broken);
        let mut h = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut h);
        it.import_state(&state).unwrap();
        run(&mut it, "Main").unwrap();
        drop(it);
        h.0
    });
    check(&b, &[("A1", json!(201)), ("A2", json!("Byte")), ("A3", json!(77)), ("A4", json!("Byte")), ("A5", json!("Byte"))]);
}
#[test]
fn byte_with_empty_stays_byte_and_vbbyte_is_defined() {
    let b = book(
        r#"
Option Explicit
Sub Main()
 Dim e As Variant, x As Byte
 Range("A1").Value=TypeName(CByte(1)+e)
 Range("A2").Value=TypeName(e+CByte(1))
 Range("A3").Value=TypeName(CByte(1)*e)
 Range("A4").Value=TypeName(e+e)
 Range("A5").Value=TypeName(CByte(5) And e)
 Range("A6").Value=TypeName(CByte(7) \ (e + CByte(2)))
 Range("A7").Value=vbByte
 Range("A8").Value=(VarType(CByte(1))=vbByte)
 x=True
 Range("A9").Value=x
 On Error Resume Next
 x=e-CByte(1): Range("B1").Value=Err.Number: Err.Clear
End Sub
"#,
    );
    check(
        &b,
        &[
            ("A1", json!("Byte")),
            ("A2", json!("Byte")),
            ("A3", json!("Byte")),
            ("A4", json!("Integer")),
            ("A5", json!("Integer")),
            ("A6", json!("Byte")),
            ("A7", json!(17)),
            ("A8", json!(true)),
            ("A9", json!(255)),
            ("B1", json!(6)),
        ],
    );
}
#[test]
fn checkpoint_15_from_v32_migrates_byte_variables_and_arrays() {
    let source = r#"
Dim kept As Byte
Dim many(1 To 2) As Byte
Dim loose As Variant
Sub Main()
 kept = 201
 many(2) = 77
 loose = CByte(9)
End Sub
"#;
    let fresh = big_stack(move || {
        let p = Program::new(&[("M".into(), source.into())]);
        let mut h = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut h);
        run(&mut it, "Main").unwrap();
        it.export_state().unwrap()
    });
    assert_eq!(fresh["version"], json!(22));
    // Rebuild what v32 wrote: version 15, Byte as Integer, the Variant (Integer then) unchanged.
    let old = fresh
        .to_string()
        .replace("\"version\":22", "\"version\":15")
        .replace("[\"byte\",false", "[\"integer\",false")
        .replace("[\"byte\",true", "[\"integer\",true")
        .replace("[\"byte\",", "[\"int\",");
    let old: serde_json::Value = serde_json::from_str(&old).unwrap();
    let text = old.to_string();
    assert!(!text.contains("\"byte\","), "{text}");
    let check_source = r#"
Dim kept As Byte
Dim many(1 To 2) As Byte
Dim loose As Variant
Sub Main()
 Range("A1").Value = TypeName(kept)
 Range("A2").Value = kept
 Range("A3").Value = TypeName(many(2))
 Range("A4").Value = many(2)
End Sub
"#;
    let b = big_stack(move || {
        let p = Program::new(&[("M".into(), check_source.into())]);
        let mut h = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut h);
        it.import_state(&old).unwrap();
        run(&mut it, "Main").unwrap();
        drop(it);
        h.0
    });
    check(&b, &[("A1", json!("Byte")), ("A2", json!(201)), ("A3", json!("Byte")), ("A4", json!(77))]);
}

#[test]
fn empty_divided_by_byte_returns_integer() {
    let b = book(
        r#"Sub Main()
 Dim e As Variant
 Range("A1").Value = TypeName(e \ CByte(2))
 Range("A2").Value = TypeName(e Mod CByte(2))
End Sub"#,
    );
    assert_eq!([b.get("Sheet1", "A1"), b.get("Sheet1", "A2")], [json!("Integer"), json!("Integer")]);
}
#[test]
fn byte_and_empty_use_integer_logical_operations() {
    let b = book(
        r#"Sub Main()
 Dim e As Variant
 Range("A1").Value = TypeName(CByte(5) And e)
 Range("A2").Value = CByte(5) Eqv e
End Sub"#,
    );
    assert_eq!([b.get("Sheet1", "A1"), b.get("Sheet1", "A2")], [json!("Integer"), json!(-6)]);
}
#[test]
fn checkpoint_15_preserves_sheet_names() {
    big_stack(|| {
        let p = Program::new(&[("M".into(), "Sub Main()\nEnd Sub".into())]);
        let mut h = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut h);
        let mut old = it.export_state().unwrap();
        old["version"] = json!(15);
        old["sheets"] = json!(["integer", "B", "C", "D", "Byte", "F", "G", "H"]);
        it.import_state(&old).unwrap();
        assert_eq!(it.export_state().unwrap()["sheets"], old["sheets"]);
    });
}

#[test]
fn byte_array_string_conversions_follow_utf16le_and_preserve_data_on_error() {
    let b = book(
        r#"Option Explicit
Sub Main()
 Dim buf() As Byte, src(1 To 2,1 To 2) As Byte, s As String, v As Variant
 s=buf
 Range("A1").Value=Len(s)
 buf="A😀"
 Range("A2").Value=UBound(buf)
 Range("A3").Value=CStr(buf)
 src(1,1)=65: src(2,1)=0: src(1,2)=66: src(2,2)=0
 s=src: Range("A4").Value=s
 ReDim buf(1 To 3)
 buf(1)=0: buf(2)=216: buf(3)=65
 s=buf: Range("A5").Value=s
 v=Array(1,2)
 On Error Resume Next
 buf=v: Range("A6").Value=Err.Number: Err.Clear
 Range("A7").Value=buf(3)
End Sub"#,
    );
    check(&b, &[("A1", json!(0)), ("A2", json!(5)), ("A3", json!("A😀")), ("A4", json!("AB")), ("A5", json!("?")), ("A6", json!(13)), ("A7", json!(65))]);
}

#[test]
fn forged_byte_state_rejection_is_atomic() {
    big_stack(|| {
        let p = Program::new(&[("M".into(), "Dim saved As Byte\nSub Main()\nsaved=201\nEnd Sub".into())]);
        let mut h = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut h);
        run(&mut it, "Main").unwrap();
        let original = it.export_state().unwrap();
        for bad in [json!(-1), json!(256), json!(1.5), json!("1")] {
            let mut state = original.clone();
            state["globals"][0][2][2] = json!(["byte", bad]);
            assert!(it.import_state(&state).is_err());
            assert_eq!(it.export_state().unwrap(), original);
        }
    });
}
