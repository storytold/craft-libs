//! What holds for every command, whatever it does.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::{App, Part, Report, caught, detailed, short};

/// A command that changes nothing adds no undo step and keeps the steps that can be redone.
pub const NO_CHANGE: &str = "a step without a change";
/// A command that changes the document adds one undo step, however many objects it changes.
pub const ONE_STEP: &str = "one step for a change";
/// Undo gives the document before the command.
pub const UNDO: &str = "undo";
/// Redo gives the document after the command.
pub const REDO: &str = "redo";
/// A command that fails leaves the document and its steps as they were.
pub const FAILED: &str = "a failed command changes nothing";
/// A parameter of the wrong type, or a word that is none of its choices, is refused.
pub const WRONG_TYPE: &str = "a wrong type is refused";
/// A number outside the stated range is refused.
pub const OUT_OF_RANGE: &str = "a number out of range is refused";
/// No command panics.
pub const PANIC: &str = "no panic";

/// The number of steps that can be undone and redone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Steps {
    /// Steps to undo.
    pub undo: usize,
    /// Steps to redo.
    pub redo: usize,
}

/// What a parameter takes.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum Kind {
    /// True or false.
    Switch,
    /// A number, with the smallest and the largest one that the description states. Leave a bound out when the
    /// description says that the command uses the nearest allowed number.
    Number {
        /// The smallest number.
        min: Option<f64>,
        /// The largest number.
        max: Option<f64>,
        /// Whether it takes no fraction.
        whole: bool,
    },
    /// One of these words.
    Choice(Vec<String>),
    /// Something else. [`App::values`] gives its values, and its type is not checked.
    Other,
}

impl Kind {
    /// Valid values: both states, a number in the range, and each word.
    fn samples(&self) -> Vec<Value> {
        match self {
            Kind::Switch => vec![json!(true), json!(false)],
            Kind::Number { min, max, whole } => {
                let middle = match (min, max) {
                    (Some(min), Some(max)) => f64::midpoint(*min, *max),
                    (Some(min), None) => min + 7.0,
                    (None, Some(max)) => max.min(7.0),
                    (None, None) => 7.0,
                };
                vec![number(middle, *whole)]
            }
            Kind::Choice(words) => words.iter().map(|word| json!(word)).collect(),
            Kind::Other => Vec::new(),
        }
    }

    /// Values of another type. Text is among them for each kind, so it is no number with a unit and no word that
    /// an app could know.
    fn wrong(&self) -> Vec<Value> {
        match self {
            Kind::Switch => vec![json!("~no such value~"), json!(2), json!([])],
            Kind::Number { .. } => vec![json!("~no such value~"), json!(true), json!([])],
            Kind::Choice(_) => vec![json!("~no such value~"), json!(2), json!([])],
            Kind::Other => Vec::new(),
        }
    }

    /// Numbers below and above the range.
    fn outside(&self) -> Vec<Value> {
        let Kind::Number { min, max, whole } = self else { return Vec::new() };
        let far = |bound: f64| 1.0_f64.max(bound.abs() / 2.0).ceil();
        let below = min.map(|min| min - far(min));
        let above = max.map(|max| max + far(max));
        below.into_iter().chain(above).map(|n| number(n, *whole)).collect()
    }
}

/// `n` as JSON, without a fraction when it has to be a whole number.
fn number(n: f64, whole: bool) -> Value {
    #[expect(clippy::cast_possible_truncation, reason = "a whole number beside the range of a parameter")]
    if whole { json!(n.ceil() as i64) } else { json!(n) }
}

/// A parameter of a command.
#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    /// Its key.
    pub name: String,
    /// What it takes.
    pub kind: Kind,
    /// Whether the command needs it.
    pub required: bool,
}

/// A command of an app.
#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    /// Its id.
    pub id: String,
    /// Its parameters.
    pub params: Vec<Param>,
    /// Whether it may change the document without an undo step, as its description says: the zoom, for example.
    pub keeps_no_step: bool,
}

/// What a call did that was not plainly refused.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Outcome {
    /// The command took it and changed nothing: the session is as before.
    Same,
    /// The session is another one now.
    Changed,
}

