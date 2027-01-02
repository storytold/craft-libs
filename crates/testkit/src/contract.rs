//! Suites that hold for every feature of an app, which the app gets by describing itself once.
//!
//! [`App`] lists the commands of an app and runs them, [`WritesFiles`] lists its ways to write a file, and
//! [`Paints`] gives pictures of scenes with the bounds that the app reports for them. Each suite takes its
//! rows from those lists, so a command, a writer or an effect added later is checked without a new test:
//!
//! - [`commands::check`]: a command that changes nothing adds no undo step, one that changes the document
//!   adds one, undo and redo are exact, a failed command leaves everything as it was, and a parameter of
//!   the wrong type, out of its range or with a fraction that it does not take is refused. The type of a
//!   [`Kind::Other`] is not checked.
//! - [`writers::check`]: a write is refused with every file as before, or complete with all of its files,
//!   whatever is at its destination, and no temporary file stays. This also holds for a write that is canceled
//!   or that fails in any way that the app can cause.
//! - [`painting::check`]: what is painted lies inside the reported bounds, those are not much larger, and
//!   a picture drawn in parts equals the one drawn whole.
//!
//! A suite returns a [`Report`]. [`Report::problems`] compares it with the faults that are known
//! ([`Known`]) and names each new one, and each known one that no longer fails, so that its entry goes
//! with the fix. A suite can be split over several tests with [`Part`].
//!
//! ```
//! use craft_testkit::contract::{Known, Report};
//!
//! const KNOWN: &[Known] = &[Known { rule: "undo", rows: &["shape.turn"], cause: "the old angle is rounded" }];
//!
//! let mut report = Report::new(["shape.move", "shape.turn"]);
//! report.fail("undo", "shape.turn", "{\"angle\": 1}", "the angle is 0.9 and was 1");
//! assert_eq!(report.problems(KNOWN), Vec::<String>::new());
//! report.fail("undo", "shape.move", "{}", "x is 2 and was 1");
//! assert_eq!(report.problems(KNOWN), ["undo: shape.move {}: x is 2 and was 1"]);
//! assert_eq!(Report::new(["shape.turn"]).problems(KNOWN), ["undo: shape.turn no longer fails: remove it from the known faults"]);
//! ```

use std::any::Any;
use std::collections::{BTreeMap, BTreeSet};
use std::panic::{AssertUnwindSafe, catch_unwind};

use serde_json::Value;

pub mod commands;
pub mod painting;
pub mod writers;

pub use commands::{Command, Kind, Param, Steps};
pub use painting::{Area, Paints, Picture};
pub use writers::{Destination, Writer, WritesFiles};

/// An app with documents that commands change.
pub trait App {
    /// The app with an open document.
    type Session;
    /// The content of a document, to compare.
    type Snapshot: PartialEq;

    /// The names of the documents that the commands run in. Several kinds of objects in one document, turned,
    /// grouped, hidden and locked ones among them, find more than one document for each kind.
    fn fixtures(&self) -> Vec<&'static str>;

