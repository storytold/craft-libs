use super::*;
use crate::{fakehost::Book, tests::FakeHost};
fn run(it: &mut Interp<'_>, name: &str) -> Result<(), Failure> {
    let (m, p) = it.find(name).unwrap();
    it.run(m, p)
}
#[test]
fn record_array_byref_allocates_forwards_resizes_and_survives_requests() {
    let p = Program::new(&[(
        "M".into(),
        r#"
Public Type Item
 Quantity As Long
 Code As String * 4
End Type
Private saved() As Item
Sub Main()
 Fill saved
 Forward saved
 Range("A1").Value=saved(3).Quantity
 Range("B1").Value=saved(3).Code
 Range("C1").Value=UBound(saved)
End Sub
Sub Fill(ByRef items() As Item)
 ReDim items(2 To 3)
 items(3).Quantity=7
 items(3).Code="X"
End Sub
Sub Forward(ByRef items() As Item)
 Grow items
End Sub
Sub Grow(ByRef items() As Item)
 ReDim Preserve items(2 To 4)
 items(3).Quantity=items(3).Quantity+2
End Sub
Sub NextRun()
 Grow saved
 Range("A2").Value=saved(3).Quantity
 Range("B2").Value=saved(4).Quantity
End Sub
"#
        .into(),
    )]);
    assert!(p.broken.is_empty(), "{:?}", p.broken);
    let mut h = FakeHost(Book::default());
    let state = {
        let mut it = Interp::new(&p, &mut h);
        run(&mut it, "M.Main").unwrap();
        it.export_state().unwrap()
    };
    let mut it = Interp::new(&p, &mut h);
    it.import_state(&state).unwrap();
    run(&mut it, "M.NextRun").unwrap();
    drop(it);
    for (at, v) in [("A1", json!(9)), ("B1", json!("X   ")), ("C1", json!(4)), ("A2", json!(11)), ("B2", json!(0))] {
        assert_eq!(h.0.get("Sheet1", at), v, "{at}");
    }
}
#[test]
fn record_array_fields_and_multidimensional_arrays_are_addressed_byref() {
    let p = Program::new(&[(
        "M".into(),
        r#"
Type Item
 Quantity As Long
End Type
Type Packet
 Rows(1 To 2) As Item
End Type
Sub Main()
 Dim packet As Packet
 Fill packet.Rows
 Dim grid(-1 To 0, 4 To 5) As Item
 ChangeGrid grid
 Range("A1").Value=packet.Rows(2).Quantity
 Range("B1").Value=grid(-1,5).Quantity
End Sub
Sub Fill(ByRef items() As Item)
 items(2).Quantity=17
End Sub
Sub ChangeGrid(ByRef items() As Item)
 items(LBound(items,1),UBound(items,2)).Quantity=23
End Sub
"#
        .into(),
    )]);
    let mut h = FakeHost(Book::default());
    let mut it = Interp::new(&p, &mut h);
    run(&mut it, "M.Main").unwrap();
    drop(it);
    assert_eq!(h.0.get("Sheet1", "A1"), json!(17));
    assert_eq!(h.0.get("Sheet1", "B1"), json!(23));
}
#[test]
fn different_record_array_types_are_refused_before_the_callee_runs() {
    let p = Program::new(&[(
        "M".into(),
        r#"
Type A
 Quantity As Long
End Type
Type B
 Quantity As Long
End Type
Sub Main()
 Dim data() As B
 On Error Resume Next
 Fill data
 Range("A1").Value=Err.Number
End Sub
Sub Fill(ByRef items() As A)
 Range("Z1").Value=99
 ReDim items(1 To 2)
End Sub
"#
        .into(),
    )]);
    let mut h = FakeHost(Book::default());
    let mut it = Interp::new(&p, &mut h);
    run(&mut it, "M.Main").unwrap();
    drop(it);
    assert_eq!(h.0.get("Sheet1", "A1"), json!(13));
    assert_eq!(h.0.get("Sheet1", "Z1"), serde_json::Value::Null);
}

#[test]
fn omitted_required_record_array_reports_argument_not_optional() {
    let p=Program::new(&[("M".into(),"Type Item\nn As Long\nEnd Type\nSub Main()\nOn Error Resume Next\nFill\nRange(\"A1\").Value=Err.Number\nEnd Sub\nSub Fill(ByRef items() As Item)\nEnd Sub".into())]);
    let mut h = FakeHost(Book::default());
    let mut it = Interp::new(&p, &mut h);
    run(&mut it, "M.Main").unwrap();
    drop(it);
    assert_eq!(h.0.get("Sheet1", "A1"), json!(449));
}
