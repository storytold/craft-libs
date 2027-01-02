use super::*;
use crate::{
    fakehost::Book,
    host::{Host, HostError},
};
use std::collections::VecDeque;
pub(super) struct Harness {
    pub(super) book: Book,
    actions: VecDeque<Json>,
    pub(super) stops: Vec<Json>,
    pub(super) pause_after: Option<usize>,
    logs: Vec<String>,
}
impl Host for Harness {
    fn call(&mut self, method: &str, p: Json) -> Result<Json, HostError> {
        if method == "host/debugPoll" {
            let pause = self.pause_after.as_mut().is_some_and(|n| {
                *n = n.saturating_sub(1);
                *n == 0
            });
            if pause {
                self.pause_after = None;
            }
            return Ok(json!({"pause":pause}));
        }
        if method == "host/debug" {
            self.stops.push(p);
            return self.actions.pop_front().ok_or(HostError { code: 1, message: "cancel".into(), data: Json::Null });
        }
        if method == "host/log" {
            self.logs.push(p["text"].as_str().unwrap().into());
            return Ok(json!({}));
        }
        self.book.handle(method, &p).map_err(|(code, message, data)| HostError { code, message, data })
    }
}
pub(super) fn harness(actions: Vec<Json>) -> Harness {
    Harness { book: Book::default(), actions: actions.into(), stops: Vec::new(), logs: Vec::new(), pause_after: None }
}
fn run(source: &str, config: Json, actions: Vec<Json>) -> Harness {
    let prog = Program::new(&[("Module1".into(), source.into())]);
    let mut h = harness(actions);
    let mut it = Interp::new(&prog, &mut h);
    it.configure_debugger(&config).unwrap();
    let (m, p) = it.find("Main").unwrap();
    it.run(m, p).unwrap();
    h
}
const SOURCE: &str =
    "Sub Main()\nDim n As Long\nn=3\nRange(\"A1\").Value=n\nCall Add(n)\nRange(\"A2\").Value=n\nEnd Sub\nSub Add(ByRef n As Long)\nn=n+4\nEnd Sub";
