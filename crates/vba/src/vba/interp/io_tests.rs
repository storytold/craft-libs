use super::*;
use crate::{fakehost::Book, tests::FakeHost};
fn run(it: &mut Interp<'_>, name: &str) -> Result<(), Failure> {
    let (m, p) = it.find(name).unwrap();
    it.run(m, p)
}
#[test]
fn byref_elements_lock_storage_and_release_on_return_or_error() {
    let p = Program::new(&[(
        "M".into(),
        r#"
Private a() As Long
Sub Main()
 ReDim a(1 To 3)
 a(2)=7
 Change a(2)
 Range("A1").Value=a(2)
 ReDim Preserve a(1 To 4)
 Range("B1").Value=UBound(a)
 On Error Resume Next
 Fail a(2)
 Err.Clear
 ReDim Preserve a(1 To 5)
 Range("C1").Value=Err.Number
 Range("D1").Value=UBound(a)
End Sub
Sub Change(ByRef x As Long)
 x=x+10
 Range("E1").Value=a(2)
 On Error Resume Next
 ReDim a(1 To 9)
 Range("F1").Value=Err.Number
 Err.Clear
 Erase a
 Range("G1").Value=Err.Number
End Sub
Sub Fail(ByRef x As Long)
 Err.Raise 5
End Sub
"#
        .into(),
    )]);
    let mut h = FakeHost(Book::default());
    let mut it = Interp::new(&p, &mut h);
    run(&mut it, "M.Main").unwrap();
    drop(it);
    for (at, v) in [("A1", 17), ("B1", 4), ("C1", 0), ("D1", 5), ("E1", 17), ("F1", 10), ("G1", 10)] {
        assert_eq!(h.0.get("Sheet1", at), json!(v), "{at}");
    }
}
#[test]
fn for_each_variant_replacement_is_locked_and_exit_releases_it() {
    let p = Program::new(&[(
        "M".into(),
        r#"
Sub Main()
 Dim a As Variant,item As Variant
 a=Array(1,2)
 For Each item In a
  On Error Resume Next
  a=99
  Range("A1").Value=Err.Number
  Err.Clear
  Erase a
  Range("B1").Value=Err.Number
  Exit For
 Next
 Err.Clear
 a=23
 Range("C1").Value=a
End Sub
"#
        .into(),
    )]);
    let mut h = FakeHost(Book::default());
    let mut it = Interp::new(&p, &mut h);
    run(&mut it, "M.Main").unwrap();
    drop(it);
    for (at, v) in [("A1", 10), ("B1", 10), ("C1", 23)] {
        assert_eq!(h.0.get("Sheet1", at), json!(v));
    }
}
#[test]
fn exposed_public_records_box_copy_and_checkpoint_without_aliasing() {
    let p = Program::new(&[
        ("Records".into(), "Attribute VB_Exposed = True\nPublic Type Item\nCount As Long\nCode As String * 4\nEnd Type".into()),
        (
            "M".into(),
            r#"
Private original As Records.Item
Private box As Variant
Sub Main()
 original.Count=7:original.Code="ABC"
 box=original
 original.Count=19
 Range("A1").Value=box.Count
 Range("B1").Value=VarType(box)
 Range("C1").Value=TypeName(box)
 Copy box
End Sub
Sub Copy(ByVal v As Variant)
 v.Count=53
End Sub
Sub NextRun()
 Dim back As Records.Item
 back=box
 Range("A2").Value=back.Count
 Range("B2").Value=back.Code
End Sub
"#
            .into(),
        ),
    ]);
    assert!(p.broken.is_empty(), "{:?}", p.broken);
    let mut h = FakeHost(Book::default());
    let state = {
        let mut it = Interp::new(&p, &mut h);
        it.register_classes(&["Records".into()]);
        run(&mut it, "M.Main").unwrap();
        it.export_state().unwrap()
    };
    let mut it = Interp::new(&p, &mut h);
    it.register_classes(&["Records".into()]);
    it.import_state(&state).unwrap();
    run(&mut it, "M.NextRun").unwrap();
    drop(it);
    for (at, v) in [("A1", json!(7)), ("B1", json!(36)), ("C1", json!("Item")), ("A2", json!(7)), ("B2", json!("ABC "))] {
        assert_eq!(h.0.get("Sheet1", at), v, "{at}");
    }
}
#[test]
fn standard_module_record_arrays_cannot_be_boxed_to_variant() {
    let p = Program::new(&[("M".into(), "Type Item\nCount As Long\nEnd Type\nSub Main()\nDim rows(1 To 2) As Item\nDim v As Variant\nv=rows\nEnd Sub".into())]);
    let mut h = FakeHost(Book::default());
    let mut it = Interp::new(&p, &mut h);
    assert_eq!(run(&mut it, "M.Main").unwrap_err().number, 13);
}
#[test]
fn typed_array_variant_copies_preserve_metadata_and_checkpoints() {
    let p = Program::new(&[(
        "M".into(),
        r#"
Private v As Variant
Sub Main()
 Dim n(1 To 2) As Long
 n(1)=7:v=n:n(1)=99
 Range("A1").Value=VarType(v)
 Range("B1").Value=TypeName(v)
 Range("C1").Value=v(1)
End Sub
Sub NextRun()
 Range("A2").Value=VarType(v)
 Range("B2").Value=v(1)
End Sub
"#
        .into(),
    )]);
    let mut h = FakeHost(Book::default());
    let state = {
        let mut it = Interp::new(&p, &mut h);
        run(&mut it, "M.Main").unwrap();
        it.export_state().unwrap()
    };
    let mut it = Interp::new(&p, &mut h);
    let mut bad = state.clone();
    for node in bad["nodes"].as_array_mut().unwrap() {
        if node[0] == "array" {
            node[3] = json!("ForgedType");
        }
    }
    assert!(it.import_state(&bad).is_err());
    it.import_state(&state).unwrap();
    run(&mut it, "M.NextRun").unwrap();
    drop(it);
    for (at, v) in [("A1", json!(8195)), ("B1", json!("Long()")), ("C1", json!(7)), ("A2", json!(8195)), ("B2", json!(7))] {
        assert_eq!(h.0.get("Sheet1", at), v, "{at}");
    }
}
#[test]
fn exposed_udt_arrays_box_as_independent_typed_arrays_and_restore() {
    let p = Program::new(&[
        ("Records".into(), "Attribute VB_Exposed = True\nPublic Type Item\nCount As Long\nEnd Type".into()),
        (
            "M".into(),
            r#"
Private rows(1 To 2) As Records.Item
Private boxed As Variant
Sub Main()
 rows(1).Count=7
 boxed=rows
 rows(1).Count=19
 boxed(1).Count=boxed(1).Count+3
 Range("A1").Value=VarType(boxed)
 Range("B1").Value=TypeName(boxed)
End Sub
Sub NextRun()
 Dim back() As Records.Item
 ReDim back(1 To 2)
 back=boxed
 Range("A2").Value=back(1).Count
 back(1).Count=99
 Range("B2").Value=boxed(1).Count
End Sub
"#
            .into(),
        ),
    ]);
    let mut h = FakeHost(Book::default());
    let state = {
        let mut it = Interp::new(&p, &mut h);
        it.register_classes(&["Records".into()]);
        run(&mut it, "M.Main").unwrap();
        it.export_state().unwrap()
    };
    let mut it = Interp::new(&p, &mut h);
    it.register_classes(&["Records".into()]);
    it.import_state(&state).unwrap();
    run(&mut it, "M.NextRun").unwrap();
    drop(it);
    for (at, v) in [("A1", json!(8228)), ("B1", json!("Item()")), ("A2", json!(10)), ("B2", json!(10))] {
        assert_eq!(h.0.get("Sheet1", at), v, "{at}");
    }
}
#[test]
fn new_intrinsics_do_not_shadow_user_procedures_or_repeat_object_array_indices() {
    let p = Program::new(&[(
        "M".into(),
        r#"
Private calls As Long
Private rows(1 To 1) As Collection
Sub Main()
 Set rows(1)=New Collection
 rows(1).Add 7
 Accept rows(NextIndex()).Count
 Range("A1").Value=calls
 Range("B1").Value=Len(123)
 Range("C1").Value=FreeFile
End Sub
Function NextIndex() As Long
 calls=calls+1
 NextIndex=1
End Function
Function Len(ByVal x As Long) As Long
 Len=97
End Function
Function FreeFile() As Long
 FreeFile=98
End Function
Sub Accept(ByVal x As Long)
 Range("D1").Value=x
End Sub
"#
        .into(),
    )]);
    let mut h = FakeHost(Book::default());
    let mut it = Interp::new(&p, &mut h);
    run(&mut it, "M.Main").unwrap();
    drop(it);
    for (at, n) in [("A1", 1), ("B1", 97), ("C1", 98), ("D1", 1)] {
        assert_eq!(h.0.get("Sheet1", at), json!(n), "{at}");
    }
}
