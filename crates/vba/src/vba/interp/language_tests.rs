//! Language regressions use a real in-memory workbook host, never successful stub operations.
use super::*;
use crate::{
    fakehost::Book,
    tests::{FakeHost, big_stack},
};

fn run(source: &str) -> Result<Book, Failure> {
    let source = source.to_owned();
    big_stack(move || {
        let p = Program::new(&[("M".into(), source)]);
        let mut host = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut host);
        let (m, f) = it.find("Main").map_err(|e| Failure { number: 0, message: e, module: "M".into(), line: 0, compile: true })?;
        it.run(m, f)?;
        drop(it);
        Ok(host.0)
    })
}
#[test]
fn records_nested_fields_arrays_value_copies_and_object_identity() {
    let b = run(r#"
Type Address
 City As String
End Type
Type Product
 Name As String
 Count As Long
 Location As Address
 Prices(1 To 2) As Double
 Items As Collection
End Type
Sub Main()
 Dim a As Product, b As Product
 a.Name="Wood": a.Count=3
 a.Location.City="Recife": a.Prices(1)=12.5
 Set a.Items=New Collection
 a.Items.Add "shared"
 b=a
 b.Name="Copy": b.Location.City="Olinda": b.Prices(1)=9
 b.Items.Add "second"
 Range("A1").Value=a.Name
 Range("A2").Value=a.Location.City
 Range("A3").Value=a.Prices(1)
 Range("A4").Value=a.Items.Count
 Range("B1").Value=TypeName(a)
 With b.Location
 .City="Paulista"
 End With
 Range("B2").Value=b.Location.City
End Sub
"#)
    .unwrap();
    assert_eq!(b.get("Sheet1", "A1"), json!("Wood"));
    assert_eq!(b.get("Sheet1", "A2"), json!("Recife"));
    assert_eq!(b.get("Sheet1", "A3"), json!(12.5));
    assert_eq!(b.get("Sheet1", "A4"), json!(2));
    assert_eq!(b.get("Sheet1", "B1"), json!("Product"));
    assert_eq!(b.get("Sheet1", "B2"), json!("Paulista"));
}
#[test]
fn record_byref_fields_array_elements_and_whole_value_assignment() {
    let b = run(r#"
Type Item
 Qty As Long
End Type
Sub Change(ByRef x As Item)
 Dim replacement As Item
 replacement.Qty=7
 x=replacement
End Sub
Sub Increment(ByRef n As Long)
 n=n+1
End Sub
Sub Main()
 Dim a(1 To 2) As Item, b As Item
 Change b
 Change a(1)
 Increment b.Qty
 Range("A1").Value=b.Qty
 Range("A2").Value=a(1).Qty
 Range("A3").Value=a(2).Qty
 Dim dynamic() As Item
 ReDim dynamic(2 To 3)
 dynamic(2)=b
 ReDim Preserve dynamic(2 To 4)
 Range("B1").Value=dynamic(2).Qty
 Range("B2").Value=dynamic(4).Qty
End Sub
"#)
    .unwrap();
    assert_eq!(b.get("Sheet1", "A1"), json!(8));
    assert_eq!(b.get("Sheet1", "A2"), json!(7));
    assert_eq!(b.get("Sheet1", "A3"), json!(0));
    assert_eq!(b.get("Sheet1", "B1"), json!(8));
    assert_eq!(b.get("Sheet1", "B2"), json!(0));
}
#[test]
fn record_type_mismatches_recursion_and_allocations_fail() {
    for (src, number) in [
        ("Type A\nx As Long\nEnd Type\nType B\nx As Long\nEnd Type\nSub Main()\nDim x As A,y As B\nx=y\nEnd Sub", 13),
        ("Type A\nx As A\nEnd Type\nSub Main()\nDim x As A\nEnd Sub", -1),
        ("Type A\nx(1 To 100001) As Long\nEnd Type\nSub Main()\nDim x As A\nEnd Sub", 7),
        ("Type A\nx As Long\nEnd Type\nSub Main()\nDim x As A\nChange x\nEnd Sub\nSub Change(ByVal x As A)\nEnd Sub", -1),
        ("Type A\nx As Long\nEnd Type\nSub Main()\nDim x As A,v\nv=x\nEnd Sub", 13),
    ] {
        let f = run(src).unwrap_err();
        assert_eq!(if f.compile { -1 } else { f.number }, number, "{}", f.text());
    }
    assert!(crate::vba::parser::parse_module("M", "Type A\ns As String * 10\nEnd Type").is_ok());
}
#[test]
fn typed_enums_and_qualified_members_work_as_values_and_bounds() {
    let b=run("Public Enum Status\nFirst=3\nLast\nEnd Enum\nSub Main()\nDim s As Status\ns=Status.Last\nDim a(1 To Status.Last) As Long\nRange(\"A1\").Value=s\nRange(\"A2\").Value=UBound(a)\nEnd Sub").unwrap();
    assert_eq!(b.get("Sheet1", "A1"), json!(4));
    assert_eq!(b.get("Sheet1", "A2"), json!(4));
}
#[test]
fn resume_retries_innermost_statement_without_replaying_loop_writes() {
    let b = run(r#"
Sub Main()
 Dim i As Long, count As Long, divisor As Long
 divisor=1
 On Error GoTo Fix
 For i=1 To 3
 count=count+1
 If i=2 Then
 divisor=0
 End If
 If i>0 Then
 Range("A" & i).Value=6/divisor
 End If
 Range("B" & i).Value=count
 Next i
 Exit Sub
Fix:
 divisor=2
 Resume 0
End Sub
"#)
    .unwrap();
    assert_eq!(b.get("Sheet1", "A2"), json!(3.0));
    assert_eq!(b.get("Sheet1", "B3"), json!(3));
    let b = run("Sub Main()\nDim d\nOn Error GoTo Fix\nRange(\"A1\").Value=4/d\nExit Sub\nFix:\nd=2\nResume\nEnd Sub").unwrap();
    assert_eq!(b.get("Sheet1", "A1"), json!(2.0));
}
#[test]
fn resume_next_keeps_loop_and_handler_failure_propagates_to_caller() {
    let b=run("Sub Main()\nDim i\nOn Error GoTo Fix\nFor i=1 To 3\nRange(\"A\" & i).Value=1/0\nRange(\"B\" & i).Value=i\nNext i\nExit Sub\nFix:\nResume Next\nEnd Sub").unwrap();
    assert_eq!(b.get("Sheet1", "B3"), json!(3));
    let b=run("Sub Main()\nOn Error GoTo Catch\nBroken\nRange(\"A2\").Value=2\nExit Sub\nCatch:\nRange(\"A1\").Value=Err.Number\nResume Next\nEnd Sub\nSub Broken()\nOn Error GoTo Handler\nErr.Raise 11\nExit Sub\nHandler:\nErr.Raise 5\nEnd Sub").unwrap();
    assert_eq!(b.get("Sheet1", "A1"), json!(5));
    assert_eq!(b.get("Sheet1", "A2"), json!(2));
}
#[test]
fn gosub_nested_loops_numeric_labels_and_return_validation() {
    let b=run("Sub Main()\nDim i,n\nFor i=1 To 3\nGoSub First\nn=n+1\nNext i\nRange(\"A1\").Value=n\nExit Sub\nFirst:\nn=n+10\nGoSub 100\nReturn\n100 n=n+100\nReturn\nEnd Sub").unwrap();
    assert_eq!(b.get("Sheet1", "A1"), json!(333));
    assert_eq!(run("Sub Main()\nReturn\nEnd Sub").unwrap_err().number, 3);
    assert_eq!(run("Sub Main()\nGoSub Recursive\nExit Sub\nRecursive:\nGoSub Recursive\nReturn\nEnd Sub").unwrap_err().number, 28);
    assert_eq!(run("Sub Main()\nResume\nEnd Sub").unwrap_err().number, 20);
    let b = run("Sub Main()\nGoSub Finish\nRange(\"A1\").Value=1\nExit Sub\nFinish:\nRange(\"B1\").Value=2\nEnd Sub").unwrap();
    assert_eq!(b.get("Sheet1", "A1"), serde_json::Value::Null);
}
#[test]
fn record_checkpoint_keeps_static_nested_values_and_class_fields_and_rejects_tampering() {
    big_stack(|| {
        let p=Program::new(&[("Types".into(),"Public Type Item\nCount As Long\nName As String\nEnd Type\nPrivate saved As Item\nPrivate holder As Holder\nSub Init()\nsaved.Count=3\nSet holder=New Holder\nholder.Write\nEnd Sub\nSub Tick()\nStatic s As Item\ns.Count=s.Count+1\nsaved.Count=saved.Count+1\nRange(\"A1\").Value=saved.Count\nRange(\"A2\").Value=s.Count\nRange(\"A3\").Value=holder.Value\nEnd Sub".into()),("Holder".into(),"Private data As Types.Item\nSub Write()\ndata.Count=9\nEnd Sub\nProperty Get Value() As Long\nValue=data.Count\nEnd Property".into())]);
        let mut host = FakeHost(Book::default());
        let state = {
            let mut it = Interp::new(&p, &mut host);
            it.register_classes(&["Holder".into()]);
            for n in ["Init", "Tick"] {
                let (m, f) = it.find(n).unwrap();
                it.run(m, f).unwrap();
            }
            it.export_state().unwrap()
        };
        let mut it = Interp::new(&p, &mut host);
        it.register_classes(&["Holder".into()]);
        it.import_state(&state).unwrap();
        let (m, f) = it.find("Tick").unwrap();
        it.run(m, f).unwrap();
        let good = it.export_state().unwrap();
        let mut corrupt = good.clone();
        let nodes = corrupt["nodes"].as_array_mut().unwrap();
        let record = nodes.iter_mut().find(|n| n[0] == "record").unwrap();
        record[3][0][0] = json!("unknown");
        assert!(it.import_state(&corrupt).is_err());
        assert_eq!(it.export_state().unwrap(), good);
        drop(it);
        assert_eq!(host.0.get("Sheet1", "A1"), json!(5));
        assert_eq!(host.0.get("Sheet1", "A2"), json!(2));
        assert_eq!(host.0.get("Sheet1", "A3"), json!(9));
    });
}

#[test]
fn record_function_results_qualified_public_types_and_private_visibility() {
    big_stack(|| {
        let p = Program::new(&[
            ("Types".into(), "Public Type Item\nCount As Long\nEnd Type\nFunction Make() As Item\nMake.Count=21\nEnd Function".into()),
            ("M".into(), "Sub Main()\nDim a As Types.Item\na=Types.Make()\nRange(\"A1\").Value=a.Count\nEnd Sub".into()),
        ]);
        let mut host = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut host);
        let (m, f) = it.find("M.Main").unwrap();
        it.run(m, f).unwrap();
        drop(it);
        assert_eq!(host.0.get("Sheet1", "A1"), json!(21));
        let p = Program::new(&[
            ("Types".into(), "Private Type Item\nCount As Long\nEnd Type".into()),
            ("M".into(), "Sub Main()\nDim a As Types.Item\nEnd Sub".into()),
        ]);
        let mut it = Interp::new(&p, &mut host);
        let (m, f) = it.find("M.Main").unwrap();
        assert!(it.run(m, f).unwrap_err().compile);
    });
}

#[test]
fn hostile_record_identifiers_and_string_growth_are_bounded() {
    let source = format!("Type {}\nx As Long\nEnd Type", "A".repeat(129));
    assert!(crate::vba::parser::parse_module("M", &source).is_err());
    let error=run("Type Data\nText As String\nEnd Type\nSub Main()\nDim rows(1 To 1025) As Data\nDim i As Long\nFor i=1 To 1025\nrows(i).Text=String(8192,\"x\")\nNext i\nEnd Sub").unwrap_err();
    assert_eq!(error.number, 7);
    assert!(error.message.contains("string allocation/copy budget"));
}

#[test]
fn private_enum_array_bounds_resolve_in_the_declaring_module() {
    big_stack(|| {
        let p = Program::new(&[
            ("Other".into(), "Option Explicit".into()),
            (
                "M".into(),
                "Private Enum Status\nFirst=1\nLast\nEnd Enum\nPrivate data(1 To Status.Last) As Long\nSub Main()\nRange(\"A1\").Value=UBound(data)\nEnd Sub"
                    .into(),
            ),
        ]);
        let mut host = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut host);
        let (m, f) = it.find("M.Main").unwrap();
        it.run(m, f).unwrap();
        drop(it);
        assert_eq!(host.0.get("Sheet1", "A1"), json!(2));
    });
}

// v23: exercise language statements against actual workbook storage.
#[test]
fn v23_mid_assignment_preserves_byref_fixed_strings_records_and_array_addresses() {
    let book = run(r#"
Option Explicit
Type Product
 Code As String * 6
End Type
Private counter As Long
Function IndexOnce() As Long
 counter=counter+1
 IndexOnce=1
End Function
Sub Patch(ByRef code As String)
 Mid$(code, 2, 2)="12"
End Sub
Sub Main()
 Dim values(1 To 2) As String, product As Product, label As String * 6, v As Variant
 values(1)="ABCDEF": values(2)="second"
 Mid(values(IndexOnce()), 2, 2)="XY"
 Patch values(1)
 product.Code="ABCDEF"
 Mid(product.Code, 3)="xyz123456"
 label="ABCDEF"
 Mid(label, 2, 4)="Q"
 v=12345
 Mid(v, 2, 2)="AB"
 Range("A1").Value=values(1)
 Range("A2").Value=values(2)
 Range("A3").Value=counter
 Range("B1").Value=product.Code
 Range("B2").Value=label
 Range("B3").Value=v
End Sub
"#)
    .unwrap();
    assert_eq!(book.get("Sheet1", "A1"), json!("A12DEF"));
    assert_eq!(book.get("Sheet1", "A2"), json!("second"));
    assert_eq!(book.get("Sheet1", "A3"), json!(1));
    assert_eq!(book.get("Sheet1", "B1"), json!("ABxyz1"));
    assert_eq!(book.get("Sheet1", "B2"), json!("AQCDEF"));
    assert_eq!(book.get("Sheet1", "B3"), json!("1AB45"));
}
#[test]
fn v23_mid_errors_are_atomic_and_resume_next_preserves_the_loop() {
    let book = run(r#"
Sub Main()
 Dim s As String, i As Long, caught As Long
 s="ABC"
 On Error Resume Next
 For i=0 To 4
  Err.Clear
  Mid(s, i, 1)="X"
  If Err.Number=5 Then caught=caught+1
 Next i
 Range("A1").Value=s
 Range("A2").Value=caught
 Mid(s, 1, -1)="X"
 Range("A3").Value=Err.Number
 Range("A4").Value=s
End Sub
"#)
    .unwrap();
    assert_eq!(book.get("Sheet1", "A1"), json!("XXX"));
    assert_eq!(book.get("Sheet1", "A2"), json!(2));
    assert_eq!(book.get("Sheet1", "A3"), json!(5));
    assert_eq!(book.get("Sheet1", "A4"), json!("XXX"));
}
#[test]
fn v23_text_intrinsics_bind_named_arguments_and_apply_compare_option() {
    let book = run(r#"
Option Explicit
Option Base 1
Option Compare Text
Sub Main()
 Dim parts As Variant
 parts=Split("aXbxc", "x", Limit:=2, Compare:=vbTextCompare)
 Range("A1").Value=LBound(parts)
 Range("A2").Value=parts(0)
 Range("A3").Value=parts(1)
 Range("B1").Value=Replace("aAbA", "a", "x", Count:=2, Compare:=vbUseCompareOption)
 Range("B2").Value=InStrRev("abAB", "ab", Start:=3, Compare:=vbUseCompareOption)
 Range("B3").Value=InStrRev("abAB", "ab")
 Range("B4").Value=Replace("AB", "a", "x")
 parts=Split("a,b", ",", 0)
 Range("C1").Value=UBound(parts)
 parts=Split("aXb", "x")
 Range("C2").Value=parts(1)
End Sub
"#)
    .unwrap();
    assert_eq!(book.get("Sheet1", "A1"), json!(0));
    assert_eq!(book.get("Sheet1", "A2"), json!("a"));
    assert_eq!(book.get("Sheet1", "A3"), json!("bxc"));
    assert_eq!(book.get("Sheet1", "B1"), json!("xxbA"));
    assert_eq!(book.get("Sheet1", "B2"), json!(1));
    assert_eq!(book.get("Sheet1", "B3"), json!(1));
    assert_eq!(book.get("Sheet1", "B4"), json!("xB"));
    assert_eq!(book.get("Sheet1", "C1"), json!(-1));
    assert_eq!(book.get("Sheet1", "C2"), json!("b"));
}
#[test]
fn v23_mid_rejects_non_variables_and_non_string_declared_targets() {
    for stmt in ["Mid(\"constant\", 1)=\"x\"", "Dim n As Long\nMid(n, 1)=\"x\"", "Dim s As String\nMid(s)=\"x\"", "Dim s As String\nSet Mid(s, 1)=Nothing"] {
        let failure = run(&format!("Sub Main()\n{stmt}\nEnd Sub")).unwrap_err();
        assert!(failure.compile, "{stmt}: {failure:?}");
    }
}
#[test]
fn v23_mid_rhs_cannot_redim_an_addressed_array_and_lease_is_released_on_error() {
    let book = run(r#"
Private data() As String
Function Resize() As String
 ReDim data(1 To 3)
 Resize="X"
End Function
Sub Main()
 ReDim data(1 To 2)
 data(1)="ABC"
 On Error Resume Next
 Mid(data(1), 1)=Resize()
 Range("A1").Value=Err.Number
 Range("A2").Value=data(1)
 ReDim data(1 To 3)
 Range("A3").Value=UBound(data)
End Sub
"#)
    .unwrap();
    assert_eq!(book.get("Sheet1", "A1"), json!(10));
    assert_eq!(book.get("Sheet1", "A2"), json!("ABC"));
    assert_eq!(book.get("Sheet1", "A3"), json!(3));
}

#[test]
fn variant_error_is_a_value_and_explicit_conversions_are_required() {
    let b = run(r#"Option Explicit
Function GetError() As Variant
 GetError=CVErr(2001)
End Function
Sub Main()
 Dim e As Variant, n As Long, text As String
 e=GetError()
 Range("A1").Value=IsError(e)
 Range("A2").Value=VarType(e)
 Range("A3").Value=TypeName(e)
 Range("A4").Value=CLng(e)
 Range("A5").Value=CStr(e)
 Range("A6").Value=Err.Number
 Range("A7").Value=CLng(CVErr(e))
 Range("C1").Value=CByte(CVErr(7))
 Range("C2").Value=CDbl(e)
 Range("C3").Value=TypeName(CDec(e))
 Range("C4").Value=TypeName(CCur(e))
 Range("C5").Value=TypeName(CSng(e))
 Range("C6").Value=CBool(e)
 Range("C7").Value=CBool(CVErr(0))
 On Error Resume Next
 n=e: Range("B1").Value=Err.Number: Err.Clear
 text=e: Range("B2").Value=Err.Number: Err.Clear
 n=e+1: Range("B3").Value=Err.Number: Err.Clear
 n=CVErr(-1): Range("B4").Value=Err.Number: Err.Clear
 e=CVErr(65536): Range("B5").Value=Err.Number: Err.Clear
 n=CInt(CVErr(65535)): Range("B6").Value=Err.Number: Err.Clear
 e=CVErr(Null): Range("B7").Value=Err.Number: Err.Clear
 Range("B8").Value=IsError(2001)
 Range("B9").Value=CLng(CVErr(2.5))
End Sub"#)
    .unwrap();
    for (at, v) in [
        ("A1", json!(true)),
        ("A2", json!(10)),
        ("A3", json!("Error")),
        ("A4", json!(2001)),
        ("A5", json!("Error 2001")),
        ("A6", json!(0)),
        ("A7", json!(2001)),
        ("C1", json!(7)),
        ("C2", json!(2001.0)),
        ("C3", json!("Decimal")),
        ("C4", json!("Currency")),
        ("C5", json!("Single")),
        ("C6", json!(true)),
        ("C7", json!(false)),
        ("B1", json!(13)),
        ("B2", json!(13)),
        ("B3", json!(13)),
        ("B4", json!(5)),
        ("B5", json!(5)),
        ("B6", json!(6)),
        ("B7", json!(94)),
        ("B8", json!(false)),
        ("B9", json!(2)),
    ] {
        assert_eq!(b.get("Sheet1", at), v, "{at}");
    }
}

#[test]
fn variant_error_checkpoint_and_debugger_preserve_the_code() {
    big_stack(|| {
        let source = r#"
Private saved As Variant
Private items(1 To 2) As Variant
Private bag As Collection
Sub Main()
 saved=CVErr(Expression:=2001)
 items(2)=CVErr(65535)
 Set bag=New Collection
 bag.Add saved
End Sub
Sub InspectSaved()
 Range("A1").Value=CLng(saved)
 Range("A2").Value=CLng(items(2))
 Range("A3").Value=CLng(bag(1))
 Range("A4").Value=IsError(Expression:=saved)
End Sub"#;
        let p = Program::new(&[("M".into(), source.into())]);
        let mut h = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut h);
        let (m, f) = it.find("Main").unwrap();
        it.run(m, f).unwrap();
        let state = it.export_state().unwrap();
        assert_eq!(debugger::inspect("e", &Value::Error(2001))["value"], json!("Error 2001"));
        drop(it);
        let mut restored = Interp::new(&p, &mut h);
        restored.import_state(&state).unwrap();
        let (m, f) = restored.find("InspectSaved").unwrap();
        restored.run(m, f).unwrap();
        drop(restored);
        assert_eq!(h.0.get("Sheet1", "A1"), json!(2001));
        assert_eq!(h.0.get("Sheet1", "A2"), json!(65535));
        assert_eq!(h.0.get("Sheet1", "A3"), json!(2001));
        assert_eq!(h.0.get("Sheet1", "A4"), json!(true));
    });
}

#[test]
fn malformed_variant_error_checkpoint_is_rejected_atomically() {
    big_stack(|| {
        let source = "Dim saved As Variant\nSub Main()\nsaved=CVErr(9)\nEnd Sub";
        let p = Program::new(&[("M".into(), source.into())]);
        let mut h = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut h);
        let (m, f) = it.find("Main").unwrap();
        it.run(m, f).unwrap();
        let state = it.export_state().unwrap();
        for bad in [json!(-1), json!(65536), json!(1.5), json!("9")] {
            let mut forged = state.clone();
            forged["globals"][0][2][2] = json!(["error", bad]);
            assert!(it.import_state(&forged).is_err());
            assert_eq!(it.export_state().unwrap(), state);
        }
    });
}

#[test]
fn v51_nested_jump_skips_conditions_and_falls_through_once() {
    let b = run(r#"Sub Main()
Dim n As Long
GoTo Inside
If 1/0 Then
 n=100
Else
 Select Case 1/0
 Case 3
  n=200
inside:
  n=n+1
 Case Else
  n=300
 End Select
 n=n+10
End If
Range("A1").Value=n
End Sub"#)
    .unwrap();
    assert_eq!(b.get("Sheet1", "A1"), json!(11));
}

#[test]
fn v51_resume_to_sibling_keeps_for_and_with() {
    let b = run(r#"Sub Main()
Dim i As Long
On Error GoTo Fix
With Range("A1")
 For i=1 To 3
  If True Then
   Err.Raise 11
  Else
Recovered:
   .Value=.Value+i
  End If
 Next i
End With
Exit Sub
If False Then
Fix:
 Resume Recovered
End If
End Sub"#)
    .unwrap();
    assert_eq!(b.get("Sheet1", "A1"), json!(6.0));
}

#[test]
fn v51_resume_in_same_loop_and_numeric_gosub() {
    let b = run(r#"Sub Main()
Dim i,n
On Error GoTo Fix
For i=1 To 3
 Err.Raise 11
 n=900
again:
 On 1 GoSub 120
Next i
Range("A1").Value=n
Exit Sub
Fix:
 Resume again
If False Then
120 n=n+i
 Return
End If
End Sub"#)
    .unwrap();
    assert_eq!(b.get("Sheet1", "A1"), json!(6));
}

#[test]
fn v51_jump_into_conditional_loops_skips_only_first_test() {
    let b=run("Sub Main()\nDim i As Long\nGoTo StartHere\nDo While i<2\ni=i+10\nStartHere:\ni=i+1\nLoop\nGoTo Tail\nWhile False\nTail:\ni=i+1\nWend\nRange(\"A1\").Value=i\nEnd Sub").unwrap();
    assert_eq!(b.get("Sheet1", "A1"), json!(13));
}

#[test]
fn v51_uninitialized_blocks_do_not_evaluate_skipped_headers() {
    assert_eq!(run("Sub Main()\nDim i\nGoTo Inside\nFor i=1 To 1/0\nInside:\ni=3\nNext i\nEnd Sub").unwrap_err().number, 92);
    assert_eq!(run("Sub Main()\nGoTo Inside\nWith Range(\"A1\")\nInside:\n.Value=3\nEnd With\nEnd Sub").unwrap_err().number, 91);
}

#[test]
fn v51_all_label_references_are_procedure_scoped() {
    for src in [
        "Sub Main()\nIf False Then\nGoTo Missing\nEnd If\nEnd Sub",
        "Sub Main()\nGoSub Missing\nEnd Sub",
        "Sub Main()\nOn Error GoTo Missing\nEnd Sub",
        "Sub Main()\nResume Missing\nEnd Sub",
        "Sub Main()\nGoTo Outside\nEnd Sub\nSub Other()\nOutside:\nEnd Sub",
        "Sub Main()\nIf True Then\nDup:\nElse\ndUp:\nEnd If\nEnd Sub",
    ] {
        assert!(crate::vba::parser::parse_module("M", src).is_err(), "{src}");
    }
}

#[test]
fn v51_cross_branch_back_edges_do_not_grow_the_call_stack() {
    let b = run(r#"Sub Main()
Dim i As Long
If True Then
LeftSide:
 i=i+1
 On 1 GoTo RightSide
Else
RightSide:
 If i<2000 Then GoTo LeftSide
End If
Range("A1").Value=i
End Sub"#)
    .unwrap();
    assert_eq!(b.get("Sheet1", "A1"), json!(2000));
}

#[test]
fn v51_resume_zero_retries_only_the_failed_statement_in_entered_branch() {
    let b = run(r#"Sub Main()
Dim d,n
On Error GoTo Handle
GoTo Target
If False Then
Target:
 n=n+1
 Range("A1").Value=12/d
 Range("A2").Value=n
End If
Exit Sub
Select Case 1/0
Case Else
Handle:
 d=3
 Resume 0
End Select
End Sub"#)
    .unwrap();
    assert_eq!(b.get("Sheet1", "A1"), json!(4.0));
    assert_eq!(b.get("Sheet1", "A2"), json!(1));
}

#[test]
fn doevents_forms_and_return_v52() {
    let b = run(r#"Sub Main()
    DoEvents
    Call DoEvents()
    Range("A1") = DoEvents
    Range("A2") = dOeVeNtS()
End Sub"#)
    .unwrap();
    assert_eq!(b.get("Sheet1", "A1"), json!(0));
    assert_eq!(b.get("Sheet1", "A2"), json!(0));
}

#[test]
fn doevents_rejects_arguments_v52() {
    for args in ["1", "invalid:=1"] {
        let err = run(&format!("Sub Main()\n Dim n\n n = DoEvents({args})\nEnd Sub")).err().unwrap();
        assert_eq!(err.number, 450);
    }
}

#[test]
fn doevents_local_function_takes_precedence_v52() {
    let b = run(r#"Function DoEvents(x As Long) As Long
    DoEvents = x + 1
End Function
Sub Main()
    Range("A1") = DoEvents(41)
End Sub"#)
    .unwrap();
    assert_eq!(b.get("Sheet1", "A1"), json!(42));
}

#[test]
fn explicit_recursive_calls_keep_each_function_result_slot() {
    let b = run(r#"
Option Explicit
Private Function Factorial(ByVal n As Long) As Long
    Factorial = 1
    If n > 1 Then Factorial = n * Factorial(n - 1)
End Function
Public Function SumDown(ByVal n As Long) As Long
    SumDown = n
    If n > 0 Then SumDown = SumDown + SumDown(n - 1)
End Function
Sub Main()
    Range("A1").Value = Factorial(5)
    Range("A2").Value = SumDown(5)
    Range("A3").Value = Factorial(0)
End Sub
"#)
    .unwrap();
    assert_eq!(b.get("Sheet1", "A1"), json!(120));
    assert_eq!(b.get("Sheet1", "A2"), json!(15));
    assert_eq!(b.get("Sheet1", "A3"), json!(1));
}
