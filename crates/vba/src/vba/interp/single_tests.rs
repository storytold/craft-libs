//! Original VBA programs exercise Single through real execution and stored values.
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
fn single_v27_identity_literals_conversions_and_effective_operator_types() {
    let b = book(
        r#"
Sub Main()
 Dim s As Single, boxed As Variant
 s=16777217#
 boxed=s
 Range("A1").Value=CDbl(s)
 Range("A2").Value=TypeName(boxed)
 Range("A3").Value=VarType(boxed)
 Range("A4").Value=Len(s)
 Range("A5").Value=LenB(s)
 Range("A6").Value=CStr(CSng(0.1))
 Range("A7").Value=TypeName(1.25!)
 Range("A8").Value=TypeName(1!+2!)
 Range("A9").Value=TypeName(1!+CInt(2))
 Range("B1").Value=TypeName(1!+CLng(2))
 Range("B2").Value=TypeName(1!+CLngLng(2))
 Range("B3").Value=TypeName(1!+2#)
 Range("B4").Value=TypeName(1!*2@)
 Range("B5").Value=TypeName(1!+2@)
 Range("B6").Value=TypeName(1!/2!)
 Range("B7").Value=TypeName(1!/CLng(2))
 Range("B8").Value=TypeName(CDec("1")/2!)
 Range("B9").Value=CStr(CDec(CSng("0.1")))
 Range("C1").Value=TypeName(-1!)
 Range("C2").Value=TypeName(Abs(-1!))
 Range("C3").Value=TypeName(Int(-1.1!))
 Range("C4").Value=TypeName(Fix(-1.1!))
 Range("C5").Value=TypeName(Round(1.25!,1))
 Range("C6").Value=CInt(2.5!)
 Range("C7").Value=CBool(1e-45!)
 Range("C8").Value=IsNull(CSng(1)+Null)
End Sub
"#,
    );
    for (a, v) in [
        ("A1", json!(16777216.0)),
        ("A2", json!("Single")),
        ("A3", json!(4)),
        ("A4", json!(4)),
        ("A5", json!(4)),
        ("A6", json!("0.1")),
        ("A7", json!("Single")),
        ("A8", json!("Single")),
        ("A9", json!("Single")),
        ("B1", json!("Double")),
        ("B2", json!("Double")),
        ("B3", json!("Double")),
        ("B4", json!("Double")),
        ("B5", json!("Currency")),
        ("B6", json!("Single")),
        ("B7", json!("Double")),
        ("B8", json!("Decimal")),
        ("B9", json!("0.100000001490116119384765625")),
        ("C1", json!("Single")),
        ("C2", json!("Single")),
        ("C3", json!("Single")),
        ("C4", json!("Single")),
        ("C5", json!("Single")),
        ("C6", json!(2)),
        ("C7", json!(true)),
        ("C8", json!(true)),
    ] {
        assert_eq!(b.get("Sheet1", a), v, "{a}");
    }
}
#[test]
fn single_v27_operations_round_after_each_step_and_for_bounds_use_counter_type() {
    let b = book(
        r#"
Sub Main()
 Dim s As Single, n As Single, count As Long
 s=16777216#
 s=s+1!
 Range("A1").Value=CDbl(s)
 s=s+2!
 Range("A2").Value=CDbl(s)
 Range("A3").Value=CDbl(1!/10!)
 For n=0.1 To 0.3 Step 0.1
 count=count+1
 Next
 Range("A4").Value=count
 Range("A5").Value=VarType(n)
 Range("A6").Value=CSng(CDec("1.0000000596046447753906250001"))>1!
 Range("A7").Value=CStr(Int(-1.1!))
 Range("A8").Value=CStr(Fix(-1.1!))
End Sub
"#,
    );
    for (a, v) in [
        ("A1", json!(16777216.0)),
        ("A2", json!(16777218.0)),
        ("A3", json!(f64::from(0.1f32))),
        ("A4", json!(3)),
        ("A5", json!(4)),
        ("A6", json!(true)),
        ("A7", json!("-2")),
        ("A8", json!("-1")),
    ] {
        assert_eq!(b.get("Sheet1", a), v, "{a}");
    }
}
#[test]
fn single_v27_udt_arrays_byref_function_return_and_erase_preserve_single() {
    let b = book(
        r#"
Type Packet
 Amount As Single
End Type
Sub Bump(ByRef n As Single)
 n=n+2!
End Sub
Sub Fill(ByRef a() As Single)
 ReDim a(1 To 2)
 a(1)=16777216#
 Bump a(1)
End Sub
Function Twice(ByVal n As Single) As Single
 Twice=n*2!
End Function
Sub Main()
 Dim a() As Single, p As Packet, fixed(1 To 2) As Single, copy As Variant
 Fill a
 p.Amount=a(1)
 Bump p.Amount
 copy=a
 ReDim Preserve a(1 To 3)
 Range("A1").Value=CDbl(p.Amount)
 Range("A2").Value=TypeName(a)
 Range("A3").Value=VarType(a)
 Range("A4").Value=TypeName(a(3))
 Range("A5").Value=CDbl(copy(1))
 Range("A6").Value=TypeName(Twice(1.25!))
 Range("A7").Value=CDbl(Twice(1.25!))
 fixed(1)=3.5!
 Erase fixed
 Range("A8").Value=TypeName(fixed(1))
 Range("A9").Value=CDbl(fixed(1))
End Sub
"#,
    );
    for (a, v) in [
        ("A1", json!(16777220.0)),
        ("A2", json!("Single()")),
        ("A3", json!(8196)),
        ("A4", json!("Single")),
        ("A5", json!(16777218.0)),
        ("A6", json!("Single")),
        ("A7", json!(2.5)),
        ("A8", json!("Single")),
        ("A9", json!(0.0)),
    ] {
        assert_eq!(b.get("Sheet1", a), v, "{a}");
    }
}
#[test]
fn single_v27_overflow_null_invalid_input_and_narrow_byref_are_catchable() {
    for expression in ["CSng(\"3.4028235e38\")", "CSng(\"340282346638528859811704183484516925440\")*2!", "CLng(CSng(2147483647#))", "CInt(CSng(32767.25))"] {
        let b = book(&format!(
            "Sub Main()\nDim s As Single\ns=2.5!\nOn Error Resume Next\ns={expression}\nRange(\"A1\").Value=Err.Number\nRange(\"A2\").Value=CStr(s)\nEnd Sub"
        ));
        assert_eq!(b.get("Sheet1", "A1"), json!(6), "{expression}");
        assert_eq!(b.get("Sheet1", "A2"), json!("2.5"));
    }
    for (expression, error) in [("CSng(Null)", 94), ("CSng(\"1,25\")", 13), ("1!/0!", 11), ("0!/0!", 6)] {
        let b = book(&format!("Sub Main()\nOn Error Resume Next\nDim n\nn={expression}\nRange(\"A1\").Value=Err.Number\nEnd Sub"));
        assert_eq!(b.get("Sheet1", "A1"), json!(error), "{expression}");
    }
    for (declaration, parameter) in [("Double", "Single"), ("Single", "Double"), ("Long", "Single"), ("Single", "Long")] {
        let b = book(&format!(
            "Sub Change(ByRef n As {parameter})\nn=9\nEnd Sub\nSub Main()\nDim n As {declaration}\nn=2\nOn Error Resume Next\nChange n\nRange(\"A1\").Value=Err.Number\nRange(\"A2\").Value=CStr(n)\nEnd Sub"
        ));
        assert_eq!(b.get("Sheet1", "A1"), json!(13), "{declaration}/{parameter}");
        assert_eq!(b.get("Sheet1", "A2"), json!("2"));
    }
}
const SAVED: &str = r#"
Type Packet
 Amount As Single
End Type
Private saved As Single
Private values() As Single
Private boxed As Variant
Private packet As Packet
Sub Init()
 saved=0.1!
 boxed=-0!
 ReDim values(1 To 2)
 values(1)=1e-45!
 packet.Amount=16777216!
 Tick
End Sub
Sub Tick()
 Static local As Single
 local=local+0.25!
 saved=saved+0.1!
 Range("A1").Value=CStr(saved)
 Range("A2").Value=VarType(values)
 Range("A3").Value=VarType(boxed)
 Range("A4").Value=TypeName(packet.Amount)
 Range("A5").Value=CStr(local)
End Sub
"#;
#[test]
fn single_v27_checkpoint_roundtrip_retains_bits_subnormals_and_negative_zero_atomically() {
    let p = Program::new(&[("M".into(), SAVED.into())]);
    assert!(p.broken.is_empty(), "{:?}", p.broken);
    let mut h = FakeHost(Book::default());
    let state = {
        let mut it = Interp::new(&p, &mut h);
        run(&mut it, "Init").unwrap();
        it.export_state().unwrap()
    };
    assert_eq!(state["version"], 22);
    let text = state.to_string();
    assert!(text.contains("80000000"));
    assert!(text.contains("00000001"));
    let mut it = Interp::new(&p, &mut h);
    it.import_state(&state).unwrap();
    run(&mut it, "Tick").unwrap();
    let before = it.export_state().unwrap();
    fn replace(v: &mut serde_json::Value, new: &serde_json::Value) -> bool {
        if v.as_array().is_some_and(|a| a.first().and_then(serde_json::Value::as_str) == Some("single")) {
            *v = new.clone();
            return true;
        }
        match v {
            serde_json::Value::Array(a) => a.iter_mut().any(|v| replace(v, new)),
            serde_json::Value::Object(o) => o.values_mut().any(|v| replace(v, new)),
            _ => false,
        }
    }
    for bad in [
        json!(["single", "7f800000"]),
        json!(["single", "ff800000"]),
        json!(["single", "7fc00001"]),
        json!(["single", "3F800000"]),
        json!(["single", "000000000"]),
        json!(["single", 1.0]),
        json!(["single", "3f800000", true]),
    ] {
        let mut state = before.clone();
        assert!(replace(&mut state, &bad));
        assert!(it.import_state(&state).is_err(), "{bad}");
        assert_eq!(it.export_state().unwrap(), before);
    }
    let mut wrong = before.clone();
    let row = wrong["globals"].as_array_mut().unwrap().iter_mut().find(|row| row[1] == "saved").unwrap();
    row[2][2] = json!(["number", 1.0]);
    assert!(it.import_state(&wrong).is_err());
    assert_eq!(it.export_state().unwrap(), before);
    let mut old = before.clone();
    old["version"] = json!(11);
    assert!(it.import_state(&old).is_err());
    drop(it);
    for (a, v) in [("A1", json!("0.3")), ("A2", json!(8196)), ("A3", json!(4)), ("A4", json!("Single")), ("A5", json!("0.5"))] {
        assert_eq!(h.0.get("Sheet1", a), v, "{a}");
    }
}
#[test]
fn single_v27_pure_debugger_retains_single_literals_and_conversions() {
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
    for (e, want) in [("TypeName(1!+2!)", "Single"), ("CStr(CSng(0.1))", "0.1"), ("CStr(16777216!+1!)", "1.677722E+07")] {
        let e = crate::vba::parser::parse_debug_expression(e).unwrap();
        assert_eq!(it.debug_value(0, &e).unwrap().to_str().unwrap(), want);
    }
    assert!(it.debug_value(0, &crate::vba::parser::parse_debug_expression("Range(\"A1\")").unwrap()).is_err());
}
#[test]
fn single_v27_literal_overflow_is_a_compile_error() {
    for n in ["3.4028235e38!", "340282346638528859811704183484516925441!"] {
        assert!(crate::vba::parser::parse_module("M", &format!("Sub Main()\nDim n\nn={n}\nEnd Sub")).is_err());
    }
}

#[test]
fn single_v27_integral_operators_check_operand_bounds_before_calculation() {
    let b = book(
        r#"
Sub Main()
 Range("A1").Value=5.5! \ 2!
 Range("A2").Value=TypeName(5.5! \ 2!)
 Range("A3").Value=TypeName(5.5! \ CInt(2))
 Range("A4").Value=5.5! Mod 4!
 Range("A5").Value=Not 1.5!
 On Error Resume Next
 Dim n
 n=CSng(1e20) Mod 1!
 Range("A6").Value=Err.Number
End Sub
"#,
    );
    for (a, v) in [("A1", json!(3)), ("A2", json!("Long")), ("A3", json!("Integer")), ("A4", json!(2)), ("A5", json!(-3)), ("A6", json!(6))] {
        assert_eq!(b.get("Sheet1", a), v, "{a}");
    }
}
