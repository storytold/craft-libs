use super::*;
use crate::{fakehost::Book, tests::FakeHost};
fn run(it: &mut Interp<'_>, name: &str) -> Result<(), Failure> {
    let (m, p) = it.find(name).unwrap();
    it.run(m, p)
}
const SOURCE: &str = "Public Event Change(ByRef amount As Long)\nSub Fire(ByRef amount As Long)\nRaiseEvent Change(amount)\nEnd Sub";
const SINK: &str = r#"
Private WithEvents input As Source
Public Mark As String
Sub Attach(ByVal value As Source)
 Set input=value
End Sub
Private Sub input_Change(ByRef amount As Long)
 M.log=M.log & Mark & CStr(amount) & ";"
 amount=amount+1
End Sub
"#;
const MAIN: &str = r#"
Public log As String
Private source As Source
Private first As Sink, second As Sink
Sub Init()
 Set source=New Source
 Set first=New Sink
 Set second=New Sink
 first.Mark="A":second.Mark="B"
 second.Attach source
 first.Attach source
End Sub
Sub Main()
 Dim amount As Long
 amount=10
 source.Fire amount
 Range("A1").Value=log
 Range("B1").Value=amount
End Sub
Sub Reconnect()
 log=""
 second.Attach Nothing
 second.Attach source
End Sub
Sub Detach()
 log=""
 first.Attach Nothing
 second.Attach Nothing
End Sub
"#;
#[test]
fn ordered_events_byref_reconnect_detach_and_checkpoints() {
    let p = Program::new(&[("Source".into(), SOURCE.into()), ("Sink".into(), SINK.into()), ("M".into(), MAIN.into())]);
    assert!(p.broken.is_empty(), "{:?}", p.broken);
    let mut h = FakeHost(Book::default());
    let state = {
        let mut it = Interp::new(&p, &mut h);
        it.register_classes(&["Source".into(), "Sink".into()]);
        run(&mut it, "M.Init").unwrap();
        run(&mut it, "M.Main").unwrap();
        it.export_state().unwrap()
    };
    assert_eq!(h.0.get("Sheet1", "A1"), json!("B10;A11;"));
    assert_eq!(h.0.get("Sheet1", "B1"), json!(12));
    let mut it = Interp::new(&p, &mut h);
    it.register_classes(&["Source".into(), "Sink".into()]);
    it.import_state(&state).unwrap();
    run(&mut it, "M.Reconnect").unwrap();
    run(&mut it, "M.Main").unwrap();
    let state = it.export_state().unwrap();
    let mut bad = state.clone();
    bad["nextEvent"] = json!(1);
    assert!(it.import_state(&bad).is_err());
    assert_eq!(it.export_state().unwrap(), state);
    run(&mut it, "M.Detach").unwrap();
    run(&mut it, "M.Main").unwrap();
    drop(it);
    assert_eq!(h.0.get("Sheet1", "A1"), json!(""));
    assert_eq!(h.0.get("Sheet1", "B1"), json!(10));
    let mut it = Interp::new(&p, &mut h);
    it.register_classes(&["Source".into(), "Sink".into()]);
    it.import_state(&state).unwrap();
    run(&mut it, "M.Main").unwrap();
    drop(it);
    assert_eq!(h.0.get("Sheet1", "A1"), json!("A10;B11;A10;B11;"));
}
const CONTRACT: &str = "Public Property Get Value() As Long\nEnd Property\nPublic Property Let Value(ByVal amount As Long)\nEnd Property\nPublic Sub Add(ByRef amount As Long)\nEnd Sub";
const COUNTER: &str = r#"
Implements IValue
Private n As Long
Private Property Get IValue_Value() As Long
 IValue_Value=n
End Property
Private Property Let IValue_Value(ByVal amount As Long)
 n=amount
End Property
Private Sub IValue_Add(ByRef amount As Long)
 n=n+amount:amount=amount+1
End Sub
Public Function Concrete() As Long
 Concrete=99
End Function
"#;
const FACE_MAIN: &str = r#"
Private concrete As Counter
Private face As IValue
Sub Init()
 Set concrete=New Counter
 Set face=concrete
 face.Value=7
End Sub
Sub Main()
 Dim amount As Long
 amount=3
 face.Add amount
 Range("A1").Value=face.Value
 Range("B1").Value=amount
 Range("C1").Value=(face Is concrete)
 Range("D1").Value=TypeName(face)
 Range("E1").Value=TypeOf face Is IValue
 Range("F1").Value=TypeOf concrete Is Counter
 ReadFace concrete