/// Runs the commands of `part` in each document of the app, each with valid parameters and then with one invalid
/// parameter after valid ones. A command that takes none of the valid calls is in [`Report::unchecked`].
pub fn check<A: App>(app: &A, part: Part) -> Report {
    let commands: Vec<Command> = app.commands().into_iter().enumerate().filter(|(at, _)| part.takes(*at)).map(|(_, c)| c).collect();
    let mut report = Report::new(commands.iter().map(|c| c.id.clone()));
    let mut refusals: BTreeMap<String, Option<String>> = BTreeMap::new();
    let common = app.fixtures().into_iter().map(|fixture| (fixture, false));
    for (fixture, special) in common.chain(app.special().into_iter().map(|fixture| (fixture, true))) {
        let mut suite = Suite { app, fixture, session: app.open(fixture), report: &mut report };
        for command in &commands {
            if special && refusals.get(&command.id).is_some_and(Option::is_none) {
                continue;
            }
            let refusal = suite.command(command).err();
            let first = refusals.entry(command.id.clone()).or_insert_with(|| refusal.clone());
            if refusal.is_none() {
                *first = None;
            }
        }
    }
    report.unchecked = refusals.into_iter().filter_map(|(id, refusal)| Some((id, refusal?))).collect();
    report
}

/// The suite in one document.
struct Suite<'a, A: App> {
    app: &'a A,
    fixture: &'a str,
    session: A::Session,
    report: &'a mut Report,
}

impl<A: App> Suite<'_, A> {
    /// Checks `command` in the document. An error tells why it takes none of the valid calls.
    fn command(&mut self, command: &Command) -> Result<(), String> {
        let calls = valid_calls(self.app, &self.session, command).map_err(|param| format!("no value is known for `{param}`"))?;
        let mut works = Err(String::new());
        for call in calls {
            let ran = self.valid(command, &call);
            if works.is_err() {
                works = ran.map(|()| call);
            }
        }
        let call = works.map_err(|why| short(&why))?;
        self.invalid(command, &call);
        Ok(())
    }

    /// Records a broken rule.
    fn fail(&mut self, rule: &'static str, row: &str, call: &Value, what: &str) {
        let input = short(&format!("{call} in `{}`", self.fixture));
        self.report.fail(rule, row, input, short(what));
    }

    /// Runs a call that the command should take. The session is as before afterwards.
    fn valid(&mut self, command: &Command, call: &Value) -> Result<(), String> {
        let ran = self.run(command, &command.id, call);
        if matches!(ran, Ok(Outcome::Changed)) {
            self.session = self.app.open(self.fixture);
        }
        ran.map(drop)
    }

    /// Runs a call and checks the rules on steps. An error is the one with which the command was refused.
    fn run(&mut self, command: &Command, row: &str, call: &Value) -> Result<Outcome, String> {
        let app = self.app;
        let (before, steps) = (app.snapshot(&self.session), app.steps(&self.session));
        self.report.calls += 1;
        let result = match caught(|| app.run(&mut self.session, &command.id, call)) {
            Ok(result) => result,
            Err(panic) => {
                self.fail(PANIC, row, call, &panic);
                return Ok(Outcome::Changed);
            }
        };
        let after = app.snapshot(&self.session);
        let in_front = app.in_front(&self.session);
        let now = if in_front { app.steps(&self.session) } else { steps };
        if let Err(why) = result {
            if after == before && now == steps && in_front {
                return Err(why);
            }
            let what = if after == before { told(steps, now) } else { app.difference(&before, &after) };
            self.fail(FAILED, row, call, &format!("{what}; refused with: {why}"));
            return Ok(Outcome::Changed);
        }
        if !in_front {
            // Another document is in front: this one has to be as it was, and its steps are not seen.
            if after != before {
                self.fail(ONE_STEP, row, call, &format!("changes a document that is not in front: {}", app.difference(&before, &after)));
            }
            return Ok(Outcome::Changed);
        }
        if after == before {
            if now != steps {
                self.fail(NO_CHANGE, row, call, &told(steps, now));
                return Ok(Outcome::Changed);
            }
            return Ok(Outcome::Same);
        }
        if !command.keeps_no_step {
            self.undone(row, call, (&before, steps), (&after, now));
            self.repeated(command, row, call);
        }
        Ok(Outcome::Changed)
    }

    /// Checks the step that a call added, and takes it back and repeats it.
    fn undone(&mut self, row: &str, call: &Value, (before, had): (&A::Snapshot, Steps), (after, has): (&A::Snapshot, Steps)) {
        let app = self.app;
        if has != (Steps { undo: had.undo + 1, redo: 0 }) {
            let what = format!("{}: {}", told(had, has), app.difference(before, after));
            self.fail(ONE_STEP, row, call, &what);
            return;
        }
        for (rule, step, wanted) in [(UNDO, A::undo as Step<A>, before), (REDO, A::redo as Step<A>, after)] {
            let moved = caught(|| step(app, &mut self.session)).and_then(|moved| moved);
            let given = app.snapshot(&self.session);
            let what = match moved {
                Err(why) => why,
                Ok(()) if given != *wanted => app.difference(wanted, &given),
                Ok(()) => continue,
            };
            self.fail(rule, row, call, &what);
            return;
        }
    }

    /// Runs the call again: when the document has that state already, no step is added.
    fn repeated(&mut self, command: &Command, row: &str, call: &Value) {
        let app = self.app;
        let (before, steps) = (app.snapshot(&self.session), app.steps(&self.session));
        self.report.calls += 1;
        match caught(|| app.run(&mut self.session, &command.id, call)) {
            Err(panic) => self.fail(PANIC, row, call, &format!("the second time: {panic}")),
            Ok(_) if !app.in_front(&self.session) => {}
            Ok(result) => {
                let (after, now) = (app.snapshot(&self.session), app.steps(&self.session));
                if after == before && now != steps {
                    let rule = if result.is_ok() { NO_CHANGE } else { FAILED };
                    self.fail(rule, row, call, &format!("the second time: {}", told(steps, now)));
                }
            }
        }
    }

    /// Runs the valid `call` with one invalid parameter for each parameter and each invalid value.
    fn invalid(&mut self, command: &Command, call: &Value) {
        for param in &command.params {
            let row = detailed(&command.id, &param.name);
            let cases = [(WRONG_TYPE, param.kind.wrong()), (OUT_OF_RANGE, param.kind.outside())];
            for (rule, value) in cases.iter().flat_map(|(rule, values)| values.iter().map(|value| (*rule, value))) {
                let mut call = call.clone();
                if let Value::Object(params) = &mut call {
                    params.insert(param.name.clone(), value.clone());
                }
                self.refused(command, rule, &row, &call);
            }
        }
    }

    /// Runs a call that the command has to refuse, leaving everything as it was.
    fn refused(&mut self, command: &Command, rule: &'static str, row: &str, call: &Value) {
        let app = self.app;
        let (before, steps) = (app.snapshot(&self.session), app.steps(&self.session));
        self.report.calls += 1;
        let result = caught(|| app.run(&mut self.session, &command.id, call));
        let same = result.is_ok() && app.in_front(&self.session) && app.steps(&self.session) == steps && app.snapshot(&self.session) == before;
        match result {
            Err(panic) => self.fail(PANIC, row, call, &panic),
            Ok(Ok(_)) => self.fail(rule, row, call, "the command takes it"),
            Ok(Err(why)) if !same => self.fail(FAILED, row, call, &format!("the document or its steps changed; refused with: {why}")),
            Ok(Err(_)) => {}
        }
        if !same {
            self.session = app.open(self.fixture);
        }
    }
}