    /// The names of documents for commands that need something special: a graph, or a clipboard with art. They are
    /// tried in turn for each command that takes no call in any of [`App::fixtures`], until one takes it.
    fn special(&self) -> Vec<&'static str> {
        Vec::new()
    }

    /// A session with the document `fixture` in front. Each call gives the same content with the same ids, since the values
    /// that [`App::calls`] and [`App::values`] take from one session are used in others. A step that can be
    /// redone shows whether a command that changes nothing keeps it.
    fn open(&self, fixture: &str) -> Self::Session;

    /// Every command of the app.
    fn commands(&self) -> Vec<Command>;

    /// Parameters that `command` is known to take in `session`, for a command that needs more than a value for
    /// each required parameter.
    fn calls(&self, _session: &Self::Session, _command: &Command) -> Vec<Value> {
        Vec::new()
    }

    /// Values of `param` of `command` that exist in `session`, for a parameter whose [`Kind`] does not give
    /// any: the id of an object, the name of a swatch, a point on the page.
    fn values(&self, _session: &Self::Session, _command: &Command, _param: &Param) -> Vec<Value> {
        Vec::new()
    }

    /// Runs a command.
    ///
    /// # Errors
    ///
    /// The message with which the app refuses it.
    fn run(&self, session: &mut Self::Session, id: &str, params: &Value) -> Result<Value, String>;

    /// The steps that can be undone and redone in the document in front.
    fn steps(&self, session: &Self::Session) -> Steps;

    /// Takes back the last step.
    ///
    /// # Errors
    ///
    /// The message with which the app refuses it.
    fn undo(&self, session: &mut Self::Session) -> Result<(), String>;

    /// Repeats the step taken back last.
    ///
    /// # Errors
    ///
    /// The message with which the app refuses it.
    fn redo(&self, session: &mut Self::Session) -> Result<(), String>;

    /// The content of the document that the fixture opened.
    fn snapshot(&self, session: &Self::Session) -> Self::Snapshot;

    /// The first difference of two contents, for a message.
    fn difference(&self, before: &Self::Snapshot, after: &Self::Snapshot) -> String;

    /// Whether the document that the fixture opened is still in front. A command that opens another one leaves
    /// the undo steps of the first one alone.
    fn in_front(&self, _session: &Self::Session) -> bool {
        true
    }
}

/// Faults of an app that a suite finds and that are not corrected yet. The suite fails when one of them no
/// longer does.
#[derive(Clone, Copy, Debug)]
pub struct Known {
    /// The rule that the rows break.
    pub rule: &'static str,
    /// The rows, as the message names them.
    pub rows: &'static [&'static str],
    /// The cause, in one line.
    pub cause: &'static str,
}

/// One broken rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// The rule.
    pub rule: &'static str,
    /// The command, writer or scene, followed by ` / ` and the parameter, the destination or the step when the rule is about
    /// one.
    pub row: String,
    /// What the row was given.
    pub input: String,
    /// What differed.
    pub what: String,
}

/// A share of the rows, for a suite that several tests divide.
#[derive(Clone, Copy, Debug)]
pub struct Part {
    /// The number of this part, from 0.
    pub index: usize,
    /// How many parts there are.
    pub of: usize,
}

impl Part {
    /// All rows.
    pub const WHOLE: Part = Part { index: 0, of: 1 };

    /// Whether the row number `at` is in this part. A part has no rows when there are more parts than rows.
    ///
    /// # Panics
    ///
    /// When there is no part with this number, so that a suite for it would check nothing.
    #[must_use]
    pub fn takes(self, at: usize) -> bool {
        let of = self.of.max(1);
        assert!(self.index < of, "there is no part {} of {of}: the first one is 0", self.index);
        at % of == self.index
    }
}

/// What a suite found.
#[derive(Clone, Debug, Default)]
pub struct Report {
    rows: BTreeSet<String>,
    /// The commands, writers or scenes of the other parts.
    others: BTreeSet<String>,
    failures: Vec<Failure>,
    /// How many calls the suite made.
    pub calls: usize,
    /// The rows that could not be checked, with the reason. They are no failure: the test decides how many it accepts.
    ///
    /// - A command that took none of the calls made for it.
    /// - A writer with a locked folder in which this user can write, or with each step at which it was to stop, when it
    ///   does not come to the first one and writes nothing.
    /// - A writer or a scene whose check ended early, with the failure that says why.
    pub unchecked: BTreeMap<String, String>,
}

impl Report {
    /// An empty report on `rows`.
    pub fn new(rows: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self { rows: rows.into_iter().map(Into::into).collect(), ..Self::default() }
    }

    /// Records that `row` breaks `rule` with `input`.
    pub fn fail(&mut self, rule: &'static str, row: impl Into<String>, input: impl ToString, what: impl Into<String>) {
        self.failures.push(Failure { rule, row: row.into(), input: input.to_string(), what: what.into() });
    }

    /// The rows that the suite was given.
    #[must_use]
    pub fn rows(&self) -> &BTreeSet<String> {
        &self.rows
    }

    /// The broken rules, in the order in which the suite found them.
    #[must_use]
    pub fn failures(&self) -> &[Failure] {
        &self.failures
    }

