//! Original numeric regressions; no Office-produced fixtures or COM calls.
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
#[test]
fn numeric_v26_decimal_precision_coercion_and_rounding() {
    let b = book(
        r#"
Sub Main()
 Dim d As Variant, i As Long
 d=CDec("0")
 For i=1 To 1000
 d=d+CDec("0.0001")
 Next
 Range("A1").Value=CStr(d)
 Range("A2").Value=TypeName(d)
 Range("A3").Value=VarType(d)
 Range("A4").Value=CStr(CDec("79228162514264337593543950335"))
 Range("A5").Value=CStr(CDec("0.0000000000000000000000000001"))
 Range("A6").Value=CStr(Round(CDec("1.2345"),3))
 Range("A7").Value=CStr(Round(CDec("1.2355"),3))
 Range("A8").Value=CStr(Int(CDec("-1.1")))
 Range("A9").Value=CStr(Fix(CDec("-1.1")))
 Range("B1").Value=CStr(Abs(CDec("-1.25")))
 Range("B2").Value=CStr(CDec("1")/CDec("8"))
 Range("B3").Value=CStr(CCur(CDec("922337203685477.5807")))
 Range("B4").Value=CStr(CDec(922337203685477.5807@))
 Range("B5").Value=CInt(CDec("2.5"))
 Range("B6").Value=CLng(CDec("-3.5"))
 Range("B7").Value=CBool(CDec("1e-28"))
 Range("B8").Value=TypeName(CDec("1")/2#)
 Range("B9").Value=CStr(CDec("1")+CDec("1e-28"))
End Sub
"#,
    );
    for (a, v) in [
        ("A1", json!("0.1")),
        ("A2", json!("Decimal")),
        ("A3", json!(14)),
        ("A4", json!("79228162514264337593543950335")),
        ("A5", json!("0.0000000000000000000000000001")),
        ("A6", json!("1.234")),
        ("A7", json!("1.236")),
        ("A8", json!("-2")),
        ("A9", json!("-1")),
        ("B1", json!("1.25")),
        ("B2", json!("0.125")),
        ("B3", json!("922337203685477.5807")),
        ("B4", json!("922337203685477.5807")),
        ("B5", json!(2)),
        ("B6", json!(-4)),
        ("B7", json!(true)),
        ("B8", json!("Double")),
        ("B9", json!("1.0000000000000000000000000001")),
    ] {
        assert_eq!(b.get("Sheet1", a), v, "{a}");
    }
}
#[test]
#[cfg(target_pointer_width = "64")]
fn numeric_v26_longlong_literals_operators_bits_and_loop_boundaries() {
    let b = book(
        r#"
Sub Main()
 Dim n As LongLong, p As LongPtr, count As Long
 n=9007199254740993^
 p=n
 Range("A1").Value=CStr(n)
 Range("A2").Value=TypeName(p)
 Range("A3").Value=VarType(p)
 Range("A4").Value=CStr(n+1^)
 Range("A5").Value=CStr(n-1^)
 Range("A6").Value=CStr(n*1^)
 Range("A7").Value=n<9007199254740994^
 Range("A8").Value=CStr(-9223372036854775808^)
 Range("A9").Value=CStr(&HFFFFFFFFFFFFFFFF^)
 Range("B1").Value=CStr(9223372036854775807^ \ 2^)
 Range("B2").Value=CStr(9223372036854775807^ Mod 2^)
 Range("B3").Value=CStr(Not 0^)
 Range("B4").Value=CStr(n And 1^)
 Range("B5").Value=CStr(CLngPtr("9223372036854775807"))
 Range("B6").Value=CStr(CLngLng(CDec("9007199254740993.5")))
 Range("B7").Value=2^3
 For n=9007199254740993^ To 9007199254740995^
 count=count+1
 Next
 Range("B8").Value=count
 Range("B9").Value=Len(p)
End Sub
"#,
    );
    for (a, v) in [
        ("A1", json!("9007199254740993")),
        ("A2", json!("LongLong")),
        ("A3", json!(20)),
        ("A4", json!("9007199254740994")),
        ("A5", json!("9007199254740992")),
        ("A6", json!("9007199254740993")),
        ("A7", json!(true)),
        ("A8", json!("-9223372036854775808")),
        ("A9", json!("-1")),
        ("B1", json!("4611686018427387903")),
        ("B2", json!("1")),
        ("B3", json!("-1")),
        ("B4", json!("1")),
        ("B5", json!("9223372036854775807")),
        ("B6", json!("9007199254740994")),
        ("B7", json!(8.0)),
        ("B8", json!(3)),
        ("B9", json!(8)),
    ] {
        assert_eq!(b.get("Sheet1", a), v, "{a}");
    }
}
#[test]
#[cfg(target_pointer_width = "64")]
fn numeric_v26_arrays_byref_udt_and_pointer_aliases() {
    let b = book(
        r#"
Type Packet
 Key As LongLong
End Type
Sub Bump(ByRef n As LongLong)
 n=n+1^
End Sub
Sub Fill(ByRef a() As LongLong)
 ReDim a(1 To 2)
 a(1)=9007199254740993^
 Bump a(1)
End Sub
Sub DecimalBump(ByRef n As Variant)
 n=n+CDec("0.0000000000000000000000000001")
End Sub
Sub Main()
 Dim a() As LongPtr, p As LongPtr, box As Variant, item As Packet, decimals(0 To 1) As Variant
 Fill a
 p=a(1)
 Bump p
 item.Key=p
 box=item.Key
 decimals(0)=CDec("1e-28")
 DecimalBump decimals(0)
 Range("A1").Value=CStr(box)
 Range("A2").Value=TypeName(a)
 Range("A3").Value=VarType(a)
 Range("A4").Value=CStr(decimals(0))
 Range("A5").Value=VarType(decimals)
 Range("A6").Value=TypeName(decimals(0))
End Sub
"#,
    );
    for (a, v) in [
        ("A1", json!("9007199254740995")),
        ("A2", json!("LongLong()")),
        ("A3", json!(8212)),
        ("A4", json!("0.0000000000000000000000000002")),
        ("A5", json!(8204)),
        ("A6", json!("Decimal")),
    ] {
        assert_eq!(b.get("Sheet1", a), v, "{a}");
    }
}
#[test]
fn numeric_v26_catchable_overflows_preserve_previous_store() {
    let b = book(
        r#"
Sub Main()
 Dim d As Variant
 d=CDec("1.25")
 On Error Resume Next
 d=CDec("79228162514264337593543950336")
 Range("A1").Value=Err.Number
 Err.Clear
 d=CDec("79228162514264337593543950335")+CDec("1")
 Range("A2").Value=Err.Number
 Err.Clear
 Range("A3").Value=CStr(d)
 d=CDec(Null)
 Range("A4").Value=Err.Number
 Err.Clear
 d=CDec("R$ 1,25")
 Range("A5").Value=Err.Number
 Err.Clear
 d=CDec("1")/CDec("0")
 Range("A6").Value=Err.Number
 Err.Clear
 d=CInt(CDec("32767.1"))
 Range("A7").Value=Err.Number
End Sub
"#,
    );
    for (a, v) in [("A1", json!(6)), ("A2", json!(6)), ("A3", json!("1.25")), ("A4", json!(94)), ("A5", json!(13)), ("A6", json!(11)), ("A7", json!(6))] {
        assert_eq!(b.get("Sheet1", a), v, "{a}");
    }
}
#[test]
#[cfg(target_pointer_width = "64")]
fn numeric_v26_longlong_overflows_never_saturate_or_round_through_double() {
    for expr in [
        "CLngLng(\"9223372036854775808\")",
        "CLngLng(\"-9223372036854775809\")",
        "9223372036854775807^+1^",
        "-(-9223372036854775808^)",
        "Abs(-9223372036854775808^)",
        "-9223372036854775808^ \\ -1^",
        "CLng(9007199254740993^)",
        "CCur(9223372036854775807^)",
    ] {
        let b = book(&format!(
            "Sub Main()\nDim x As LongLong\nx=3^\nOn Error Resume Next\nx={expr}\nRange(\"A1\").Value=Err.Number\nRange(\"A2\").Value=CStr(x)\nEnd Sub"
        ));
        assert_eq!(b.get("Sheet1", "A1"), json!(6), "{expr}");
        assert_eq!(b.get("Sheet1", "A2"), json!("3"), "{expr}");
    }
}
const SAVED: &str = r#"
Type Packet
 Key As LongLong
End Type
Private wide As LongLong
Private decimalValue As Variant
Private ids() As LongPtr
Private decimals(0 To 1) As Variant
Private packet As Packet
Sub Init()
 wide=9007199254740993^
 decimalValue=CDec("7922816251426433759354395033.5")
 ReDim ids(1 To 2)
 ids(1)=-9223372036854775808^
 decimals(0)=CDec("1e-28")
 packet.Key=wide
 Tick
End Sub
Sub Tick()
 Static n As LongLong
 n=n+1^
 Range("A1").Value=CStr(wide)
 Range("A2").Value=CStr(decimalValue)
 Range("A3").Value=CStr(ids(1))
 Range("A4").Value=CStr(decimals(0))
 Range("A5").Value=CStr(packet.Key)
 Range("A6").Value=CStr(n)
End Sub
"#;
#[test]
#[cfg(target_pointer_width = "64")]
fn numeric_v26_checkpoint_roundtrip_and_hostile_tags_are_atomic() {
    let p = Program::new(&[("M".into(), SAVED.into())]);
    assert!(p.broken.is_empty(), "{:?}", p.broken);
    let mut h = FakeHost(Book::default());
    let state = {
        let mut it = Interp::new(&p, &mut h);
        run(&mut it, "Init").unwrap();
        it.export_state().unwrap()
    };
    assert_eq!(state["version"], 22);
    let mut it = Interp::new(&p, &mut h);
    it.import_state(&state).unwrap();
    run(&mut it, "Tick").unwrap();
    let before = it.export_state().unwrap();
    fn replace(v: &mut serde_json::Value, tag: &str, new: &serde_json::Value) -> bool {
        if v.as_array().is_some_and(|a| a.first().and_then(serde_json::Value::as_str) == Some(tag)) {
            *v = new.clone();
            return true;
        }
        match v {
            serde_json::Value::Array(a) => a.iter_mut().any(|v| replace(v, tag, new)),
            serde_json::Value::Object(o) => o.values_mut().any(|v| replace(v, tag, new)),
            _ => false,
        }
    }
    for (tag, bad) in [
        ("decimal", json!(["decimal", "79228162514264337593543950336", 0])),
        ("decimal", json!(["decimal", "1", 29])),
        ("decimal", json!(["decimal", "-0", 1])),
        ("decimal", json!(["decimal", "01", 0])),
        ("decimal", json!(["decimal", 1, 0])),
        ("decimal", json!(["decimal", "1", -1])),
        ("longlong", json!(["longlong", "9223372036854775808"])),
        ("longlong", json!(["longlong", 9007199254740993i64])),
        ("longlong", json!(["longlong", "+1"])),
    ] {
        let mut badstate = before.clone();
        assert!(replace(&mut badstate, tag, &bad));
        assert!(it.import_state(&badstate).is_err(), "{bad}");
        assert_eq!(it.export_state().unwrap(), before);
    }
    let mut old = before.clone();
    old["version"] = json!(10);
    assert!(it.import_state(&old).is_err());
    drop(it);
    for (a, v) in [
        ("A1", "9007199254740993"),
        ("A2", "7922816251426433759354395033.5"),
        ("A3", "-9223372036854775808"),
        ("A4", "0.0000000000000000000000000001"),
        ("A5", "9007199254740993"),
        ("A6", "2"),
    ] {
        assert_eq!(h.0.get("Sheet1", a), json!(v), "{a}");
    }
}
#[test]
fn numeric_v26_decimal_cannot_be_a_declared_primitive() {
    for declaration in ["Dim d As Decimal", "Dim d(1) As Decimal", "Dim d As New Decimal"] {
        assert!(crate::vba::parser::parse_module("M", &format!("Sub Main()\n{declaration}\nEnd Sub")).is_err());
    }
    for source in ["Sub Main(ByRef d As Decimal)\nEnd Sub", "Function Main() As Decimal\nEnd Function", "Type T\nd As Decimal\nEnd Type"] {
        assert!(crate::vba::parser::parse_module("M", source).is_err());
    }
}

#[test]
#[cfg(target_pointer_width = "64")]
fn numeric_v26_byref_rejects_narrow_slot_and_keeps_callers_value() {
    for (declaration, parameter) in [("Long", "LongLong"), ("LongLong", "Long")] {
        let b = book(&format!(
            "Sub Change(ByRef n As {parameter})\nn=9\nEnd Sub\nSub Main()\nDim n As {declaration}\nn=2\nOn Error Resume Next\nChange n\nRange(\"A1\").Value=Err.Number\nRange(\"A2\").Value=CStr(n)\nEnd Sub"
        ));
        assert_eq!(b.get("Sheet1", "A1"), json!(13));
        assert_eq!(b.get("Sheet1", "A2"), json!("2"));
    }
}
#[test]
#[cfg(target_pointer_width = "64")]
fn numeric_v26_pure_debugger_inspects_wide_and_decimal_without_host_calls() {
    let p = Program::new(&[("M".into(), "Sub Main()\nEnd Sub".into())]);
    let mut h = FakeHost(Book::default());
    let mut it = Interp::new(&p, &mut h);
    let (m, f) = it.find("Main").unwrap();
    it.frames.push(Frame {
        array_locks: Vec::new(),
        module: m,
        procedure: f,
        is_static: false,
        instance: None,
        locals: HashMap::new(),
        consts: HashMap::new(),
        with: Vec::new(),
        on_error: OnErr::Off,
        handling: false,
        gosub_depth: 0,
        line: 1,
    });
    for (e, want) in [
        ("9223372036854775807^ - 9223372036854775806^", "1"),
        ("CDec(\"1e-28\") + CDec(\"1e-28\")", "0.0000000000000000000000000002"),
        ("CLngLng(\"9007199254740993\")", "9007199254740993"),
    ] {
        let e = crate::vba::parser::parse_debug_expression(e).unwrap();
        assert_eq!(it.debug_value(0, &e).unwrap().to_str().unwrap(), want);
    }
    assert!(it.debug_value(0, &crate::vba::parser::parse_debug_expression("Range(\"A1\")").unwrap()).is_err());
}
#[test]
#[cfg(target_pointer_width = "64")]
fn numeric_v26_variant_arrays_copy_and_redim_preserve_exact_subtypes() {
    let b = book(
        r#"
Sub Main()
 Dim values() As Variant, copy As Variant
 ReDim values(1 To 2)
 values(1)=CDec("1e-28")
 values(2)=CLngLng("9007199254740993")
 copy=values
 ReDim Preserve values(1 To 3)
 values(1)=CDec("2e-28")
 Range("A1").Value=CStr(copy(1))
 Range("A2").Value=CStr(copy(2))
 Range("A3").Value=CStr(values(1))
 Range("A4").Value=CStr(values(2))
 Range("A5").Value=IsEmpty(values(3))
End Sub
"#,
    );
    for (a, v) in [
        ("A1", json!("0.0000000000000000000000000001")),
        ("A2", json!("9007199254740993")),
        ("A3", json!("0.0000000000000000000000000002")),
        ("A4", json!("9007199254740993")),
        ("A5", json!(true)),
    ] {
        assert_eq!(b.get("Sheet1", a), v, "{a}");
    }
}

#[test]
#[cfg(target_pointer_width = "64")]
fn numeric_v26_integer_suffix_does_not_consume_power_operators() {
    let b = book(
        "Sub Main()\nRange(\"A1\").Value=2^3\nRange(\"A2\").Value=&H2^3\nRange(\"A3\").Value=CStr(7^                    Mod 3^)\nRange(\"A4\").Value=CStr(&HFFFFFFFFFFFFFFFF^)\nEnd Sub",
    );
    assert_eq!(b.get("Sheet1", "A1"), json!(8.0));
    assert_eq!(b.get("Sheet1", "A2"), json!(8.0));
    assert_eq!(b.get("Sheet1", "A3"), json!("1"));
    assert_eq!(b.get("Sheet1", "A4"), json!("-1"));
}