#[test]
fn conditions_hit_counts_and_pure_watches() {
    crate::tests::big_stack(|| {
        let source =
            "Sub Main()\nDim n As Long\nFor n=1 To 5\nRange(\"A1\").Value=n\nNext\nEnd Sub\nFunction Touch()\nRange(\"Z1\").Value=99\nTouch=1\nEnd Function";
        let points = json!([{"module":"Module1","line":4,"condition":"n Mod 2 = 0","hitCount":2},{"module":"Module1","line":2,"enabled":false}]);
        let resume = json!({"action":"continue","breakpoints":points});
        let h = run(
            source,
            json!({"stopOnEntry":false,"breakpoints":points,"watches":["n","n*2","Touch()","1/0","Range(\"A1\").Value"]}),
            vec![resume.clone(), resume],
        );
        assert_eq!(h.stops.len(), 2);
        assert_eq!(h.stops[0]["watches"][0]["result"]["value"], "2");
        assert_eq!(h.stops[1]["watches"][1]["result"]["value"], "8");
        for i in 2..5 {
            assert!(h.stops[0]["watches"][i]["error"].is_string());
        }
        assert_eq!(h.book.get("Sheet1", "Z1"), Json::Null);
        assert_eq!(h.book.get("Sheet1", "A1"), json!(5));
    });
}
#[test]
fn immediate_queries_assignments_calls_errors_and_print() {
    crate::tests::big_stack(|| {
        let mut actions: Vec<_> =
            ["? n+2", "n=10", "Call Add(n)", "Debug.Print n", "n=1/0", "n=2:n=3"].iter().map(|s| json!({"action":"immediate","source":s})).collect();
        actions.push(json!({"action":"continue","breakpoints":[]}));
        let h = run(SOURCE, json!({"stopOnEntry":false,"breakpoints":[{"module":"Module1","line":5}],"watches":["n"]}), actions);
        assert_eq!(h.stops.len(), 7);
        assert!(h.stops.iter().all(|s| s["frames"][0]["line"] == 5 && s["sequence"] == 1));
        assert_eq!(h.stops[1]["immediate"][0]["result"]["result"]["value"], "5");
        assert_eq!(h.stops[3]["watches"][0]["result"]["value"], "14");
        assert_eq!(h.stops[6]["watches"][0]["result"]["value"], "14");
        assert_eq!(h.stops[6]["immediate"][4]["result"]["ok"], false);
        assert_eq!(h.stops[6]["immediate"][5]["result"]["ok"], false);
        assert_eq!(h.logs, ["14"]);
        assert_eq!(h.book.get("Sheet1", "A2"), json!(18));
    });
}
#[test]
fn selected_caller_keeps_byref_aliases_and_invalid_requests_are_atomic() {
    crate::tests::big_stack(|| {
        let h = run(
            SOURCE,
            json!({"stopOnEntry":false,"breakpoints":[{"module":"Module1","line":9}],"watches":["n"]}),
            vec![
                json!({"action":"immediate","source":"n=20","frame":0}),
                json!({"action":"inspect","frame":999,"breakpoints":[],"watches":["bad"]}),
                json!({"action":"inspect","frame":1}),
                json!({"action":"continue","breakpoints":[]}),
            ],
        );
        assert_eq!(h.stops[1]["watches"][0]["result"]["value"], "20");
        assert_eq!(h.stops[2]["watches"][0]["expression"], "n");
        assert_eq!(h.stops[2]["frame"], 0);
        assert!(h.stops[2]["error"].is_string());
        assert_eq!(h.book.get("Sheet1", "A2"), json!(24));
    });
}
#[test]
fn bad_conditions_pause_and_limits_are_checked() {
    crate::tests::big_stack(|| {
        let prog = Program::new(&[("Module1".into(), SOURCE.into())]);
        for c in [
            json!({"breakpoints":[{"module":"Module1","line":3,"condition":"n >"}]}),
            json!({"breakpoints":[{"module":"Module1","line":3,"hitCount":0}]}),
            json!({"breakpoints":[],"watches":vec!["n";65]}),
        ] {
            assert!(prog.debug_validate(&c).is_err());
        }
        let h = run(
            SOURCE,
            json!({"stopOnEntry":false,"breakpoints":[{"module":"Module1","line":5,"condition":"1/0"}]}),
            vec![json!({"action":"continue","breakpoints":[]})],
        );
        assert_eq!(h.stops[0]["reason"], "condition-error");
        assert!(h.stops[0]["error"].is_string());
    });
}
#[test]
fn arrays_records_and_constant_scope_are_inspectable() {
    crate::tests::big_stack(|| {
        let source = "Public Type Data\nAmount As Long\nEnd Type\nSub Main()\nDim a(1 To 2) As Long\na(1)=7\nDim r As Data\nr.Amount=9\nStop\nEnd Sub";
        let h = run(source, json!({"stopOnEntry":false,"breakpoints":[],"watches":["a(1)","UBound(a)","r.Amount"]}), vec![json!({"action":"continue"})]);
        for (i, v) in ["7", "2", "9"].iter().enumerate() {
            assert_eq!(h.stops[0]["watches"][i]["result"]["value"], *v);
        }
        let prog = Program::new(&[
            ("Module1".into(), "Sub Main()\nDim Base\nBase=99\nStop\nEnd Sub".into()),
            ("Other".into(), "Private Const Base=3\nPublic Const Answer=Base+1".into()),
        ]);
        let mut h = harness(vec![json!({"action":"continue"})]);
        let mut it = Interp::new(&prog, &mut h);
        it.configure_debugger(&json!({"stopOnEntry":false,"breakpoints":[],"watches":["Answer","Other.Answer"]})).unwrap();
        let (m, p) = it.find("Main").unwrap();
        it.run(m, p).unwrap();
        for i in 0..2 {
            assert_eq!(h.stops[0]["watches"][i]["result"]["value"], "4");
        }
    });
}

#[test]
fn immediate_budget_is_fatal_even_with_resume_next() {
    crate::tests::big_stack(|| {
        let source = "Sub Main()\nOn Error Resume Next\nStop\nRange(\"Z1\").Value=1\nEnd Sub\nSub Spin()\nOn Error Resume Next\nDo\nLoop\nEnd Sub";
        let prog = Program::new(&[("Module1".into(), source.into())]);
        let mut h = harness(vec![json!({"action":"immediate","source":"Call Spin()"})]);
        let mut it = Interp::new(&prog, &mut h);
        it.configure_debugger(&json!({"stopOnEntry":false,"breakpoints":[]})).unwrap();
        let (m, p) = it.find("Main").unwrap();
        let error = it.run(m, p).unwrap_err();
        assert!(error.message.contains("Immediate"));
        assert_eq!(h.stops.len(), 1);
        assert_eq!(h.book.get("Sheet1", "Z1"), Json::Null);
    });
}
