//! The suites of `contract` on a small app: a sound one breaks no rule, and each fault breaks the rule about it.

use std::path::{Path, PathBuf};
use std::{fs, io};

use craft_testkit::contract::commands::{self, FAILED, FRACTION, NO_CHANGE, ONE_STEP, OUT_OF_RANGE, REDO, UNDO, WRONG_TYPE};
use craft_testkit::contract::painting::{self, INSIDE, PARTS, SCENE, TIGHT};
use craft_testkit::contract::writers::{self, COMPLETE, FOREIGN, LEFTOVER, OTHERS, REFUSED, Stop, Stopped, WRITES};
use craft_testkit::contract::{App, Area, Command, Kind, Known, Paints, Param, Part, Picture, Report, Steps, Writer, WritesFiles, unknown_rows};
use serde_json::{Value, json};

/// What is wrong with the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    None,
    /// The app gives no document.
    NoDocument,
    StepWithoutChange,
    StepForEachObject,
    NoStep,
    /// Only the first change adds a step.
    SecondChangeAddsNoStep,
    /// A second change leaves another document in front.
    SecondChangeShowsAnother,
    InexactUndo,
    /// Undo is exact for the first change only.
    InexactSecondUndo,
    InexactRedo,
    UndoKeepsTheStep,
    /// Undo leaves another document in front.
    UndoShowsAnother,
    RedoAddsNoStep,
    /// Undo panics, and the session cannot be read after that.
    UndoPanics,
    /// Redo panics in the same way.
    RedoPanics,
    /// A command that keeps no step works once. The second time it changes the document and fails.
    SecondTurnFails,
    /// That command adds one step, which can be undone and redone. No fault.
    TurnAddsAStep,
    /// That command ends the steps to redo. No fault.
    TurnEndsRedo,
    TurnAddsTwoSteps,
    /// That command adds a step to redo.
    TurnAddsARedo,
    /// The step that the command adds holds the document after it.
    TurnStepIsWrong,
    /// That command adds a step the first time and removes it the second time.
    SecondTurnEndsTheSteps,
    ChangeBeforeTheCheck,
    /// A call for a state that the document has already changes it and fails.
    RepeatChangesAndFails,
    /// Such a call fails with another document in front.
    RepeatFailsElsewhere,
    /// A size of 7 always changes the document and fails. Any other one takes text for the switch.
    SevenFails,
    /// A size of 7 always panics. Any other one takes text for the switch.
    SevenPanics,
    /// A call that changes nothing clears the selection, which no snapshot holds. Without it the sizes stay as they are, and
    /// with it a change adds no step.
    NoChangeClearsTheSelection,
    /// A call that is refused clears the selection. Without it every call is refused, and with it the range is not checked.
    RefusalClearsTheSelection,
    WrongTypeIsADefault,
    FractionIsRounded,
    RangeIsNotChecked,
    Panic,
    /// Each write panics, also the one to an empty folder.
    EachWritePanics,
    InPlace,
    HalfFile,
    /// A write that is done before the step at which it is to stop leaves half of each file.
    HalfWhenDoneBefore,
    /// The app takes the last of [`FAILURES`] for the end of the file.
    InterruptedIsDone,
    TemporaryFileStays,
    /// A write that fails at a file removes that one under its other name, and leaves those before it.
    EarlierFilesStay,
    /// Each write leaves a file with the same hidden name.
    HiddenFileStays,
    /// Each write leaves a file with the same name that ends in `.part`.
    PartFileStays,
    /// Each write leaves a copy in the folder that no writer is given.
    CopyBeside,
    /// A package goes to that folder instead of the one that it is given.
    PackageBeside,
    NotCompared,
    OldFileRemoved,
    WritesNothing,
    /// The name of the file to write has a folder in it.
    FileInAFolder,
    /// A save makes a folder with the name of the file to write, and a file in it.
    FolderForTheFile,
    /// A write that is to stop is not made. No fault.
    CannotBeStopped,
    /// A save under another name writes the document's own file too.
    OwnFileRewritten,
    /// A package leaves out the file that is there already.
    OldFileStays,
    /// A package writes its own such file twice, under other names, and leaves out the one beside it.
    FileIsMissing,
    /// A package writes its own such file twice, under other names.
    FileTwice,
    /// The short file of such a package is empty.
    ShortFileIsEmpty,
    /// A package gives the files in a folder other names when one is taken. No fault.
    OtherNames,
    /// The files of a package are put in their places one after the other.
    InTurn,
    PaintOutside,
    LargeBounds,
    /// The same bounds as with [`Fault::LargeBounds`], around a shape that clips the square. No fault.
    LargeClip,
    PartsDiffer,
    /// Only two of eight dots in a diagonal row are in the parts of the picture.
    DotsMissingInParts,
    /// None of three such dots is.
    FewDotsMissingInParts,
    /// The only dot is faint, and no part of the picture has it.
    FaintDotMissingInParts,
    /// The only dot is just strong enough to count as paint, and a part rounds it down. No fault.
    FaintDotRoundedInParts,
    /// The four corner pixels of the square have another color in the parts. No fault.
    CornersRoundedInParts,
    /// A part of the picture ends with a row too many, which is painted.
    PartHasARowMore,
    /// The pixels of that row are there, and the height does not count it.
    PartHasBytesMore,
    PaintsNothing,
    /// Hidden art, which has no bounds. One pixel is too faint to count as paint, and a part rounds it up. No fault.
    Hidden,
    /// Hidden art of which a part of the picture shows a faint pixel.
    HiddenOnlyInTheWhole,
    /// The app has a second scene, whose name begins with that of the first one. No fault.
    SecondScene,
}

