//! Debugger pauses keep the live Rust stack. Automatic inspection never invokes user code.
#[cfg(test)]
use super::{Array, Failure, RefCell};

use super::{BTreeMap, BTreeSet, Expr, Fail, HashMap, Interp, Line, Obj, OnErr, Program, Rc, Slot, Stmt, Value, VbaError, X};
use serde_json::{Value as Json, json};
#[derive(Clone)]
struct Point {
    condition: Option<Expr>,
    text: Option<String>,
    hit_count: u64,
    enabled: bool,
    hits: u64,
}
#[derive(Clone)]
struct Watch {
    text: String,
    expression: Result<Expr, String>,
}
#[derive(Default)]
pub(super) struct Debugger {
    points: BTreeMap<(usize, u32), Point>,
    watches: Vec<Watch>,
    mode: Mode,
    sequence: u64,
    frame: usize,
    immediate: Vec<Json>,
    operations: u64,
    break_on_error: String,
    preview_depth: usize,
    targets: BTreeMap<u32, usize>,
    fault: Option<Json>,
}
#[derive(Default)]
enum Mode {
    #[default]
    Continue,
    Into,
    Over(usize),
    Out(usize),
    To(usize, u32),
}
pub(super) enum Resume {
    Run,
    Jump(usize),
    Retry,
}
fn error_mode(p: &Json) -> Result<String, String> {
    match p.get("breakOnError") {
        Some(v) if !v.is_string() => return Err("Invalid breakOnError".into()),
        _ => {}
    }
    match p.get("breakOnError").and_then(Json::as_str).unwrap_or("unhandled") {
        m @ ("none" | "unhandled" | "all") => Ok(m.into()),
        _ => Err("breakOnError must be none, unhandled or all".into()),
    }
}
fn watch_list(p: &Json) -> Result<Vec<Watch>, String> {
    let Some(w) = p.get("watches") else {
        return Ok(Vec::new());
    };
    w.as_array()
        .filter(|w| w.len() <= 64)
        .ok_or("Expected at most 64 watches")?
        .iter()
        .map(|v| {
            let text =
                v.as_str().filter(|s| !s.is_empty() && s.len() <= 1024 && !s.contains(['\r', '\n', '\0'])).ok_or("Invalid watch expression")?.to_string();
            let expression = super::super::parser::parse_debug_expression(&text).map_err(|(_, e)| e);
            Ok(Watch { text, expression })
        })
        .collect()
}
fn locations(lines: &[Line], out: &mut BTreeSet<u32>) {
    for line in lines {
        out.insert(line.line);
        match &line.stmt {
            Stmt::If { branches, otherwise } => {
                for (_, body) in branches {
                    locations(body, out);
                }
                if let Some(body) = otherwise {
                    locations(body, out);
                }
            }
            Stmt::Select { cases, otherwise, .. } => {
                for (_, body) in cases {
                    locations(body, out);
                }
                if let Some(body) = otherwise {
                    locations(body, out);
                }
            }
            Stmt::For { body, .. } | Stmt::ForEach { body, .. } | Stmt::Do { body, .. } | Stmt::While { body, .. } | Stmt::With { body, .. } => {
                locations(body, out)
            }
            _ => {}
        }
    }
}
impl Program {
    pub fn debug_module(&self, name: &str) -> Json {
        let Some(module) = self.modules.iter().find(|m| m.name.eq_ignore_ascii_case(name)) else {
            return json!({"procedures":[],"executableLines":[]});
        };
        let mut lines = BTreeSet::new();
        for p in &module.procs {
            locations(&p.body, &mut lines);
        }
        json!({"procedures":module.procs.iter().map(|p|json!({"name":p.name,"line":p.line})).collect::<Vec<_>>(),"executableLines":lines})
    }
    fn debug_point(&self, p: &Json) -> Result<(usize, u32), String> {
        let module = p.get("module").and_then(Json::as_str).ok_or("Missing breakpoint module")?;
        let line = p.get("line").and_then(Json::as_u64).and_then(|n| u32::try_from(n).ok()).ok_or("Invalid breakpoint line")?;
        let m = self.modules.iter().position(|m| m.name.eq_ignore_ascii_case(module)).ok_or("Unknown breakpoint module")?;
        let mut lines = BTreeSet::new();
        for p in &self.modules.get(m).ok_or("Unknown breakpoint module")?.procs {
            locations(&p.body, &mut lines);
        }
        if !lines.contains(&line) {
            return Err(format!("No executable statement at {module}:{line}"));
        }
        Ok((m, line))
    }
    fn debug_points(&self, p: &Json) -> Result<BTreeMap<(usize, u32), Point>, String> {
        let mut result = BTreeMap::new();
        for p in p.get("breakpoints").and_then(Json::as_array).filter(|v| v.len() <= 256).ok_or("Expected at most 256 breakpoints")? {
            let at = self.debug_point(p)?;
            let text = match p.get("condition") {
                None | Some(Json::Null) => None,
                Some(Json::String(s)) if s.trim().is_empty() => None,
                Some(Json::String(s)) if s.len() <= 1024 => Some(s.clone()),
                _ => return Err("Invalid breakpoint condition".into()),
            };
            let condition =
                text.as_deref().map(super::super::parser::parse_debug_expression).transpose().map_err(|(_, e)| format!("Breakpoint condition: {e}"))?;
            let hit_count = match p.get("hitCount") {
                None => 1,
                Some(v) => v.as_u64().filter(|n| (1..=1_000_000).contains(n)).ok_or("Invalid hit count")?,
            };
            let enabled = match p.get("enabled") {
                None => true,
                Some(v) => v.as_bool().ok_or("Invalid Enabled")?,
            };
            if result.insert(at, Point { condition, text, hit_count, enabled, hits: 0 }).is_some() {
                return Err("Duplicate breakpoint location".into());
            }
        }
        Ok(result)
    }
    pub fn debug_validate(&self, p: &Json) -> Result<(), String> {
        self.debug_points(p)?;
        watch_list(p)?;
        error_mode(p)?;
        tree::depth(p)?;
        Ok(())
    }
}
pub(super) fn clipped(s: &str) -> String {
    let mut end = s.len().min(512);
    while !s.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    format!("{}{}", s.get(..end).unwrap_or_default(), if end < s.len() { "…" } else { "" })
}
pub(super) fn inspect(name: &str, value: &Value) -> Json {
    let display = match value {
        Value::Str(s) => format!("\"{}\"", clipped(s)),
        Value::Record(r) => format!("<Type {}: {} fields>", clipped(&r.name), r.fields.len()),
        Value::Array(a) => {
            let Ok(a) = a.try_borrow() else {
                return json!({"name":clipped(name),"type":"Array","value":"<Array currently borrowed>"});
            };
            format!("Array {:?}; {} dimensions; {} items", a.bounds.iter().take(8).collect::<Vec<_>>(), a.bounds.len(), a.data.len())
        }
        Value::Object(_) => format!("<{}>", clipped(value.type_name())),
        Value::Nothing => "Nothing".into(),
        Value::Empty => "Empty".into(),
        Value::Null => "Null".into(),
        Value::Missing => "Missing".into(),
        Value::Error(code) => format!("Error {code}"),
        _ => value.to_str().unwrap_or_default(),
    };
    json!({"name":clipped(name),"type":clipped(value.type_name()),"value":clipped(&display)})
}
fn slots(it: &Interp<'_>, vars: &HashMap<String, Slot>, preview: &mut tree::Preview) -> Vec<Json> {
    // Bound before sorting/formatting; maps may contain far more variables than the inspector shows.
    let mut rows: Vec<_> = vars
        .iter()
        .take(128)
        .map(|(n, v)| match super::debug_eval::stored(v) {
            Ok(value) => preview.value(it, n, &value, preview.depth),
            Err(error) => json!({"name":clipped(n),"type":"unavailable","value":error}),
        })
        .collect();
    rows.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
    rows
}
impl Interp<'_> {
    pub fn configure_debugger(&mut self, c: &Json) -> Result<(), String> {
        if c.is_null() {
            return Ok(());
        }
        let preview_depth = tree::depth(c)?;
        let break_on_error = error_mode(c)?;
        let points = self.prog.debug_points(c)?;
        let watches = watch_list(c)?;
        let stop = c.get("stopOnEntry").and_then(Json::as_bool).ok_or("Missing stopOnEntry")?;
        self.debugger =
            Some(Debugger { points, watches, break_on_error, preview_depth, mode: if stop { Mode::Into } else { Mode::Continue }, ..Default::default() });
        Ok(())
    }
    fn debug_snapshot(&self, d: &Debugger, reason: &str, error: Option<&str>) -> Json {
        let mut budget = 1024usize;
        let mut preview = tree::Preview::new(d.preview_depth);
        let frames:Vec<_>=self.frames.iter().enumerate().rev().map(|(index,f)| {
            let module=self.prog.modules.get(f.module);let proc=module.and_then(|m|m.procs.get(f.procedure));
            let mut locals=if budget>0 {slots(self,&f.locals,&mut preview)}else{Vec::new()};locals.truncate(budget);budget=budget.saturating_sub(locals.len());
            json!({"index":index,"module":module.map(|m|&m.name),"procedure":proc.map(|p|&p.name),"line":f.line,"locals":locals,"localsTruncated":locals.len()<f.locals.len()})
        }).collect();
        let globals = self.frames.get(d.frame).and_then(|f| self.globals.get(f.module)).map(|vars| slots(self, vars, &mut preview)).unwrap_or_default();
        let watches: Vec<_> = d
            .watches
            .iter()
            .map(|w| match w.expression.as_ref().map_err(Clone::clone).and_then(|e| self.debug_value(d.frame, e)) {
                Ok(v) => json!({"expression":w.text,"result":preview.value(self,"",&v,d.preview_depth)}),
                Err(e) => json!({"expression":w.text,"error":clipped(&e)}),
            })
            .collect();
        let points:Vec<_>=d.points.iter().map(|((m,l),p)|json!({"module":self.prog.modules.get(*m).map(|m|&m.name),"line":l,"condition":p.text,"hitCount":p.hit_count,"enabled":p.enabled,"hits":p.hits})).collect();
        json!({"version":4,"previewDepth":d.preview_depth,"setNextLines":d.targets.keys().collect::<Vec<_>>(),"fault":d.fault,"breakOnError":d.break_on_error,"sequence":d.sequence,"reason":reason,"frames":frames,"globals":globals,"frame":d.frame,"watches":watches,"breakpoints":points,"immediate":d.immediate,"error":error})
    }
    pub(super) fn debug_before(&mut self, line: &Line, lines: &[Line]) -> X<Option<usize>> {
        let Some(mut d) = self.debugger.take() else {
            return Ok(None);
        };
        let at = (self.frame()?.module, line.line);
        let depth = self.frames.len();
        let mut error = None;
        let breakpoint = if let Some(p) = d.points.get_mut(&at).filter(|p| p.enabled) {
            p.hits = p.hits.saturating_add(1);
            if p.hits < p.hit_count {
                false
            } else if let Some(e) = &p.condition {
                match self.debug_value(depth - 1, e).and_then(|v| if matches!(v, Value::Null) { Ok(false) } else { v.to_bool().map_err(|e| e.description) }) {
                    Ok(v) => v,
                    Err(e) => {
                        error = Some(e);
                        true
                    }
                }
            } else {
                true
            }
        } else {
            false
        };
        let reason = if matches!(line.stmt, Stmt::Stop) {
            Some("stop")
        } else if error.is_some() {
            Some("condition-error")
        } else if breakpoint {
            Some("breakpoint")
        } else if match d.mode {
            Mode::Into => true,
            Mode::Over(n) => depth <= n,
            Mode::Out(n) => depth < n,
            Mode::To(m, l) => at == (m, l),
            Mode::Continue => false,
        } {
            Some("step")
        } else {
            None
        };
        let Some(reason) = reason else {
            self.debugger = Some(d);
            return Ok(None);
        };
        d.sequence = d.sequence.saturating_add(1);
        d.frame = depth - 1;
        d.fault = None;
        d.targets = self.debug_targets(lines);
        match self.debug_wait(d, reason, error)? {
            Resume::Jump(target) => Ok(Some(target)),
            _ => Ok(None),
        }
    }
    fn debug_wait(&mut self, mut d: Debugger, reason: &str, mut error: Option<String>) -> X<Resume> {
        loop {
            let result = self.model.flush(self.host);
            self.x(result)?;
            let snapshot = self.debug_snapshot(&d, reason, error.as_deref());
            let answer = self.host.call("host/debug", snapshot).map_err(|e| {
                let mut f = self.fail(VbaError::with(0, e.message));
                f.fatal = true;
                f
            })?;
            let action = answer.get("action").and_then(Json::as_str).unwrap_or_default();
            // Validate control flow before publishing any configuration changes.
            let frame = answer.get("frame").and_then(Json::as_u64).and_then(|n| usize::try_from(n).ok()).unwrap_or(d.frame);
            let movement = match action {
                "setNext" => {
                    let module = answer.get("module").and_then(Json::as_str);
                    let top = self.frames.last().and_then(|f| self.prog.modules.get(f.module));
                    let target = answer.get("line").and_then(Json::as_u64).and_then(|n| u32::try_from(n).ok()).and_then(|n| d.targets.get(&n)).copied();
                    if frame != self.frames.len().saturating_sub(1)
                        || !module.zip(top).is_some_and(|(n, m)| n.eq_ignore_ascii_case(&m.name))
                        || target.is_none()
                    {
                        error = Some("Set Next Statement requires a unique direct statement in the active lexical block and top stack frame".into());
                        continue;
                    }
                    target.map(Resume::Jump)
                }
                "retry" if d.fault.is_some() => Some(Resume::Retry),
                "continue" | "step" | "next" | "out" | "inspect" | "immediate" => None,
                "runTo" => {
                    if let Err(e) = self.prog.debug_point(&answer) {
                        error = Some(e);
                        continue;
                    }
                    None
                }
                _ => {
                    error = Some("Invalid debugger action at this pause".into());
                    continue;
                }
            };
            let update = (|| -> Result<(), String> {
                let mut points = if answer.get("breakpoints").is_some() { self.prog.debug_points(&answer)? } else { d.points.clone() };
                for (at, p) in &mut points {
                    if let Some(old) = d.points.get(at)
                        && p.text == old.text
                        && p.hit_count == old.hit_count
                        && p.enabled == old.enabled
                    {
                        p.hits = old.hits;
                    }
                }
                let watches = if answer.get("watches").is_some() { watch_list(&answer)? } else { d.watches.clone() };
                let frame = match answer.get("frame") {
                    None => d.frame,
                    Some(f) => f.as_u64().and_then(|n| usize::try_from(n).ok()).filter(|n| *n < self.frames.len()).ok_or("Invalid stack frame")?,
                };
                let break_on_error = if answer.get("breakOnError").is_some() { error_mode(&answer)? } else { d.break_on_error.clone() };
                let preview_depth = if answer.get("previewDepth").is_some() { tree::depth(&answer)? } else { d.preview_depth };
                d.preview_depth = preview_depth;
                d.break_on_error = break_on_error;
                d.points = points;
                d.watches = watches;
                d.frame = frame;
                Ok(())
            })();
            if let Err(e) = update {
                error = Some(e);
                continue;
            }
            error = None;
            if let Some(movement) = movement {
                d.mode = if matches!(movement, Resume::Jump(_)) { Mode::Into } else { Mode::Continue };
                d.fault = None;
                self.debugger = Some(d);
                return Ok(movement);
            }
            if action == "inspect" {
                continue;
            }
            if action == "immediate" {
                d.operations = d.operations.saturating_add(1);
                let source = answer.get("source").and_then(Json::as_str).unwrap_or_default();
                let result = self.debug_immediate(d.frame, source)?;
                if d.immediate.len() >= 32 {
                    d.immediate.remove(0);
                }
                d.immediate.push(json!({"id":d.operations,"source":clipped(source),"frame":d.frame,"result":result}));
                continue;
            }
            let mode = match action {
                "continue" => Ok(Mode::Continue),
                "step" => Ok(Mode::Into),
                "next" => Ok(Mode::Over(self.frames.len())),
                "out" => Ok(Mode::Out(self.frames.len())),
                "runTo" => self.prog.debug_point(&answer).map(|(m, l)| Mode::To(m, l)),
                _ => Err("Invalid debugger action".into()),
            };
            match mode {
                Ok(mode) => {
                    d.mode = mode;
                    self.debugger = Some(d);
                    return Ok(Resume::Run);
                }
                Err(e) => error = Some(e),
            }
        }
    }
}
mod execution;
#[cfg(test)]
mod execution_tests;
mod tree;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        fakehost::Book,
        host::{Host, HostError},
    };
    use std::collections::VecDeque;
    const SOURCE: &str =
        "Sub Main()\nDim n As Long\nn=3\nRange(\"A1\").Value=n\nCall Add(n)\nRange(\"A2\").Value=n\nEnd Sub\nSub Add(ByRef n As Long)\nn=n+4\nEnd Sub";
    struct DebugHost {
        book: Book,
        actions: VecDeque<Json>,
        stops: Vec<(Json, Json)>,
    }
    impl Host for DebugHost {
        fn call(&mut self, method: &str, params: Json) -> Result<Json, HostError> {
            if method == "host/debug" {
                self.stops.push((params, self.book.get("Sheet1", "A1")));
                return self.actions.pop_front().ok_or(HostError { code: 1, message: "cancel debug".into(), data: Json::Null });
            }
            self.book.handle(method, &params).map_err(|(code, message, data)| HostError { code, message, data })
        }
    }
    fn action(a: &str) -> Json {
        json!({"action":a,"breakpoints":[]})
    }
    #[test]
    fn stepping_keeps_live_byref_slots_nested_stack_and_flushed_cells() {
        crate::tests::big_stack(|| {
            let prog = Program::new(&[("Module1".into(), SOURCE.into())]);
            let mut host = DebugHost {
                book: Book::default(),
                actions: ["step", "step", "next", "step", "out", "continue"].into_iter().map(action).collect(),
                stops: Vec::new(),
            };
            let mut it = Interp::new(&prog, &mut host);
            it.configure_debugger(&json!({"stopOnEntry":true,"breakpoints":[]})).unwrap();
            let (m, p) = it.find("Main").unwrap();
            it.run(m, p).unwrap();
            assert_eq!(host.stops.iter().map(|(v, _)| v["frames"][0]["line"].as_u64().unwrap()).collect::<Vec<_>>(), vec![2, 3, 4, 5, 9, 6]);
            assert_eq!(host.stops[3].1, json!(3));
            assert_eq!(host.stops[4].0["frames"].as_array().unwrap().len(), 2);
            assert_eq!(host.stops[4].0["frames"][0]["locals"][0]["value"], "3");
            assert_eq!(host.stops[5].0["frames"][0]["locals"][0]["value"], "7");
            assert_eq!(host.book.get("Sheet1", "A2"), json!(7));
        });
    }
    #[test]
    fn breakpoint_step_over_run_to_stop_and_invalid_locations() {
        crate::tests::big_stack(|| {
            let prog = Program::new(&[("Module1".into(), SOURCE.into())]);
            let mut host = DebugHost { book: Book::default(), actions: [action("next"), action("continue")].into(), stops: Vec::new() };
            let mut it = Interp::new(&prog, &mut host);
            assert!(it.configure_debugger(&json!({"stopOnEntry":false,"breakpoints":[{"module":"Module1","line":7}]})).is_err());
            it.configure_debugger(&json!({"stopOnEntry":false,"breakpoints":[{"module":"module1","line":5}]})).unwrap();
            let (m, p) = it.find("Main").unwrap();
            it.run(m, p).unwrap();
            assert_eq!(host.stops.iter().map(|(v, _)| v["frames"][0]["line"].as_u64().unwrap()).collect::<Vec<_>>(), vec![5, 6]);
            let prog = Program::new(&[("Module1".into(), "Sub Main()\nDim n\nn=1\nStop\nn=2\nRange(\"A1\").Value=n\nEnd Sub".into())]);
            let mut host = DebugHost {
                book: Book::default(),
                actions: [json!({"action":"runTo","module":"Module1","line":4,"breakpoints":[]}), action("step"), action("continue")].into(),
                stops: Vec::new(),
            };
            let mut it = Interp::new(&prog, &mut host);
            it.configure_debugger(&json!({"stopOnEntry":true,"breakpoints":[]})).unwrap();
            let (m, p) = it.find("Main").unwrap();
            it.run(m, p).unwrap();
            assert_eq!(host.stops[1].0["reason"], "stop");
            assert_eq!(host.stops[2].0["frames"][0]["line"], 5);
            assert_eq!(host.book.get("Sheet1", "A1"), json!(2));
        });
    }
    #[test]
    fn preview_caps_utf8_and_hostile_array_dimensions() {
        let array = Value::Array(Rc::new(RefCell::new(Array { bounds: vec![(0, 0); 100_000], data: vec![Value::Empty], ..Array::default() })));
        let summary = inspect("large", &array);
        assert!(summary["value"].as_str().unwrap().len() < 512);
        let summary = inspect("text", &Value::str("ç".repeat(10_000)));
        assert!(summary["value"].as_str().unwrap().len() <= 515);
    }
    #[test]
    fn inspector_is_shallow_and_host_cancellation_cannot_be_swallowed() {
        crate::tests::big_stack(|| {
            let prog=Program::new(&[("Module1".into(),"Sub Main()\nOn Error Resume Next\nDim d As Object\nSet d=CreateObject(\"Scripting.Dictionary\")\nd.Add \"self\", d\nRange(\"A1\").Value=1\nEnd Sub".into())]);
            let mut host = DebugHost { book: Book::default(), actions: VecDeque::new(), stops: Vec::new() };
            let mut it = Interp::new(&prog, &mut host);
            it.configure_debugger(&json!({"stopOnEntry":false,"breakpoints":[{"module":"Module1","line":6}]})).unwrap();
            let (m, p) = it.find("Main").unwrap();
            assert!(it.run(m, p).is_err());
            assert_eq!(host.stops[0].0["frames"][0]["locals"][0]["value"], "<Dictionary>");
            assert_eq!(host.book.get("Sheet1", "A1"), Json::Null);
        });
    }
}

#[cfg(test)]
mod expressions_tests;