    /// Takes the items of `part` out of `all`, with an empty report on them. `name` gives the row of an item.
    fn on_part<T>(all: Vec<T>, part: Part, name: impl Fn(&T) -> &str) -> (Vec<T>, Self) {
        let (mut items, mut report) = (Vec::new(), Self::default());
        for (at, item) in all.into_iter().enumerate() {
            let row = name(&item).to_string();
            if part.takes(at) {
                report.rows.insert(row);
                items.push(item);
            } else {
                report.others.insert(row);
            }
        }
        (items, report)
    }

    /// Whether the suite was given `row`, or the name that [`detailed`] made it from.
    fn has(&self, row: &str) -> bool {
        self.row_or_name(row, |name| self.rows.contains(name))
    }

    /// Whether `holds` is true for `row`, or for the name that [`detailed`] made it from. A `row` that is itself the name
    /// of a command, a writer or a scene was not made from another name.
    fn row_or_name(&self, row: &str, holds: impl Fn(&str) -> bool) -> bool {
        let is_name = self.rows.contains(row) || self.others.contains(row);
        holds(row) || (!is_name && row.rsplit_once(DETAIL).is_some_and(|(name, _)| holds(name)))
    }

    /// What is wrong, a line for each: the first failure of each rule and row that is not in `known`, and each row
    /// of `known` that no longer fails. A row that this report was not given is another part's. A row that is
    /// [`unchecked`](Self::unchecked), or whose command, writer or scene is, and one with a failure that is not in `known`
    /// is not named as one that no longer fails: the check that found the known fault need not have run.
    #[must_use]
    pub fn problems(&self, known: &[Known]) -> Vec<String> {
        let listed: BTreeSet<(&str, &str)> = known.iter().flat_map(|k| k.rows.iter().map(|row| (k.rule, *row))).collect();
        let (mut found, mut new_rows) = (BTreeSet::new(), BTreeSet::new());
        let mut problems = Vec::new();
        for Failure { rule, row, input, what } in &self.failures {
            if found.insert((*rule, row.as_str())) && !listed.contains(&(*rule, row.as_str())) {
                let given = if input.is_empty() { String::new() } else { format!(" {input}") };
                problems.push(format!("{rule}: {row}{given}: {what}"));
                new_rows.insert(row.as_str());
            }
        }
        let ran = |row: &str| !new_rows.contains(row) && !self.row_or_name(row, |name| self.unchecked.contains_key(name));
        let corrected = listed.difference(&found).filter(|(_, row)| self.has(row) && ran(row));
        problems.extend(corrected.map(|(rule, row)| format!("{rule}: {row} no longer fails: remove it from the known faults")));
        problems
    }
}

/// The rows of `known` that `all`, every row of the app, does not hold: a command or a writer that is gone. A suite in
/// parts cannot tell them from the rows of another part.
#[must_use]
pub fn unknown_rows(known: &[Known], all: impl IntoIterator<Item = impl Into<String>>) -> Vec<String> {
    let all = Report::new(all);
    known.iter().flat_map(|k| k.rows).filter(|row| !all.has(row)).map(|row| (*row).to_string()).collect()
}

/// What parts a parameter or a destination from the name before it in a row. Names can have spaces.
const DETAIL: &str = " / ";

/// The row of `name` with a parameter or a destination.
fn detailed(name: &str, detail: &str) -> String {
    format!("{name}{DETAIL}{detail}")
}

/// Runs `run` and gives the message of a panic as an error.
fn caught<T>(run: impl FnOnce() -> T) -> Result<T, String> {
    catch_unwind(AssertUnwindSafe(run)).map_err(|panic| message(&*panic))
}

/// The text of a panic.
fn message(panic: &(dyn Any + Send)) -> String {
    let text = panic.downcast_ref::<&str>().map(|text| (*text).to_string());
    text.or_else(|| panic.downcast_ref::<String>().cloned()).unwrap_or_else(|| "a panic without a text".to_string())
}

/// The start of `text`, for a message.
fn short(text: &str) -> String {
    const MOST: usize = 300;
    if text.chars().count() <= MOST { text.to_string() } else { text.chars().take(MOST).chain(['…']).collect() }
}
