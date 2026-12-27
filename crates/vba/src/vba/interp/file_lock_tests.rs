use super::*;
use crate::{
    fakehost::Book,
    host::{Host, HostError},
    tests::big_stack,
};
struct RecordingHost {
    book: Book,
    mode: &'static str,
    calls: Vec<serde_json::Value>,
    error: Option<i32>,
}
impl Host for RecordingHost {
    fn call(&mut self, method: &str, params: serde_json::Value) -> Result<serde_json::Value, HostError> {
        if method == "host/file" {
            self.calls.push(params.clone());
            if let Some(number) = self.error {
                return Ok(json!({"error":{"number":number,"description":"fixture"}}));
            }
            return Ok(if params["op"] == "info" { json!({"mode":self.mode}) } else { serde_json::Value::Null });
        }
        self.book.handle(method, &params).map_err(|(code, message, data)| HostError { code, message, data })
    }
}
#[test]
fn file_lock_syntax_rounding_optional_hash_and_single_evaluation() {
    big_stack(|| {
        let source = r#"Private calls As Long
Function First() As Long
 calls=calls+1
 First=2
End Function
Function Last() As Long
 calls=calls+10
 Last=5
End Function
Sub Main()
 Lock #1, First() To Last()
 Unlock 1, 2 To 5
 Lock 1, To 3
 Unlock #1, 1 To 3
 Lock #1, 2.5
 Unlock #1, 2
 Lock 1
 Unlock 1
 Range("A1").Value=calls
End Sub"#;
        let p = Program::new(&[("M".into(), source.into())]);
        assert!(p.broken.is_empty(), "{:?}", p.broken);
        let mut h = RecordingHost { book: Book::default(), mode: "binary", calls: vec![], error: None };
        let mut it = Interp::new(&p, &mut h);
        let (m, f) = it.find("Main").unwrap();
        it.run(m, f).unwrap();
        drop(it);
        assert_eq!(h.book.get("Sheet1", "A1"), json!(11));
        let calls: Vec<_> = h.calls.iter().filter(|c| c["op"] != "info").collect();
        assert_eq!(calls.len(), 8);
        for (call, (op, start, end)) in calls.into_iter().zip([
            ("lock", json!(2), json!(5)),
            ("unlock", json!(2), json!(5)),
            ("lock", json!(1), json!(3)),
            ("unlock", json!(1), json!(3)),
            ("lock", json!(2), json!(2)),
            ("unlock", json!(2), json!(2)),
            ("lock", json!(null), json!(null)),
            ("unlock", json!(null), json!(null)),
        ]) {
            assert_eq!(*call, json!({"op":op,"number":1,"start":start,"end":end}));
        }
    });
}
#[test]
fn file_lock_sequential_modes_ignore_ranges_and_errors_are_catchable() {
    big_stack(|| {
        for mode in ["input", "output", "append"] {
            let p = Program::new(&[("M".into(), "Sub Main()\nLock #1, 1/0 To 0\nUnlock #1, 99\nEnd Sub".into())]);
            let mut h = RecordingHost { book: Book::default(), mode, calls: vec![], error: None };
            let mut it = Interp::new(&p, &mut h);
            let (m, f) = it.find("Main").unwrap();
            it.run(m, f).unwrap();
            drop(it);
            assert_eq!(h.calls.len(), 4);
            assert_eq!(h.calls[1]["start"], json!(null));
            assert_eq!(h.calls[3]["start"], json!(null));
        }
        for (statement, number, host_error) in
            [("Lock #1, 2147483648#", 6, None), ("Unlock #1, Null", 94, None), ("Lock #7", 52, Some(52)), ("Lock #1, 3", 70, Some(70))]
        {
            let p = Program::new(&[("M".into(), format!("Sub Main()\nOn Error Resume Next\n{statement}\nRange(\"A1\").Value=Err.Number\nEnd Sub"))]);
            let mut h = RecordingHost { book: Book::default(), mode: "binary", calls: vec![], error: host_error };
            let mut it = Interp::new(&p, &mut h);
            let (m, f) = it.find("Main").unwrap();
            it.run(m, f).unwrap();
            drop(it);
            assert_eq!(h.book.get("Sheet1", "A1"), json!(number), "{statement}");
        }
    });
}
#[test]
fn file_lock_malformed_ranges_are_compile_errors() {
    for line in ["Lock #1,", "Lock #1, To", "Unlock", "Lock #1, 1 To", "Unlock #1, 1, 2"] {
        assert!(crate::vba::parser::parse_module("M", &format!("Sub Main()\n{line}\nEnd Sub")).is_err(), "{line}");
    }
}
