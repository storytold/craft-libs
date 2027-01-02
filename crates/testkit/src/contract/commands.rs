//! What holds for every command, whatever it does.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::{App, Part, Report, caught, detailed, short};

/// A command that changes nothing adds no undo step and keeps the steps that can be redone.
pub const NO_CHANGE: &str = "a step without a change";
/// A command that changes the document adds one undo step, however many objects it changes.
pub const ONE_STEP: &str = "one step for a change";
/// Undo gives the document before the command, with its steps to undo and one to redo.
pub const UNDO: &str = "undo";
/// Redo gives the document after the command, with its steps.
pub const REDO: &str = "redo";
/// A command that fails leaves the document and its steps as they were.
pub const FAILED: &str = "a failed command changes nothing";
/// A parameter of the wrong type, or a word that is none of its choices, is refused. The type of a [`Kind::Other`] is not
/// checked.
pub const WRONG_TYPE: &str = "a wrong type is refused";
/// A number with a fraction is refused where the parameter takes whole numbers only.
pub const FRACTION: &str = "a fraction is refused";
/// A number outside the stated range is refused.
pub const OUT_OF_RANGE: &str = "a number out of range is refused";
/// No command panics, and neither does undo or redo after it.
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
        /// Whether it takes no fraction. `false` when the description says that the command rounds.
        whole: bool,
    },
    /// One of these words.
    Choice(Vec<String>),
    /// Something else. [`App::values`] gives its values, and its type is not checked.
    Other,
}

