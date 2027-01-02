use super::*;
use crate::{fakehost::Book, tests::FakeHost};
fn run(it: &mut Interp<'_>, name: &str) -> Result<(), Failure> {
    let (m, p) = it.find(name).unwrap();
    it.run(m, p)
}
const SOURCE: &str = r#"
Type Child
 Count As Long
End Type
Type Item
 Count As Long
 Code As String * 4
 Child As Child
 Data(1 To 2) As Long
 Ref As Collection
End Type
Private fixed(1 To 2) As Item
Private dynamic() As Item
Sub Main()
 fixed(1).Count=17:fixed(1).Code="X"
 fixed(1).Child.Count=8:fixed(1).Data(2)=9
 Set fixed(1).Ref=New Collection
 fixed(1).Ref.Add "value"
 ReDim dynamic(2 To 3)
 dynamic(3).Count=23
 Clear dynamic
 Erase fixed
 Range("A1").Value=fixed(1).Count
 Range("B1").Value=Asc(fixed(1).Code)
 Range("C1").Value=fixed(1).Child.Count
 Range("D1").Value=fixed(1).Data(2)
 Range("E1").Value=(fixed(1).Ref Is Nothing)
 Range("F1").Value=UBound(fixed)
 Range("G1").Value=IsArray(dynamic)
 On Error Resume Next
 Range("H1").Value=UBound(dynamic)
 Range("I1").Value=Err.Number
End Sub
Sub Clear(ByRef items() As Item)
 Erase items
End Sub
Sub NextRun()
 On Error Resume Next
 Range("A2").Value=UBound(dynamic)
 Range("B2").Value=Err.Number
 Err.Clear
 ReDim dynamic(4 To 5)
 dynamic(5).Count=31
 Range("C2").Value=dynamic(5).Count
 Range("D2").Value=UBound(fixed)
End Sub
"#;
#[test]
fn erase_records_resets_fields_and_deallocates_dynamic_storage_across_requests() {
    let p = Program::new(&[("M".into(), SOURCE.into())]);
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
    for (at, v) in [
        ("A1", json!(0)),
        ("B1", json!(0)),
        ("C1", json!(0)),
        ("D1", json!(0)),
        ("E1", json!(true)),
        ("F1", json!(2)),
        ("G1", json!(true)),
        ("I1", json!(9)),
        ("B2", json!(9)),
        ("C2", json!(31)),
        ("D2", json!(2)),
    ] {
        assert_eq!(h.0.get("Sheet1", at), v, "{at}");
    }
}
#[test]
fn erase_static_record_array_preserves_an_active_byref_field_address() {
    let p=Program::new(&[("M".into(),"Type Item\nCount As Long\nEnd Type\nPrivate rows(1 To 2) As Item\nSub Main()\nrows(1).Count=4\nClear rows(1).Count\nRange(\"A1\").Value=rows(1).Count\nEnd Sub\nSub Clear(ByRef n As Long)\nErase rows\nn=n+5\nEnd Sub".into())]);
    let mut h = FakeHost(Book::default());
    let mut it = Interp::new(&p, &mut h);
    run(&mut it, "M.Main").unwrap();
    drop(it);
    assert_eq!(h.0.get("Sheet1", "A1"), json!(5));
}