/// [`App::undo`] or [`App::redo`].
type Step<A> = fn(&A, &mut <A as App>::Session) -> Result<(), String>;

/// The change of the steps, for a message.
fn told(had: Steps, has: Steps) -> String {
    format!("{} steps to undo and {} to redo, before {} and {}", has.undo, has.redo, had.undo, had.redo)
}

/// The calls that `command` should take: those of [`App::calls`], and its required parameters alone and with each
/// value of each optional one. An error names a required parameter without a known value.
fn valid_calls<A: App>(app: &A, session: &A::Session, command: &Command) -> Result<Vec<Value>, String> {
    let mut calls = app.calls(session, command);
    let values = |param: &Param| {
        let own = app.values(session, command, param);
        if own.is_empty() { param.kind.samples() } else { own }
    };
    let mut base = calls.first().and_then(Value::as_object).cloned();
    if base.is_none() {
        let mut required = Map::new();
        for param in command.params.iter().filter(|p| p.required) {
            let Some(value) = values(param).into_iter().next() else { return Err(param.name.clone()) };
            required.insert(param.name.clone(), value);
        }
        calls.push(Value::Object(required.clone()));
        base = Some(required);
    }
    let base = base.unwrap_or_default();
    for param in &command.params {
        for value in values(param) {
            let mut call = base.clone();
            if call.insert(param.name.clone(), value.clone()) != Some(value) {
                calls.push(Value::Object(call));
            }
        }
    }
    Ok(calls)
}
