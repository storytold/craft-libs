use super::{
    expressions_tests::{Harness, harness},
    *,
};
#[test]
fn fault_pause_retains_callee_byref_and_retry_repairs_failed_statement() {
    crate::tests::big_stack(|| {
        let prog=Program::new(&[("Module1".into(),"Sub Main()\nDim n As Long\nn=0\nCall Divide(n)\nRange(\"A2\").Value=n\nEnd Sub\nSub Divide(ByRef n As Long)\nDim answer As Double\nanswer=12/n\nRange(\"A1\").Value=answer\nEnd Sub".into())]);
        let mut h = harness(vec![json!({"action":"immediate","source":"n=3"}), json!({"action":"retry"})]);
        let mut it = Interp::new(&prog, &mut h);
        it.configure_debugger(&json!({"stopOnEntry":false,"breakpoints":[],"watches":["n"]})).unwrap();
        let (m, p) = it.find("Main").unwrap();
        it.run(m, p).unwrap();
        assert_eq!(h.stops.len(), 2);
        assert_eq!(h.stops[0]["reason"], "runtime-error");
        assert_eq!(h.stops[0]["fault"]["number"], 11);
        assert_eq!(h.stops[0]["frames"].as_array().unwrap().len(), 2);
        assert_eq!(h.stops[0]["frames"][0]["line"], 9);
        assert_eq!(h.book.get("Sheet1", "A1"), json!(4.0));
        assert_eq!(h.book.get("Sheet1", "A2"), json!(3));
    });
}
fn execute(source: &str, config: Json, h: &mut Harness) -> Result<(), Failure> {
    let prog = Program::new(&[("Module1".into(), source.into())]);
    let mut it = Interp::new(&prog, h);
    it.configure_debugger(&config).unwrap();
    let (m, p) = it.find("Main").unwrap();
    it.run(m, p)
}
#[test]
fn error_modes_preserve_handlers_and_faults_pause_once_before_unwind() {
    crate::tests::big_stack(|| {
        let source = "Sub Main()\nOn Error GoTo Handler\nCall Broken()\nExit Sub\nHandler:\nRange(\"A1\").Value=Err.Number\nEnd Sub\nSub Broken()\nDim x\nx=1/0\nEnd Sub";
        let mut h = harness(vec![]);
        execute(source, json!({"stopOnEntry":false,"breakpoints":[]}), &mut h).unwrap();
        assert!(h.stops.is_empty());
        assert_eq!(h.book.get("Sheet1", "A1"), json!(11));
        let mut h = harness(vec![json!({"action":"continue"})]);
        execute(source, json!({"stopOnEntry":false,"breakpoints":[],"breakOnError":"all"}), &mut h).unwrap();
        assert_eq!(h.stops.len(), 1);
        assert_eq!(h.stops[0]["fault"]["handled"], true);
        assert_eq!(h.book.get("Sheet1", "A1"), json!(11));
        let mut h = harness(vec![json!({"action":"continue"})]);
        let error = execute("Sub Main()\nCall Broken()\nEnd Sub\nSub Broken()\nDim n\nn=1/0\nEnd Sub", json!({"stopOnEntry":false,"breakpoints":[]}), &mut h)
            .unwrap_err();
        assert_eq!(error.number, 11);
        assert_eq!(h.stops.len(), 1);
        assert_eq!(h.stops[0]["frames"].as_array().unwrap().len(), 2);
    });
}
#[test]
fn set_next_moves_without_executing_and_rejects_entering_nested_blocks() {
    crate::tests::big_stack(|| {
        let source = "Sub Main()\nDim n As Long\nn=1\nIf True Then\nn=99\nEnd If\nn=7\nRange(\"A1\").Value=n\nEnd Sub";
        let mut h = harness(vec![
            json!({"action":"setNext","module":"Module1","line":5}),
            json!({"action":"setNext","module":"Module1","line":7}),
            json!({"action":"continue","breakpoints":[]}),
        ]);
        execute(source, json!({"stopOnEntry":false,"breakpoints":[{"module":"Module1","line":4}]}), &mut h).unwrap();
        assert_eq!(h.stops.len(), 3);
        assert!(h.stops[1]["error"].is_string());
        assert_eq!(h.stops[1]["frames"][0]["line"], 4);
        assert_eq!(h.stops[2]["frames"][0]["line"], 7);
        assert_eq!(h.stops[2]["frames"][0]["locals"][0]["value"], "1");
        assert_eq!(h.book.get("Sheet1", "A1"), json!(7));
    });
}
#[test]
fn cpu_checkpoints_pause_an_empty_loop_and_allow_live_repair() {
    crate::tests::big_stack(|| {
        let mut h = harness(vec![json!({"action":"immediate","source":"done=True"}), json!({"action":"continue"})]);
        h.pause_after = Some(1);
        execute(
            "Sub Main()\nDim done As Boolean\nDo While Not done\nLoop\nRange(\"A1\").Value=42\nEnd Sub",
            json!({"stopOnEntry":false,"breakpoints":[]}),
            &mut h,
        )
        .unwrap();
        assert_eq!(h.stops[0]["reason"], "pause-request");
        assert_eq!(h.stops[0]["setNextLines"], json!([]));
        assert_eq!(h.book.get("Sheet1", "A1"), json!(42));
    });
}
#[test]
fn relocation_rejects_caller_and_ambiguous_colon_targets_without_advancing() {
    crate::tests::big_stack(|| {
        let source = "Sub Main()\nDim n As Long\nCall Add(n)\nEnd Sub\nSub Add(ByRef n As Long)\nStop\nn=3:n=4\nRange(\"A1\").Value=n\nEnd Sub";
        let mut h = harness(vec![
            json!({"action":"setNext","module":"Module1","line":7}),
            json!({"action":"setNext","module":"Module1","line":8,"frame":0}),
            json!({"action":"continue"}),
        ]);
        execute(source, json!({"stopOnEntry":false,"breakpoints":[]}), &mut h).unwrap();
        assert_eq!(h.stops.len(), 3);
        assert!(h.stops[0]["setNextLines"].as_array().unwrap().iter().all(|n| n != 7));
        assert_eq!(h.stops[1]["sequence"], h.stops[0]["sequence"]);
        assert_eq!(h.stops[2]["sequence"], h.stops[0]["sequence"]);
        assert_eq!(h.stops[2]["frame"], 1);
        assert_eq!(h.book.get("Sheet1", "A1"), json!(4));
    });
}
#[test]
fn stored_inspection_expands_arrays_records_and_cycles_without_getters() {
    crate::tests::big_stack(|| {
        let source = "Public Type Data\nAmount As Long\nEnd Type\nSub Main()\nDim r As Data\nr.Amount=9\nDim a(1 To 2, 3 To 4) As Long\na(1,3)=7\nDim c As Collection\nSet c=New Collection\nc.Add c\nStop\nEnd Sub";
        let mut h = harness(vec![json!({"action":"inspect","previewDepth":5}), json!({"action":"continue"})]);
        execute(source, json!({"stopOnEntry":false,"breakpoints":[],"previewDepth":3}), &mut h).unwrap();
        let locals = h.stops[0]["frames"][0]["locals"].as_array().unwrap();
        let record = locals.iter().find(|r| r["name"] == "r").unwrap();
        assert_eq!(record["children"][0]["name"], "amount");
        assert_eq!(record["children"][0]["value"], "9");
        let a = locals.iter().find(|r| r["name"] == "a").unwrap();
        assert_eq!(a["children"][0]["name"], "(1,3)");
        assert_eq!(a["children"][0]["value"], "7");
        let c = locals.iter().find(|r| r["name"] == "c").unwrap();
        assert_eq!(c["children"][0]["cycle"], true);
        assert_eq!(h.stops[1]["previewDepth"], 3);
        assert!(h.stops[1]["error"].is_string());
    });
}
#[test]
fn class_inspection_reads_fields_without_invoking_property_get() {
    crate::tests::big_stack(|| {
        let p = Program::new(&[
            ("Module1".into(), "Sub Main()\nDim item As Box\nSet item=New Box\nitem.Stored=7\nSet item.Link=item\nStop\nEnd Sub".into()),
            (
                "Box".into(),
                "Public Stored As Long\nPublic Link As Box\nPublic Property Get Dangerous() As Long\nRange(\"Z1\").Value=99\nDangerous=88\nEnd Property".into(),
            ),
        ]);
        let mut h = harness(vec![json!({"action":"continue"})]);
        let mut it = Interp::new(&p, &mut h);
        it.register_classes(&["Box".into()]);
        it.configure_debugger(&json!({"stopOnEntry":false,"breakpoints":[],"previewDepth":4})).unwrap();
        let (m, f) = it.find("Main").unwrap();
        it.run(m, f).unwrap();
        let item = h.stops[0]["frames"][0]["locals"].as_array().unwrap().iter().find(|r| r["name"] == "item").unwrap();
        let children = item["children"].as_array().unwrap();
        assert!(children.iter().any(|r| r["name"] == "stored" && r["value"] == "7"));
        assert!(children.iter().any(|r| r["name"] == "link" && r["cycle"] == true));
        assert_eq!(h.book.get("Sheet1", "Z1"), Json::Null);
    });
}