impl Kind {
    /// Valid values: both states, a number in the range, and each word. None for a range that holds no such number.
    fn samples(&self) -> Vec<Value> {
        match self {
            Kind::Switch => vec![json!(true), json!(false)],
            Kind::Number { min, max, whole } => inside(*min, *max, *whole).map(|n| number(n, *whole)).into_iter().collect(),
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

    /// A number in the range that is no whole one, for a parameter that takes whole numbers. None when the range has no
    /// room for it.
    fn fractions(&self) -> Vec<Value> {
        let Kind::Number { min, max, whole: true } = self else { return Vec::new() };
        let valid = middle(*min, *max).ceil();
        // Large numbers have no fraction, and a short range need not hold a half, so those next to 0 and to the ends are
        // tried too, and the ends themselves.
        let ends = [*min, *max].into_iter().flatten().flat_map(|end| [end + 0.5, end - 0.5, end]);
        let fits = |n: &f64| n.fract().abs() > 0.0 && within(*min, *max, *n);
        let fraction = [valid - 0.5, valid + 0.5, 0.5, -0.5].into_iter().chain(ends).find(fits);
        fraction.map(|n| json!(n)).into_iter().collect()
    }

    /// Numbers below and above the range. None on a side where JSON has no number beyond it.
    fn outside(&self) -> Vec<Value> {
        let Kind::Number { min, max, whole } = self else { return Vec::new() };
        let far = |bound: f64| 1.0_f64.max(bound.abs() / 2.0).ceil();
        let below = min.map(|min| min - far(min));
        let above = max.map(|max| max + far(max));
        let beyond = |value: &Value| value.as_f64().is_some_and(|n| !within(*min, *max, n));
        below.into_iter().chain(above).map(|n| number(n, *whole)).filter(beyond).collect()
    }
}

/// Whether `n` is in the range from `min` to `max`.
fn within(min: Option<f64>, max: Option<f64>, n: f64) -> bool {
    min.is_none_or(|min| min <= n) && max.is_none_or(|max| n <= max)
}

/// A number in the range from `min` to `max`, a whole one when `whole`. None when the range holds no such number.
fn inside(min: Option<f64>, max: Option<f64>, whole: bool) -> Option<f64> {
    let middle = middle(min, max);
    // A range with a whole number holds one of the two next to its middle.
    let near = if whole { [middle.ceil(), middle.floor()] } else { [middle; 2] };
    near.into_iter().find(|n| within(min, max, *n))
}

/// A number between `min` and `max`. An infinite end is none.
fn middle(min: Option<f64>, max: Option<f64>) -> f64 {
    let finite = |end: Option<f64>| end.filter(|end| end.is_finite());
    match (finite(min), finite(max)) {
        (Some(min), Some(max)) => f64::midpoint(min, max),
        (Some(min), None) => min + 7.0,
        (None, Some(max)) => max.min(7.0),
        (None, None) => 7.0,
    }
}

/// The first whole number that is too large for an `i64`. Twice as much is the first one that is too large for a `u64`.
const TOO_LARGE: f64 = 9_223_372_036_854_775_808.0;

/// `n` as JSON, without a fraction when it has to be a whole number. One that neither integer type holds keeps its value.
fn number(n: f64, whole: bool) -> Value {
    if !whole {
        return json!(n);
    }
    let n = n.ceil();
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a whole number that the type holds")]
    if (-TOO_LARGE..TOO_LARGE).contains(&n) {
        json!(n as i64)
    } else if (0.0..2.0 * TOO_LARGE).contains(&n) {
        json!(n as u64)
    } else {
        json!(n)
    }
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
    /// Whether it may change the document without an undo step, as its description says: the zoom, for example. Such a
    /// change may end the steps to redo. When the command adds or removes undo steps, or adds steps to redo, the rules of
    /// every other command hold for it.
    pub keeps_no_step: bool,
}

/// A rule that a call breaks, with what differed.
type Broken = (&'static str, String);

/// How a call ended.
struct Ran {
    /// Whether the session is as before.
    same: bool,
    /// Whether the command, or undo or redo after it, panicked. The session can be in any state then.
    panicked: bool,
    /// An error when the command did not take the call: its message, or that of its panic.
    taken: Result<(), String>,
}

/// Runs the commands of `part` in each document of the app, each with valid parameters and then with one invalid
/// parameter in a call that it takes. A command that takes none of the valid calls is in [`Report::unchecked`], and so is
/// each one when the app gives no document. Each call gets a session of its own from [`App::open`], except that a call
/// which changed the document runs again in the same one.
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
    // Without a document no command ran, and none has an entry.
    let no_document = || Some("the app gives no document to run it in".to_string());
    let unchecked = |command: &Command| refusals.get(&command.id).cloned().unwrap_or_else(no_document);
    report.unchecked = commands.iter().filter_map(|command| Some((command.id.clone(), unchecked(command)?))).collect();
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
    /// Checks `command` in the document. The first valid call that it takes is the base of the invalid ones. An error tells
    /// why it takes none.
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

    /// Runs a call that the command should take, and runs it again when it changed the document and left it in front. The
    /// second call finds the state that it asks for, is refused, or changes the document once more, and the same rules hold
    /// for it. An error tells why the command did not take the first call. The session is a new one afterwards, also when
    /// the document is as before: the call can have changed what no snapshot holds, such as the selection or the tool.
    fn valid(&mut self, command: &Command, call: &Value) -> Result<(), String> {
        let first = self.run(command, call, "");
        // An undo that failed can have left another document in front, where the call is not repeated.
        if !first.same && first.taken.is_ok() && !first.panicked && self.app.in_front(&self.session) {
            self.run(command, call, "the second time: ");
        }
        self.session = self.app.open(self.fixture);
        first.taken
    }

    /// Runs a call and records the rule that it breaks, with `time` before what differed.
    fn run(&mut self, command: &Command, call: &Value, time: &str) -> Ran {
        let app = self.app;
        let (before, steps) = (app.snapshot(&self.session), app.steps(&self.session));
        self.report.calls += 1;
        let (same, broken, taken) = match caught(|| app.run(&mut self.session, &command.id, call)) {
            Ok(Ok(_)) => {
                let (same, broken) = self.stepped(command, (&before, steps));
                (same, broken, Ok(()))
            }
            Ok(Err(why)) => {
                let broken = self.differs((&before, steps)).map(|what| (FAILED, format!("{what}; refused with: {why}")));
                (broken.is_none(), broken, Err(why))
            }
            Err(panic) => (false, Some((PANIC, panic.clone())), Err(panic)),
        };
        let panicked = broken.as_ref().is_some_and(|(rule, _)| *rule == PANIC);
        if let Some((rule, what)) = broken {
            self.fail(rule, &command.id, call, &format!("{time}{what}"));
        }
        Ran { same, panicked, taken }
    }

    /// Whether a call that the command took left the session as it was, with the document `before` and its `steps`, and
    /// the rule on steps that the call breaks.
    fn stepped(&mut self, command: &Command, (before, steps): (&A::Snapshot, Steps)) -> (bool, Option<Broken>) {
        let app = self.app;
        let after = app.snapshot(&self.session);
        if !app.in_front(&self.session) {
            // Another document is in front: this one has to be as it was, and its steps are not seen.
            let what = || format!("changes a document that is not in front: {}", app.difference(before, &after));
            return (false, (after != *before).then(|| (ONE_STEP, what())));
        }
        let now = app.steps(&self.session);
        if after == *before {
            return (now == steps, (now != steps).then(|| (NO_CHANGE, told(steps, now))));
        }
        // A change without a step can end the steps to redo, which were made for the document before it.
        let no_step = now.undo == steps.undo && now.redo <= steps.redo;
        let broken = if command.keeps_no_step && no_step { None } else { self.undone((before, steps), (&after, now)) };
        (false, broken)
    }

    /// How the session differs from one with the document `wanted` in front and with `steps`. The steps are those of the
    /// document in front, so they are read last.
    fn differs(&self, (wanted, steps): (&A::Snapshot, Steps)) -> Option<String> {
        let given = self.app.snapshot(&self.session);
        if given != *wanted {
            return Some(self.app.difference(wanted, &given));
        }
        if !self.app.in_front(&self.session) {
            return Some("another document is in front".to_string());
        }
        let now = self.app.steps(&self.session);
        (now != steps).then(|| told(steps, now))
    }

    /// Checks the step that a change added, takes it back and repeats it. Gives the first rule that this breaks.
    fn undone(&mut self, (before, had): (&A::Snapshot, Steps), (after, has): (&A::Snapshot, Steps)) -> Option<Broken> {
        let app = self.app;
        let (added, taken_back) = (Steps { undo: had.undo + 1, redo: 0 }, Steps { undo: had.undo, redo: 1 });
        if has != added {
            return Some((ONE_STEP, format!("{}: {}", told(added, has), app.difference(before, after))));
        }
        for (rule, step, wanted) in [(UNDO, A::undo as Step<A>, (before, taken_back)), (REDO, A::redo as Step<A>, (after, added))] {
            let moved = match caught(|| step(app, &mut self.session)) {
                Ok(moved) => moved,
                Err(panic) => return Some((PANIC, format!("{rule}: {panic}"))),
            };
            if let Some(what) = moved.err().or_else(|| self.differs(wanted)) {
                return Some((rule, what));
            }
        }
        None
    }

    /// Runs the valid `call` with one invalid parameter for each parameter and each invalid value.
    fn invalid(&mut self, command: &Command, call: &Value) {
        for param in &command.params {
            let row = detailed(&command.id, &param.name);
            let cases = [(WRONG_TYPE, param.kind.wrong()), (FRACTION, param.kind.fractions()), (OUT_OF_RANGE, param.kind.outside())];
            for (rule, value) in cases.iter().flat_map(|(rule, values)| values.iter().map(|value| (*rule, value))) {
                let mut call = call.clone();
                if let Value::Object(params) = &mut call {
                    params.insert(param.name.clone(), value.clone());
                }
                self.refused(command, rule, &row, &call);
            }
        }
    }

    /// Runs a call that the command has to refuse, leaving everything as it was. The session is a new one afterwards.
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
        self.session = app.open(self.fixture);
    }
}

/// [`App::undo`] or [`App::redo`].
type Step<A> = fn(&A, &mut <A as App>::Session) -> Result<(), String>;

/// The steps that there are and those that there should be, for a message.
fn told(wanted: Steps, has: Steps) -> String {
    format!("{} steps to undo and {} to redo instead of {} and {}", has.undo, has.redo, wanted.undo, wanted.redo)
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

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::Kind;

    /// What the suite tries as a fraction for whole numbers from `min` to `max`.
    fn tried(min: Option<f64>, max: Option<f64>) -> Vec<f64> {
        Kind::Number { min, max, whole: true }.fractions().iter().filter_map(Value::as_f64).collect()
    }

    #[test]
    fn the_fraction_that_is_tried_lies_in_the_range() {
        for (min, max) in [
            (Some(0.0), Some(10.0)),
            (Some(0.0), Some(1.0)),
            (Some(-1.0), Some(0.0)),
            (Some(3.0), None),
            (None, Some(-3.0)),
            (None, None),
            // The middle is too large for a fraction.
            (Some(0.0), Some(1e300)),
            (Some(-1e300), Some(0.0)),
            // So are its ends.
            (Some(-1e16), Some(2e16)),
            // No half lies in the range.
            (Some(-0.1), Some(0.1)),
        ] {
            let tried = tried(min, max);
            let inside = |n: &f64| n.fract().abs() > 0.0 && min.is_none_or(|min| min <= *n) && max.is_none_or(|max| *n <= max);
            assert_eq!(tried.iter().filter(|n| inside(n)).count(), 1, "{tried:?} for {min:?} to {max:?}");
        }
    }

    #[test]
    fn a_range_without_room_for_a_fraction_gets_none() {
        for (min, max) in [(3.0, 3.0), (1e300, 1e301)] {
            assert_eq!(tried(Some(min), Some(max)), Vec::<f64>::new(), "{min} to {max}");
        }
    }

    #[test]
    fn a_number_that_is_tried_lies_in_the_range_or_past_an_end_of_it() {
        for (min, max, ends) in [
            (0.0, 10.0, 2),
            (i64::MIN as f64, i64::MAX as f64, 2),
            (0.0, u64::MAX as f64, 2),
            // No integer type holds these.
            (1e300, 1e301, 2),
            // Nothing is larger than the largest number.
            (0.0, f64::MAX, 1),
            (f64::MIN, f64::MAX, 0),
            // The whole number above the middle lies past the end.
            (0.0, 0.1, 2),
            (-1.0, -0.5, 2),
            // An infinite end is none.
            (f64::NEG_INFINITY, 6.5, 1),
            (0.0, f64::INFINITY, 1),
            (f64::NEG_INFINITY, f64::INFINITY, 0),
        ] {
            for whole in [true, false] {
                let kind = Kind::Number { min: Some(min), max: Some(max), whole };
                let given = |values: Vec<Value>| values.iter().map(|value| value.as_f64().expect("a number")).collect::<Vec<f64>>();
                let (valid, invalid) = (given(kind.samples()), given(kind.outside()));
                let row = format!("{valid:?} and {invalid:?} for {min} to {max}");
                assert!(valid.len() == 1 && (min..=max).contains(&valid[0]), "{row}");
                assert!(invalid.len() == ends && invalid.iter().all(|n| !(min..=max).contains(n)), "{row}");
                assert!(!whole || valid.iter().chain(&invalid).all(|n| n.fract() == 0.0), "{row}");
            }
        }
    }

    #[test]
    fn a_range_without_a_whole_number_gets_no_valid_one() {
        for (min, max) in [(0.2, 0.8), (-0.8, -0.2), (1.0, 0.0)] {
            let valid = Kind::Number { min: Some(min), max: Some(max), whole: true }.samples();
            assert_eq!(valid, Vec::<Value>::new(), "{min} to {max}");
        }
    }

    #[test]
    fn a_whole_number_that_an_integer_type_holds_is_an_integer_in_json() {
        let middle = |min, max| Kind::Number { min: Some(min), max: Some(max), whole: true }.samples();
        assert_eq!(middle(i64::MIN as f64, i64::MAX as f64), [json!(0)]);
        // Too large for an `i64`.
        assert_eq!(middle(0.0, u64::MAX as f64), [json!(1_u64 << 63)]);
    }
}