End Sub
Sub ReadFace(ByVal other As IValue)
 Range("G1").Value=other.Value
End Sub
Sub BadMember()
 Range("A1").Value=face.Concrete()
End Sub
Sub BadByRef()
 RefFace concrete
End Sub
Sub RefFace(ByRef value As IValue)
 value.Value=999
End Sub
"#;
#[test]
fn interfaces_properties_methods_identity_types_state_and_byref() {
    let p = Program::new(&[("IValue".into(), CONTRACT.into()), ("Counter".into(), COUNTER.into()), ("M".into(), FACE_MAIN.into())]);
    assert!(p.broken.is_empty(), "{:?}", p.broken);
    let mut h = FakeHost(Book::default());
    let state = {
        let mut it = Interp::new(&p, &mut h);
        it.register_classes(&["IValue".into(), "Counter".into()]);
        run(&mut it, "M.Init").unwrap();
        it.export_state().unwrap()
    };
    let mut it = Interp::new(&p, &mut h);
    it.register_classes(&["IValue".into(), "Counter".into()]);
    it.import_state(&state).unwrap();
    run(&mut it, "M.Main").unwrap();
    assert_eq!(run(&mut it, "M.BadMember").unwrap_err().number, 438);
    assert_eq!(run(&mut it, "M.BadByRef").unwrap_err().number, 13);
    let before = it.export_state().unwrap();
    let mut bad = before.clone();
    for row in bad["globals"].as_array_mut().unwrap() {
        if row[1] == "face" {
            row[2][2][3] = json!("Missing");
        }
    }
    assert!(it.import_state(&bad).is_err());
    assert_eq!(before, it.export_state().unwrap());
    drop(it);
    for (at, v) in
        [("A1", json!(10)), ("B1", json!(4)), ("C1", json!(true)), ("D1", json!("Counter")), ("E1", json!(true)), ("F1", json!(true)), ("G1", json!(10))]
    {
        assert_eq!(h.0.get("Sheet1", at), v, "{at}");
    }
}
#[test]
fn incomplete_contracts_and_invalid_events_fail() {
    for source in ["Implements IValue\nSub Main()\nEnd Sub", "Private WithEvents input As Source\nPrivate Sub input_Change(ByVal amount As Long)\nEnd Sub"] {
        let p = Program::new(&[("IValue".into(), CONTRACT.into()), ("Source".into(), SOURCE.into()), ("Bad".into(), source.into())]);
        let mut h = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut h);
        it.register_classes(&["IValue".into(), "Source".into(), "Bad".into()]);
        assert!(it.validate_contracts().is_err());
    }
    for s in ["Dim WithEvents x() As Source", "Private WithEvents x As New Source", "Event Bad(Optional n As Long)", "Sub Main()\nRaiseEvent Empty()\nEnd Sub"]
    {
        assert!(!Program::new(&[("Bad".into(), s.into())]).broken.is_empty(), "{s}");
    }
}
#[test]
fn fixed_strings_defaults_padding_truncation_utf16_byref_records() {
    let p = Program::new(&[(
        "M".into(),
        r#"
Const Width=5
Type Item
 Code As String * Width
End Type
Private saved As Item
Sub Main()
 Dim a As Item,b As Item,s As String * 4
 Range("A1").Value=Asc(a.Code)
 a.Code="AB":b=a:b.Code="123456"
 Range("A2").Value=a.Code
 Range("B2").Value=b.Code
 s="😀x"
 Range("C1").Value=Len(s)
 Range("D1").Value=LenB(s)
 Fill s
 Range("C2").Value=s
 Dim names(1 To 2) As String * 3
 names(1)="XYZ1"
 Range("D2").Value=names(1)
 Erase names
 Range("E2").Value=Asc(names(1))
 saved=a
End Sub
Sub Fill(ByRef s As String)
 s="K"
End Sub
Sub NextRun()
 Range("A3").Value=saved.Code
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
    for (at, v) in [
        ("A1", json!(0)),
        ("A2", json!("AB   ")),
        ("B2", json!("12345")),
        ("C1", json!(4)),
        ("D1", json!(8)),
        ("C2", json!("K   ")),
        ("D2", json!("XYZ")),
        ("E2", json!(0)),
        ("A3", json!("AB   ")),
    ] {
        assert_eq!(h.0.get("Sheet1", at), v, "{at}");
    }
}
#[test]
fn native_registry_rejects_unknown_libraries_wrong_abi_and_unbounded_strings() {
    for (decl, number) in [
        ("Declare PtrSafe Function Nope Lib \"evil.dll\" () As Long", 453),
        ("Declare PtrSafe Function Nope Lib \"kernel32\" Alias \"GetCurrentProcessId\" () As Double", 49),
        ("Declare PtrSafe Function Nope Lib \"kernel32\" Alias \"GetTickCount64\" () As LongLong", 453),
    ] {
        let p = Program::new(&[("M".into(), format!("{decl}\nSub Main()\nRange(\"A1\").Value=Nope()\nEnd Sub"))]);
        let mut h = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut h);
        assert_eq!(run(&mut it, "M.Main").unwrap_err().number, number);
    }
    for len in ["0", "65527", "999999999"] {
        let p = Program::new(&[("M".into(), format!("Dim value As String * {len}\nSub Main()\nEnd Sub"))]);
        let mut h = FakeHost(Book::default());
        let mut it = Interp::new(&p, &mut h);
        assert!(run(&mut it, "M.Main").is_err());
    }
}
#[cfg(not(windows))]
#[test]
fn windows_calls_are_not_simulated_on_other_platforms() {
    let p = Program::new(&[(
        "M".into(),
        "Declare PtrSafe Function Process Lib \"kernel32.dll\" Alias \"GetCurrentProcessId\" () As Long\nSub Main()\nRange(\"A1\").Value=Process()\nEnd Sub"
            .into(),
    )]);
    let mut h = FakeHost(Book::default());
    let mut it = Interp::new(&p, &mut h);
    assert_eq!(run(&mut it, "M.Main").unwrap_err().number, 453);
}
#[cfg(windows)]
#[test]
fn windows_verified_native_calls_execute() {
    let p = Program::new(&[(
        "M".into(),
        r#"
Declare PtrSafe Function Process Lib "kernel32.dll" Alias "GetCurrentProcessId" () As Long
Declare PtrSafe Function Thread Lib "kernel32" Alias "GetCurrentThreadId" () As Long
Declare PtrSafe Function Ticks Lib "kernel32" Alias "GetTickCount" () As Long
Declare PtrSafe Sub Wait Lib "kernel32" Alias "Sleep" (ByVal milliseconds As Long)
Declare PtrSafe Sub Clock Lib "kernel32" Alias "GetSystemTime" (ByRef output As SYSTEMTIME)
Type SYSTEMTIME
 wYear As Integer
 wMonth As Integer
 wDayOfWeek As Integer
 wDay As Integer
 wHour As Integer
 wMinute As Integer
 wSecond As Integer
 wMilliseconds As Integer
End Type
Sub Main()
 Dim t As SYSTEMTIME
 Clock t
 Range("A1").Value=Process()
 Range("B1").Value=Thread()
 Range("C1").Value=Ticks()
 Range("D1").Value=t.wYear
 Wait 1
End Sub
"#
        .into(),
    )]);
    let mut h = FakeHost(Book::default());
    let mut it = Interp::new(&p, &mut h);
    run(&mut it, "M.Main").unwrap();
    drop(it);
    assert!(h.0.get("Sheet1", "A1").as_i64().unwrap() > 0);
    assert!(h.0.get("Sheet1", "B1").as_i64().unwrap() > 0);
    assert!(h.0.get("Sheet1", "C1").is_number());
    assert!(h.0.get("Sheet1", "D1").as_i64().unwrap() >= 2020);
}

#[test]
fn an_earlier_event_handler_can_disconnect_a_later_sink() {
    let sink = SINK.replace("amount=amount+1", "amount=amount+1\n If Mark=\"A\" Then M.DetachSecond");
    let main = format!("{MAIN}\nSub DetachSecond()\nsecond.Attach Nothing\nEnd Sub");
    let p = Program::new(&[("Source".into(), SOURCE.into()), ("Sink".into(), sink), ("M".into(), main)]);
    let mut h = FakeHost(Book::default());
    let mut it = Interp::new(&p, &mut h);
    it.register_classes(&["Source".into(), "Sink".into()]);
    run(&mut it, "M.Init").unwrap();
    run(&mut it, "M.Reconnect").unwrap();
    run(&mut it, "M.Main").unwrap();
    drop(it);
    assert_eq!(h.0.get("Sheet1", "A1"), json!("A10;"));
    assert_eq!(h.0.get("Sheet1", "B1"), json!(11));
}
#[test]
fn hostile_fixed_string_metadata_and_surrogate_splits_fail() {
    let p = Program::new(&[("M".into(), "Type Item\nCode As String * 5\nEnd Type\nPrivate saved As Item\nSub Main()\nsaved.Code=\"ABC\"\nEnd Sub".into())]);
    let mut h = FakeHost(Book::default());
    let mut it = Interp::new(&p, &mut h);
    run(&mut it, "M.Main").unwrap();
    let before = it.export_state().unwrap();
    let mut bad = before.clone();
    for node in bad["nodes"].as_array_mut().unwrap() {
        if node[0] == "record" {
            for field in node[3].as_array_mut().unwrap() {
                field[1][6] = json!(6);
                field[1][2] = json!(["str", "123456"]);
            }
        }
    }
    assert!(it.import_state(&bad).is_err());
    assert_eq!(it.export_state().unwrap(), before);
    let p = Program::new(&[("M".into(), "Sub Main()\nDim code As String * 1\ncode=\"😀\"\nEnd Sub".into())]);
    let mut h = FakeHost(Book::default());
    let mut it = Interp::new(&p, &mut h);
    assert_eq!(run(&mut it, "M.Main").unwrap_err().number, 13);
}
#[test]
fn native_sleep_rejects_unbounded_durations_before_platform_dispatch() {
    let p = Program::new(&[(
        "M".into(),
        "Declare PtrSafe Sub Wait Lib \"kernel32\" Alias \"Sleep\" (ByVal milliseconds As Long)\nSub Main()\nWait 251\nEnd Sub".into(),
    )]);
    let mut h = FakeHost(Book::default());
    let mut it = Interp::new(&p, &mut h);
    assert_eq!(run(&mut it, "M.Main").unwrap_err().number, 5);
}

#[test]
fn a_checkpoint_cannot_rewrite_module_types_or_lazy_construction() {
    let p = Program::new(&[("M".into(), "Private n As Long\nSub Main()\nn=7\nEnd Sub".into())]);
    let mut h = FakeHost(Book::default());
    let mut it = Interp::new(&p, &mut h);
    run(&mut it, "M.Main").unwrap();
    let before = it.export_state().unwrap();
    for field in [0, 3, 4] {
        let mut bad = before.clone();
        bad["globals"][0][2][field] = match field {
            0 => json!("variant"),
            3 => json!("Scripting.Dictionary"),
            _ => json!("Variant"),
        };
        assert!(it.import_state(&bad).is_err());
        assert_eq!(it.export_state().unwrap(), before);
    }
}

#[test]
fn native_systemtime_validates_declaration_before_argument_side_effects() {
    let p = Program::new(&[(
        "M".into(),
        r#"
Declare PtrSafe Sub Clock Lib "kernel32" Alias "GetSystemTime" (ByRef output As Long)
Private touched As Long
Sub Main()
 On Error Resume Next
 M.Clock Touch()
 Range("A1").Value=Err.Number
 Range("B1").Value=touched
End Sub
Function Touch() As Long
 touched=touched+1
 Touch=0
End Function
"#
        .into(),
    )]);
    let mut h = FakeHost(Book::default());
    let mut it = Interp::new(&p, &mut h);
    run(&mut it, "M.Main").unwrap();
    drop(it);
    assert_eq!(h.0.get("Sheet1", "A1"), json!(49));
    assert_eq!(h.0.get("Sheet1", "B1"), json!(0));
}
#[test]
fn native_record_identity_uses_the_declaring_module() {
    let fields = "wYear As Integer\nwMonth As Integer\nwDayOfWeek As Integer\nwDay As Integer\nwHour As Integer\nwMinute As Integer\nwSecond As Integer\nwMilliseconds As Integer";
    let declaration = format!(
        "Private Type TimeBits\n{fields}\nEnd Type\nPublic Declare PtrSafe Sub Clock Lib \"kernel32\" Alias \"GetSystemTime\" (ByRef output As TimeBits)"
    );
    let main = format!(
        "Private Type TimeBits\n{fields}\nEnd Type\nSub Main()\nDim t As TimeBits\nOn Error Resume Next\nNativeApi.Clock t\nRange(\"A1\").Value=Err.Number\nEnd Sub"
    );
    let p = Program::new(&[("NativeApi".into(), declaration), ("M".into(), main)]);
    let mut h = FakeHost(Book::default());
    let mut it = Interp::new(&p, &mut h);
    run(&mut it, "M.Main").unwrap();
    drop(it);
    assert_eq!(h.0.get("Sheet1", "A1"), json!(13));
}