/// A document of sizes, with a command that sets them all or adds to them all.
struct Small(Fault);

struct Session {
    sizes: Vec<i64>,
    undo: Vec<Vec<i64>>,
    redo: Vec<Vec<i64>>,
    in_front: bool,
    /// Whether neither undo nor redo panicked, as with a lock that a panic leaves unusable.
    usable: bool,
    /// Whether the sizes are selected.
    selected: bool,
    own: Option<(PathBuf, Vec<u8>)>,
    beside: PathBuf,
}

impl App for Small {
    type Session = Session;
    type Snapshot = Vec<i64>;

    fn fixtures(&self) -> Vec<&'static str> {
        if self.0 == Fault::NoDocument { vec![] } else { vec!["empty", "three sizes"] }
    }

    fn special(&self) -> Vec<&'static str> {
        if self.0 == Fault::NoDocument { vec![] } else { vec!["one size"] }
    }

    fn open(&self, fixture: &str) -> Session {
        let sizes = match fixture {
            "empty" => vec![],
            "one size" => vec![4],
            _ => vec![1, 2, 3],
        };
        let redo = vec![vec![9; sizes.len()]];
        Session { redo, sizes, undo: vec![], in_front: true, usable: true, selected: true, own: None, beside: PathBuf::new() }
    }

    fn commands(&self) -> Vec<Command> {
        let size = Kind::Number { min: Some(0.0), max: Some(10.0), whole: true };
        let param = |name: &str, kind, required| Param { name: name.into(), kind, required };
        let set = vec![param("size", size, true), param("grow", Kind::Switch, false), param("name", Kind::Other, false)];
        let set = Command { id: "size.set".into(), params: set, keeps_no_step: false };
        let named = Command { id: "size.named".into(), params: vec![param("name", Kind::Other, true)], keeps_no_step: false };
        // Takes a document with one size only, which is a special one, and shows another document after that.
        let only = Command { id: "size.only".into(), params: vec![], keeps_no_step: false };
        let turn = Command { id: "size.turn".into(), params: vec![], keeps_no_step: true };
        vec![set, named, only, turn]
    }

    fn calls(&self, _: &Session, command: &Command) -> Vec<Value> {
        match self.0 {
            _ if command.id != "size.set" => vec![],
            Fault::SevenFails | Fault::SevenPanics => vec![json!({"size": 7}), json!({"size": 8})],
            Fault::NoChangeClearsTheSelection => vec![json!({"size": 0, "grow": true}), json!({"size": 8})],
            _ => vec![],
        }
    }

    fn run(&self, s: &mut Session, id: &str, params: &Value) -> Result<Value, String> {
        assert!(self.0 != Fault::Panic, "a fault");
        match id {
            "size.set" => {}
            "size.only" if s.sizes.len() == 1 => {
                s.in_front = false;
                return Ok(json!(s.sizes[0]));
            }
            "size.turn" => {
                let again = !s.sizes.is_sorted();
                let before = s.sizes.clone();
                s.sizes.reverse();
                if s.sizes != before {
                    self.turn_steps(s, before, again);
                }
                return if again && self.0 == Fault::SecondTurnFails { Err("the sizes are turned already".into()) } else { Ok(Value::Null) };
            }
            _ => return Err("there are no names, or not one size".into()),
        }
        if self.0 == Fault::RefusalClearsTheSelection && !s.selected {
            return Err("nothing is selected".into());
        }
        let rounded = params["size"].as_f64().filter(|_| self.0 == Fault::FractionIsRounded).map(|size| size.round() as i64);
        let size = match params["size"].as_i64().or(rounded) {
            Some(size) => size,
            None if self.0 == Fault::WrongTypeIsADefault && !params["size"].is_number() => 5,
            None => {
                s.selected = self.0 != Fault::RefusalClearsTheSelection;
                return Err("`size` must be a whole number".into());
            }
        };
        if !(0..=10).contains(&size) && !matches!(self.0, Fault::RangeIsNotChecked | Fault::RefusalClearsTheSelection) {
            return Err("`size` must be from 0 to 10".into());
        }
        if size == 7 && self.seven() {
            assert!(self.0 != Fault::SevenPanics, "a fault");
            s.sizes.push(size);
            return Err("7 is none of the sizes".into());
        }
        let adds = params["grow"] == json!(true);
        let before = s.sizes.clone();
        let after: Vec<i64> = before.iter().map(|old| if adds { old + size } else { size }).collect();
        if before == after && !s.undo.is_empty() && matches!(self.0, Fault::RepeatChangesAndFails | Fault::RepeatFailsElsewhere) {
            s.in_front = self.0 != Fault::RepeatFailsElsewhere;
            if s.in_front {
                s.sizes.truncate(1);
            }
            return Err("every size is that one".into());
        }
        if self.0 == Fault::ChangeBeforeTheCheck {
            s.sizes.clone_from(&after);
        }
        if params.get("grow").is_some_and(|grow| !grow.is_boolean()) && !self.seven() {
            return Err("`grow` must be true or false".into());
        }
        if self.0 == Fault::NoChangeClearsTheSelection {
            s.selected &= before != after;
            if !s.selected {
                return Ok(Value::Null);
            }
        }
        if self.0 == Fault::SecondChangeShowsAnother && before != after && !s.undo.is_empty() {
            s.in_front = false;
        }
        let steps = match self.0 {
            Fault::StepWithoutChange => 1,
            Fault::NoStep | Fault::NoChangeClearsTheSelection => 0,
            Fault::SecondChangeAddsNoStep if !s.undo.is_empty() => 0,
            Fault::StepForEachObject => before.iter().zip(&after).filter(|(old, new)| old != new).count(),
            _ => usize::from(before != after),
        };
        if steps > 0 {
            s.undo.extend(std::iter::repeat_n(before, steps));
            s.redo.clear();
        }
        s.sizes = after;
        Ok(Value::Null)
    }

    fn steps(&self, s: &Session) -> Steps {
        assert!(s.in_front, "the steps of a document that is not in front");
        Steps { undo: s.undo.len(), redo: s.redo.len() }
    }

    fn undo(&self, s: &mut Session) -> Result<(), String> {
        s.usable = self.0 != Fault::UndoPanics;
        assert!(s.usable, "a fault");
        let before = s.undo.pop().ok_or("nothing to undo")?;
        if self.0 == Fault::UndoKeepsTheStep {
            s.undo.push(before.clone());
        }
        s.redo.push(std::mem::replace(&mut s.sizes, before));
        if self.0 == Fault::InexactUndo || (self.0 == Fault::InexactSecondUndo && !s.undo.is_empty()) {
            s.sizes.reverse();
        }
        s.in_front = self.0 != Fault::UndoShowsAnother;
        Ok(())
    }

    fn redo(&self, s: &mut Session) -> Result<(), String> {
        s.usable = self.0 != Fault::RedoPanics;
        assert!(s.usable, "a fault");
        let after = s.redo.pop().ok_or("nothing to redo")?;
        let before = std::mem::replace(&mut s.sizes, after);
        if self.0 != Fault::RedoAddsNoStep {
            s.undo.push(before);
        }
        if self.0 == Fault::InexactRedo {
            s.sizes.push(0);
        }
        Ok(())
    }

    fn snapshot(&self, s: &Session) -> Vec<i64> {
        s.sizes.clone()
    }

    fn difference(&self, before: &Vec<i64>, after: &Vec<i64>) -> String {
        format!("{after:?} and was {before:?}")
    }

    fn in_front(&self, s: &Session) -> bool {
        assert!(s.usable, "the session after a panic");
        s.in_front
    }
}

