//! Currency regressions execute original VBA against the real in-memory host.
use super::*;
use crate::vba::parser;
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
fn currency_literals_conversions_and_aggregate_types_are_exact() {
    let b = book(
        r#"
Type Price
 Amount As Currency
End Type
Function Tax(ByVal amount As Currency) As Currency
 Tax=amount*1.5@
End Function
Sub Increase(ByRef amount As Currency)
 amount=amount+0.0001@
End Sub
Sub Fill(ByRef prices() As Currency)
 ReDim prices(1 To 2)
 prices(1)=922337203685477.5806@
 Increase prices(1)
End Sub
Sub Main()
 Dim amount As Currency, prices() As Currency, item As Price, box As Variant
 Range("A1").Value=TypeName(amount)
 Range("A2").Value=VarType(amount)
 Range("A3").Value=CStr(amount)
 Fill prices
 item.Amount=prices(1)
 box=item.Amount
 item.Amount=0@
 Range("A4").Value=CStr(box)
 Range("A5").Value=TypeName(box)
 Range("A6").Value=VarType(prices)
 Range("A7").Value=TypeName(prices)
 Range("A8").Value=Len(amount)
 Range("A9").Value=CStr(Tax(0.0001@))
 Range("B1").Value=CStr(-922337203685477.5808@)
 Range("B2").Value=CStr(CCur("922337203685477.5807"))
 Range("B3").Value=CStr(CCur(True))
 Range("B4").Value=CStr(CCur(Empty))
 Range("B5").Value=CLng(2.5@)
 Range("B6").Value=CLng(-3.5@)
 Range("B7").Value=CBool(0.0001@)
 Range("B8").Value=CDbl(2.5@)
 Range("B9").Value=LenB(amount)
End Sub
"#,
    );
    for (at, expected) in [
        ("A1", json!("Currency")),
        ("A2", json!(6)),
        ("A3", json!("0")),
        ("A4", json!("922337203685477.5807")),
        ("A5", json!("Currency")),
        ("A6", json!(8198)),
        ("A7", json!("Currency()")),
        ("A8", json!(8)),
        ("A9", json!("0.0002")),
        ("B1", json!("-922337203685477.5808")),
        ("B2", json!("922337203685477.5807")),
        ("B3", json!("-1")),
        ("B4", json!("0")),
        ("B5", json!(2)),
        ("B6", json!(-4)),
        ("B7", json!(true)),
        ("B8", json!(2.5)),
        ("B9", json!(8)),
    ] {
        assert_eq!(b.get("Sheet1", at), expected, "{at}");
    }
}

