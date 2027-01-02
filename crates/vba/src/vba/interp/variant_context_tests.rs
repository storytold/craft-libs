use super::*;
use crate::{
    fakehost::Book,
    tests::{FakeHost, big_stack},
};
fn book(source: &str) -> Book {
    let source = source.to_owned();
    big_stack(move || {
        let p = Program::new(&[("M".into(), source)]);
        assert!(p.broken.is_empty(), "{:?}", p.broken);
        let mut h = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut h);
        let (m, f) = it.find("Main").unwrap();
        it.run(m, f).unwrap();
        drop(it);
        h.0
    })
}
#[test]
fn variant_arithmetic_promotes_but_fixed_inputs_and_destinations_overflow() {
    let b = book(
        r#"Option Explicit
Sub Main()
 Dim x As Variant, y As Variant, n As Integer
 x=CByte(255): y=CByte(255)
 Range("A1").Value=TypeName(x+1)
 Range("A2").Value=TypeName(x+y)
 Range("A3").Value=TypeName(x*y)
 x=CInt(30000)
 Range("A4").Value=x+x
 Range("A5").Value=TypeName(x*x)
 x=CLng(2147483647)
 Range("A6").Value=TypeName(x+1)
 x=CSng(3E38)
 Range("A7").Value=TypeName(x*2)
 x=CLng(-2147483648#)
 Range("A8").Value=TypeName(-x)
 x=DateSerial(9999,12,31)
 Range("A9").Value=TypeName(x+1)
 Range("A10").Value=TypeName(x+CLngLng(1))
 x=CInt(-32768): y=CInt(-1)
 Range("C1").Value=TypeName(x\y)
 x=CLng(-2147483648#):y=CLng(-1)
 Range("C2").Value=TypeName(x\y)
 On Error Resume Next
 y=CInt(30000)+CInt(30000): Range("B1").Value=Err.Number: Err.Clear
 x=CInt(30000): n=x+x: Range("B2").Value=Err.Number: Err.Clear
 x=CCur("922337203685477.5807"): y=x+1: Range("B3").Value=Err.Number: Err.Clear
 x=CDec("79228162514264337593543950335"): y=x+1: Range("B4").Value=Err.Number: Err.Clear
 x=1E308: y=x*x: Range("B5").Value=Err.Number: Err.Clear
 x=CLngLng("9223372036854775807"): y=x+1: Range("B6").Value=Err.Number: Err.Clear
End Sub"#,
    );
    for (at, v) in [
        ("A1", json!("Integer")),
        ("A2", json!("Integer")),
        ("A3", json!("Long")),
        ("A4", json!(60000)),
        ("A5", json!("Long")),
        ("A6", json!("Double")),
        ("A7", json!("Double")),
        ("A8", json!("Double")),
        ("A9", json!("Double")),
        ("A10", json!("Double")),
        ("C1", json!("Long")),
        ("C2", json!("Double")),
        ("B6", json!(6)),
        ("B1", json!(6)),
        ("B2", json!(6)),
        ("B3", json!(6)),
        ("B4", json!(6)),
        ("B5", json!(6)),
    ] {
        assert_eq!(b.get("Sheet1", at), v, "{at}");
    }
}
#[test]
fn comparisons_distinguish_declared_types_from_variant_subtypes() {
    let b = book(
        r#"Option Explicit
Function FixedText() As String
 FixedText="10"
End Function
Function BoxedNumber() As Variant
 BoxedNumber=2
End Function
Sub Main()
 Dim a As Variant,b As Variant,n As Long,s As String
 a=10: b="2": n=10: s="10"
 Range("A1").Value=(a<b)
 Range("A2").Value=(n<b)
 Range("A3").Value=(s<BoxedNumber())
 Range("A4").Value=(FixedText()<BoxedNumber())
 Range("A5").Value=(a>b)
 Range("A6").Value=(a=b)
 Range("A7").Value=(a<>b)
 Range("A8").Value=(a<=b)
 Range("A9").Value=(a>=b)
 b=Empty: Range("B1").Value=(b=0): Range("B2").Value=(b="")
 Range("B3").Value=(CSng(0.1)=CDbl(0.1))
 a=2: Range("C1").Value=s+a
 b="2": Range("C2").Value=a+b
 b="text"
 On Error Resume Next
 a=(n=b): Range("B4").Value=Err.Number: Err.Clear
End Sub"#,
    );
    for (at, v) in [
        ("A1", json!(true)),
        ("A2", json!(false)),
        ("A3", json!(true)),
        ("A4", json!(true)),
        ("A5", json!(false)),
        ("A6", json!(false)),
        ("A7", json!(true)),
        ("A8", json!(true)),
        ("A9", json!(false)),
        ("B1", json!(true)),
        ("B2", json!(true)),
        ("B3", json!(true)),
        ("C1", json!("102")),
        ("C2", json!(4.0)),
        ("B4", json!(13)),
    ] {
        assert_eq!(b.get("Sheet1", at), v, "{at}");
    }
}
#[test]
fn null_logic_matches_office_boolean_tables_and_keeps_eager_evaluation() {
    let b = book(
        r#"Option Explicit
Private count As Long
Function RightSide() As Boolean
 count=count+1
 RightSide=True
End Function
Sub Main()
 Dim v As Variant
 Range("A1").Value=(False And Null)
 Range("A2").Value=(True Or Null)
 Range("A3").Value=(False Imp Null)
 Range("A4").Value=(Null Imp True)
 Range("A5").Value=IsNull(True And Null)
 Range("A6").Value=IsNull(False Or Null)
 Range("A7").Value=IsNull(Null Xor True)
 Range("A8").Value=IsNull(Null Eqv False)
 v=False And RightSide()
 v=True Or RightSide()
 Range("B1").Value=count
 On Error Resume Next
 v=False And (1/0): Range("B2").Value=Err.Number
End Sub"#,
    );
    for (at, v) in [
        ("A1", json!(false)),
        ("A2", json!(true)),
        ("A3", json!(true)),
        ("A4", json!(true)),
        ("A5", json!(true)),
        ("A6", json!(true)),
        ("A7", json!(true)),
        ("A8", json!(true)),
        ("B1", json!(2)),
        ("B2", json!(11)),
    ] {
        assert_eq!(b.get("Sheet1", at), v, "{at}");
    }
}

#[test]
fn all_boolean_null_truth_tables_and_invalid_operands() {
    let values = [Value::Bool(false), Value::Bool(true), Value::Null];
    let tables = [
        (BinOp::And, [[Some(false), Some(false), Some(false)], [Some(false), Some(true), None], [Some(false), None, None]]),
        (BinOp::Or, [[Some(false), Some(true), None], [Some(true), Some(true), Some(true)], [None, Some(true), None]]),
        (BinOp::Xor, [[Some(false), Some(true), None], [Some(true), Some(false), None], [None, None, None]]),
        (BinOp::Eqv, [[Some(true), Some(false), None], [Some(false), Some(true), None], [None, None, None]]),
        (BinOp::Imp, [[Some(true), Some(true), Some(true)], [Some(false), Some(true), None], [None, Some(true), None]]),
    ];
    for (op, table) in tables {
        for (i, a) in values.iter().enumerate() {
            for (j, b) in values.iter().enumerate() {
                let expected = table.get(i).and_then(|r| r.get(j)).copied().flatten().map(Value::Bool).unwrap_or(Value::Null);
                assert_eq!(ops::binary(op, a, b, false).unwrap(), expected, "{op:?} {a:?} {b:?}");
            }
        }
        assert_eq!(ops::binary(op, &Value::Error(9), &Value::Null, false).unwrap_err().number, 13);
    }
    assert_eq!(ops::binary(BinOp::Or, &Value::str("invalid"), &Value::Null, false).unwrap_err().number, 13);
}

#[test]
fn getters_arrays_records_with_and_default_members_keep_declaration_context() {
    big_stack(|| {
        let class = r#"Public Property Get Text() As String
 M.getters=M.getters+1
 Text="10"
End Property
Attribute Text.VB_UserMemId = 0
"#;
        let source = r#"Option Explicit
Public getters As Long
Private subscripts As Long
Type Pair
 Text As String
End Type
Function NextIndex() As Long
 subscripts=subscripts+1
 NextIndex=1
End Function
Function Factory() As Thing
 Set Factory=New Thing
End Function
Function Number() As Variant
 Number=2
End Function
Sub Main()
 Dim o As Thing, a(1 To 1) As Variant, p As Pair
 Set o=New Thing
 a(1)=CInt(30000): p.Text="10"
 Range("A1").Value=TypeName(a(NextIndex())+a(NextIndex()))
 Range("A2").Value=subscripts
 Range("A3").Value=(o.Text<Number())
 With o
  Range("A4").Value=(.Text<Number())
 End With
 Range("A5").Value=(Factory().Text<Number())
 Range("A6").Value=(p.Text<Number())
 Range("A7").Value=(o<Number())
 Range("A8").Value=getters
 Range("A9").Value=(Range("A1").Address<Number())
End Sub"#;
        let p = Program::new(&[("M".into(), source.into()), ("Thing".into(), class.into())]);
        assert!(p.broken.is_empty(), "{:?}", p.broken);
        let mut h = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut h);
        it.register_classes(&["Thing".into()]);
        let (m, f) = it.find("M.Main").unwrap();
        it.run(m, f).unwrap();
        drop(it);
        for (at, v) in [
            ("A1", json!("Long")),
            ("A2", json!(2)),
            ("A3", json!(true)),
            ("A4", json!(true)),
            ("A5", json!(true)),
            ("A6", json!(true)),
            ("A7", json!(true)),
            ("A8", json!(4)),
            ("A9", json!(true)),
        ] {
            assert_eq!(h.0.get("Sheet1", at), v, "{at}");
        }
    });
}

#[test]
fn select_case_and_for_variant_counter_use_the_same_rules() {
    let b = book(
        r#"Option Explicit
Const boxed As Variant=30000
Const total=boxed+boxed
Sub Main()
 Dim v As Variant, text As Variant, hits As Long
 v=10: text="2"
 Select Case v
 Case Is < text
  Range("A1").Value="less"
 Case Else
  Range("A1").Value="wrong"
 End Select
 For v=CInt(32766) To 32768
  hits=hits+1
 Next v
 Range("A2").Value=hits
 Range("A3").Value=TypeName(v)
 Range("A4").Value=total
End Sub"#,
    );
    for (at, v) in [("A1", json!("less")), ("A2", json!(3)), ("A3", json!("Long")), ("A4", json!(60000))] {
        assert_eq!(b.get("Sheet1", at), v, "{at}");
    }
}

#[test]
fn debugger_uses_the_selected_frame_declarations_without_running_code() {
    let p = Program::new(&[(
        "M".into(),
        "Sub Outer()
End Sub
Sub Main()
End Sub"
            .into(),
    )]);
    let mut h = FakeHost(Book::default());
    let mut it = Interp::new(&p, &mut h);
    for (name, ty) in [("Outer", Ty::Variant), ("Main", Ty::Integer)] {
        let (m, f) = it.find(name).unwrap();
        let mut locals = HashMap::new();
        locals.insert("x".into(), slot(Value::Int(30000), ty));
        it.frames.push(Frame {
            array_locks: Vec::new(),
            module: m,
            procedure: f,
            is_static: false,
            instance: None,
            locals,
            consts: HashMap::new(),
            with: Vec::new(),
            on_error: OnErr::Off,
            handling: false,
            gosub_depth: 0,
            line: 1,
        });
    }
    let e = crate::vba::parser::parse_debug_expression("x+x").unwrap();
    assert_eq!(it.debug_value(0, &e).unwrap(), Value::Long(60000));
    assert!(it.debug_value(1, &e).is_err());
}