#[test]
fn v23_mid_fault_can_be_inspected_repaired_and_retried_without_unwinding_byref() {
    crate::tests::big_stack(|| {
        let source = "Sub Main()\nDim s As String\ns=\"ABC\"\nCall Patch(s)\nRange(\"A1\").Value=s\nEnd Sub\nSub Patch(ByRef s As String)\nDim at As Long\nat=0\nMid(s, at, 1)=\"X\"\nEnd Sub";
        let mut h = harness(vec![json!({"action":"immediate","source":"at=2"}), json!({"action":"retry"})]);
        execute(source, json!({"stopOnEntry":false,"breakpoints":[],"watches":["s"]}), &mut h).unwrap();
        assert_eq!(h.stops.len(), 2);
        assert_eq!(h.stops[0]["reason"], "runtime-error");
        assert_eq!(h.stops[0]["fault"]["number"], 5);
        assert_eq!(h.stops[0]["frames"][0]["line"], 10);
        assert_eq!(h.book.get("Sheet1", "A1"), json!("AXC"));
    });
}
#[test]
fn v23_mid_can_edit_a_live_string_from_the_immediate_window() {
    crate::tests::big_stack(|| {
        let source = "Sub Main()\nDim s As String\ns=\"ABC\"\nStop\nRange(\"A1\").Value=s\nEnd Sub";
        let mut h = harness(vec![json!({"action":"immediate","source":"Mid(s, 1, 1)=\"Z\""}), json!({"action":"continue"})]);
        execute(source, json!({"stopOnEntry":false,"breakpoints":[]}), &mut h).unwrap();
        assert_eq!(h.book.get("Sheet1", "A1"), json!("ZBC"));
    });
}