#[test]
fn currency_operators_preserve_fixed_point_and_use_documented_effective_types() {
    let b = book(
        r#"
Sub Main()
 Dim total As Currency, i As Long, near As Currency, count As Long
 For i=1 To 1000
 total=total+0.0001@
 Next
 Range("A1").Value=CStr(total)
 Range("A2").Value=TypeName(1@+2#)
 Range("A3").Value=TypeName(1@*2#)
 Range("A4").Value=TypeName(1@*2)
 Range("A5").Value=TypeName(1@/2@)
 Range("A6").Value=CStr(Round(1.2345@,3))
 Range("A7").Value=CStr(Int(-1.1@))
 Range("A8").Value=CStr(Fix(-1.1@))
 Range("A9").Value=CStr(Abs(-1.5@))
 Range("B1").Value=922337203685477.5806@ < 922337203685477.5807@
 Range("B2").Value=CStr(922337203685477.5807@-922337203685477.5806@)
 Range("B3").Value=5.5@ \ 2@
 Range("B4").Value=5.5@ Mod 4@
 Range("B5").Value=CStr(1@+".0001")
 Range("B6").Value=TypeName(1@*"2")
 For near=922337203685477.5803@ To 922337203685477.5805@ Step 0.0001@
 count=count+1
 Next
 Range("B7").Value=count
 Range("B8").Value=IsNull(1@+Null)
End Sub
"#,
    );
    for (at, expected) in [
        ("A1", json!("0.1")),
        ("A2", json!("Currency")),
        ("A3", json!("Double")),
        ("A4", json!("Currency")),
        ("A5", json!("Double")),
        ("A6", json!("1.234")),
        ("A7", json!("-2")),
        ("A8", json!("-1")),
        ("A9", json!("1.5")),
        ("B1", json!(true)),
        ("B2", json!("0.0001")),
        ("B3", json!(3)),
        ("B4", json!(2)),
        ("B5", json!("1.0001")),
        ("B6", json!("Double")),
        ("B7", json!(3)),
        ("B8", json!(true)),
    ] {
        assert_eq!(b.get("Sheet1", at), expected, "{at}");
    }
}

#[test]
fn currency_errors_are_catchable_and_failed_store_keeps_prior_value() {
    let b = book(
        r#"
Sub Main()
 Dim amount As Currency
 amount=2.5@
 On Error Resume Next
 amount=CCur("922337203685477.5808")
 Range("A1").Value=Err.Number
 Err.Clear
 Range("A2").Value=CStr(amount)
 amount=CCur(Null)
 Range("A3").Value=Err.Number
 Err.Clear
 amount=CCur("R$ 1,25")
 Range("A4").Value=Err.Number
 Err.Clear
 amount=922337203685477.5807@+0.0001@
 Range("A5").Value=Err.Number
 Err.Clear
 amount=-(-922337203685477.5808@)
 Range("A6").Value=Err.Number
 Err.Clear
 amount=CLng(2147483647.5@)
 Range("A7").Value=Err.Number
 Range("A8").Value=CStr(amount)
End Sub
"#,
    );
    for (at, expected) in [
        ("A1", json!(6)),
        ("A2", json!("2.5")),
        ("A3", json!(94)),
        ("A4", json!(13)),
        ("A5", json!(6)),
        ("A6", json!(6)),
        ("A7", json!(6)),
        ("A8", json!("2.5")),
    ] {
        assert_eq!(b.get("Sheet1", at), expected, "{at}");
    }
    for expr in ["922337203685477.5808@", "922337203685477.5809@", "-922337203685477.5809@"] {
        assert!(parser::parse_module("M", &format!("Sub Main()\nDim n\nn={expr}\nEnd Sub")).is_err());
    }
}

pub(super) const SAVED: &str = r#"
Type Price
 Amount As Currency
End Type
Private saved As Currency
Private prices() As Currency
Private record As Price
Private boxed As Variant
Sub Init()
 saved=922337203685477.5806@
 ReDim prices(1 To 2)
 prices(1)=-922337203685477.5808@
 record.Amount=1.2345@
 boxed=record.Amount
End Sub
Sub Tick()
 Static local As Currency
 local=local+0.0001@
 saved=saved+0.0001@
 Range("A1").Value=CStr(saved)
 Range("A2").Value=CStr(prices(1))
 Range("A3").Value=CStr(record.Amount)
 Range("A4").Value=CStr(boxed)
 Range("A5").Value=CStr(local)
End Sub
"#;

#[test]
fn currency_checkpoint_preserves_globals_arrays_records_variants_and_statics() {
    let p = Program::new(&[("M".into(), SAVED.into())]);
    let mut h = FakeHost(Book::default());
    let state = {
        let mut it = Interp::new(&p, &mut h);
        run(&mut it, "Init").unwrap();
        it.export_state().unwrap()
    };
    assert_eq!(state["version"], 22);
    assert!(state.to_string().contains("9223372036854775806"));
    let state = {
        let mut it = Interp::new(&p, &mut h);
        it.import_state(&state).unwrap();
        run(&mut it, "Tick").unwrap();
        it.export_state().unwrap()
    };
    let mut it = Interp::new(&p, &mut h);
    it.import_state(&state).unwrap();
    let before = it.export_state().unwrap();
    for bad in ["9223372036854775808", "-9223372036854775809", "1.2", "+1", "01", "-0"] {
        let mut hostile = state.clone();
        fn replace(v: &mut serde_json::Value, bad: &str) -> bool {
            if let Some(a) = v.as_array_mut() {
                if a.first().and_then(serde_json::Value::as_str) == Some("currency") {
                    a[1] = json!(bad);
                    return true;
                }
                for x in a {
                    if replace(x, bad) {
                        return true;
                    }
                }
            } else if let Some(o) = v.as_object_mut() {
                for x in o.values_mut() {
                    if replace(x, bad) {
                        return true;
                    }
                }
            }
            false
        }
        assert!(replace(&mut hostile, bad));
        assert!(it.import_state(&hostile).is_err(), "{bad}");
        assert_eq!(it.export_state().unwrap(), before);
    }
    let mut old = state;
    old["version"] = json!(9);
    assert!(it.import_state(&old).is_err());
    drop(it);
    for (at, value) in [("A1", "922337203685477.5807"), ("A2", "-922337203685477.5808"), ("A3", "1.2345"), ("A4", "1.2345"), ("A5", "0.0001")] {
        assert_eq!(h.0.get("Sheet1", at), json!(value));
    }
}

#[test]
fn currency_pure_debug_expression_keeps_low_digits_without_host_calls() {
    // The pure evaluator shares literals and operators with execution. It must
    // inspect stored values without invoking any host member or VBA property.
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
    let e = parser::parse_debug_expression("922337203685477.5807@ - 922337203685477.5806@").unwrap();
    assert_eq!(it.debug_value(0, &e).unwrap().to_str().unwrap(), "0.0001");
}