/// The rules that `report` says are broken, each once, in the order of the rules.
fn rules(report: &Report) -> Vec<&'static str> {
    let mut rules: Vec<&str> = report.failures().iter().map(|f| f.rule).collect();
    rules.sort_unstable();
    rules.dedup();
    rules
}

/// Those of `faults` for which the suite `check` reports another rule than the one beside them, or others with it.
fn missed(faults: &[(Fault, &'static str)], check: fn(&Small, Part) -> Report) -> Vec<String> {
    let found = faults.iter().map(|(fault, rule)| (fault, rule, rules(&check(&Small(*fault), Part::WHOLE))));
    found.filter(|(_, rule, found)| *found != [**rule]).map(|(fault, rule, found)| format!("{fault:?} breaks {found:?}, not {rule:?}")).collect()
}

#[test]
fn a_sound_app_breaks_no_rule_on_commands() {
    for sound in [Fault::None, Fault::TurnAddsAStep, Fault::TurnEndsRedo] {
        let report = commands::check(&Small(sound), Part::WHOLE);
        assert_eq!(report.problems(&[]), Vec::<String>::new(), "{sound:?}");
        let unchecked = report.unchecked.into_iter().collect::<Vec<_>>();
        assert_eq!(unchecked, [("size.named".to_string(), "no value is known for `name`".to_string())], "{sound:?}");
        assert!(report.calls > 10, "{} calls", report.calls);
    }
}

#[test]
fn each_fault_of_a_command_breaks_its_rule() {
    let faults = [
        (Fault::StepWithoutChange, NO_CHANGE),
        (Fault::StepForEachObject, ONE_STEP),
        (Fault::NoStep, ONE_STEP),
        (Fault::SecondChangeAddsNoStep, ONE_STEP),
        (Fault::SecondChangeShowsAnother, ONE_STEP),
        (Fault::InexactUndo, UNDO),
        (Fault::InexactSecondUndo, UNDO),
        (Fault::InexactRedo, REDO),
        (Fault::UndoKeepsTheStep, UNDO),
        (Fault::UndoShowsAnother, UNDO),
        (Fault::RedoAddsNoStep, REDO),
        (Fault::UndoPanics, commands::PANIC),
        (Fault::RedoPanics, commands::PANIC),
        (Fault::SecondTurnFails, FAILED),
        (Fault::TurnAddsTwoSteps, ONE_STEP),
        (Fault::TurnAddsARedo, ONE_STEP),
        (Fault::TurnStepIsWrong, UNDO),
        (Fault::SecondTurnEndsTheSteps, ONE_STEP),
        (Fault::ChangeBeforeTheCheck, FAILED),
        (Fault::RepeatChangesAndFails, FAILED),
        (Fault::RepeatFailsElsewhere, FAILED),
        (Fault::NoChangeClearsTheSelection, ONE_STEP),
        (Fault::RefusalClearsTheSelection, OUT_OF_RANGE),
        (Fault::WrongTypeIsADefault, WRONG_TYPE),
        (Fault::FractionIsRounded, FRACTION),
        (Fault::RangeIsNotChecked, OUT_OF_RANGE),
        (Fault::Panic, commands::PANIC),
    ];
    assert_eq!(missed(&faults, commands::check), Vec::<String>::new());
}

#[test]
fn a_call_that_the_command_does_not_take_is_no_base_for_invalid_ones() {
    let found = |fault| rules(&commands::check(&Small(fault), Part::WHOLE));
    assert_eq!(found(Fault::SevenFails), [FAILED, WRONG_TYPE]);
    assert_eq!(found(Fault::SevenPanics), [WRONG_TYPE, commands::PANIC]);
}

#[test]
fn a_command_without_a_document_is_unchecked() {
    let report = commands::check(&Small(Fault::NoDocument), Part::WHOLE);
    assert_eq!(report.calls, 0);
    assert_eq!(report.unchecked.keys().collect::<Vec<_>>(), ["size.named", "size.only", "size.set", "size.turn"]);
}

#[test]
fn parts_of_a_suite_share_the_rows() {
    let shares = |of: usize| {
        let reports = (0..of).map(|index| commands::check(&Small(Fault::None), Part { index, of }));
        reports.map(|report| (report.rows().len(), report.unchecked.len())).collect::<Vec<_>>()
    };
    assert_eq!(shares(2), [(2, 0), (2, 1)]);
    // Four commands leave the last of five parts without one.
    assert_eq!(shares(5), [(1, 0), (1, 1), (1, 0), (1, 0), (0, 0)]);
}

#[test]
#[should_panic(expected = "there is no part 2 of 2")]
fn a_part_after_the_last_one_is_refused() {
    commands::check(&Small(Fault::None), Part { index: 2, of: 2 });
}

#[test]
fn a_known_fault_is_named_once_it_no_longer_fails() {
    const KNOWN: &[Known] = &[Known { rule: OUT_OF_RANGE, rows: &["size.set / size"], cause: "the range is not checked" }];
    let found = |fault| commands::check(&Small(fault), Part { index: 0, of: 2 }).problems(KNOWN);
    assert_eq!(found(Fault::RangeIsNotChecked), Vec::<String>::new());
    assert_eq!(found(Fault::None), [format!("{OUT_OF_RANGE}: size.set / size no longer fails: remove it from the known faults")]);
    // The row is in the other part.
    assert_eq!(commands::check(&Small(Fault::None), Part { index: 1, of: 2 }).problems(KNOWN), Vec::<String>::new());
    assert_eq!(unknown_rows(KNOWN, ["size.set"]), Vec::<String>::new());
    assert_eq!(unknown_rows(KNOWN, ["size.other"]), ["size.set / size"]);
}

#[test]
fn a_known_fault_is_not_named_as_corrected_when_its_check_did_not_run() {
    const LOCKED: &str = "save / locked-folder";
    const OWN: &str = "save / own-file";
    // The row that was not checked, that of a new failure, the row of the known fault, and whether its entry has to go.
    let cases = [
        (Some(LOCKED), None, &[LOCKED], false),
        (Some("save"), None, &[LOCKED], false),
        (Some("save"), None, &["save"], false),
        (Some(LOCKED), None, &[OWN], true),
        (Some(LOCKED), None, &["save"], true),
        (None, Some(OWN), &[OWN], false),
        (None, Some("save"), &[OWN], true),
        (None, None, &[OWN], true),
    ];
    for (unchecked, new, rows, goes) in cases {
        let [row] = rows;
        let mut report = Report::new(["save"]);
        report.unchecked.extend(unchecked.map(|row| (row.to_string(), "a reason".to_string())));
        if let Some(new) = new {
            report.fail(COMPLETE, new, "", "half of it");
        }
        let known = Known { rule: LEFTOVER, rows, cause: "a file stays" };
        let mut wanted: Vec<String> = new.iter().map(|new| format!("{COMPLETE}: {new}: half of it")).collect();
        wanted.extend(goes.then(|| format!("{LEFTOVER}: {row} no longer fails: remove it from the known faults")));
        assert_eq!(report.problems(&[known]), wanted, "{row} with {unchecked:?} unchecked and {new:?} new");
    }
}

/// The rows that `report` has as unchecked, without those of a locked folder, which depend on the user.
fn unchecked(report: &Report) -> Vec<&str> {
    report.unchecked.keys().map(String::as_str).filter(|row| !row.ends_with("locked-folder")).collect()
}

#[test]
fn a_writer_or_a_scene_whose_check_ends_early_is_unchecked() {
    const KNOWN: &[Known] = &[
        Known { rule: OTHERS, rows: &["package / own-file", "save / own-file"], cause: "the file is written in place" },
        Known { rule: TIGHT, rows: &["square"], cause: "the square is measured by its box" },
    ];
    // The rule and the row of each problem.
    let start = |line: &String| line.splitn(3, ": ").take(2).collect::<Vec<_>>().join(": ");
    let named = |report: &Report| report.problems(KNOWN).iter().map(start).collect::<Vec<_>>();
    for (fault, rule) in [(Fault::WritesNothing, WRITES), (Fault::EachWritePanics, writers::PANIC)] {
        let report = writers::check(&Small(fault), Part::WHOLE);
        assert_eq!(unchecked(&report), ["package", "save"], "{fault:?}");
        assert_eq!(named(&report), [format!("{rule}: save"), format!("{rule}: package")], "{fault:?}");
    }
    for (fault, rule) in [(Fault::PaintsNothing, SCENE), (Fault::Panic, painting::PANIC)] {
        let report = painting::check(&Small(fault), Part::WHOLE);
        assert_eq!(unchecked(&report), ["square"], "{fault:?}");
        assert_eq!(named(&report), [format!("{rule}: square")], "{fault:?}");
    }
}

#[test]
fn a_write_that_cannot_be_stopped_is_unchecked_at_each_step() {
    const KNOWN: &[Known] = &[Known { rule: LEFTOVER, rows: &["save / canceled-at-1"], cause: "a canceled write leaves its file" }];
    let report = writers::check(&Small(Fault::CannotBeStopped), Part::WHOLE);
    assert_eq!(report.problems(KNOWN), Vec::<String>::new());
    let stops = || std::iter::once("canceled".to_string()).chain(FAILURES.iter().map(|kind| format!("failure-{kind:?}")));
    let first: Vec<&str> = unchecked(&report).into_iter().filter_map(|row| row.strip_suffix("-at-0")).collect();
    let mut wanted: Vec<String> = ["package", "save"].iter().flat_map(|writer| stops().map(move |stop| format!("{writer} / {stop}"))).collect();
    wanted.sort_unstable();
    assert_eq!(first, wanted);
}

#[test]
fn a_scene_is_not_taken_for_another_whose_name_starts_with_its_name() {
    const KNOWN: &[Known] = &[Known { rule: TIGHT, rows: &["square in a symbol"], cause: "the symbol is measured by its box" }];
    assert_eq!(painting::check(&Small(Fault::None), Part::WHOLE).problems(KNOWN), Vec::<String>::new());
    assert_eq!(unknown_rows(KNOWN, ["square"]), ["square in a symbol"]);
}

#[test]
fn a_scene_with_a_detail_in_its_name_is_a_row_of_its_own() {
    const KNOWN: &[Known] = &[Known { rule: TIGHT, rows: &["square / clipped"], cause: "the clip is not measured" }];
    let gone = [format!("{TIGHT}: square / clipped no longer fails: remove it from the known faults")];
    // The row that was not checked, and the number of problems.
    for (unchecked, count) in [("square", 1), ("square / clipped", 0)] {
        let mut report = Report::new(["square", "square / clipped"]);
        report.unchecked.insert(unchecked.to_string(), "a reason".to_string());
        assert_eq!(report.problems(KNOWN), gone[..count], "{unchecked} is unchecked");
    }
    // Only the part with the scene tells that its fault is gone.
    for (index, count) in [(0, 0), (1, 1)] {
        let report = painting::check(&Small(Fault::SecondScene), Part { index, of: 2 });
        assert_eq!(report.rows().len(), 1, "part {index} has one scene");
        assert_eq!(report.problems(KNOWN), gone[..count], "part {index}");
    }
}

/// What the app writes: a head and many bytes.
fn content(s: &Session) -> Vec<u8> {
    let mut bytes = format!("SIZES {:?}", s.sizes).into_bytes();
    bytes.resize(1000, b'.');
    bytes
}

impl WritesFiles for Small {
    type Saved = Session;

    fn writers(&self) -> Vec<Writer> {
        let file = if self.0 == Fault::FileInAFolder { "data/art.sizes" } else { "art.sizes" };
        vec![Writer { name: "save".into(), file: Some(file.into()) }, Writer { name: "package".into(), file: None }]
    }

    fn failures(&self) -> Vec<String> {
        FAILURES.iter().map(|kind| format!("{kind:?}")).collect()
    }

    fn saved(&self, own: &Path, beside: &Path, _writer: &Writer) -> Session {
        let mut s = self.open("three sizes");
        s.beside = beside.to_path_buf();
        let bytes = content(&s);
        fs::write(own, &bytes).expect("the document's file");
        s.own = Some((own.to_path_buf(), bytes));
        s.sizes = vec![7, 7, 7];
        s
    }

    fn write(&self, s: &mut Session, writer: &Writer, to: &Path) -> Result<(), String> {
        match self.write_stopped(s, writer, to, Stop::Canceled(usize::MAX)) {
            Stopped::Here(result) => result,
            Stopped::Before => Ok(()),
        }
    }

    fn write_stopped(&self, s: &mut Session, writer: &Writer, to: &Path, stop: Stop) -> Stopped {
        if self.0 == Fault::CannotBeStopped && stop != Stop::Canceled(usize::MAX) {
            return Stopped::Before;
        }
        let files = self.files(s, writer, to);
        let written = match self.0 {
            Fault::InTurn => files.chunks(1).enumerate().try_for_each(|(done, file)| self.written(s, file, after(stop, done))),
            _ => self.written(s, &files, stop),
        };
        let written = written.map_err(|e| e.to_string());
        // A write has the steps 0 and 1, and can fail at each of its files.
        let comes = matches!(stop, Stop::Canceled(0..=1)) || (0..files.len()).any(|number| failure(stop, number).is_some());
        if written.is_ok() && !comes { Stopped::Before } else { Stopped::Here(written) }
    }
}

/// The failures that the app can cause while it writes the content of a file. No write comes to the second one.
const FAILURES: [io::ErrorKind; 5] =
    [io::ErrorKind::StorageFull, io::ErrorKind::Unsupported, io::ErrorKind::PermissionDenied, io::ErrorKind::TimedOut, io::ErrorKind::Interrupted];

/// The failure that `stop` causes at the file `number` of a write, counted from 0.
fn failure(stop: Stop, number: usize) -> Option<io::ErrorKind> {
    match stop {
        Stop::Failure { kind, at } if at == number => Some(FAILURES[kind]).filter(|kind| *kind != FAILURES[1]),
        _ => None,
    }
}

/// `stop` for the rest of a write of which `done` files are written.
fn after(stop: Stop, done: usize) -> Stop {
    match stop {
        Stop::Failure { kind, at } => Stop::Failure { kind, at: at.wrapping_sub(done) },
        Stop::Canceled(_) => stop,
    }
}

/// The files of a write, with their content.
type Files = [(PathBuf, Vec<u8>)];

/// The name that a file has until it is whole.
fn part(file: &Path) -> PathBuf {
    file.with_extension("part")
}

impl Small {
    /// Changes the steps of a document that the turn of `before` changed, `again` when it was turned already.
    fn turn_steps(&self, s: &mut Session, before: Vec<i64>, again: bool) {
        let added = match self.0 {
            Fault::TurnAddsAStep => vec![before],
            Fault::TurnAddsTwoSteps => vec![before.clone(), before],
            Fault::TurnStepIsWrong => vec![s.sizes.clone()],
            Fault::SecondTurnEndsTheSteps if again => return s.undo.clear(),
            Fault::SecondTurnEndsTheSteps => vec![before],
            Fault::TurnAddsARedo => return s.redo.push(before),
            Fault::TurnEndsRedo => vec![],
            _ => return,
        };
        s.undo.extend(added);
        s.redo.clear();
    }

    /// Whether a size of 7 never works.
    fn seven(&self) -> bool {
        matches!(self.0, Fault::SevenFails | Fault::SevenPanics)
    }

    /// How many dots in a diagonal row, five pixels apart, are in the whole picture and in its parts, for an app that
    /// paints them in place of the square.
    fn dots(&self) -> Option<(i32, i32)> {
        match self.0 {
            Fault::DotsMissingInParts => Some((8, 2)),
            Fault::FewDotsMissingInParts => Some((3, 0)),
            _ => None,
        }
    }

    /// What `writer` writes. A package has a short list of names, and a folder with the colors and the sizes.
    fn files(&self, s: &Session, writer: &Writer, to: &Path) -> Vec<(PathBuf, Vec<u8>)> {
        if writer.file.is_some() {
            let file = if self.0 == Fault::FolderForTheFile { to.join("payload") } else { to.to_path_buf() };
            return vec![(file, content(s))];
        }
        let to: &Path = if self.0 == Fault::PackageBeside { &s.beside } else { to };
        let names = (to.join("names.txt"), b"one, two, three".to_vec());
        let colors = |name: &str| (to.join("data").join(name), b"red, green".to_vec());
        let sizes = |name: &str| (to.join("data").join(name), content(s));
        let (first, second) = (colors("colors.txt"), sizes("sizes.txt"));
        let taken = first.0.exists();
        match self.0 {
            Fault::OldFileStays if taken => vec![names, second],
            Fault::FileIsMissing if taken => vec![names, colors("colors 2.txt"), colors("colors 3.txt")],
            Fault::FileTwice if taken => vec![names, colors("colors 2.txt"), colors("colors 3.txt"), second],
            Fault::ShortFileIsEmpty if taken => vec![(names.0, vec![]), first, second],
            Fault::OtherNames if taken => vec![names, colors("colors 2.txt"), sizes("sizes 2.txt")],
            _ => vec![names, first, second],
        }
    }

    /// Writes all of `files` or none.
    fn written(&self, s: &Session, files: &Files, stop: Stop) -> io::Result<()> {
        assert!(self.0 != Fault::Panic || files.iter().all(|(to, _)| !to.exists()), "a fault");
        assert!(self.0 != Fault::EachWritePanics, "a fault");
        if self.0 == Fault::WritesNothing {
            return Ok(());
        }
        let (own, was) = s.own.as_ref().expect("a saved document");
        let now = fs::read(own)?;
        let changed = now != *was && files.iter().any(|(to, _)| fs::read(to).is_ok_and(|there| there == now));
        if changed && self.0 != Fault::NotCompared {
            return Err(io::Error::other("another program changed the file"));
        }
        if stop == Stop::Canceled(0) || files.iter().any(|(to, _)| to.is_dir()) {
            return Err(io::Error::other("canceled, or the name is that of a folder"));
        }
        if let (Fault::InPlace, [(to, bytes)]) = (self.0, files) {
            return fs::write(to, bytes);
        }
        let placed = self.placed(files, stop);
        if placed.is_err() && self.0 != Fault::TemporaryFileStays {
            let stay = match stop {
                Stop::Failure { at, .. } if self.0 == Fault::EarlierFilesStay => at,
                _ => 0,
            };
            files.iter().skip(stay).map(|(to, _)| part(to)).filter(|file| file.exists()).try_for_each(fs::remove_file)?;
        }
        placed?;
        match (self.0, files) {
            (Fault::HiddenFileStays, [(to, _), ..]) => fs::write(to.with_file_name(".half.txt"), b"half"),
            (Fault::PartFileStays, [(to, _), ..]) => fs::write(part(to), b"half"),
            (Fault::CopyBeside, _) => fs::write(s.beside.join("copy.sizes"), content(s)),
            (Fault::OwnFileRewritten, [_]) => fs::write(own, content(s)),
            _ => Ok(()),
        }
    }

    /// Writes each file under another name, and renames them once all are whole.
    fn placed(&self, files: &Files, stop: Stop) -> io::Result<()> {
        for (number, (to, bytes)) in files.iter().enumerate() {
            fs::create_dir_all(to.parent().expect("a folder"))?;
            let failure = failure(stop, number);
            let half = match self.0 {
                Fault::HalfFile => to.is_file(),
                Fault::HalfWhenDoneBefore => matches!(stop, Stop::Canceled(2..usize::MAX)),
                _ => failure.is_some(),
            };
            let end = if half { bytes.len() / 2 } else { bytes.len() };
            if self.0 == Fault::OldFileRemoved && to.is_file() {
                fs::remove_file(to)?;
            }
            fs::write(part(to), &bytes[..end])?;
            if let Some(kind) = failure.filter(|kind| self.0 != Fault::InterruptedIsDone || *kind != io::ErrorKind::Interrupted) {
                return Err(kind.into());
            }
        }
        if stop == Stop::Canceled(1) {
            return Err(io::Error::other("canceled"));
        }
        files.iter().try_for_each(|(to, _)| fs::rename(part(to), to))
    }
}

#[test]
fn a_sound_app_breaks_no_rule_on_writers() {
    for sound in [Fault::None, Fault::OtherNames] {
        let report = writers::check(&Small(sound), Part::WHOLE);
        assert_eq!(report.problems(&[]), Vec::<String>::new(), "{sound:?}");
        assert_eq!(report.rows().iter().collect::<Vec<_>>(), ["package", "save"]);
        // For a user who can write in a locked folder, and for no other one.
        let locked = ["package / file-in-locked-folder", "package / locked-folder", "save / file-in-locked-folder", "save / locked-folder"];
        let unchecked: Vec<&String> = report.unchecked.keys().collect();
        assert!(unchecked.is_empty() || unchecked == locked, "{unchecked:?}");
    }
}

#[test]
fn each_fault_of_a_writer_breaks_its_rule() {
    let faults = [
        (Fault::InPlace, OTHERS),
        (Fault::HalfFile, COMPLETE),
        (Fault::HalfWhenDoneBefore, COMPLETE),
        (Fault::InterruptedIsDone, COMPLETE),
        (Fault::TemporaryFileStays, LEFTOVER),
        (Fault::EarlierFilesStay, LEFTOVER),
        (Fault::HiddenFileStays, LEFTOVER),
        (Fault::PartFileStays, LEFTOVER),
        (Fault::CopyBeside, LEFTOVER),
        (Fault::NotCompared, FOREIGN),
        (Fault::OldFileRemoved, REFUSED),
        (Fault::WritesNothing, WRITES),
        (Fault::FileInAFolder, WRITES),
        (Fault::FolderForTheFile, WRITES),
        (Fault::OwnFileRewritten, OTHERS),
        (Fault::OldFileStays, COMPLETE),
        (Fault::FileIsMissing, COMPLETE),
        (Fault::FileTwice, LEFTOVER),
        (Fault::ShortFileIsEmpty, COMPLETE),
        (Fault::InTurn, LEFTOVER),
        (Fault::Panic, writers::PANIC),
        (Fault::EachWritePanics, writers::PANIC),
    ];
    assert_eq!(missed(&faults, writers::check), Vec::<String>::new());
}

#[test]
fn each_writer_is_tried_with_every_failure_at_each_of_its_files() {
    let report = writers::check(&Small(Fault::InterruptedIsDone), Part::WHOLE);
    let rows: Vec<&str> = report.failures().iter().map(|f| f.row.as_str()).collect();
    let wanted = [("save", 0), ("package", 0), ("package", 1), ("package", 2)];
    assert_eq!(rows, wanted.map(|(writer, file)| format!("{writer} / failure-Interrupted-at-{file}")));
}

#[test]
fn a_package_in_another_folder_than_its_own_is_none() {
    let report = writers::check(&Small(Fault::PackageBeside), Part::WHOLE);
    assert_eq!(rules(&report), [LEFTOVER, WRITES]);
    assert!(report.failures().iter().all(|f| f.row == "package"), "{:?}", report.failures());
}

#[test]
fn the_folder_of_a_file_is_the_one_that_is_locked() {
    let report = writers::check(&Small(Fault::InTurn), Part::WHOLE);
    for row in ["package / locked-folder", "package / file-in-locked-folder"] {
        // The names are written beside the folder in which the sizes cannot be made.
        let found = report.failures().iter().any(|f| f.rule == LEFTOVER && f.row == row);
        assert!(found || report.unchecked.contains_key(row), "{row} is not in {:?}", report.failures());
    }
}

#[test]
fn a_part_of_a_short_file_is_not_the_whole_one() {
    let (app, whole) = (Small(Fault::None), b"one, two, three");
    let complete = |written: &[u8]| app.is_complete(&app.writers()[0], whole, written);
    let parts: Vec<usize> = (0..=whole.len()).filter(|end| complete(&whole[..*end])).collect();
    assert!(parts.iter().all(|end| *end > whole.len() / 2) && complete(whole), "{parts:?}");
}

impl Paints for Small {
    type Scene = ();

    fn scenes(&self) -> Vec<String> {
        let second = (self.0 == Fault::SecondScene).then(|| "square / clipped".to_string());
        std::iter::once("square".to_string()).chain(second).collect()
    }

    fn scene(&self, _: &str) {}

    fn canvas(&self) -> Area {
        Area::new(-10.0, -10.0, 50.0, 40.0)
    }

    fn bounds(&self, (): &()) -> Option<Area> {
        if let Some((dots, _)) = self.dots() {
            let side = f64::from(5 * dots - 4);
            return Some(Area::new(0.0, 0.0, side, side));
        }
        let past = match self.0 {
            Fault::Hidden | Fault::HiddenOnlyInTheWhole => return None,
            Fault::FaintDotMissingInParts | Fault::FaintDotRoundedInParts => return Some(Area::new(3.0, 3.0, 4.0, 4.0)),
            Fault::PaintOutside => -3.0,
            Fault::LargeBounds | Fault::LargeClip => 9.0,
            _ => 1.0,
        };
        Some(Area::new(0.0, 0.0, 20.0 + past, 20.0 + past))
    }

    fn paint(&self, (): &(), area: Area) -> Picture {
        assert!(self.0 != Fault::Panic, "a fault");
        let side = |from: f64, to: f64| (from as i32..to as i32).collect::<Vec<_>>();
        let (columns, rows) = (side(area.x0, area.x1), side(area.y0, area.y1));
        let whole = columns.len() == 60;
        let shade = if self.0 == Fault::PartsDiffer && !whole { 100 } else { 200 };
        let dot = matches!(self.0, Fault::FaintDotMissingInParts | Fault::FaintDotRoundedInParts);
        let blank = dot || matches!(self.0, Fault::PaintsNothing | Fault::Hidden | Fault::HiddenOnlyInTheWhole);
        // The alpha of one pixel of hidden art, or of the faint dot.
        let faint = match self.0 {
            Fault::Hidden => 8 - u8::from(whole),
            Fault::FaintDotRoundedInParts => 7 + u8::from(whole),
            Fault::HiddenOnlyInTheWhole if !whole => 16,
            Fault::FaintDotMissingInParts if whole => 16,
            _ => 0,
        };
        let paints = |x: i32, y: i32| match self.dots() {
            Some((all, in_parts)) => x == y && x % 5 == 0 && (0..5 * if whole { all } else { in_parts }).contains(&x),
            None => !blank && (0..20).contains(&x) && (0..20).contains(&y),
        };
        let pixel = |x, y| match (x, y) {
            (3, 3) if blank => [0, 0, 0, faint],
            (0 | 19, 0 | 19) if self.0 == Fault::CornersRoundedInParts && !whole => [100, 0, 0, 255],
            _ if paints(x, y) => [shade, 0, 0, 255],
            _ => [0; 4],
        };
        let mut rgba: Vec<u8> = rows.iter().flat_map(|y| columns.iter().flat_map(move |x| pixel(*x, *y))).collect();
        if matches!(self.0, Fault::PartHasARowMore | Fault::PartHasBytesMore) && !whole {
            rgba.extend([200_u8, 0, 0, 255].repeat(columns.len()));
        }
        let height = rows.len() + usize::from(self.0 == Fault::PartHasARowMore && !whole);
        Picture { width: columns.len(), height, rgba }
    }

    fn room(&self, _: &str) -> f64 {
        2.0
    }

    fn frame(&self, _: &str) -> Option<Area> {
        (self.0 == Fault::LargeClip).then(|| Area::new(0.0, 0.0, 29.0, 29.0))
    }
}

#[test]
fn a_sound_app_breaks_no_rule_on_painting() {
    for sound in [Fault::None, Fault::LargeClip, Fault::Hidden, Fault::CornersRoundedInParts, Fault::FaintDotRoundedInParts] {
        let report = painting::check(&Small(sound), Part::WHOLE);
        assert_eq!(report.problems(&[]), Vec::<String>::new(), "{sound:?}");
        assert_eq!(unchecked(&report), Vec::<&str>::new(), "{sound:?}");
        assert_eq!(report.calls, 1);
    }
}

#[test]
fn each_fault_of_a_scene_breaks_its_rule() {
    let faults = [
        (Fault::PaintOutside, INSIDE),
        (Fault::LargeBounds, TIGHT),
        (Fault::PartsDiffer, PARTS),
        (Fault::DotsMissingInParts, PARTS),
        (Fault::FewDotsMissingInParts, PARTS),
        (Fault::FaintDotMissingInParts, PARTS),
        (Fault::PartHasARowMore, PARTS),
        (Fault::PartHasBytesMore, PARTS),
        (Fault::HiddenOnlyInTheWhole, PARTS),
        (Fault::PaintsNothing, SCENE),
        (Fault::Panic, painting::PANIC),
    ];
    assert_eq!(missed(&faults, painting::check), Vec::<String>::new());
}

#[test]
fn the_message_names_the_row_the_input_and_the_difference() {
    let report = commands::check(&Small(Fault::RangeIsNotChecked), Part::WHOLE);
    let given = json!({"size": 15});
    let wanted = format!("{OUT_OF_RANGE}: size.set / size {given} in `three sizes`: the command takes it");
    assert!(report.failures().iter().any(|f| f.input.starts_with(&given.to_string())), "{:?}", report.failures());
    assert_eq!(report.problems(&[]).len(), 1, "one line for a rule and a row");
    assert!(
        report.failures().iter().any(|f| format!("{}: {} {}: {}", f.rule, f.row, f.input, f.what) == wanted),
        "{wanted} is not in {:?}",
        report.failures()
    );
    // Only the second of two equal calls fails, and the message says so.
    let report = commands::check(&Small(Fault::SecondChangeAddsNoStep), Part::WHOLE);
    let starts: Vec<&str> = report.failures().iter().filter_map(|f| f.what.split(": ").next()).collect();
    assert_eq!(starts, ["the second time"]);
}
