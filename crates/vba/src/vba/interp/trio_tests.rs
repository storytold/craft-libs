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
fn lset_keeps_width_pads_and_truncates_strings_and_variants() {
    let b = book(
        r#"Option Explicit
Sub Main()
 Dim s As String,v As Variant,f As String * 5
 s="12345": LSet s="xy": Range("A1").Value=s
 LSet s="abcdef": Range("A2").Value=s
 v="1234": LSet v="é": Range("A3").Value=v
 LSet f="Q": Range("A4").Value=f
 s="": LSet s="Q": Range("A5").Value=Len(s)
End Sub"#,
    );
    for (at, value) in [("A1", json!("xy   ")), ("A2", json!("abcde")), ("A3", json!("é   ")), ("A4", json!("Q    ")), ("A5", json!(0))] {
        assert_eq!(b.get("Sheet1", at), value, "{at}");
    }
}
#[test]
fn rset_pads_left_but_truncates_the_leftmost_source_characters() {
    let b = book(
        r#"Sub Main()
 Dim s As String
 s="12345": RSet s="xy": Range("A1").Value=s
 RSet s="abcdef": Range("A2").Value=s
End Sub"#,
    );
    assert_eq!(b.get("Sheet1", "A1"), json!("   xy"));
    assert_eq!(b.get("Sheet1", "A2"), json!("abcde"));
}
#[test]
fn computed_goto_and_gosub_choose_targets_and_return_to_continuation() {
    let b = book(
        r#"Sub Main()
 Dim n As Long
 For n=1 To 2
  On n GoSub First,Second
 Next n
 On 2 GoTo Wrong,200
Wrong:
 Err.Raise 5
200 Range("A3").Value=99
 Exit Sub
First:
 Range("A1").Value=11
 Return
Second:
 Range("A2").Value=22
 Return
End Sub"#,
    );
    assert_eq!(b.get("Sheet1", "A1"), json!(11));
    assert_eq!(b.get("Sheet1", "A2"), json!(22));
    assert_eq!(b.get("Sheet1", "A3"), json!(99));
}
#[test]
fn aligned_addresses_execute_indices_once_keep_width_and_protect_leases() {
    let b = book(
        r#"Option Explicit
Type Label
 Text As String
End Type
Private calls As Long
Private values() As String
Private globalText As String
Function IndexOnce() As Long
 calls=calls+1: IndexOnce=1
End Function
Function Resize() As String
 ReDim values(1 To 3)
 Resize="X"
End Function
Function ChangeWidth() As String
 globalText="longer than before"
 ChangeWidth="X"
End Function
Sub Edit(ByRef text As String)
 RSet text="Q"
End Sub
Sub Main()
 Dim item As Label,s As String,v As Variant
 ReDim values(1 To 2)
 values(1)="12345"
 LSet values(IndexOnce())="AB"
 Edit values(1)
 Range("A1").Value=values(1): Range("A2").Value=calls
 item.Text="1234"
 With item
  LSet .Text="é"
 End With
 Range("A3").Value=item.Text
 globalText="12345": LSet globalText=ChangeWidth(): Range("A4").Value=globalText
 s="abcd": LSet s="😀X": Range("A5").Value=s
 s="123": RSet s="😀": Range("A6").Value=s
 On Error Resume Next
 LSet values(1)=Resize(): Range("B1").Value=Err.Number: Err.Clear
 Range("B2").Value=values(1)
 v=12: LSet v="X": Range("B3").Value=Err.Number: Err.Clear
 v="abc": RSet v=Null: Range("B4").Value=Err.Number: Err.Clear
 Range("B5").Value=v
 s="x": LSet s="😀": Range("B6").Value=Err.Number: Err.Clear
 Range("B7").Value=s
End Sub"#,
    );
    for (at, v) in [
        ("A1", json!("    Q")),
        ("A2", json!(1)),
        ("A3", json!("é   ")),
        ("A4", json!("X    ")),
        ("A5", json!("😀X ")),
        ("A6", json!(" 😀")),
        ("B1", json!(10)),
        ("B2", json!("    Q")),
        ("B3", json!(13)),
        ("B4", json!(94)),
        ("B5", json!("abc")),
        ("B6", json!(5)),
        ("B7", json!("x")),
    ] {
        assert_eq!(b.get("Sheet1", at), v, "{at}");
    }
}
#[test]
fn lset_record_images_reinterpret_fixed_values_and_preserve_tail_and_field_aliases() {
    let b = book(
        r#"Type Bits
 n As Long
End Type
Type Pair
 x As Single
 y As Single
End Type
Type Packed
 a As Long
 b As Long
End Type
Type TextPair
 Text As String * 2
End Type
Type Numbers
 values(1 To 2) As Long
End Type
Type SingleValues
 values(1 To 2) As Single
End Type
Sub CopyWithAlias(ByRef field As Single,ByRef target As Pair,ByRef source As Bits)
 LSet target=source
 Range("A3").Value=field
End Sub
Sub Main()
 Dim b As Bits,p As Pair,raw As Packed,t As TextPair,a As Numbers,f As SingleValues
 b.n=1065353216: p.x=3: p.y=77
 CopyWithAlias p.x,p,b
 Range("A1").Value=p.x: Range("A2").Value=p.y
 b.n=4325441: LSet t=b: Range("A4").Value=t.Text
 a.values(1)=1065353216: a.values(2)=1073741824
 LSet f=a: Range("A5").Value=f.values(1): Range("A6").Value=f.values(2)
 raw.a=1065353216: raw.b=2139095040
 p.x=3: p.y=4
 On Error Resume Next
 LSet p=raw: Range("B1").Value=Err.Number: Err.Clear
 Range("B2").Value=p.x: Range("B3").Value=p.y
End Sub"#,
    );
    for (at, v) in [
        ("A1", json!(1.0)),
        ("A2", json!(77.0)),
        ("A3", json!(1.0)),
        ("A4", json!("AB")),
        ("A5", json!(1.0)),
        ("A6", json!(2.0)),
        ("B1", json!(6)),
        ("B2", json!(3.0)),
        ("B3", json!(4.0)),
    ] {
        assert_eq!(b.get("Sheet1", at), v, "{at}");
    }
}
#[test]
fn computed_selectors_coerce_integer_once_and_reject_invalid_ranges() {
    let b = book(
        r#"Private calls As Long
Function Selector() As Double
 calls=calls+1: Selector=1.5
End Function
Sub Main()
 On Selector() GoSub First,Second
 On 0 GoSub First,Second
 On 3 GoTo First,Second
 On 255 GoSub First,Second
 Range("A2").Value=calls
 On Error Resume Next
 On -1 GoSub First,Second
 Range("B1").Value=Err.Number: Err.Clear
 On 256 GoTo First,Second
 Range("B2").Value=Err.Number: Err.Clear
 On 32768 GoTo First,Second
 Range("B3").Value=Err.Number: Err.Clear
 On Null GoTo First,Second
 Range("B4").Value=Err.Number: Err.Clear
 On "text" GoTo First,Second
 Range("B5").Value=Err.Number: Err.Clear
 Exit Sub
First:
 Err.Raise 5
 Return
Second:
 Range("A1").Value=2
 Return
End Sub"#,
    );
    for (at, v) in [("A1", json!(2)), ("A2", json!(1)), ("B1", json!(5)), ("B2", json!(5)), ("B3", json!(6)), ("B4", json!(94)), ("B5", json!(13))] {
        assert_eq!(b.get("Sheet1", at), v, "{at}");
    }
}
#[test]
fn computed_gosub_nested_calls_resume_next_and_restore_with_context() {
    let b = book(
        r#"Type Label
 Text As String
End Type
Sub Main()
 Dim label As Label
 label.Text="1234"
 On Error Resume Next
 With label
  On 1 GoSub First
  RSet .Text="X"
 End With
 Range("A1").Value=label.Text
 Exit Sub
First:
 On 1 GoSub Second
 Range("A2").Value=22
 Return
Second:
 Err.Raise 5
 Range("A3").Value=33
 Return
End Sub"#,
    );
    assert_eq!(b.get("Sheet1", "A1"), json!("   X"));
    assert_eq!(b.get("Sheet1", "A2"), json!(22));
    assert_eq!(b.get("Sheet1", "A3"), json!(33));
}
#[test]
fn computed_branch_labels_are_checked_even_when_the_selector_skips_them() {
    for source in [
        "Sub Main()\nOn 0 GoTo Missing\nEnd Sub",
        "Sub Main()\nOn 0 GoSub 100\nEnd Sub",
        "Sub Main()\nOn 0 GoTo Target\nTarget:\nTarget:\nEnd Sub",
        "Sub Main()\nOn 1 GoTo Target,\nTarget:\nEnd Sub",
        "Sub Main()\nOn 1 GoTo 1.5\nEnd Sub",
        "Sub Main()\nOn 1 GoTo A+1\nA:\nEnd Sub",
    ] {
        assert!(crate::vba::parser::parse_module("M", source).is_err(), "{source}");
    }
    assert!(crate::vba::parser::parse_immediate("LSet s=\"x\"").is_ok());
    assert!(crate::vba::parser::parse_immediate("On 1 GoTo Target").is_err());
}
#[test]
fn aligned_public_class_fields_and_with_fields_use_stored_addresses() {
    big_stack(|| {
        let class = "Public Text As String\nPublic Values(1 To 2) As String\nPrivate hidden As String\nProperty Get Getter() As String\nM.getters=M.getters+1\nGetter=Text\nEnd Property";
        let main = r#"Public getters As Long
Sub Main()
 Dim o As Holder
 Set o=New Holder
 o.Text="12345": o.Values(1)="1234"
 LSet o.Text="AB"
 With o
  RSet .Text="Q"
  LSet .Values(1)="Z"
 End With
 Range("A1").Value=o.Text
 Range("A2").Value=o.Values(1)
End Sub"#;
        let p = Program::new(&[("M".into(), main.into()), ("Holder".into(), class.into())]);
        let mut h = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut h);
        it.register_classes(&["Holder".into()]);
        let (m, f) = it.find("M.Main").unwrap();
        it.run(m, f).unwrap();
        drop(it);
        assert_eq!(h.0.get("Sheet1", "A1"), json!("    Q"));
        assert_eq!(h.0.get("Sheet1", "A2"), json!("Z   "));
    });
}
#[test]
fn lset_record_images_reject_references_and_invalid_utf16_without_partial_writes() {
    let b = book(
        r#"Type TextValue
 Text As String * 2
End Type
Type Bits
 n As Long
End Type
Type VariableText
 Text As String
End Type
Sub Main()
 Dim t As TextValue,b As Bits,v As VariableText
 t.Text="OK": b.n=55296
 On Error Resume Next
 LSet t=b: Range("A1").Value=Err.Number: Err.Clear
 Range("A2").Value=t.Text
 v.Text="safe"
 LSet v=b: Range("A3").Value=Err.Number: Err.Clear
 Range("A4").Value=v.Text
End Sub"#,
    );
    for (at, v) in [("A1", json!(13)), ("A2", json!("OK")), ("A3", json!(5)), ("A4", json!("safe"))] {
        assert_eq!(b.get("Sheet1", at), v, "{at}");
    }
}
#[test]
fn alignment_rejects_numeric_array_constant_and_rset_record_destinations() {
    for statement in ["Dim n As Long\nLSet n=\"x\"", "Dim a(1 To 2) As String\nRSet a=\"x\"", "LSet \"literal\"=\"x\"", "Dim r As Rec\nRSet r=\"x\""] {
        let source = format!("Type Rec\n n As Long\nEnd Type\nSub Main()\n{statement}\nEnd Sub");
        let p = Program::new(&[("M".into(), source)]);
        let mut h = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut h);
        let (m, f) = it.find("Main").unwrap();
        assert!(it.run(m, f).is_err(), "{statement}");
    }
}