#[test]
fn erase_primitive_variant_and_fixed_string_arrays_keep_their_declarations() {
    let source = r#"
Sub Main()
 Dim numbers(2 To 3) As Double
 Dim text(1 To 2) As String
 Dim padded(0 To 1) As String * 3
 Dim objects(1 To 2) As Collection
 Dim variants(1 To 2) As Variant
 Dim data() As Long
 Dim wrapped As Variant
 numbers(2)=7:text(1)="hello":padded(0)="X"
 Set objects(1)=New Collection
 variants(1)="X"
 ReDim data(1 To 3)
 data(1)=8
 wrapped=Array(7,8)
 Erase numbers,text,padded,objects,variants,data,wrapped
 Range("A1").Value=numbers(2)
 Range("B1").Value=Len(text(1))
 Range("C1").Value=Len(padded(0))
 Range("D1").Value=Asc(padded(0))
 Range("E1").Value=(objects(1) Is Nothing)
 Range("F1").Value=IsEmpty(variants(1))
 Range("G1").Value=IsArray(data)
 Range("H1").Value=IsArray(wrapped)
 Range("I1").Value=LBound(numbers)
 On Error Resume Next
 ReDim numbers(1 To 4)
 Range("J1").Value=Err.Number
 Err.Clear
 Range("K1").Value=data(1)
 Range("L1").Value=Err.Number
End Sub
"#;
    let p = Program::new(&[("M".into(), source.into())]);
    let mut h = FakeHost(Book::default());
    let mut it = Interp::new(&p, &mut h);
    run(&mut it, "M.Main").unwrap();
    drop(it);
    for (at, v) in [
        ("A1", json!(0.0)),
        ("B1", json!(0)),
        ("C1", json!(3)),
        ("D1", json!(0)),
        ("E1", json!(true)),
        ("F1", json!(true)),
        ("G1", json!(true)),
        ("H1", json!(false)),
        ("I1", json!(2)),
        ("J1", json!(10)),
        ("L1", json!(9)),
    ] {
        assert_eq!(h.0.get("Sheet1", at), v, "{at}");
    }
}

#[test]
fn erase_static_and_class_array_kinds_survive_checkpoints_and_reject_tampering() {
    let p = Program::new(&[
        (
            "M".into(),
            r#"
Private box As Box
Sub Init()
 Set box=New Box
 box.Init
 Tick
End Sub
Sub NextRun()
 box.Check
 Tick
End Sub
Static Sub Tick()
 Dim fixed(2 To 3) As Long
 Dim dynamic() As Long
 fixed(2)=fixed(2)+1
 Range("A1").Value=fixed(2)
 Erase dynamic
 Range("B1").Value=IsArray(dynamic)
End Sub
"#
            .into(),
        ),
        (
            "Box".into(),
            r#"
Private fixed(2 To 3) As Long
Private dynamic() As Long
Public Sub Init()
 ReDim dynamic(1 To 4)
 fixed(2)=17
 Erase dynamic
End Sub
Public Sub Check()
 Range("C1").Value=fixed(2)
 Erase fixed
 Range("D1").Value=fixed(2)
 Range("E1").Value=IsArray(dynamic)
 On Error Resume Next
 Range("F1").Value=UBound(dynamic)
 Range("G1").Value=Err.Number
End Sub
"#
            .into(),
        ),
    ]);
    let mut h = FakeHost(Book::default());
    let state = {
        let mut it = Interp::new(&p, &mut h);
        it.register_classes(&["Box".to_string()]);
        run(&mut it, "M.Init").unwrap();
        it.export_state().unwrap()
    };
    let mut it = Interp::new(&p, &mut h);
    it.register_classes(&["Box".to_string()]);
    for kind in ["statics", "instances"] {
        let mut bad = state.clone();
        if kind == "statics" {
            bad[kind][0][4][7] = json!(!bad[kind][0][4][7].as_bool().unwrap());
        } else {
            bad[kind][0][3][0][1][7] = json!(!bad[kind][0][3][0][1][7].as_bool().unwrap());
        }
        let before = it.export_state().unwrap();
        assert!(it.import_state(&bad).is_err(), "{kind}");
        assert_eq!(it.export_state().unwrap(), before);
    }
    it.import_state(&state).unwrap();
    run(&mut it, "M.NextRun").unwrap();
    drop(it);
    for (at, v) in [("A1", json!(2)), ("B1", json!(true)), ("C1", json!(17)), ("D1", json!(0)), ("E1", json!(true)), ("G1", json!(9))] {
        assert_eq!(h.0.get("Sheet1", at), v, "{at}");
    }
}
