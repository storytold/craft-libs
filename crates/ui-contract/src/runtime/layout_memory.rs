//! Layout memory: sizes one pass measures and the next pass places by, the one discard pass a change asks for, what
//! this pass's measuring runs found, and the measurements bodies keep across passes.
//!
//! A body's measuring run leaves a transcript: every value it hands forward (a record by id, a measure or a text the
//! content beside the body shows, a contribution to an aggregator open around it, the transcripts of the bodies nested
//! in it, in order) and every measure call each
//! component in it got. A later pass whose inputs are the body's key takes the transcript instead of running the
//! content: its records serve this pass and its contributions are made again. The real run then asks each component
//! the calls the transcript holds, at the measuring run's own proposal and room, and compares; a component added,
//! removed or answering differently drops the kept transcript of the body it is in and asks for the frame's discard
//! pass, so a change shows in its frame. The bodies further out (up to a boundary) keep theirs with the changed body as
//! a hole: it measures in its own run, and a size other than the one their transcript holds drops theirs too.
//!
//! A measuring run can run as a draft (`draft`): its caller sees its result before it hands anything forward for good,
//! and a draft taken back leaves the pass as it found it.

use crate::runtime::egui::{memory::FastHasher, sizing};
use crate::runtime::frame::{self, PerViewport};
use crate::runtime::inputs::Input;
use crate::runtime::reads::BindKey;
use craft_behavior::layout_memory::{REPEAT_CHANGE_WINDOW, SizeTween, measure_tolerance, measured_change_asks_for_discard, repeat_change_asks};
use craft_behavior::{Axis, Proposal};
use egui::{Context, Id, IdMap, IdSet, Vec2};
use smallvec::SmallVec;
use std::any::{Any, TypeId};
use std::cell::Cell;
use std::collections::HashSet;
use std::hash::BuildHasherDefault;
use std::sync::{Arc, Mutex};

/// What an entry holds.
#[derive(Clone, Copy, Debug)]
enum Value {
    Size(Vec2),
    #[cfg_attr(not(feature = "testing"), expect(dead_code, reason = "size tweens are used by the body step"))]
    Tween(SizeTween),
}

impl Value {
    fn at(self, now: f64) -> Vec2 {
        match self {
            Value::Size(size) => size,
            Value::Tween(tween) => tween.at(now),
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Entry {
    value: Option<Value>,
    /// The pass that read the entry for a placement, and what it read.
    used: Option<(u64, Option<Vec2>)>,
    /// The frame the size last changed in.
    changed: Option<u64>,
    /// The last frame that read or wrote the entry.
    touched: u64,
}

/// What a measuring run found for a container (under its id) or one of its regions (under `sub(id, "header")`,
/// `"footer"`, `"end"` and `"controls"`): the room the container was offered and what the region took. Valid only in the egui pass
/// that recorded it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Measured {
    pub room: Vec2,
    pub took: Vec2,
    /// The other inputs the measure read, as a fingerprint: the shared column widths its rows were given (0 for none).
    /// [`emit_record`] sets it.
    pub inputs: u64,
    /// Whether the measure laid the body out across its room (`MeasureKey::wide`) rather than at its content. A held
    /// container measures content-sized in its column's first sweep and across the column in the second, in rooms that
    /// can differ by less than the tolerance: the two are different measures.
    pub wide: bool,
    /// Whether a leaf in the container showed less than its whole content in this room. A cut line ends where its last
    /// whole character does, so the container can take less than a room that bounded it.
    pub cut: bool,
}

impl Measured {
    pub(crate) fn new(room: Vec2, took: Vec2) -> Measured {
        Measured { room, took, inputs: 0, wide: false, cut: false }
    }

    /// Whether this record serves a run offered `now` along one axis, where it was offered `was` and what it measures
    /// took `took`: the rooms are equal (within `tolerance`), or the axis is not `given`, the old room did not bound
    /// what it took and it fits the room now. The one reuse rule for every record of this pass.
    pub(crate) fn serves(now: f32, was: f32, given: bool, took: f32, tolerance: f32) -> bool {
        now == was || (now - was).abs() <= tolerance || (!given && took < was - tolerance && took <= now + tolerance)
    }
}

/// A value a measuring run hands to an aggregator open around it (a column group, a label scope). `apply` finds its
/// target among the aggregators open now and does nothing when that one is not open: an aggregator inside the body
/// closed inside the run, and the body's transcript holds its result as a record.
pub(crate) trait Contribution: Send + Sync {
    fn apply(&self, ctx: &Context);

    /// What the contribution reports: its target and kind by id, and its value. A real run's contributions are
    /// compared with the transcript's by these. `None` for a report only a measuring run makes.
    fn report(&self) -> Option<(Id, f32)>;

    /// What takes the contribution back, read before it is made: a [`draft`] that is taken back runs it.
    fn undo(&self, ctx: &Context) -> TakeBack;

    /// What [`contribute_again`] makes in place of this contribution: `None` unless it goes to the label scope of
    /// `container`. `awaits_min`: no control of the scope had reported its narrowest width when the repeat began. The
    /// result has no [`report`](Self::report): the transcript of the body this one was made in holds it.
    fn again(&self, _container: Id, _awaits_min: bool) -> Option<Arc<dyn Contribution>> {
        None
    }
}

/// Restores what a contribution changed in its aggregator ([`Contribution::undo`]).
pub(crate) type TakeBack = Box<dyn FnOnce(&Context) + Send + Sync>;

/// What a record holds: a measure, or a text the run found that content outside the body shows (the value text a
/// viewer shows beside a story). A text is an output of the measuring run as much as its size, so it serves exactly
/// when the run's measure does.
#[derive(Clone, Debug, PartialEq)]
enum Recorded {
    Measured(Measured),
    /// The width a row's shrink step gave a unit, as a measure, and whether it narrowed the unit or dropped it.
    Shrink(Measured, ShrinkGiven),
    Text(Option<Arc<str>>),
    /// A width a run measured that a step outside the run sizes by (`emit_width`).
    Width(f32),
}

/// One thing a measuring run handed forward, in the order it did.
enum Item {
    Record(Id, Recorded),
    Contribute(Arc<dyn Contribution>),
    Body(Id, Arc<Transcript>),
}

impl Item {
    /// What a contribution it holds reports (`Contribution::report`).
    fn report(&self) -> Option<(Id, f32)> {
        match self {
            Item::Contribute(contribution) => contribution.report(),
            Item::Record(..) | Item::Body(..) => None,
        }
    }
}

/// The inputs outside a measure that it read (`read_input`), by key: the widest value of each.
pub(crate) type Inputs = IdMap<f32>;

/// A leaf's `Proposal::Min` answer that a body keeps apart from its components' entries (`note_least`), and the
/// inputs besides the room that call read.
type Least = (Vec2, Inputs);

/// A kept answer a real run asks again: the inputs it read are what `read_input` gives while it runs.
enum Replay {
    /// The call at the index of the component's calls in the transcript.
    Call(Arc<Transcript>, Id, usize),
    /// The least the transcript holds for a leaf behind a memoized view's boundary (`note_least`).
    Least(Arc<Transcript>, Id),
}

impl Replay {
    fn read(&self, key: &Id) -> Option<f32> {
        match self {
            Self::Call(transcript, id, at) => transcript.leaves.get(id)?.calls.get(*at)?.inputs.get(key).copied(),
            Self::Least(transcript, id) => transcript.least.get(id)?.1.get(key).copied(),
        }
    }
}

/// One measure call a component got, the inputs besides its room it read, and its answer.
#[derive(Clone)]
pub(crate) struct Call {
    pub proposal: Proposal,
    pub room: Option<f32>,
    pub inputs: Inputs,
    pub took: Vec2,
}

/// What the components of a body's content got from its measuring run: each measure call, and whether it filled the
/// body's main axis (`Some(axis)`).
#[derive(Clone, Default)]
struct Leaf {
    fill: Option<Axis>,
    calls: Vec<Call>,
}

/// What a body's measuring run found.
struct Transcript {
    /// The inputs the run measured under.
    key: Box<dyn Any + Send + Sync>,
    /// Where the body was placed among `key` (its room, and whether it was given the room or sized to its content): a
    /// later measure in another placement reports other widths to the aggregators around by design.
    placement: Box<dyn Any + Send + Sync>,
    items: Vec<Item>,
    leaves: IdMap<Leaf>,
    /// The `Proposal::Min` answers of the leaves that measured inside a memoized view in the body (`note_least`).
    least: IdMap<Least>,
    /// What the run read beyond its inputs `key`, the bodies nested in it included.
    read: Read,
    /// What the real run of the pass that measured found for the body's regions and its rows that run lazily: the
    /// backstop for content that allocates without a component.
    real: Mutex<Option<IdMap<Vec2>>>,
}

/// The bindings, inherited geometry and framework inputs a measuring run read, behind boundaries too.
#[derive(Default)]
struct Read {
    bindings: HashSet<BindKey, BuildHasherDefault<FastHasher>>,
    app_values: AppValueReads,
    sensed: bool,
}

impl Read {
    /// Takes in what the nested transcripts among `items` read: a nested body that served from its own transcript
    /// read nothing in this run.
    fn with_nested(mut self, items: &[Item]) -> Read {
        for item in items {
            if let Item::Body(_, nested) = item {
                self.bindings.extend(nested.read.bindings.iter().copied());
                extend_app_value_reads(&mut self.app_values, &nested.read.app_values);
                self.sensed |= nested.read.sensed;
            }
        }
        self
    }

    /// Whether a rerun that shows the bindings `edited` anew may take the transcript: the run read no framework input,
    /// which a rerun can show otherwise (a press edge enters only a frame's first pass), and no binding an edit in
    /// `edited` reaches.
    fn unchanged_by(&self, edited: &[BindKey]) -> bool {
        !self.sensed && !self.bindings.iter().any(|read| edited.iter().any(|edit| edit.reaches(*read)))
    }
}

/// A record of this pass's runs.
#[derive(Clone)]
struct Found {
    /// The cumulative pass number that recorded it.
    pass: u64,
    recorded: Recorded,
    /// The body whose kept transcript gave it, rather than a run of this pass.
    kept: Option<Id>,
}

/// What a body's last measuring run found, kept for later passes.
struct Kept {
    transcript: Arc<Transcript>,
    /// Other inputs the transcript's records served in the pass that measured (`kept_also_under`).
    aliases: Vec<Box<dyn Any + Send + Sync>>,
    /// False once a real run found the content changed.
    valid: bool,
    /// The nested bodies whose content changed since the transcript was kept, or changes still (their own kept
    /// transcript moved in this frame or the last). The transcript still serves, but these bodies measure in their own
    /// runs, and a run that finds them taking other sizes than the transcript holds drops it.
    holes: IdSet,
    /// The frame a real run found a nested body changed: the transcript does not serve in that frame's discard pass,
    /// where nothing is left to show a hole that measured another size.
    opened: Option<u64>,
    /// By hole, a transcript of the nested body that compared the same as what this transcript holds for it.
    verified: Vec<(Id, Arc<Transcript>)>,
    /// The last frame a real run found the content changed under the same inputs: content that changes measures
    /// again in that frame and the next.
    moved: Option<u64>,
    touched: u64,
}

impl Kept {
    /// Whether the transcript was kept under the inputs `key`, or serves them too (`aliases`).
    fn under<K: PartialEq + 'static>(&self, key: &K) -> bool {
        self.transcript.key.downcast_ref::<K>() == Some(key) || self.aliases.iter().any(|alias| alias.downcast_ref::<K>() == Some(key))
    }
}

/// A measuring run whose hand-forwards can be taken back ([`draft`]), and what restores the pass to how it was before it.
struct Draft {
    /// How many entries `measuring` had open when the draft began: the ones below are outside it.
    floor: usize,
    /// The innermost transcript outside the draft, by its place in `measuring`, and how many items it held then.
    items: Option<(usize, usize)>,
    /// How many hand-forwards (`handing`) and leasts (`handing_least`) the innermost memoized view's sizing run
    /// open around the draft held when it began.
    handing: Option<(usize, usize)>,
    /// What the run changed, in order; taken back in reverse.
    undo: Vec<Undo>,
}

/// One change a draft made outside itself, with what was there before.
enum Undo {
    /// The record under the id, before the draft's emit replaced it.
    Record(Id, Option<Found>),
    /// What a recalled record stands for (`recall_handed`), before the draft's emit took its place.
    #[cfg(feature = "testing")]
    Recalled(Id, Option<Found>),
    /// The body's kept and served transcripts, before the draft's run of the body replaced them.
    Kept(Id, Option<Kept>, Option<Arc<Transcript>>),
    /// The draft added an alias to the body's kept transcript.
    Alias(Id),
    /// A component's entry in the transcript open at the place, before the draft added to it.
    Leaf(usize, Id, Option<Leaf>),
    /// A leaf's least in the body open at the place, before the draft noted it (`note_least`).
    Least(usize, Id, Option<Least>),
    /// An input the entry open at the place read, before the draft read it.
    Input(usize, Id, Option<f32>),
    Contribution(TakeBack),
    /// What restores a write the draft made to a store outside layout memory (`note_undo`).
    Store(TakeBack),
    /// A run of a hole (`Kept::holes`), or of a body with its last measure, the draft made: checked when the outermost
    /// draft is kept (`check_hole`).
    Hole(Id, Arc<Transcript>, Option<Arc<Transcript>>),
    /// The hole a transcript the draft took served around, before the draft opened it, and whether opening it
    /// displaced another transcript's unchecked hole (`Entries::displaced`).
    HoleOpen(Id, Option<Hole>, bool),
}

impl Scope {
    fn boundary() -> Scope {
        Scope { body: None, boundary: true, served: None, fresh: None, visited: IdSet::default(), fills: IdSet::default(), reported: Vec::new() }
    }
}

/// What a measuring run has open: a body's transcript, content whose emits no enclosing transcript takes, a probe, or
/// a component's measure call.
enum Open {
    /// `inputs`: what the body's content read outside the body.
    Body {
        id: Id,
        items: Vec<Item>,
        leaves: IdMap<Leaf>,
        /// The `Proposal::Min` answers of the leaves that measured behind a boundary inside the body (`note_least`).
        least: IdMap<Least>,
        inputs: Inputs,
        /// What the content read beyond the body's inputs.
        read: Read,
    },
    Boundary,
    /// A run that asks a question of content and reads nothing the pass found outside it (`probing`).
    Probe,
    /// `inputs`: what the measure read outside its own room.
    Call {
        inputs: Inputs,
    },
}

/// A content scope of the real run.
struct Scope {
    body: Option<Id>,
    /// Whether a change found inside stops here: a collection's rows, a layer's content.
    boundary: bool,
    /// The transcript the body's records came from in this pass (checked against), or the one its measuring run of
    /// this pass left (whose `real` this run fills).
    served: Option<Arc<Transcript>>,
    fresh: Option<Arc<Transcript>>,
    visited: IdSet,
    fills: IdSet,
    /// What the real run contributed in this scope.
    reported: Vec<(Id, f32)>,
}

/// The size the last block of a kind recorded (`note_typical`): what a pass reads, and what this pass's real runs
/// recorded for the passes after it.
#[derive(Clone, Copy, Debug, Default)]
struct Typical {
    now: Option<Vec2>,
    next: Option<Vec2>,
    /// The last frame that recorded it.
    touched: u64,
}

/// A text or width a kept transcript gave the pass, handed forward again by a run of the pass: the runs that hand it
/// forward may run more than once (a row's first sweep, then its sweep at the settled widths), so the last one counts.
struct HandedAgain {
    kept: Recorded,
    /// The bodies whose kept transcripts a change drops: the one that gave it and those the run was inside.
    bodies: Vec<Id>,
}

/// A nested body a kept transcript served around in this pass (`Kept::holes`).
#[derive(Clone)]
struct Hole {
    /// The body whose transcript served.
    from: Id,
    /// What that transcript holds for the nested body.
    was: Arc<Transcript>,
    /// The transcript holds the nested body more than once (a row measures a unit at its ideal width and at its
    /// share): one run of the body does not show every one.
    several: bool,
    /// A run of the body, or its own kept transcript, was checked against `was` in this pass.
    checked: bool,
}

#[derive(Default)]
pub(crate) struct Entries {
    entries: IdMap<Entry>,
    /// By kind, the size the blocks of that kind recorded last (`typical`).
    typical: IdMap<Typical>,
    measured: IdMap<Found>,
    /// What each record of `recall_handed` replaced, while the run that reads it goes on and has not written its own.
    #[cfg(feature = "testing")]
    recalled: IdMap<Option<Found>>,
    kept: IdMap<Kept>,
    /// The bodies whose records a kept transcript gave in this pass, with that transcript.
    served: IdMap<Arc<Transcript>>,
    measuring: Vec<Open>,
    /// How many open runs require exact inputs for reusing a measurement from this pass (`measuring_afresh`).
    afresh: usize,
    scopes: Vec<Scope>,
    /// What the real runs of each body's content read in a frame (`note_measured_read`, `note_sensed` outside a
    /// measuring run), by body, with the frame: a later pass of that frame checks it as well as the transcript's.
    live: IdMap<(u64, Read)>,
    /// Which kept transcripts the running pass may take (`pass_reuse`), by cumulative pass number and edit serial.
    reuse: Option<((u64, u64), Arc<Reuse>)>,
    /// The kept calls and leasts a real run asks again, innermost last: `read_input` gives what they read.
    replaying: Vec<Replay>,
    /// The drafts open, innermost last.
    drafts: Vec<Draft>,
    /// The texts, widths and contributions handed forward in each memoized view's sizing run open
    /// (`handing_forward`), innermost last.
    handing: Vec<Vec<Handing>>,
    /// The texts and widths a kept transcript gave this pass that a run of the pass handed forward again, by id: the
    /// end hook compares each with the last one handed forward (`settle_handed`).
    handed: IdMap<HandedAgain>,
    /// The leasts noted in each memoized view's sizing run open (`note_least`), innermost last.
    handing_least: Vec<Vec<(Id, Least)>>,
    /// The geometry read in each open memoized view's sizing run, innermost last.
    handing_app_values: Vec<AppValueReads>,
    /// This pass asked for the frame's discard pass; the end hook requests it.
    ask: bool,
    /// How many times a discard pass was asked, so a record open around the asking run notes it (`with`).
    asks: u64,
    /// The frame whose one discard pass the end hook requested.
    asked: Option<u64>,
    /// The holes a kept transcript served around in this pass (`Kept::holes`): by the nested body, the body whose
    /// transcript served and what that transcript holds for the nested body.
    holes: IdMap<Hole>,
    /// The bodies whose unchecked hole another transcript's hole for the same nested body replaced in this pass: no run
    /// is checked against what they hold for it, so they measure again (`end_hook`).
    displaced: Vec<Id>,
    /// By body, what a transcript that served around a hole in this pass holds for the body, when the hole's run took
    /// all of a room narrower than the held one (`HoleRun::Narrowed`): the body's real run checks its components
    /// against it, as against a served transcript (`open_content`).
    verifying: IdMap<Arc<Transcript>>,
    /// The last frame a kept transcript moved (`Kept::moved`): before the frame after it, no body is unsettled.
    last_moved: Option<u64>,
    /// The last time and frame each changed key (a mismatched leaf, else a changed body) was found
    /// changed, for [`Entries::ask_for_change`]. Retained only while recent (`end_hook`), like `entries`.
    change_ask_last: IdMap<(f64, u64)>,
    /// A change this pass was gated (its ask suppressed as a repeat): the end hook still asks egui
    /// for one repaint pass, so the fresh run the dropped transcripts force is shown next frame
    /// instead of whenever something else next schedules a pass.
    gated: bool,
    /// How many changes have gated in this viewport's life: `with` compares it around each access
    /// to note every gated change into the run record open around it (a boolean edge would miss
    /// sibling views gated later in the same pass).
    gated_count: u64,
    /// The current pass's time and frame, set by `with` before every access: the clock and frame
    /// counter `ask_for_change` reads.
    now: f64,
    frame: u64,
}

impl Entries {
    /// Asks for the frame's discard pass.
    fn ask_discard(&mut self) {
        self.ask = true;
        self.asks += 1;
    }

    /// Whether a change found under `key` asks for the discard pass, stamping the key at the current
    /// time and frame either way (as `record` stamps a changed size): the first change and a change
    /// that is no longer a repeat ask ([`repeat_change_asks`]) — past
    /// [`REPEAT_CHANGE_WINDOW`] with a frame without a change under the key since, or after a
    /// nap-sized gap — while a change inside the window or in the next frame does not. Only
    /// changes stamp — a settled frame leaves the last stamp aging, so a one-off change after quiet
    /// asks in its own frame, while content changing every frame keeps re-stamping and stays gated.
    /// A gated change invalidates its transcripts without the discard pass (dropping for a leaf,
    /// hole-keeping for a body); the end hook asks egui for one repaint pass (`gated`), so the
    /// fresh run still shows next frame.
    fn ask_for_change(&mut self, key: Id) -> bool {
        let last = self.change_ask_last.insert(key, (self.now, self.frame));
        repeat_change_asks(last, self.now, self.frame)
    }

    /// Marks the change just found under a key as gated: the pass's `gated` flag for the end hook's
    /// repaint, and the count `with` watches to note the gated change into the open run record.
    fn gate(&mut self) {
        self.gated = true;
        self.gated_count += 1;
    }

    /// Stamps `key` as changed at the current time and frame without asking, so a later change found
    /// under the same key by another path (`changed` for a body whose leaf `mismatch` just found) is
    /// a repeat.
    fn stamp_change(&mut self, key: Id) {
        self.change_ask_last.insert(key, (self.now, self.frame));
    }

    /// Stamps every body the real run is inside under both its container id (the scope's) and its body
    /// id (`sub(body, "body")`, the id a hole at that body is keyed by): the same change is found at
    /// different nesting levels on different frames (a hole's inner body one frame, its outer body the
    /// next), and each level keys its ask on its own id — without the outward stamps each level asks
    /// once in turn. Stopping at boundaries matches `invalidate_changed`'s, including its exception
    /// for a boundary between the finding and `body`. Leaf mismatches stamp the enclosing bodies too
    /// (`mismatch` calls this): a leaf change is a change of every body around it, and the levels above
    /// it must not each ask for the same change on the next frame.
    fn stamp_enclosing(&mut self, body: Option<Id>) {
        let mut inside = match body {
            Some(body) => self.scopes.iter().any(|scope| scope.body == Some(body)),
            None => true,
        };
        let mut bodies: Vec<Id> = Vec::new();
        for scope in self.scopes.iter().rev() {
            if let Some(at) = scope.body {
                bodies.push(at);
                if inside {
                    inside = body.is_some_and(|body| body != at);
                }
            }
            if scope.boundary && !(body.is_some() && inside) {
                break;
            }
        }
        for body in bodies {
            self.stamp_change(body);
            self.stamp_change(crate::runtime::memory::sub(body, "body"));
        }
    }

    /// A real run found the content changed: drops the kept transcripts as [`Entries::invalidate_changed`]
    /// does, and asks for the discard pass unless the same change is a repeat
    /// ([`Entries::ask_for_change`]). A gated change invalidates without the discard pass — dropping
    /// outright when `body` is `None`, hole-keeping when it names the body (so a memoized view inside
    /// re-runs fresh next pass instead of serving its recorded output) — and sets `gated`, so the end
    /// hook asks egui for one repaint pass to show that run. The enclosing bodies are stamped either
    /// way, so the same change found at an outer level next frame is a repeat there too.
    fn changed(&mut self, frame: u64, body: Option<Id>) {
        let key = body.or_else(|| self.scopes.iter().rev().find_map(|scope| scope.body)).unwrap_or(Id::NULL);
        let ask = self.ask_for_change(key);
        if !ask {
            self.gate();
        }
        if let Some(at) = body {
            self.stamp_change(at);
        }
        self.stamp_enclosing(body);
        // A gated body change hole-keeps here as a gated least mismatch does in `mismatch`: dropping
        // would leave a memoized view inside serving its recorded output under the new allocation.
        self.invalidate_changed(frame, body, !ask && body.is_none());
        if ask {
            self.ask_discard();
        }
    }

    /// Drops the kept transcript of `body` (else of the innermost body the real run is inside): each body
    /// further out, up to the first boundary, keeps its transcript with the changed body inside it as a hole
    /// (`Kept::holes`) when the transcript holds that body, and drops it otherwise — unless `drop` (a gated
    /// repeat change with no body), when every body out to the boundary drops outright so the next pass runs fresh
    /// instead of serving around a hole. Asking is the caller's: `changed` gates it by body, `mismatch`
    /// by the leaf that differed.
    fn invalidate_changed(&mut self, frame: u64, body: Option<Id>, drop: bool) {
        log::debug!(target: sizing::RERUN_LOG, "the content of {body:?} changed from its kept transcript");
        self.last_moved = Some(frame);
        let invalidate = |kept: &mut IdMap<Kept>, body: Id| {
            if let Some(kept) = kept.get_mut(&body) {
                kept.valid = false;
                kept.moved = Some(frame);
            }
        };
        if let Some(body) = body {
            invalidate(&mut self.kept, body);
        }
        // The bodies inside `body` the real run is in hold what changed, unknown to `body`'s transcript: they drop
        // theirs. Without `body`, the innermost one is where the change was found.
        let mut inside = match body {
            Some(body) => self.scopes.iter().any(|scope| scope.body == Some(body)),
            None => true,
        };
        // The changed bodies, innermost first.
        let mut path: Vec<Id> = body.into_iter().collect();
        for scope in self.scopes.iter().rev() {
            if let Some(at) = scope.body {
                if inside {
                    invalidate(&mut self.kept, at);
                    inside = body.is_some_and(|body| body != at);
                    // A body inside `body` is not a hole of the bodies outside it: `body` around it changed too.
                    if body.is_none() {
                        path.push(at);
                    }
                } else if drop {
                    invalidate(&mut self.kept, at);
                } else {
                    let held =
                        self.kept.get(&at).filter(|kept| kept.valid).and_then(|kept| path.iter().rev().find(|id| holds(&kept.transcript, **id)));
                    match (held.copied(), self.kept.get_mut(&at)) {
                        (Some(held), Some(kept)) => {
                            kept.holes.insert(held);
                            kept.opened = Some(frame);
                        }
                        _ => invalidate(&mut self.kept, at),
                    }
                    path.push(at);
                }
            }
            // A boundary stops the change at the bodies outside it, but one between the finding and `body` (a row's
            // hosted controls, whose least `check_least` found changed) does not: the bodies around `body` hold it
            // too, and one that kept serving its old transcript of `body` would find the change again in every pass.
            if scope.boundary && !(body.is_some() && inside) {
                break;
            }
        }
    }

    /// `body` and every body the real run is inside, up to the first boundary: the kept transcripts a handed-forward
    /// value that changed drops (`settle_handed`).
    fn open_bodies(&self, body: Option<Id>) -> Vec<Id> {
        let mut bodies: Vec<Id> = body.into_iter().collect();
        for scope in self.scopes.iter().rev() {
            bodies.extend(scope.body);
            if scope.boundary {
                break;
            }
        }
        bodies
    }

    /// Drops the kept transcripts of `bodies`. Asking is the caller's (`settle_handed` gates it by the
    /// handed-forward id, as `mismatch` gates by leaf).
    fn invalidate(&mut self, frame: u64, bodies: &[Id]) {
        for body in bodies {
            if let Some(kept) = self.kept.get_mut(body) {
                kept.valid = false;
                kept.moved = Some(frame);
            }
        }
    }

    /// Compares each text and width a kept transcript gave this pass with the last one a run of the pass handed
    /// forward under its id (`emit_text`, `emit_width`), and drops the transcripts that gave the ones that changed.
    fn settle_handed(&mut self, frame: u64, tolerance: f32) {
        for (id, handed) in std::mem::take(&mut self.handed) {
            let Some(now) = self.measured.get(&id).map(|found| &found.recorded) else { continue };
            if handed_differs(&handed.kept, now, tolerance) {
                log::debug!(target: sizing::RERUN_LOG, "{id:?} handed forward {now:?}; its kept transcript said {:?}", handed.kept);
                self.invalidate(frame, &handed.bodies);
                if self.ask_for_change(id) {
                    self.ask_discard();
                } else {
                    self.gate();
                }
                for body in &handed.bodies {
                    self.stamp_change(*body);
                }
            }
        }
    }

    /// The innermost open transcript: a body's or a boundary, past the measure calls open inside it.
    fn transcript(&mut self) -> Option<&mut Open> {
        self.measuring.iter_mut().rev().find(|open| !matches!(open, Open::Call { .. }))
    }

    fn push(&mut self, item: Item) {
        if let Some(Open::Body { items, .. }) = self.transcript() {
            items.push(item);
        }
    }

    /// Where the innermost open transcript sits in `measuring`.
    fn transcript_at(&self) -> Option<usize> {
        self.measuring.iter().rposition(|open| !matches!(open, Open::Call { .. }))
    }

    /// The component entry `id` of the innermost open body's transcript, to add to: a draft that holds no such body
    /// notes what it was.
    fn leaf(&mut self, id: Id) -> Option<&mut Leaf> {
        let at = self.transcript_at()?;
        let outside = self.drafts.last().is_some_and(|draft| at < draft.floor);
        let Open::Body { leaves, .. } = &mut self.measuring[at] else { return None };
        if outside && let Some(draft) = self.drafts.last_mut() {
            draft.undo.push(Undo::Leaf(at, id, leaves.get(&id).cloned()));
        }
        Some(leaves.entry(id).or_default())
    }

    /// Notes `took`, the `Proposal::Min` answer of the leaf `id` that measured where no body's transcript is open (behind
    /// a memoized view's boundary), and the inputs besides the room that call read, in the innermost body open around
    /// it: `fill_least` reads it there.
    fn note_least(&mut self, id: Id, took: Least) {
        if let Some(handing) = self.handing_least.last_mut() {
            handing.push((id, took.clone()));
        }
        let Some(at) = self.measuring.iter().rposition(|open| matches!(open, Open::Body { .. })) else { return };
        let outside = self.drafts.last().is_some_and(|draft| at < draft.floor);
        let Open::Body { least, .. } = &mut self.measuring[at] else { return };
        let last = least.insert(id, took);
        if outside && let Some(draft) = self.drafts.last_mut() {
            draft.undo.push(Undo::Least(at, id, last));
        }
    }

    /// Keeps a draft that ended: its changes stand, and an open draft around it takes them back with its own. The
    /// outermost one finds the records it replaced from a kept transcript at the same room changed, as each emit
    /// outside a draft does.
    fn keep(&mut self, draft: Draft, frame: u64, pass: u64, tolerance: f32) {
        if let Some(outer) = self.drafts.last_mut() {
            let floor = outer.floor;
            outer.undo.extend(draft.undo.into_iter().filter(|undo| match undo {
                Undo::Leaf(at, ..) | Undo::Least(at, ..) | Undo::Input(at, ..) => *at < floor,
                _ => true,
            }));
            return;
        }
        let changed: Vec<Id> = draft
            .undo
            .iter()
            .filter_map(|undo| match undo {
                Undo::Record(id, Some(last)) => kept_differs(last, &self.measured.get(id)?.recorded, pass, tolerance),
                _ => None,
            })
            .collect();
        for from in changed {
            self.changed(frame, Some(from));
        }
        for undo in draft.undo {
            if let Undo::Hole(body, now, last) = undo {
                check_hole(self, frame, body, &now, last, tolerance);
            }
        }
    }

    /// Takes a draft that ended back: the records, kept transcripts and transcript entries are as before it. Returns
    /// what takes its contributions and its writes to other stores back, in reverse order, to run outside the memory's
    /// lock, each with whether it takes a contribution back.
    fn take_back(&mut self, draft: Draft) -> Vec<(TakeBack, bool)> {
        let mut later = Vec::new();
        for undo in draft.undo.into_iter().rev() {
            match undo {
                Undo::Record(id, last) => match last {
                    Some(found) => drop(self.measured.insert(id, found)),
                    None => drop(self.measured.remove(&id)),
                },
                #[cfg(feature = "testing")]
                Undo::Recalled(id, before) => drop(self.recalled.insert(id, before)),
                Undo::Kept(body, kept, served) => {
                    match kept {
                        Some(kept) => drop(self.kept.insert(body, kept)),
                        None => drop(self.kept.remove(&body)),
                    }
                    match served {
                        Some(served) => drop(self.served.insert(body, served)),
                        None => drop(self.served.remove(&body)),
                    }
                }
                Undo::Alias(body) => {
                    if let Some(kept) = self.kept.get_mut(&body) {
                        kept.aliases.pop();
                    }
                }
                Undo::Leaf(at, id, leaf) => {
                    if let Some(Open::Body { leaves, .. }) = self.measuring.get_mut(at) {
                        match leaf {
                            Some(leaf) => drop(leaves.insert(id, leaf)),
                            None => drop(leaves.remove(&id)),
                        }
                    }
                }
                Undo::Least(at, id, last) => {
                    if let Some(Open::Body { least, .. }) = self.measuring.get_mut(at) {
                        match last {
                            Some(last) => {
                                least.insert(id, last);
                            }
                            None => {
                                least.remove(&id);
                            }
                        }
                    }
                }
                Undo::Input(at, key, value) => {
                    if let Some(Open::Body { inputs, .. } | Open::Call { inputs }) = self.measuring.get_mut(at) {
                        match value {
                            Some(value) => drop(inputs.insert(key, value)),
                            None => drop(inputs.remove(&key)),
                        }
                    }
                }
                Undo::Contribution(undo) => later.push((undo, true)),
                Undo::Store(undo) => later.push((undo, false)),
                Undo::Hole(..) => {}
                Undo::HoleOpen(id, hole, displaced) => {
                    if displaced {
                        self.displaced.pop();
                    }
                    match hole {
                        Some(hole) => drop(self.holes.insert(id, hole)),
                        None => drop(self.holes.remove(&id)),
                    }
                }
            }
        }
        if let Some((at, len)) = draft.items
            && let Some(Open::Body { items, .. }) = self.measuring.get_mut(at)
        {
            items.truncate(len);
        }
        if let Some((texts, leasts)) = draft.handing {
            if let Some(handing) = self.handing.last_mut() {
                handing.truncate(texts);
            }
            if let Some(handing) = self.handing_least.last_mut() {
                handing.truncate(leasts);
            }
        }
        later
    }

    /// Whether a probe is open (`probing`).
    fn probing(&self) -> bool {
        self.measuring.iter().any(|open| matches!(open, Open::Probe))
    }

    /// The innermost real-run scope when it checks a kept transcript.
    fn checking(&mut self) -> Option<&mut Scope> {
        self.scopes.last_mut().filter(|scope| scope.served.is_some())
    }

    /// Whether a real run, outside every measuring run, is inside a scope that checks a kept transcript, up to the
    /// first boundary.
    fn checked_around(&self) -> bool {
        let mut reach = true;
        self.measuring.is_empty()
            && self.scopes.iter().rev().take_while(|scope| std::mem::replace(&mut reach, !scope.boundary)).any(|scope| scope.served.is_some())
    }
}

/// The pass, frame and clock of the running viewport, read before the service lock is taken.
struct Moment {
    viewport: egui::ViewportId,
    pass: u64,
    frame: u64,
    now: f64,
}

impl Moment {
    fn of(ctx: &Context) -> Moment {
        let facts = frame::facts(ctx);
        Moment { viewport: facts.viewport, pass: facts.pass_nr, frame: facts.frame_nr, now: facts.now }
    }
}

fn with<R>(ctx: &Context, moment: &Moment, f: impl FnOnce(&mut Entries) -> R) -> R {
    let (out, asked, gated) = PerViewport::<Entries>::with(ctx, moment.viewport, |memory| {
        memory.now = moment.now;
        memory.frame = moment.frame;
        let asks = memory.asks;
        let gated_before = memory.gated_count;
        let out = f(memory);
        (out, memory.asks != asks, memory.gated_count != gated_before)
    });
    // The ask reaches egui only in the end hook, after the runs of the pass: the record open around the run that asked
    // notes it here, as every other discard request is counted in egui's output (`replay::close`). A gated
    // change notes itself the same way, so the run that placed stale is never replayed.
    if asked {
        crate::runtime::replay::note_discard(ctx);
    }
    if gated {
        crate::runtime::replay::note_gated(ctx);
    }
    out
}

/// The size entry under `id` as this pass places by it. A placement that read the entry (`None` on a block's
/// first appearance) compares it with the real size at `record`.
pub(crate) fn read(ctx: &Context, id: Id) -> Option<Vec2> {
    if crate::runtime::measure::active(ctx) {
        return peeking(ctx, |read| read(id));
    }
    crate::runtime::replay::note_layout_keep(ctx, id);
    let moment = Moment::of(ctx);
    with(ctx, &moment, |memory| {
        let entry = memory.entries.entry(id).or_default();
        entry.touched = moment.frame;
        let value = entry.value.map(|value| value.at(moment.now));
        if entry.used.is_none_or(|(pass, _)| pass != moment.pass) {
            entry.used = Some((moment.pass, value));
        }
        value
    })
}

/// The size entry under `id` without a placement using it.
#[cfg(feature = "testing")]
pub(crate) fn peek(ctx: &Context, id: Id) -> Option<Vec2> {
    peeking(ctx, |read| read(id))
}

/// Runs `f` with a reader of the size entries that takes no placement and fixes the pass and clock once, for a
/// caller that reads many entries.
pub(crate) fn peeking<R>(ctx: &Context, f: impl FnOnce(&dyn Fn(Id) -> Option<Vec2>) -> R) -> R {
    let moment = Moment::of(ctx);
    with(ctx, &moment, |memory| f(&|id| memory.entries.get(&id).and_then(|entry| entry.value).map(|value| value.at(moment.now))))
}

/// Records the size a block measured this pass. A change asks for a discard pass only under the tolerance
/// rule: this pass placed with the old value, and the size did not also change in the previous frame. A size within the
/// tolerance of the old value keeps the old value, so the next run places the block where this pass showed it. On a
/// first appearance the old value is the size the pass placed the block by ([`assume`]).
pub(crate) fn record(ctx: &Context, id: Id, real: Vec2) {
    crate::runtime::replay::note_layout_keep(ctx, id);
    let moment = Moment::of(ctx);
    let tolerance = measure_tolerance(crate::runtime::egui::scale::pixels_per_point(ctx));
    with(ctx, &moment, |memory| {
        let entry = memory.entries.entry(id).or_default();
        entry.touched = moment.frame;
        let placed = entry.used.take().filter(|(pass, _)| *pass == moment.pass).map(|(_, value)| value);
        let changed_last_frame = entry.changed.is_some_and(|frame| frame + 1 == moment.frame);
        let previous = entry.value.map(|value| value.at(moment.now)).or(placed.flatten());
        if let Some(recorded) = placed
            && measured_change_asks_for_discard(recorded, real, changed_last_frame, tolerance)
        {
            log::debug!(target: sizing::RERUN_LOG, "{id:?} measured {real:?}; the pass placed it by {recorded:?}");
            memory.ask_discard();
        }
        let entry = memory.entries.entry(id).or_default();
        let differs = previous.is_none_or(|old| (old - real).abs().max_elem() > tolerance);
        if differs {
            entry.changed = Some(moment.frame);
        }
        entry.value = Some(Value::Size(if differs { real } else { previous.unwrap_or(real) }));
    });
}

/// The size a block of `kind` recorded last ([`note_typical`]) before this pass. Every run of a pass reads the same
/// value: what a real run notes in this pass serves from the next pass on.
pub(crate) fn typical(ctx: &Context, kind: Id) -> Option<Vec2> {
    let moment = Moment::of(ctx);
    with(ctx, &moment, |memory| memory.typical.get(&kind).and_then(|typical| typical.now))
}

/// Notes `size` as what a block of `kind` recorded, for the passes after this one ([`typical`]). A measuring run notes
/// nothing. A replay of the run keeps the note ([`keep`]).
pub(crate) fn note_typical(ctx: &Context, kind: Id, size: Vec2) {
    if !real(ctx) {
        return;
    }
    crate::runtime::replay::note_layout_keep(ctx, kind);
    let moment = Moment::of(ctx);
    with(ctx, &moment, |memory| {
        let typical = memory.typical.entry(kind).or_default();
        typical.next = Some(size);
        typical.touched = moment.frame;
    });
}

/// Stores `baseline`, the distance from the top of the control of the labeled row `row` to its first baseline, for the
/// next pass's label placement. With the control's `size`, it also notes the baseline for the first appearance of
/// later rows with a control of that size ([`control_baseline_kind`]).
pub(crate) fn record_control_baseline(ctx: &Context, row: Id, size: Option<craft_theme::ControlSize>, baseline: f32) {
    record(ctx, crate::runtime::memory::sub(row, "baseline"), Vec2::new(0.0, baseline));
    if let Some(size) = size {
        note_typical(ctx, control_baseline_kind(size), Vec2::new(0.0, baseline));
    }
}

/// The layout memory stores the controls' center line and removes their previous text baseline.
pub(crate) fn record_control_center(ctx: &Context, row: Id, center: f32) {
    let baseline = crate::runtime::memory::sub(row, "baseline");
    crate::runtime::replay::note_layout_keep(ctx, baseline);
    let moment = Moment::of(ctx);
    with(ctx, &moment, |memory| {
        let placed = memory.entries.remove(&baseline).and_then(|entry| entry.used);
        if placed.is_some_and(|(pass, value)| pass == moment.pass && value.is_some()) {
            memory.ask_discard();
        }
    });
    record(ctx, crate::runtime::memory::sub(row, "centre"), Vec2::new(0.0, center));
}

/// The key the baselines of the controls of `size` are noted under ([`typical`]).
pub(crate) fn control_baseline_kind(size: craft_theme::ControlSize) -> Id {
    crate::runtime::memory::unique(("label control baseline", size))
}

/// This pass placed the block `id` by `size`, which it took from elsewhere (a block of the same kind, [`typical`]),
/// where the entry under `id` holds no size yet: [`record`] compares the real size with `size`, as it compares a size
/// from the last pass, so a first appearance that measures what the placement assumed asks no discard pass. It
/// changes nothing when the entry holds a size, when this pass did not read the entry, or in a measuring run.
pub(crate) fn assume(ctx: &Context, id: Id, size: Vec2) {
    if !real(ctx) {
        return;
    }
    let moment = Moment::of(ctx);
    with(ctx, &moment, |memory| {
        if let Some(entry) = memory.entries.get_mut(&id)
            && entry.value.is_none()
            && entry.used.is_some_and(|(pass, read)| pass == moment.pass && read.is_none())
        {
            entry.used = Some((moment.pass, Some(size)));
        }
    });
}

/// Whether this pass is a real run's: no measuring run is open and egui does not run a sizing pass.
fn real(ctx: &Context) -> bool {
    !crate::runtime::measure::active(ctx)
}

/// Hands forward what a measuring run found under `id`: it serves the rest of this pass, and joins the transcript of
/// the innermost body whose measuring run is open. A run of this pass that finds, at the same room, something other
/// than what a kept transcript gave the pass shows that transcript changed.
pub(crate) fn emit_record(ctx: &Context, id: Id, measured: Measured) {
    emit(ctx, id, Recorded::Measured(measured));
}

/// Whether a row's shrink step narrowed a unit below what it asks for in no room, and whether it dropped the unit out
/// of the row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ShrinkGiven {
    pub dropped: bool,
    pub narrowed: bool,
}

/// Hands forward what a row's shrink step gave a unit under `id`: its width as `measured` and what else it `given`.
/// It serves as [`emit_record`]'s measure does.
pub(crate) fn emit_shrink(ctx: &Context, id: Id, measured: Measured, given: ShrinkGiven) {
    emit(ctx, id, Recorded::Shrink(measured, given));
}

/// Hands forward a text a run found under `id` that content outside the body it runs in shows, as `emit_record`
/// hands forward a measure: it serves the rest of this pass, and a later pass that takes the kept measurement of a body
/// it ran in gets it with that measurement, where the content that found it does not run. A real run emits it too: a
/// text other than the one a kept transcript gave the pass shows that transcript changed.
///
/// A memoized view that replays emits it again.
pub fn emit_text(ctx: &Context, id: Id, text: Option<&str>) {
    emit(ctx, id, Recorded::Text(text.map(Arc::from)));
    super::replay::journal(ctx, || (id, text.map(Arc::<str>::from)), |ctx, (id, text)| emit(ctx, *id, Recorded::Text(text.clone())));
}

/// The text a run of this pass handed forward under `id` ([`emit_text`]), or a kept transcript gave this pass.
pub fn text(ctx: &Context, id: Id) -> Option<Arc<str>> {
    let moment = Moment::of(ctx);
    let pass = moment.pass;
    with(ctx, &moment, |memory| match memory.measured.get(&id).filter(|found| found.pass == pass) {
        Some(Found { recorded: Recorded::Text(text), .. }) => text.clone(),
        _ => None,
    })
}

/// Hands forward a width a run measured under `id` that a step outside the content that measured it sizes by, as
/// [`emit_text`] hands forward a text (the room a container's header parts leave for items its host adds, for
/// example): it serves the rest of this pass, and a later pass that takes the kept measurement of a body it ran in
/// gets it with that measurement. A real run emits it too: a width that differs by more than the measuring tolerance
/// from the one a kept transcript gave the pass shows that transcript changed.
///
/// A memoized view that replays emits it again.
pub fn emit_width(ctx: &Context, id: Id, width: f32) {
    emit(ctx, id, Recorded::Width(width));
    super::replay::journal(ctx, || (id, width), |ctx, (id, width)| emit(ctx, *id, Recorded::Width(*width)));
}

/// The width a run of this pass handed forward under `id` ([`emit_width`]), or a kept transcript gave this pass.
pub fn width(ctx: &Context, id: Id) -> Option<f32> {
    let moment = Moment::of(ctx);
    let pass = moment.pass;
    with(ctx, &moment, |memory| match memory.measured.get(&id).filter(|found| found.pass == pass) {
        Some(Found { recorded: Recorded::Width(width), .. }) => Some(*width),
        _ => None,
    })
}

/// What a memoized view's sizing run handed forward: the texts and widths ([`emit_text`], [`emit_width`]) and the
/// contributions to aggregators open around the view (a shared column's widths, [`contribute`]), in the order it did,
/// and the leasts of its leaves it noted for the body around it (`note_least`, with the inputs besides the room the
/// call read): content outside the view reads them in the pass, so a sizing run that takes the view's kept measure in
/// place of running hands them forward again ([`hand_forward_again`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Handed {
    handings: Arc<[Handing]>,
    least: Arc<[(Id, Least)]>,
    pub(crate) app_values: AppValueReads,
}

/// One thing a memoized view's sizing run handed forward (`Handed`).
#[derive(Clone)]
enum Handing {
    Record(Id, Recorded),
    Contribute(Arc<dyn Contribution>),
}

impl std::fmt::Debug for Handing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Handing::Record(id, recorded) => f.debug_tuple("Record").field(id).field(recorded).finish(),
            Handing::Contribute(contribution) => f.debug_tuple("Contribute").field(&contribution.report()).finish(),
        }
    }
}

impl PartialEq for Handing {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Handing::Record(a, x), Handing::Record(b, y)) => a == b && x == y,
            (Handing::Contribute(a), Handing::Contribute(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

pub(crate) type AppValueReads = SmallVec<[TypeId; 2]>;

/// Adds the types of the values keyed when read that a run read. A read of the whole scope stands for each of them, but
/// not for a read of the panel around it.
pub(crate) fn extend_app_value_reads(reads: &mut AppValueReads, extra: &[TypeId]) {
    let (whole, panel) = (crate::runtime::env::AppValues::whole_scope(), crate::runtime::env::AppValues::enclosing_panel());
    for &ty in extra {
        if reads.contains(&ty) || (ty != panel && reads.contains(&whole)) {
            continue;
        }
        if ty == whole {
            reads.retain(|read| *read == panel);
        }
        reads.push(ty);
    }
}

thread_local! {
    static SIZING_HANDOFFS: Cell<usize> = const { Cell::new(0) };
}

pub(crate) fn handing_app_values() -> bool {
    SIZING_HANDOFFS.get() != 0
}

/// Runs `f`, a memoized view's sizing run, and returns what it handed forward, the hand-forwards of the views it shows
/// included.
pub(crate) fn handing_forward<R>(ctx: &Context, f: impl FnOnce() -> R) -> (R, Handed) {
    let moment = Moment::of(ctx);
    with(ctx, &moment, |memory| {
        memory.handing.push(Vec::new());
        memory.handing_least.push(Vec::new());
        memory.handing_app_values.push(AppValueReads::new());
    });
    struct Handoff;
    impl Drop for Handoff {
        fn drop(&mut self) {
            SIZING_HANDOFFS.set(SIZING_HANDOFFS.get() - 1);
        }
    }

    SIZING_HANDOFFS.set(SIZING_HANDOFFS.get() + 1);
    let handoff = Handoff;
    let out = f();
    drop(handoff);
    let (handed, least, app_values) = with(ctx, &moment, |memory| {
        let handed = memory.handing.pop().unwrap_or_default();
        if let Some(outer) = memory.handing.last_mut() {
            outer.extend(handed.iter().cloned());
        }
        let least = memory.handing_least.pop().unwrap_or_default();
        if let Some(outer) = memory.handing_least.last_mut() {
            outer.extend(least.iter().cloned());
        }
        let app_values = memory.handing_app_values.pop().unwrap_or_default();
        if let Some(outer) = memory.handing_app_values.last_mut() {
            extend_app_value_reads(outer, &app_values);
        }
        (handed, least, app_values)
    });
    (out, Handed { handings: handed.into(), least: least.into(), app_values })
}

/// Hands forward again what a memoized view's sizing run handed forward (`handing_forward`), as that run did, and
/// notes again the leasts of the filling leaves inside it in the body open around it (`note_least`): a second sweep
/// that runs the view at a new share reads them there (`fill_least`).
pub(crate) fn hand_forward_again(ctx: &Context, handed: &Handed) {
    crate::runtime::replay::note_app_values(ctx, &handed.app_values);
    if !handed.least.is_empty() {
        let moment = Moment::of(ctx);
        with(ctx, &moment, |memory| {
            for (id, took) in handed.least.iter() {
                memory.note_least(*id, took.clone());
            }
        });
    }
    for handing in handed.handings.iter() {
        match handing {
            Handing::Record(id, Recorded::Text(text)) => emit_text(ctx, *id, text.as_deref()),
            Handing::Record(id, Recorded::Width(width)) => emit_width(ctx, *id, *width),
            Handing::Record(_, Recorded::Measured(_) | Recorded::Shrink(..)) => {}
            // The run made it behind the view's boundary, which no transcript around the view takes.
            Handing::Contribute(contribution) => {
                make(ctx, &**contribution, || contribution.apply(ctx), || Arc::clone(contribution), false);
            }
        }
    }
}

/// Gives this pass the texts and widths of `handed`, what a memoized view's last sizing run handed forward, where the
/// pass holds none under their ids: a pass that takes a kept transcript of the body around the view does not run the
/// view's sizing run, and the run that the replay audit compares with the view's replay reads them. Returns their ids
/// for [`forget_recalled`], since a replay gives the pass none of them.
#[cfg(feature = "testing")]
pub(crate) fn recall_handed(ctx: &Context, handed: &Handed) -> Vec<Id> {
    let moment = Moment::of(ctx);
    with(ctx, &moment, |memory| {
        let mut recalled = Vec::new();
        // The last record under an id stands, as it does after the sizing run.
        for handing in handed.handings.iter().rev() {
            if let Handing::Record(id, recorded @ (Recorded::Text(_) | Recorded::Width(_))) = handing
                && memory.measured.get(id).is_none_or(|found| found.pass != moment.pass)
            {
                let last = memory.measured.insert(*id, Found { pass: moment.pass, recorded: recorded.clone(), kept: None });
                memory.recalled.insert(*id, last);
                recalled.push(*id);
            }
        }
        recalled
    })
}

/// Takes the records `recalled` by [`recall_handed`] back after the run that read them, except those the run wrote.
#[cfg(feature = "testing")]
pub(crate) fn forget_recalled(ctx: &Context, recalled: &[Id]) {
    with(ctx, &Moment::of(ctx), |memory| {
        for id in recalled {
            match memory.recalled.remove(id) {
                Some(Some(last)) => drop(memory.measured.insert(*id, last)),
                Some(None) => drop(memory.measured.remove(id)),
                None => {}
            }
        }
    });
}

fn emit(ctx: &Context, id: Id, mut recorded: Recorded) {
    let moment = Moment::of(ctx);
    let pass = moment.pass;
    let tolerance = measure_tolerance(crate::runtime::egui::scale::pixels_per_point(ctx));
    with(ctx, &moment, |memory| {
        // A measure keys on what it read: the room, and the inputs the innermost open body read so far.
        if let Recorded::Measured(measured) | Recorded::Shrink(measured, _) = &mut recorded {
            measured.inputs = memory
                .measuring
                .iter()
                .rev()
                .find_map(|open| match open {
                    Open::Body { inputs, .. } => Some(fingerprint(inputs)),
                    Open::Boundary | Open::Probe | Open::Call { .. } => None,
                })
                .unwrap_or(0);
        }
        if let (Recorded::Text(_) | Recorded::Width(_), Some(handing)) = (&recorded, memory.handing.last_mut()) {
            handing.push(Handing::Record(id, recorded.clone()));
        }
        let last = memory.measured.insert(id, Found { pass, recorded: recorded.clone(), kept: None });
        #[cfg(feature = "testing")]
        if let Some(before) = memory.recalled.remove(&id)
            && let Some(draft) = memory.drafts.last_mut()
        {
            draft.undo.push(Undo::Recalled(id, before));
        }
        // A run of a hole (`Kept::holes`) may write a record more than once (a row's first sweep, then its second): the
        // last records of the whole run are checked against the transcript around it when it ends (`check_hole`).
        let in_hole = memory.measuring.iter().any(|open| matches!(open, Open::Body { id, .. } if memory.holes.contains_key(id)));
        // A draft finds a change when it is kept, against the record it replaced.
        if let Some(draft) = memory.drafts.last_mut() {
            draft.undo.push(Undo::Record(id, last));
        } else if !in_hole
            && let (Recorded::Text(_) | Recorded::Width(_), Some(Found { pass: at, recorded: kept, kept: Some(from) })) = (&recorded, &last)
            && *at == pass
        {
            // A handed-forward value counts as the last run of the pass hands it forward: the end hook compares. A
            // hole's run is checked with its records when it ends (`check_hole`).
            let bodies = memory.open_bodies(Some(*from));
            memory.handed.entry(id).or_insert(HandedAgain { kept: kept.clone(), bodies });
        } else if !in_hole && let Some(from) = last.and_then(|last| kept_differs(&last, &recorded, pass, tolerance)) {
            memory.changed(moment.frame, Some(from));
        }
        memory.push(Item::Record(id, recorded));
    });
}

/// Whether a run found `now` where `was` was recorded, for records other than measures: a width past the measuring
/// tolerance, or another text.
fn handed_differs(was: &Recorded, now: &Recorded, tolerance: f32) -> bool {
    match (was, now) {
        (Recorded::Width(was), Recorded::Width(now)) => (was - now).abs() > tolerance,
        (was, now) => was != now,
    }
}

/// The body whose kept transcript gave `last` to this pass, when a run of the pass found, at the same room and inputs
/// and laid out the same way (`Measured::wide`), something else (`now`): that transcript changed.
fn kept_differs(last: &Found, now: &Recorded, pass: u64, tolerance: f32) -> Option<Id> {
    let Found { pass: at, recorded: was, kept: Some(from), .. } = last else { return None };
    let measures = |was: &Measured, now: &Measured, others_differ: bool| {
        was.inputs == now.inputs
            && was.wide == now.wide
            && (was.room - now.room).abs().max_elem() <= tolerance
            && ((was.took - now.took).abs().max_elem() > tolerance || others_differ)
    };
    let differs = match (was, now) {
        (Recorded::Measured(was), Recorded::Measured(now)) => measures(was, now, false),
        (Recorded::Shrink(was, was_given), Recorded::Shrink(now, now_given)) => measures(was, now, was_given != now_given),
        (was, now) => handed_differs(was, now, tolerance),
    };
    if *at != pass || !differs {
        return None;
    }
    #[cfg(feature = "testing")]
    if std::env::var_os("CRAFT_UI_TRACE_KEPT").is_some() {
        eprintln!("layout memory: a run of this pass found {now:?}, the kept record of {from:?} said {was:?}");
    }
    Some(*from)
}

/// Every record `transcript` and the transcripts nested in it hold, in the order the run handed them forward.
fn records(transcript: &Transcript, out: &mut Vec<(Id, Recorded)>) {
    for item in &transcript.items {
        match item {
            Item::Record(id, recorded) => out.push((*id, recorded.clone())),
            Item::Body(_, inner) => records(inner, out),
            Item::Contribute(_) => {}
        }
    }
}

/// Whether a run of a nested body left other records than the transcript that served around it holds for the body
/// (`was`): another record, room, inputs or layout as well as another size. Placements read the last record under
/// each id, so the last ones are compared. The serving transcript placed the body by what it holds, so any difference
/// drops it, unless the only difference is a room narrower than the held one that the run took all of
/// (`HoleRun::Narrowed`).
/// `reports` sorted, each once: a measuring run may make one report twice (a label decided again after its control
/// reported its minimum).
fn report_set(mut reports: Vec<(Id, f32)>, tolerance: f32) -> Vec<(Id, f32)> {
    reports.sort_by(|a, b| a.0.value().cmp(&b.0.value()).then(a.1.total_cmp(&b.1)));
    reports.dedup_by(|a, b| a.0 == b.0 && (a.1 - b.1).abs() <= tolerance);
    reports
}

/// Whether two report sets (`report_set`) differ beyond `tolerance`.
fn reports_differ(was: &[(Id, f32)], now: &[(Id, f32)], tolerance: f32) -> bool {
    was.len() != now.len() || was.iter().zip(now).any(|(was, now)| was.0 != now.0 || (was.1 - now.1).abs() > tolerance)
}

/// The reports of the contributions `transcript` and the transcripts nested in it hold, as a report set.
fn transcript_reports(transcript: &Transcript, tolerance: f32) -> Vec<(Id, f32)> {
    let mut reports = Vec::new();
    let mut open = vec![transcript];
    while let Some(transcript) = open.pop() {
        for item in &transcript.items {
            match item {
                Item::Body(_, inner) => open.push(inner),
                item => reports.extend(item.report()),
            }
        }
    }
    report_set(reports, tolerance)
}

fn hole_differs(was: &Transcript, now: &Transcript, tolerance: f32) -> HoleRun {
    let near = |a: Vec2, b: Vec2| a == b || (a - b).abs().max_elem() <= tolerance;
    // The last record under each id, and whether a record under the same id came before it in another room: the
    // enclosing run measured the body more than one way (its ideal and its share of a row), and one run of the body
    // does not show the others.
    let last = |transcript: &Transcript| {
        let mut all = Vec::new();
        records(transcript, &mut all);
        let mut by_id: IdMap<Recorded> = IdMap::default();
        let mut several = false;
        for (id, recorded) in all {
            let room = |recorded: &Recorded| match recorded {
                Recorded::Measured(measured) | Recorded::Shrink(measured, _) => Some(measured.room),
                Recorded::Text(_) | Recorded::Width(_) => None,
            };
            if let Some(before) = by_id.insert(id, recorded.clone())
                && let (Some(was), Some(now)) = (room(&before), room(&recorded))
            {
                several |= !near(was, now);
            }
        }
        let mut out: Vec<(Id, Recorded)> = by_id.into_iter().collect();
        out.sort_unstable_by_key(|(id, _)| id.value());
        (out, several)
    };
    // A contribution the run makes reaches aggregators the serving transcript gave theirs already.
    let contributes = |transcript: &Transcript| hole_contributes(transcript, &IdSet::default(), true);
    let ((before, several), (after, _)) = (last(was), last(now));
    if several || contributes(now) {
        return HoleRun::Differs;
    }
    // The held record serves the room the run was offered, as `Measured::serves` has it: its room did not bound what
    // the body took, and that fits the room now.
    let unbound = |was: f32, now: f32, took: f32| Measured::serves(now, was, false, took, tolerance);
    let rooms = |was: &Measured, now: &Measured| {
        near(was.room, now.room) || (unbound(was.room.x, now.room.x, was.took.x) && unbound(was.room.y, now.room.y, was.took.y))
    };
    // A run offered less room than the enclosing run measured the body in, that took all of it, may have been held to
    // that room: what it takes in the room it was measured in is not known.
    let held = |was: f32, now: f32, took: f32| now < was - tolerance && took >= now - tolerance;
    let measures = |was: &Measured, now: &Measured, narrowed: bool| {
        (narrowed || (!held(was.room.x, now.room.x, now.took.x) && !held(was.room.y, now.room.y, now.took.y)))
            && was.inputs == now.inputs
            && was.wide == now.wide
            && near(was.took, now.took)
            && rooms(was, now)
    };
    let same = |(was_id, was): &(Id, Recorded), (now_id, now): &(Id, Recorded), narrowed: bool| {
        was_id == now_id
            && match (was, now) {
                (Recorded::Measured(was), Recorded::Measured(now)) => measures(was, now, narrowed),
                (Recorded::Shrink(was, was_given), Recorded::Shrink(now, now_given)) => measures(was, now, narrowed) && was_given == now_given,
                (Recorded::Width(was), Recorded::Width(now)) => was == now || (was - now).abs() <= tolerance,
                (was, now) => was == now,
            }
    };
    let differs = |narrowed: bool| before.len() != after.len() || before.iter().zip(&after).any(|(was, now)| !same(was, now, narrowed));
    let run = if !differs(false) {
        HoleRun::Same
    } else if !differs(true) {
        HoleRun::Narrowed
    } else {
        HoleRun::Differs
    };
    #[cfg(feature = "testing")]
    if run != HoleRun::Same && std::env::var_os("CRAFT_UI_TRACE_KEPT").is_some() {
        eprintln!("layout memory: the hole held {before:?}\nand measured {after:?}");
    }
    run
}

/// How a run of a hole compared with what the transcript around it holds for it (`hole_differs`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HoleRun {
    /// The same records.
    Same,
    /// The same records, but in a room narrower than the held one that the run took all of: what the body takes in
    /// the held room is shown only by asking its components the calls the held transcript holds, as the real run does
    /// for a served body (`Entries::verifying`).
    Narrowed,
    /// Other records.
    Differs,
}

/// Checks a run of `body` (`now`, its transcript) against the transcript that served around it in this pass, when
/// `body` is a hole of one: a difference drops that transcript. A body that is no hole is checked against its own last
/// measure in the same placement, `last`, for what it reports to the aggregators around it.
fn check_hole(memory: &mut Entries, frame: u64, body: Id, now: &Arc<Transcript>, last: Option<Arc<Transcript>>, tolerance: f32) {
    let hole = memory.holes.get(&body).cloned();
    // A draft's run counts only once the draft is kept.
    if (hole.is_some() || last.is_some())
        && let Some(draft) = memory.drafts.last_mut()
    {
        draft.undo.push(Undo::Hole(body, now.clone(), last));
        return;
    }
    let Some(Hole { from, was, several, .. }) = hole else {
        // A body measured again from a real run (its own kept transcript `last`, in the same placement, did not serve:
        // its props changed) inside a run that checks a kept transcript: other reports to the aggregators around it (a
        // shared column's widths) than `last` made change the content around, as a real run's do (`close_content`).
        // The discard pass measures it again, and every row of the column reads the new width.
        if let Some(last) = last
            && memory.checked_around()
            && reports_differ(&transcript_reports(&last, tolerance), &transcript_reports(now, tolerance), tolerance)
        {
            log::debug!(target: sizing::RERUN_LOG, "{body:?} measured again reports other widths than its last measure");
            memory.changed(frame, None);
        }
        return;
    };
    // A pair that compared the same in an earlier pass is the same still.
    let verified = Arc::ptr_eq(&was, now)
        || memory.kept.get(&from).is_some_and(|kept| kept.verified.iter().any(|(id, checked)| *id == body && Arc::ptr_eq(checked, now)));
    let run = if verified { HoleRun::Same } else { hole_differs(&was, now, tolerance) };
    if !several && run != HoleRun::Differs {
        if let Some(hole) = memory.holes.get_mut(&body) {
            hole.checked = true;
        }
        if run == HoleRun::Narrowed {
            // The real run of the body and of the bodies in it asks their components the calls `was` holds, at its
            // rooms: a component that answers otherwise drops the transcripts around it as in a served body.
            let mut open = vec![(body, was)];
            while let Some((id, transcript)) = open.pop() {
                open.extend(transcript.items.iter().filter_map(|item| match item {
                    Item::Body(at, inner) => Some((*at, inner.clone())),
                    _ => None,
                }));
                memory.verifying.insert(id, transcript);
            }
        } else if !verified && let Some(kept) = memory.kept.get_mut(&from) {
            kept.verified.retain(|(id, _)| *id != body);
            kept.verified.push((body, now.clone()));
        }
        return;
    }
    #[cfg(feature = "testing")]
    if std::env::var_os("CRAFT_UI_TRACE_KEPT").is_some() {
        eprintln!("layout memory: {body:?} measured other records than the kept transcript of {from:?} holds for it");
    }
    memory.holes.remove(&body);
    memory.changed(frame, Some(from));
}

/// Whether the components of `was` and `now`, and of the bodies nested in them, got other answers: another
/// component, another number of calls, another size, or another least kept apart from the leaves (`note_least`).
fn leaves_differ(was: &Transcript, now: &Transcript, tolerance: f32) -> bool {
    let answers = |transcript: &Transcript| {
        let mut out: Vec<(Id, Vec<Vec2>)> = Vec::new();
        let mut least: Vec<(Id, Vec<Vec2>)> = Vec::new();
        let mut pending = vec![transcript];
        while let Some(transcript) = pending.pop() {
            out.extend(transcript.leaves.iter().map(|(id, leaf)| (*id, leaf.calls.iter().map(|call| call.took).collect())));
            least.extend(transcript.least.iter().map(|(id, (took, _))| (*id, vec![*took])));
            pending.extend(transcript.items.iter().filter_map(|item| match item {
                Item::Body(_, inner) => Some(&**inner),
                _ => None,
            }));
        }
        out.sort_unstable_by_key(|(id, _)| id.value());
        least.sort_unstable_by_key(|(id, _)| id.value());
        (out, least)
    };
    let differ = |was: &[(Id, Vec<Vec2>)], now: &[(Id, Vec<Vec2>)]| {
        was.len() != now.len()
            || was.iter().zip(now).any(|((was_id, was), (now_id, now))| {
                was_id != now_id || was.len() != now.len() || was.iter().zip(now).any(|(a, b)| (*a - *b).abs().max_elem() > tolerance)
            })
    };
    let ((was, was_least), (now, now_least)) = (answers(was), answers(now));
    differ(&was, &now) || differ(&was_least, &now_least)
}

/// Whether `transcript` holds the transcript of the body `id` at any depth.
fn holds(transcript: &Transcript, id: Id) -> bool {
    transcript.items.iter().any(|item| matches!(item, Item::Body(at, inner) if *at == id || holds(inner, id)))
}

/// The bodies nested in `transcript`, at any depth, whose content changed in `frame` or the frame before.
fn unsettled(kept: &IdMap<Kept>, transcript: &Transcript, frame: u64) -> IdSet {
    let mut out = IdSet::default();
    let mut pending = vec![transcript];
    while let Some(transcript) = pending.pop() {
        for item in &transcript.items {
            if let Item::Body(at, inner) = item {
                if kept.get(at).and_then(|kept| kept.moved).is_some_and(|moved| moved + 1 >= frame) {
                    out.insert(*at);
                } else {
                    pending.push(inner);
                }
            }
        }
    }
    out
}

/// Whether a nested body of `transcript` in `holes`, or any body inside one, made a contribution: its run makes it
/// again, in another place in the order than the transcript's.
fn hole_contributes(transcript: &Transcript, holes: &IdSet, inside: bool) -> bool {
    transcript.items.iter().any(|item| match item {
        Item::Contribute(_) => inside,
        Item::Body(at, inner) => hole_contributes(inner, holes, inside || holes.contains(at)),
        Item::Record(..) => false,
    })
}

/// How many bodies and measure calls a measuring run has open: an aggregator opened now hands [`read_input`] this
/// depth, so only the bodies and calls opened inside it count what they read from it as an input.
pub(crate) fn depth(ctx: &Context) -> usize {
    let moment = Moment::of(ctx);
    with(ctx, &moment, |memory| memory.measuring.len())
}

/// Where the measure calls a measuring run has open on top of its innermost transcript start: the column the
/// innermost call lays out in is outside each of them, since each call measures in the `Ui` of the one around it.
pub(crate) fn calls_from(ctx: &Context) -> usize {
    let moment = Moment::of(ctx);
    with(ctx, &moment, |memory| memory.measuring.iter().rposition(|open| !matches!(open, Open::Call { .. })).map_or(0, |at| at + 1))
}

/// The bodies and measure calls open from `from` on read `value` from the input `key` outside them (a shared column's
/// width, the column a component sizes by): the records a body emits key on it, and a call keeps it. Returns the value
/// to measure with: while a real run asks a kept call again, the value that call read.
pub(crate) fn read_input(ctx: &Context, from: usize, key: Id, value: f32) -> f32 {
    let moment = Moment::of(ctx);
    with(ctx, &moment, |memory| {
        if let Some(read) = memory.replaying.iter().rev().find_map(|replay| replay.read(&key)) {
            return read;
        }
        let floor = memory.drafts.last().map_or(0, |draft| draft.floor);
        for (at, open) in memory.measuring.iter_mut().enumerate().skip(from) {
            if let Open::Body { inputs, .. } | Open::Call { inputs } = open {
                if at < floor
                    && let Some(draft) = memory.drafts.last_mut()
                {
                    draft.undo.push(Undo::Input(at, key, inputs.get(&key).copied()));
                }
                let read = inputs.entry(key).or_insert(value);
                *read = read.max(value);
            }
        }
        value
    })
}

/// Runs a component's measure `f` as a measure call: in a measuring run, returns with its answer the inputs it read
/// outside its room, which the call's transcript entry keeps.
pub(crate) fn measure_call<R>(ctx: &Context, f: impl FnOnce() -> R) -> (R, Inputs) {
    if !crate::runtime::measure::active(ctx) {
        return (f(), Inputs::default());
    }
    let moment = Moment::of(ctx);
    with(ctx, &moment, |memory| memory.measuring.push(Open::Call { inputs: Inputs::default() }));
    let out = f();
    let inputs = with(ctx, &moment, |memory| {
        let at = memory.measuring.iter().rposition(|open| matches!(open, Open::Call { .. }))?;
        match memory.measuring.remove(at) {
            Open::Call { inputs } => Some(inputs),
            _ => None,
        }
    });
    (out, inputs.unwrap_or_default())
}

fn fingerprint(inputs: &Inputs) -> u64 {
    use std::hash::{Hash as _, Hasher as _};
    if inputs.is_empty() {
        return 0;
    }
    let mut sorted: Vec<(u64, u32)> = inputs.iter().map(|(key, value)| (key.value(), value.to_bits())).collect();
    sorted.sort_unstable();
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    sorted.hash(&mut hasher);
    hasher.finish().max(1)
}

/// Makes `contribution` now. A measuring run joins it to the transcript of the innermost body whose run is open; a
/// real run inside a body a kept transcript serves keeps it to compare with the transcript's.
pub(crate) fn contribute(ctx: &Context, contribution: Arc<dyn Contribution>) {
    let shared = Arc::clone(&contribution);
    contribute_by(ctx, &*contribution, || contribution.apply(ctx), move || shared);
}

/// Makes `contribution` now, as [`contribute`] does, with `apply` making it, and returns what `apply` returns. Only a
/// measuring run's transcript keeps the contribution: `share` builds it there, and a real run builds none.
pub(crate) fn contribute_by<R>(
    ctx: &Context,
    contribution: &dyn Contribution,
    apply: impl FnOnce() -> R,
    share: impl FnOnce() -> Arc<dyn Contribution>,
) -> R {
    make(ctx, contribution, apply, share, true)
}

/// Gives the label scope open for `container` what the components of `body` contributed to it when the body ran in this
/// pass, in the same order. Each run of `container` opens its label scope anew, and a run that takes the body's record
/// does not run the components. `awaits_min`: no control of the scope has reported its narrowest width yet.
pub(crate) fn contribute_again(ctx: &Context, body: Id, container: Id, awaits_min: bool) {
    fn collect(transcript: &Transcript, scope: (Id, bool), out: &mut Vec<Arc<dyn Contribution>>) {
        for item in &transcript.items {
            match item {
                Item::Contribute(contribution) => out.extend(contribution.again(scope.0, scope.1)),
                Item::Body(_, nested) => collect(nested, scope, out),
                Item::Record(..) => {}
            }
        }
    }
    let again = with(ctx, &Moment::of(ctx), |memory| {
        let mut again = Vec::new();
        if let Some(kept) = memory.kept.get(&body) {
            collect(&kept.transcript, (container, awaits_min), &mut again);
        }
        again
    });
    for contribution in again {
        contribute(ctx, contribution);
    }
}

/// Makes `contribution` with `apply`: a measuring run's open draft can take it back, and the innermost memoized view's
/// sizing run open hands it forward with its measure (`handing_forward`). `joins`: the transcript of the innermost
/// body open keeps it, and a real run inside a body a kept transcript serves reports it.
fn make<R>(
    ctx: &Context,
    contribution: &dyn Contribution,
    apply: impl FnOnce() -> R,
    share: impl FnOnce() -> Arc<dyn Contribution>,
    joins: bool,
) -> R {
    let moment = Moment::of(ctx);
    let measuring = crate::runtime::measure::active(ctx);
    let drafting = measuring && with(ctx, &moment, |memory| !memory.drafts.is_empty());
    let undo = drafting.then(|| guard::emitting(|| contribution.undo(ctx)));
    let out = guard::emitting(apply);
    #[cfg(feature = "testing")]
    if measuring {
        crate::runtime::measure::count_contribution(ctx, 1);
    }
    with(ctx, &moment, |memory| {
        if measuring {
            if let (Some(undo), Some(draft)) = (undo, memory.drafts.last_mut()) {
                draft.undo.push(Undo::Contribution(undo));
            }
            let shared = share();
            if let Some(handing) = memory.handing.last_mut() {
                handing.push(Handing::Contribute(Arc::clone(&shared)));
            }
            if joins {
                memory.push(Item::Contribute(shared));
            }
        } else if let Some(scope) = memory.checking().filter(|_| joins)
            && let Some(report) = contribution.report()
        {
            scope.reported.push(report);
        }
    });
    out
}

/// Runs the measuring run `run` as a draft: everything it hands forward (records, kept transcripts, what it adds to the
/// transcript open around it, contributions) can be taken back. `keep` decides from its result. Kept, the run stands as
/// if it had run plainly; taken back, the pass is as it was before the run, so a run that follows replaces it (a body
/// that fills measured at its content height, then laid out at its room) or none does (a run that only asks). Returns
/// the result and whether it was kept.
pub(crate) fn draft<R>(ctx: &Context, run: impl FnOnce() -> R, keep: impl FnOnce(&R) -> bool) -> (R, bool) {
    let moment = Moment::of(ctx);
    with(ctx, &moment, |memory| {
        let floor = memory.measuring.len();
        let items = memory.transcript_at().and_then(|at| match &memory.measuring[at] {
            Open::Body { items, .. } => Some((at, items.len())),
            _ => None,
        });
        let handing = memory.handing.last().map(Vec::len).zip(memory.handing_least.last().map(Vec::len));
        memory.drafts.push(Draft { floor, items, handing, undo: Vec::new() });
    });
    let out = run();
    let kept = keep(&out);
    let pass = moment.pass;
    let tolerance = measure_tolerance(crate::runtime::egui::scale::pixels_per_point(ctx));
    let undo = with(ctx, &moment, |memory| {
        let draft = memory.drafts.pop()?;
        if kept {
            memory.keep(draft, moment.frame, pass, tolerance);
            return None;
        }
        Some(memory.take_back(draft))
    });
    for (undo, contribution) in undo.into_iter().flatten() {
        guard::emitting(|| undo(ctx));
        #[cfg(feature = "testing")]
        if contribution {
            crate::runtime::measure::count_contribution(ctx, -1);
        }
        let _ = contribution;
    }
    (out, kept)
}

/// Whether a draft is open (`draft`): a store outside layout memory that a measuring run writes hands what restores
/// the write to `note_undo`.
pub(crate) fn drafting(ctx: &Context) -> bool {
    with(ctx, &Moment::of(ctx), |memory| !memory.drafts.is_empty())
}

/// Adds `undo`, which restores a write to a store outside layout memory (the lazy children's entries), to the innermost
/// open draft: a draft taken back runs it, so the draft leaves nothing behind; one kept hands it to the draft around it.
/// Nothing outside a draft.
pub(crate) fn note_undo(ctx: &Context, undo: TakeBack) {
    with(ctx, &Moment::of(ctx), |memory| {
        if let Some(draft) = memory.drafts.last_mut() {
            draft.undo.push(Undo::Store(undo));
        }
    });
}

/// Runs `f` as content whose emits no enclosing transcript takes, and whose real run no enclosing body checks: a
/// collection's rows and its largest-row probe (kept by its own transcript), a layer's content, a lazy
/// child. `stops_changes`: a change the real run finds inside drops no kept transcript outside. Content whose extent
/// in the body around it comes from its measure (a lazy child) lets the change through.
pub(crate) fn boundary<R>(ctx: &Context, stops_changes: bool, f: impl FnOnce() -> R) -> R {
    let moment = Moment::of(ctx);
    let measuring = crate::runtime::measure::active(ctx);
    with(ctx, &moment, |memory| {
        if measuring {
            memory.measuring.push(Open::Boundary);
        } else {
            memory.scopes.push(Scope { boundary: stops_changes, ..Scope::boundary() });
        }
    });
    let out = f();
    with(ctx, &moment, |memory| {
        if measuring {
            if let Some(at) = memory.measuring.iter().rposition(|open| matches!(open, Open::Boundary)) {
                memory.measuring.remove(at);
            }
        } else {
            memory.scopes.pop();
        }
    });
    out
}

/// Runs `f`, a measuring run that asks a question of content (the least width of a row's body unit), as a probe: it
/// reads no record or kept transcript, so every body inside measures its content, and it runs as a [`draft`] taken
/// back, so it leaves nothing behind (no record, text, transcript, contribution or input of a run outside it). The runs
/// of the pass outside it find what they would without it.
pub(crate) fn probing<R>(ctx: &Context, f: impl FnOnce() -> R) -> R {
    let moment = Moment::of(ctx);
    with(ctx, &moment, |memory| memory.measuring.push(Open::Probe));
    let (out, _) = draft(ctx, f, |_| false);
    with(ctx, &moment, |memory| {
        if let Some(at) = memory.measuring.iter().rposition(|open| matches!(open, Open::Probe)) {
            memory.measuring.remove(at);
        }
    });
    out
}

/// The measure calls component `id` got in this run (`calls`: each with the inputs it read, `measure_call`, and its
/// answer). A measuring run adds them to the innermost body's transcript. A real run inside a body whose records a
/// kept transcript gave checks each call the transcript holds for the component, once per pass: a kept call this run
/// made too (same proposal and room, no inputs read besides the room) compares with this run's answer, and any other
/// is asked again (`ask`) under the inputs it read. A measuring run of a leaf with no entry open (one behind a memoized
/// view's boundary) notes its `Proposal::Min` answer as the body's least for it (`note_least`); a real run also checks
/// that kept least (`check_least`), which asks the leaf for `Proposal::Min` again when the run made no such call.
/// `ask` runs outside the memory's lock.
pub(crate) fn leaf_call(ctx: &Context, id: Id, calls: &mut [Call], mut ask: impl FnMut(Proposal, Option<f32>) -> Vec2) {
    let moment = Moment::of(ctx);
    if !real(ctx) {
        with(ctx, &moment, |memory| {
            if let Some(leaf) = memory.leaf(id) {
                let kept = &mut leaf.calls;
                for call in calls {
                    if !kept.iter().any(|kept| kept.proposal == call.proposal && kept.room == call.room) {
                        let inputs = std::mem::take(&mut call.inputs);
                        kept.push(Call { proposal: call.proposal, room: call.room, inputs, took: call.took });
                    }
                }
            } else if let Some(min) = calls.iter().find(|call| call.proposal == Proposal::Min) {
                memory.note_least(id, (min.took, min.inputs.clone()));
            }
        });
        return;
    }
    check_least(ctx, &moment, id, calls, &mut ask);
    check(ctx, &moment, id, calls, ask);
}

/// A real run of a leaf behind a memoized view's boundary, whose least the body around the view kept apart from its
/// components' entries (`note_least`): the leaf's `Proposal::Min` answer now is compared with that kept least, once per
/// pass, so a least that changed (new props of the view) makes the body measure again instead of sizing the leaf by
/// the old one (`fill_least`). A least whose call read inputs besides the room is asked again under the inputs it read
/// (`read_input`), as a kept call is in `check`. A changed least drops the transcript that kept it, even past a boundary
/// between the leaf and that body (a row's hosted controls): the body's next run notes the least again, so the pass
/// settles.
fn check_least(ctx: &Context, moment: &Moment, id: Id, made: &[Call], ask: &mut impl FnMut(Proposal, Option<f32>) -> Vec2) {
    let kept = with(ctx, moment, |memory| {
        if memory.checking().is_some() {
            return None;
        }
        let scope = memory.scopes.iter_mut().rev().find(|scope| scope.served.is_some())?;
        let transcript = scope.served.clone()?;
        let (took, inputs) = transcript.least.get(&id)?;
        let (took, read) = (*took, !inputs.is_empty());
        scope.visited.insert(id).then_some((transcript, took, read, scope.body))
    });
    let Some((transcript, kept, read, body)) = kept else { return };
    let tolerance = measure_tolerance(crate::runtime::egui::scale::pixels_per_point(ctx));
    let made = made.iter().find(|made| !read && made.proposal == Proposal::Min && made.room.is_none());
    let now = match made {
        Some(made) => made.took,
        None => {
            with(ctx, moment, |memory| memory.replaying.push(Replay::Least(transcript, id)));
            let now = ask(Proposal::Min, None);
            with(ctx, moment, |memory| memory.replaying.pop());
            now
        }
    };
    if (now - kept).abs().max_elem() > tolerance {
        mismatch(ctx, moment, (id, body), "its least is not the kept one");
    }
}

fn check(ctx: &Context, moment: &Moment, id: Id, made: &[Call], mut ask: impl FnMut(Proposal, Option<f32>) -> Vec2) {
    let transcript = with(ctx, moment, |memory| {
        let scope = memory.scopes.last_mut()?;
        if !scope.visited.insert(id) {
            return None;
        }
        // The measuring run of this pass did not show the component: it was added since that run, or only a real run
        // shows it (it waits for a canvas's space). A discard pass would not show the second kind either, so none is
        // asked for: the body measures again in the next frame, which counts the first kind.
        if scope.fresh.as_ref().is_some_and(|fresh| !fresh.leaves.contains_key(&id)) {
            memory.invalidate_changed(moment.frame, None, true);
            return None;
        }
        scope.served.clone()
    });
    let Some(transcript) = transcript else { return };
    let tolerance = measure_tolerance(crate::runtime::egui::scale::pixels_per_point(ctx));
    // A component the transcript does not hold was added; one that answers differently under the inputs it read then
    // changed. An input that changed since (a shared column a later row widened in the measuring run's sweep) is not a
    // change of this component: the input's own records and reports are checked where they are made.
    // Formatted only on a mismatch: most checks hold, and this runs for every served leaf.
    let mut why: Option<String> = None;
    let same = transcript.leaves.get(&id).is_some_and(|leaf| {
        leaf.calls.iter().enumerate().all(|(at, call)| {
            let made = made.iter().find(|made| call.inputs.is_empty() && made.proposal == call.proposal && made.room == call.room);
            let now = match made {
                Some(made) => made.took,
                None => {
                    with(ctx, moment, |memory| memory.replaying.push(Replay::Call(transcript.clone(), id, at)));
                    let now = ask(call.proposal, call.room);
                    with(ctx, moment, |memory| memory.replaying.pop());
                    now
                }
            };
            let same = (now - call.took).abs().max_elem() <= tolerance;
            if !same {
                let (proposal, room, kept, inputs, asked) = (call.proposal, call.room, call.took, call.inputs.len(), made.is_none());
                why = Some(format!("{proposal:?} in {room:?} answers {now:?} where it kept {kept:?} ({inputs} inputs read, asked again: {asked})"));
            }
            same
        })
    });
    if !same {
        mismatch(ctx, moment, (id, None), why.as_deref().unwrap_or("the transcript does not hold it"));
    }
}

/// The real run found `what` changed from its kept transcript: drops that of `body` (the one that kept it, when that is
/// not open around the run up to a boundary) and those the run is inside. The ask is gated by repeat changes of
/// `what` ([`Entries::ask_for_change`]), least mismatches (`body` set, `check_least`) included: a first least
/// change still asks and places in the same frame, while a least changing every frame behind its boundary is a
/// repeat like any other change and settles on the next pass the gated repaint schedules.
fn mismatch(ctx: &Context, moment: &Moment, (what, body): (Id, Option<Id>), why: &str) {
    log::debug!(target: sizing::RERUN_LOG, "a kept transcript changed at {what:?}: {why}");
    #[cfg(feature = "testing")]
    if std::env::var_os("CRAFT_UI_TRACE_KEPT").is_some() {
        eprintln!("layout memory: a kept transcript changed at {what:?}: {why}\n{}", std::backtrace::Backtrace::force_capture());
    }
    with(ctx, moment, |memory| {
        let ask = memory.ask_for_change(what);
        if !ask {
            memory.gate();
        }
        if let Some(at) = body {
            memory.stamp_change(at);
        }
        memory.stamp_enclosing(body);
        // A gated least mismatch hole-keeps where a gated leaf mismatch drops: the body around the view
        // keeps serving, with the view's body as a hole the next pass runs fresh, which re-notes the
        // least and re-places the leaf — dropping the transcript instead would leave the view's own
        // memoized output serving its stale rect under the new allocation.
        memory.invalidate_changed(moment.frame, body, !ask && body.is_none());
        if ask {
            memory.ask_discard();
        }
    });
}

/// Component `id` fills the main axis `axis` of the body `body` it sits in. A measuring run adds it to `body`'s
/// transcript; a real run checks that the transcript says so.
pub(crate) fn leaf_fill(ctx: &Context, id: Id, body: Id, axis: Axis) {
    let moment = Moment::of(ctx);
    let measuring = !real(ctx);
    let same = with(ctx, &moment, |memory| {
        if measuring {
            if let Some(Open::Body { id: open, .. }) = memory.transcript()
                && *open == body
                && let Some(leaf) = memory.leaf(id)
            {
                leaf.fill = Some(axis);
            }
            return true;
        }
        let Some(scope) = memory.checking().filter(|scope| scope.body == Some(body)) else { return true };
        scope.fills.insert(id);
        scope.served.as_ref().is_some_and(|transcript| transcript.leaves.get(&id).is_some_and(|leaf| leaf.fill == Some(axis)))
    });
    if !same {
        mismatch(ctx, &moment, (id, None), "its fill is not the kept one");
    }
}

/// The least component `id` takes along `axis` in the body whose main axis it fills: the `Proposal::Min` answer its
/// body's first sweep asked of it (`layout::counting_fills`), as the transcript of that body holds it. A measuring run
/// reads the transcript open now; a real run the one its content scope is checked against, or the one this pass's
/// measuring run left. 0 when the body asked it none. The answer is the transcript's, so it is asked again only when
/// the body measures again; for a leaf behind a memoized view's boundary the answer is the least the body noted apart
/// from the transcript's leaves (`note_least`), which a real run of the leaf asks again (`check_least`).
pub(crate) fn fill_least(ctx: &Context, id: Id, axis: Axis) -> f32 {
    fn least_of(leaf: &Leaf, axis: Axis) -> Option<f32> {
        let call = leaf.calls.iter().find(|call| call.proposal == Proposal::Min)?;
        Some(if axis == Axis::X { call.took.x } else { call.took.y })
    }
    let moment = Moment::of(ctx);
    let measuring = !real(ctx);
    with(ctx, &moment, |memory| {
        let least = if measuring {
            match memory.transcript() {
                Some(Open::Body { leaves, .. }) => leaves.get(&id).and_then(|leaf| least_of(leaf, axis)),
                _ => None,
            }
        } else {
            let scope = memory.scopes.last();
            let transcript = scope.and_then(|scope| scope.served.as_ref().or(scope.fresh.as_ref()));
            transcript.and_then(|transcript| transcript.leaves.get(&id)).and_then(|leaf| least_of(leaf, axis))
        };
        // A leaf inside a memoized view measures behind the view's boundary: the innermost body around the view holds
        // its least apart from its components' entries (`note_least`).
        let in_view = || {
            let took = if measuring {
                memory.measuring.iter().rev().find_map(|open| match open {
                    Open::Body { least, .. } => Some(least.get(&id).map(|least| least.0)),
                    _ => None,
                })?
            } else {
                memory.scopes.iter().rev().find_map(|scope| scope.served.as_ref().or(scope.fresh.as_ref()))?.least.get(&id).map(|least| least.0)
            }?;
            Some(if axis == Axis::X { took.x } else { took.y })
        };
        least.or_else(in_view).unwrap_or(0.0)
    })
}

/// What a real run found under `id` for the innermost body that does not come from a component: a region's size, a
/// lazy row's extent. The pass that measured the body keeps it; a pass its kept transcript serves compares.
pub(crate) fn backstop(ctx: &Context, id: Id, took: Vec2) {
    if !real(ctx) {
        return;
    }
    let moment = Moment::of(ctx);
    let tolerance = measure_tolerance(crate::runtime::egui::scale::pixels_per_point(ctx));
    let same = with(ctx, &moment, |memory| {
        let Some(scope) = memory.scopes.last() else { return true };
        if let Some(fresh) = &scope.fresh {
            fresh.real.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get_or_insert_default().insert(id, took);
            return true;
        }
        let Some(served) = &scope.served else { return true };
        let real = served.real.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        real.as_ref().is_none_or(|real| real.get(&id).is_some_and(|was| (*was - took).abs().max_elem() <= tolerance))
    });
    if !same {
        mismatch(ctx, &moment, (id, None), "its real extent is not the kept one");
    }
}

/// Compare the footprint of a view the fresh sizing sweep skipped with its newly visible content.
pub(crate) fn wrapping_footprint_changed(ctx: &Context, id: Id, planned: Vec2, took: Vec2) -> bool {
    let tolerance = measure_tolerance(crate::runtime::egui::scale::pixels_per_point(ctx));
    let changed = (planned - took).abs().max_elem() > tolerance;
    if changed {
        mismatch(ctx, &Moment::of(ctx), (id, None), "a newly visible view changed the wrapping line's footprint");
    }
    changed
}

/// What a measuring run of this pass found under `id`, or a kept transcript gave this pass; `None` when neither.
pub(crate) fn measured(ctx: &Context, id: Id) -> Option<Measured> {
    with_measured(ctx, |read| read(id))
}

/// Reads several measurements from one pass and one visit to the viewport's records. Like [`peeking`], this holds
/// the service lock while `f` runs: only consult the reader and local data in that callback.
pub(crate) fn with_measured<R>(ctx: &Context, f: impl FnOnce(&dyn Fn(Id) -> Option<Measured>) -> R) -> R {
    let moment = Moment::of(ctx);
    with(ctx, &moment, |memory| {
        f(&|id| match memory.measured.get(&id).filter(|found| found.pass == moment.pass && !memory.probing()) {
            Some(Found { recorded: Recorded::Measured(measured), .. }) => Some(*measured),
            _ => None,
        })
    })
}

/// Whether a column one of `reads` names has another width in this pass than the run read: the width this pass's
/// measuring runs (or a kept transcript) recorded for it. A column this pass did not measure holds: its rows read what
/// the run read.
pub(crate) fn columns_moved(ctx: &Context, reads: &[crate::runtime::replay::ColumnRead]) -> bool {
    if reads.is_empty() {
        return false;
    }
    let tolerance = measure_tolerance(crate::runtime::egui::scale::pixels_per_point(ctx));
    with_measured(ctx, |lookup| reads.iter().any(|read| lookup(read.column).is_some_and(|now| (now.took.x - read.width).abs() > tolerance)))
}

#[cfg(feature = "suite")]
#[crate::testing::trial]
fn replay_checks_all_columns_in_one_visit_to_this_pass() {
    use crate::runtime::{memory::unique, pass_state::unbound_reads, replay::ColumnRead};
    use crate::testing::Frames;

    let mut frames = Frames::new();
    let mut room = Vec2::ZERO;
    frames.frame(vec![], |ui| room = ui.available_size());
    let ctx = &frames.ctx;
    let left = unique("left column");
    let right = unique("right column");
    let set = |id, width| emit_record(ctx, id, Measured::new(room, Vec2::new(width, room.y)));
    let third = room.x / 3.0;
    set(left, third);
    set(right, third);
    let columns = [ColumnRead::new(left, third), ColumnRead::new(right, third)];
    let visits = |reads: &[ColumnRead]| {
        let before = unbound_reads();
        assert!(!columns_moved(ctx, reads));
        unbound_reads() - before
    };
    assert_eq!(visits(&columns), visits(&columns[..1]), "a longer unchanged row needs no extra pass lookup");
    set(right, 2.0 * third);
    assert!(columns_moved(ctx, &columns), "a changed later column invalidates replay");
    probing(ctx, || assert!(!columns_moved(ctx, &columns), "a probe sees no records"));
    assert!(columns_moved(ctx, &columns), "the probe left the changed width intact");
    frames.frame(vec![], |_| {});
    assert!(!columns_moved(&frames.ctx, &columns), "the next pass cannot reuse the changed width");
}

/// What a kept transcript gave this pass under `id`, while no run of this pass has recorded it since; `None` otherwise.
pub(crate) fn kept_measured(ctx: &Context, id: Id) -> Option<Measured> {
    let moment = Moment::of(ctx);
    let pass = moment.pass;
    with(ctx, &moment, |memory| match memory.measured.get(&id).filter(|found| found.pass == pass && found.kept.is_some() && !memory.probing()) {
        Some(Found { recorded: Recorded::Measured(measured), .. }) => Some(*measured),
        _ => None,
    })
}

/// What a row's shrink step of this pass gave the unit under `id` ([`emit_shrink`]): its width as a measure and
/// whether it narrowed or dropped the unit.
pub(crate) fn shrink(ctx: &Context, id: Id) -> Option<(Measured, ShrinkGiven)> {
    let moment = Moment::of(ctx);
    let pass = moment.pass;
    with(ctx, &moment, |memory| match memory.measured.get(&id).filter(|found| found.pass == pass && !memory.probing()) {
        Some(Found { recorded: Recorded::Shrink(measured, given), .. }) => Some((*measured, *given)),
        _ => None,
    })
}

/// Whether a run of this pass, not a kept transcript, recorded what serves under `id`.
pub(crate) fn run_found(ctx: &Context, id: Id) -> bool {
    let moment = Moment::of(ctx);
    let pass = moment.pass;
    with(ctx, &moment, |memory| !memory.probing() && memory.measured.get(&id).is_some_and(|found| found.pass == pass && found.kept.is_none()))
}

/// Runs `f` without reusing kept transcripts (`kept_serves`). A measurement from this pass serves a body inside
/// `f` only when the inputs match exactly. A row uses this when its counting sweep measured a content-sized column
/// without a width constraint. Its next sweep gives the column an assigned width for its held children.
pub(crate) fn measuring_afresh<R>(ctx: &Context, f: impl FnOnce() -> R) -> R {
    struct Afresh<'a> {
        ctx: &'a Context,
        moment: &'a Moment,
        before: usize,
    }

    impl Drop for Afresh<'_> {
        fn drop(&mut self) {
            with(self.ctx, self.moment, |memory| memory.afresh = self.before);
        }
    }

    let moment = Moment::of(ctx);
    let before = with(ctx, &moment, |memory| {
        let before = memory.afresh;
        memory.afresh += 1;
        before
    });
    let _afresh = Afresh { ctx, moment: &moment, before };
    f()
}

pub(crate) fn measures_afresh(ctx: &Context) -> bool {
    with(ctx, &Moment::of(ctx), |memory| memory.afresh > 0)
}

#[cfg(feature = "suite")]
#[crate::testing::trial]
fn measuring_afresh_restores_the_outer_scope_after_unwinding() {
    let ctx = Context::default();
    let depth = || with(&ctx, &Moment::of(&ctx), |memory| memory.afresh);
    measuring_afresh(&ctx, || {
        assert_eq!(depth(), 1);
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            measuring_afresh(&ctx, || std::panic::resume_unwind(Box::new("measurement interrupted")));
        }));
        assert!(unwound.is_err());
        assert_eq!(depth(), 1);
    });
    assert_eq!(depth(), 0);
}

/// Whether the transcript kept for `id` was measured under a key of type `K` that `matches` accepts.
pub(crate) fn run_key_matches<K: Send + Sync + 'static>(ctx: &Context, id: Id, matches: impl FnOnce(&K) -> bool) -> bool {
    with(ctx, &Moment::of(ctx), |memory| memory.kept.get(&id).and_then(|kept| kept.transcript.key.downcast_ref::<K>()).is_some_and(matches))
}

/// The individual measurements in the body's transcript and its nested bodies, ordered by component id.
pub(crate) fn content_measurements(ctx: &Context, body: Id) -> Vec<(Id, Vec<Vec2>)> {
    with(ctx, &Moment::of(ctx), |memory| {
        let mut content = Vec::new();
        let mut pending = memory.kept.get(&body).map(|kept| kept.transcript.clone()).into_iter().collect::<Vec<_>>();
        while let Some(transcript) = pending.pop() {
            content.extend(transcript.leaves.iter().map(|(id, leaf)| (*id, leaf.calls.iter().map(|call| call.took).collect())));
            pending.extend(transcript.items.iter().filter_map(|item| match item {
                Item::Body(_, transcript) => Some(transcript.clone()),
                _ => None,
            }));
        }
        content.sort_unstable_by_key(|(id, _)| id.value());
        content
    })
}

/// Opens the measuring run of `body`: what it hands forward until `end_measure` becomes its transcript.
pub(crate) fn begin_measure(ctx: &Context, body: Id) {
    let moment = Moment::of(ctx);
    with(ctx, &moment, |memory| {
        memory.measuring.push(Open::Body {
            id: body,
            items: Vec::new(),
            leaves: IdMap::default(),
            least: IdMap::default(),
            inputs: Inputs::default(),
            read: Read::default(),
        })
    });
}

/// Notes what `note` notes for every body whose run is open now, behind boundaries too: in each body's measuring run
/// open, and in the frame's live record of each body whose content scope is open in a real run, since a rerun that
/// takes that real run's kept transcript does not run a measurement nested in it again.
fn note_open_reads(ctx: &Context, note: impl Fn(&mut Read)) {
    let moment = Moment::of(ctx);
    let measuring = crate::runtime::measure::active(ctx);
    with(ctx, &moment, |memory| {
        for open in memory.measuring.iter_mut().filter(|_| measuring) {
            if let Open::Body { read, .. } = open {
                note(read);
            }
        }
        let Entries { scopes, live, .. } = memory;
        for body in scopes.iter().filter_map(|scope| scope.body) {
            let (frame, read) = live.entry(body).or_insert_with(|| (moment.frame, Read::default()));
            if *frame != moment.frame {
                (*frame, *read) = (moment.frame, Read::default());
            }
            note(read);
        }
    });
}

/// Keeps geometry dependencies from measuring runs even when the measurement is replayed.
pub(crate) fn note_app_values(ctx: &Context, reads: &[TypeId]) {
    let moment = Moment::of(ctx);
    with(ctx, &moment, |memory| {
        if let Some(handing) = memory.handing_app_values.last_mut() {
            extend_app_value_reads(handing, reads);
        }
        if let Some(Open::Body { read, .. }) = memory.transcript() {
            extend_app_value_reads(&mut read.app_values, reads);
        }
    });
}

/// Whether a read of `input` can see another value in a rerun of the same frame: every input but the keymap, the
/// keyboard layout, the caret blink and the window facts, which stay for the frame.
pub(crate) fn senses(input: Input) -> bool {
    !matches!(input, Input::Keymap | Input::Keyboard | Input::Caret | Input::Shell | Input::SafeRect)
}

/// Notes that the running code read the framework input `input`: when it [`senses`] it, a rerun measures every body
/// whose run is open around the read again instead of taking its kept transcript.
pub(crate) fn note_sensed(ctx: &Context, input: Input) {
    if senses(input) {
        note_open_reads(ctx, |read| read.sensed = true);
    }
}

/// Notes what a replayed memoized view's run read, the bindings `reads` and a framework input when `sensed`, as the
/// run itself would have noted it.
pub(crate) fn note_replayed(ctx: &Context, reads: &[BindKey], sensed: bool) {
    if reads.is_empty() && !sensed {
        return;
    }
    note_open_reads(ctx, |read| {
        read.bindings.extend(reads.iter().copied());
        read.sensed |= sensed;
    });
}

/// Notes that the running code read the binding `key`: a rerun after an edit that reaches it measures every body
/// whose run is open around the read again.
pub(crate) fn note_read(ctx: &Context, key: BindKey) {
    note_open_reads(ctx, |read| {
        read.bindings.insert(key);
    });
}

/// Closes the measuring run of `body` and keeps its transcript under the inputs `key` it ran under, in `placement`
/// among them (`Transcript::placement`).
pub(crate) fn end_measure<K: PartialEq + Send + Sync + 'static, P: PartialEq + Send + Sync + 'static>(ctx: &Context, body: Id, key: K, placement: P) {
    crate::runtime::replay::note_layout_keep(ctx, body);
    let moment = Moment::of(ctx);
    let tolerance = measure_tolerance(crate::runtime::egui::scale::pixels_per_point(ctx));
    with(ctx, &moment, |memory| {
        let Some(at) = memory.measuring.iter().rposition(|open| matches!(open, Open::Body { id, .. } if *id == body)) else { return };
        let Open::Body { items, leaves, least, read, .. } = memory.measuring.remove(at) else { return };
        let read = read.with_nested(&items);
        let last_measure =
            memory.kept.get(&body).map(|kept| kept.transcript.clone()).filter(|last| last.placement.downcast_ref::<P>() == Some(&placement));
        let transcript =
            Arc::new(Transcript { key: Box::new(key), placement: Box::new(placement), items, leaves, least, read, real: Mutex::new(None) });
        check_hole(memory, moment.frame, body, &transcript, last_measure, tolerance);
        let served = memory.served.remove(&body);
        let last = memory.kept.remove(&body);
        // A hole whose content changed again since its last run keeps changing: it measures in its own run in the next
        // frame too, rather than taking a transcript its real run would find changed.
        let again = memory.holes.contains_key(&body) && last.as_ref().is_some_and(|last| leaves_differ(&last.transcript, &transcript, tolerance));
        let moved = if again { Some(moment.frame) } else { last.as_ref().and_then(|last| last.moved) };
        // The nested bodies whose content changes still measure in their own runs when the transcript serves.
        if again {
            memory.last_moved = Some(moment.frame);
        }
        let holes = if memory.last_moved.is_some_and(|frame| frame + 1 >= moment.frame) {
            unsettled(&memory.kept, &transcript, moment.frame)
        } else {
            IdSet::default()
        };
        let kept = Kept {
            transcript: transcript.clone(),
            aliases: Vec::new(),
            valid: true,
            holes,
            opened: None,
            verified: Vec::new(),
            moved,
            touched: moment.frame,
        };
        memory.kept.insert(body, kept);
        if let Some(draft) = memory.drafts.last_mut() {
            draft.undo.push(Undo::Kept(body, last, served));
        }
        memory.push(Item::Body(body, transcript));
    });
}

/// The records `body`'s measuring run of this pass left also serve the inputs `key` (a real run offers its body other
/// inputs than an enclosing measuring run did, and the records still serve them): a later pass offering `key` takes the
/// transcript too.
pub(crate) fn kept_also_under<K: PartialEq + Send + Sync + 'static>(ctx: &Context, body: Id, key: K) {
    let moment = Moment::of(ctx);
    let pass = moment.pass;
    with(ctx, &moment, |memory| {
        let fresh = memory.measured.get(&body).is_some_and(|found| found.pass == pass && found.kept.is_none());
        let Some(kept) = memory.kept.get_mut(&body).filter(|_| fresh) else { return };
        if !kept.under(&key) && kept.aliases.len() < 2 {
            kept.aliases.push(Box::new(key));
            if let Some(draft) = memory.drafts.last_mut() {
                draft.undo.push(Undo::Alias(body));
            }
        }
    });
}

/// Which kept transcripts the running pass may take.
enum Reuse {
    /// Every one: a frame's first pass, or a rerun only a changed size asked for.
    All,
    /// None: a rerun for an app's own reason, a held update or a discard egui was asked for directly, or one after an
    /// edit of a value content can also read without the framework seeing it (a bound place, a tracked field, kept or
    /// saved state). Such a rerun can show state no read record holds.
    None,
    /// Those whose run read nothing this frame's edits reach and no framework input: a rerun for input, or after edits
    /// only of values content reads through the framework (an inspection record, a command state, a focused edit).
    Unchanged(Vec<BindKey>),
}

fn reuse(ctx: &Context) -> Reuse {
    let Some(reasons) = sizing::rerun_reasons(ctx) else { return Reuse::All };
    let untracked = |reason: &sizing::Rerun| matches!(reason, sizing::Rerun::App(_) | sizing::Rerun::HeldUpdate);
    if reasons.is_empty() || reasons.iter().any(untracked) || sizing::rerun_has_foreign(ctx) {
        return Reuse::None;
    }
    if reasons.iter().all(|reason| *reason == sizing::Rerun::Layout) {
        return Reuse::All;
    }
    let edited = crate::runtime::lazy::edited_in_frame(ctx);
    let mediated = |edit: &BindKey| matches!(edit, BindKey::Record(_) | BindKey::Command(..) | BindKey::FocusedEdit(_));
    if !edited.iter().all(mediated) {
        return Reuse::None;
    }
    Reuse::Unchanged(edited)
}

/// [`reuse`] for the running pass, worked out once per pass and edit serial.
fn pass_reuse(ctx: &Context, moment: &Moment) -> Arc<Reuse> {
    let at = (moment.pass, crate::runtime::lazy::edits(ctx));
    if let Some(reuse) = with(ctx, moment, |memory| memory.reuse.as_ref().filter(|(key, _)| *key == at).map(|(_, reuse)| reuse.clone())) {
        return reuse;
    }
    let reuse = Arc::new(reuse(ctx));
    with(ctx, moment, |memory| memory.reuse = Some((at, reuse.clone())));
    reuse
}

/// Whether `body`, offered the inputs `key`, takes its kept transcript in this pass instead of measuring: the inputs
/// are the ones it measured under, no real run since found its content changed, the content did not change in this
/// frame or the last, and the run read nothing the pass shows anew (`reuse`). When it does, the transcript's records serve this pass,
/// its contributions are made again, and the bodies nested in it take theirs as well.
///
/// Only the outermost measuring run takes a kept transcript (a body's own measuring run, from its real run). Inside an
/// enclosing measuring run every body runs its content, so a show call runs its closure and returns its result.
pub(crate) fn kept_serves<K: PartialEq + Send + Sync + 'static>(ctx: &Context, body: Id, key: &K) -> bool {
    if !crate::runtime::measure::outermost(ctx) {
        return false;
    }
    let moment = Moment::of(ctx);
    let reuse = pass_reuse(ctx, &moment);
    if matches!(*reuse, Reuse::None) {
        return false;
    }
    crate::runtime::replay::note_layout_keep(ctx, body);
    let pass = moment.pass;
    let tolerance = measure_tolerance(crate::runtime::egui::scale::pixels_per_point(ctx));
    let replay = with(ctx, &moment, |memory| {
        if memory.probing() || memory.afresh > 0 {
            return None;
        }
        // An enclosing body's transcript gave this body's records already, when the inputs are the ones it ran under
        // there; else its own kept transcript (from a run at the inputs of its own real run) may serve.
        if let Some(transcript) = memory.served.get(&body).cloned()
            && (transcript.key.downcast_ref::<K>() == Some(key)
                || memory.kept.get(&body).is_some_and(|kept| Arc::ptr_eq(&kept.transcript, &transcript) && kept.under(key)))
        {
            memory.push(Item::Body(body, transcript.clone()));
            return Some((Vec::new(), transcript));
        }
        let kept = memory.kept.get_mut(&body)?;
        let settled = kept.moved.is_none_or(|frame| frame + 1 < moment.frame);
        let unchanged = match &*reuse {
            Reuse::Unchanged(edited) => {
                let live = memory.live.get(&body).filter(|(frame, _)| *frame == moment.frame);
                kept.transcript.read.unchanged_by(edited) && live.is_none_or(|(_, read)| read.unchanged_by(edited))
            }
            Reuse::All | Reuse::None => true,
        };
        if !settled
            || !kept.valid
            || !kept.under(key)
            || !unchanged
            || kept.opened == Some(moment.frame)
            || (!kept.holes.is_empty() && hole_contributes(&kept.transcript, &kept.holes, false))
        {
            return None;
        }
        kept.touched = moment.frame;
        let transcript = kept.transcript.clone();
        let holes = kept.holes.clone();
        // This body may itself be a hole a transcript further out served around.
        check_hole(memory, moment.frame, body, &transcript, None, tolerance);
        let mut contributions = Vec::new();
        // A body in `holes`, and every body inside it, measures in its own run: its records serve the placements
        // around it, and its run, or its own kept transcript, is checked against them (`check_hole`).
        let mut open = Vec::new();
        let mut next = Some((body, transcript.clone(), false));
        while let Some((id, transcript, hole)) = next {
            if !hole {
                memory.served.insert(id, transcript.clone());
            }
            if let Some(kept) = memory.kept.get_mut(&id) {
                kept.touched = moment.frame;
            }
            // Append children to the same stack and reverse just that suffix. This keeps nested bodies in
            // first-wins order without a scratch vector per parent or any allocation for a childless root.
            let nested = open.len();
            for item in &transcript.items {
                match item {
                    Item::Record(at, recorded) => {
                        memory.measured.insert(*at, Found { pass, recorded: recorded.clone(), kept: Some(body) });
                    }
                    Item::Contribute(contribution) => contributions.push(contribution.clone()),
                    Item::Body(at, inner) => {
                        let opens = !hole && holes.contains(at);
                        if opens {
                            let several = memory.holes.get(at).is_some_and(|hole| hole.from == body);
                            // Another transcript's hole for the same body, not yet checked, is replaced: that
                            // transcript is not checked against a run, so it measures again at the end of the pass. A
                            // hole it holds several times is replaced even by the same records: one run does not
                            // check every one.
                            let displaced = memory
                                .holes
                                .get(at)
                                .filter(|hole| hole.from != body && !hole.checked && (hole.several || !Arc::ptr_eq(&hole.was, inner)))
                                .map(|hole| hole.from);
                            if let Some(from) = displaced {
                                memory.displaced.push(from);
                            }
                            let before = memory.holes.insert(*at, Hole { from: body, was: inner.clone(), several, checked: false });
                            if let Some(draft) = memory.drafts.last_mut() {
                                draft.undo.push(Undo::HoleOpen(*at, before, displaced.is_some()));
                            }
                        }
                        open.push((*at, inner.clone(), hole || opens));
                    }
                }
            }
            open[nested..].reverse();
            next = open.pop();
        }
        memory.push(Item::Body(body, transcript.clone()));
        Some((contributions, transcript))
    });
    let Some((contributions, transcript)) = replay else { return false };
    crate::runtime::replay::note_app_values(ctx, &transcript.read.app_values);
    if contributions.is_empty() {
        return true;
    }
    guard::emitting(|| {
        for contribution in &contributions {
            contribution.apply(ctx);
        }
    });
    // A memoized view's sizing run around the body hands them forward as if the body had run.
    with(ctx, &moment, |memory| {
        if let Some(handing) = memory.handing.last_mut() {
            handing.extend(contributions.into_iter().map(Handing::Contribute));
        }
    });
    true
}

#[cfg(feature = "suite")]
#[crate::testing::trial]
fn replay_visits_nested_bodies_before_later_siblings() {
    use crate::runtime::{measure::measuring, memory::unique};
    use crate::testing::Frames;

    let mut frames = Frames::new();
    let root = unique("root");
    let left = unique("left");
    let inner = unique("inner");
    let right = unique("right");
    let output = unique("shared output");
    let mut room = Vec2::ZERO;
    frames.frame(vec![], |ui| room = ui.available_size());
    let early = Measured::new(room, room / 3.0);
    let last = Measured::new(room, room / 2.0);
    frames.frame(vec![], |ui| {
        let ctx = ui.ctx();
        measuring(ctx, || {
            begin_measure(ctx, root);
            begin_measure(ctx, left);
            begin_measure(ctx, inner);
            emit_record(ctx, output, early);
            end_measure(ctx, inner, (), ());
            end_measure(ctx, left, (), ());
            begin_measure(ctx, right);
            emit_record(ctx, output, last);
            end_measure(ctx, right, (), ());
            end_measure(ctx, root, (), ());
            assert_eq!(measured(ctx, output), Some(last));
        });
    });
    frames.frame(vec![], |ui| {
        let ctx = ui.ctx();
        measuring(ctx, || {
            assert!(!probing(ctx, || kept_serves(ctx, root, &())));
            assert!(!measuring_afresh(ctx, || kept_serves(ctx, root, &())));
            assert!(measured(ctx, output).is_none());
            assert!(kept_serves(ctx, root, &()));
            assert_eq!(measured(ctx, output), Some(last), "replay must keep the later sibling's record");
        });
    });
}

/// Opens a content scope of the real run: `body`'s content, or (`None`) content the enclosing body's measure does not
/// count component by component. `boundary`: a change found inside does not reach the bodies outside.
pub(crate) fn open_content(ctx: &Context, body: Option<Id>, boundary: bool) {
    let moment = Moment::of(ctx);
    let pass = moment.pass;
    with(ctx, &moment, |memory| {
        let own = body.and_then(|body| memory.served.get(&body).cloned());
        let fresh = own.is_none().then(|| body.and_then(|body| memory.kept.get(&body))).flatten().and_then(|kept| {
            let fresh = memory.measured.get(&body?).is_some_and(|found| found.pass == pass && found.kept.is_none());
            fresh.then(|| kept.transcript.clone())
        });
        // A hole that took all of a narrower room is checked against what the transcript around it holds, at the wider
        // rooms that placed it, even when its own transcript served; a fresh transcript of it still takes the real
        // extents (`backstop`).
        let served = body.and_then(|body| memory.verifying.get(&body).cloned()).or(own);
        memory.scopes.push(Scope { body, boundary: boundary || body.is_none(), served, fresh, ..Scope::boundary() });
    });
}

/// Closes the innermost content scope, after `regions` (what the real run found for the body's regions) joined its
/// backstop. A component the kept transcript holds that the real run did not ask was removed.
pub(crate) fn close_content(ctx: &Context, regions: &[(Id, Vec2)]) {
    for (id, took) in regions {
        backstop(ctx, *id, *took);
    }
    let moment = Moment::of(ctx);
    let tolerance = measure_tolerance(crate::runtime::egui::scale::pixels_per_point(ctx));
    with(ctx, &moment, |memory| {
        let Some(mut scope) = memory.scopes.pop() else { return };
        let Some(served) = &scope.served else { return };
        let made = report_set(served.items.iter().filter_map(Item::report).collect(), tolerance);
        // What the real run reported to the aggregators around its rows is what the measuring run did.
        let reports_differ = reports_differ(&made, &report_set(std::mem::take(&mut scope.reported), tolerance), tolerance);
        let removed = reports_differ
            || served
                .leaves
                .iter()
                .any(|(id, leaf)| (!leaf.calls.is_empty() && !scope.visited.contains(id)) || (leaf.fill.is_some() && !scope.fills.contains(id)));
        if removed {
            #[cfg(feature = "testing")]
            if std::env::var_os("CRAFT_UI_TRACE_KEPT").is_some() {
                eprintln!("layout memory: a component of {:?} did not run", scope.body);
            }
            memory.changed(moment.frame, scope.body);
        }
    });
}

/// Starts a size tween under `id` that readers evaluate at their clock. It asks for no discard pass: the
/// size changes by design while it runs.
#[cfg_attr(not(feature = "testing"), expect(dead_code, reason = "size tweens are used by the body step"))]
pub(crate) fn tween(ctx: &Context, id: Id, from: Vec2, to: Vec2, duration: f64) {
    let moment = Moment::of(ctx);
    with(ctx, &moment, |memory| {
        let entry = memory.entries.entry(id).or_default();
        entry.touched = moment.frame;
        entry.value = Some(Value::Tween(SizeTween::new(from, to, moment.now, duration)));
    });
}

/// Whether a tween under `id` has not reached its end.
#[cfg_attr(not(feature = "testing"), expect(dead_code, reason = "size tweens are used by the body step"))]
pub(crate) fn is_animating(ctx: &Context, id: Id) -> bool {
    let moment = Moment::of(ctx);
    with(ctx, &moment, |memory| {
        memory.entries.get(&id).is_some_and(|entry| matches!(entry.value, Some(Value::Tween(tween)) if !tween.is_done(moment.now)))
    })
}

/// Drops every kept measurement, so the next pass measures each body as a first pass would.
#[cfg(feature = "testing")]
pub fn forget_kept(ctx: &Context) {
    let moment = Moment::of(ctx);
    with(ctx, &moment, |memory| {
        memory.kept.clear();
        memory.served.clear();
    });
}

/// Runs `f` as a memoized view's sizing run and returns the ids of the texts and widths it handed forward and the
/// leasts it noted, in order.
#[cfg(feature = "testing")]
pub fn sizing_run_hands<R>(ctx: &Context, f: impl FnOnce() -> R) -> (R, Vec<Id>, Vec<(Id, Vec2)>) {
    let (out, handed) = handing_forward(ctx, f);
    let records = handed.handings.iter().filter_map(|handing| match handing {
        Handing::Record(id, _) => Some(*id),
        Handing::Contribute(_) => None,
    });
    (out, records.collect(), handed.least.iter().map(|(id, (took, _))| (*id, *took)).collect())
}

/// Notes `took` as the least of the leaf `id`, as a filling leaf that measured behind a memoized view's boundary does.
#[cfg(feature = "testing")]
pub fn note_leaf_least(ctx: &Context, id: Id, took: Vec2) {
    with(ctx, &Moment::of(ctx), |memory| memory.note_least(id, (took, Inputs::default())));
}

/// Runs `f` as a draft and takes it back.
#[cfg(feature = "testing")]
pub fn taken_back_draft<R>(ctx: &Context, f: impl FnOnce() -> R) -> R {
    draft(ctx, f, |_| false).0
}

/// How many component entries the valid kept measurements hold, each body counting only the components directly in
/// it.
#[cfg(feature = "testing")]
pub fn kept_leaves(ctx: &Context) -> usize {
    let moment = Moment::of(ctx);
    with(ctx, &moment, |memory| memory.kept.values().filter(|kept| kept.valid).map(|kept| kept.transcript.leaves.len()).sum())
}

/// Asks the end hook for the frame's discard pass, as a change of measured size does.
#[track_caller]
pub(crate) fn ask_discard(ctx: &Context) {
    log::debug!(target: sizing::RERUN_LOG, "a discard asked at {}", std::panic::Location::caller());
    let moment = Moment::of(ctx);
    with(ctx, &moment, Entries::ask_discard);
}

/// Whether this pass asked for the frame's discard pass and the end hook will request it from egui: no earlier pass of
/// the frame got it, and egui can still run this one again.
pub(crate) fn discard_pending(ctx: &Context) -> bool {
    let moment = Moment::of(ctx);
    with(ctx, &moment, |memory| memory.ask && memory.asked != Some(moment.frame)) && sizing::discardable(ctx)
}

/// Keeps the entries, typical sizes and kept transcripts of `ids` through this frame, for a replayed run that kept them
/// (`replay::note_layout_keep`): the replay does not reach them, and an entry no pass touched in a frame is dropped.
pub(crate) fn keep(ctx: &Context, ids: &[Id]) {
    if ids.is_empty() {
        return;
    }
    let moment = Moment::of(ctx);
    with(ctx, &moment, |memory| {
        for id in ids {
            if let Some(entry) = memory.entries.get_mut(id) {
                entry.touched = moment.frame;
            }
            if let Some(typical) = memory.typical.get_mut(id) {
                typical.touched = moment.frame;
            }
            if let Some(kept) = memory.kept.get_mut(id) {
                kept.touched = moment.frame;
            }
        }
    });
}

/// The end hook: asks egui for at most one discard pass per frame, and for a repaint when a change cannot get one, so
/// the next frame shows it; then drops the entries no pass touched in the last frame.
pub(crate) fn end_hook(ctx: &Context) {
    let moment = Moment::of(ctx);
    let tolerance = measure_tolerance(crate::runtime::egui::scale::pixels_per_point(ctx));
    let (wanted, ask, gated) = with(ctx, &moment, |memory| {
        let gated_before = memory.gated_count;
        memory.settle_handed(moment.frame, tolerance);
        // A hole no run of the pass checked (its body did not measure: a row dropped it by the served layout) leaves
        // the transcript around it unproven: it measures again.
        // Every transcript that holds it measures again too: it served by what the unproven one held.
        // So does a transcript whose unchecked hole another one's replaced (`displaced`).
        let mut unchecked: Vec<Id> = memory.holes.values().filter(|hole| !hole.checked).map(|hole| hole.from).collect();
        unchecked.append(&mut memory.displaced);
        for from in unchecked {
            memory.changed(moment.frame, Some(from));
            let around: Vec<Id> = memory.kept.iter().filter(|(_, kept)| kept.valid && holds(&kept.transcript, from)).map(|(id, _)| *id).collect();
            for id in around {
                if let Some(kept) = memory.kept.get_mut(&id) {
                    kept.valid = false;
                    kept.moved = Some(moment.frame);
                }
                memory.stamp_change(id);
                memory.gate();
            }
        }
        if memory.gated_count != gated_before {
            // A change gated here, after the pass's run records have closed, cannot note its gated
            // fact into them, so a closed record could replay the stale placement it was dropped for.
            // Ask the discard pass instead: its fresh runs supersede the closed records, as they did
            // before the gate for these backstop paths.
            memory.ask = true;
        }
        let wanted = std::mem::take(&mut memory.ask);
        let gated = std::mem::take(&mut memory.gated);
        let ask = wanted && memory.asked != Some(moment.frame);
        if ask {
            memory.asked = Some(moment.frame);
        }
        memory.entries.retain(|_, entry| entry.touched + 1 >= moment.frame);
        memory.typical.retain(|_, typical| typical.touched + 1 >= moment.frame);
        for typical in memory.typical.values_mut() {
            if let Some(next) = typical.next.take() {
                typical.now = Some(next);
            }
        }
        memory.kept.retain(|_, kept| kept.touched + 1 >= moment.frame);
        memory.change_ask_last.retain(|_, (at, frame)| moment.now - *at <= REPEAT_CHANGE_WINDOW || moment.frame <= *frame + 1);
        memory.live.retain(|_, (frame, _)| *frame == moment.frame);
        memory.measured.clear();
        memory.served.clear();
        memory.measuring.clear();
        memory.drafts.clear();
        memory.scopes.clear();
        memory.replaying.clear();
        memory.holes.clear();
        memory.verifying.clear();
        (wanted, ask, gated)
    });
    if ask {
        sizing::request_discard(ctx, sizing::Rerun::Layout);
    } else if gated {
        // A gated change dropped its transcripts without a discard pass: ask egui for one repaint
        // pass so the fresh run they force is shown next frame, however quiet the app otherwise is.
        ctx.request_repaint();
    }
    if wanted && !(ask && sizing::discardable(ctx)) {
        ctx.request_repaint();
    }
}

/// The testing-build guard of measuring runs. A measuring run hands values forward only through `emit_record` and
/// `contribute`: in a frame a test fixture drives, a service it touches otherwise panics with the service's type, unless
/// the type is classified below.
/// Services give `&mut` for reads and writes alike, so the guard classifies by type, not by access. `Arc` handles kept
/// in component memory and raw `ctx.data_mut` writes are outside it.
pub(crate) mod guard {
    #[cfg(feature = "testing")]
    thread_local! {
        static MEASURING: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        static EMITTING: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
        /// Whether each service type name touched so far is in `CLASSIFIED`, by the address and length of the name.
        static SEEN: std::cell::RefCell<std::collections::HashMap<(usize, usize), bool>> = std::cell::RefCell::default();
    }

    /// The services a measuring run may touch, with why that hands nothing forward around layout memory.
    #[cfg(feature = "testing")]
    const CLASSIFIED: &[(&str, &str)] = &[
        ("layout_memory::Entries", "layout memory itself: emits, transcripts and reads of this pass's records"),
        // Stacks a run opens and closes itself; what reaches a frame open around the run goes through `contribute`.
        ("layout::column_group::Open", "column groups: frames the run opens and closes; reports go through contribute"),
        ("layout::section_group::Open", "section groups: frames the run opens and closes; reports go through contribute"),
        ("access::scope::Stack", "label and merge scopes: opened and closed by the run; control minimums go through contribute"),
        ("layout::body::FillCounts", "fill counts: opened and closed by the body's own measuring sweep"),
        ("layout::body::StackRanks", "stack ranks: opened and closed by the stack's own counting sweep; the drops go through emit_record"),
        ("layout::body::ContentFills", "content fills: opened and closed by the body's own measuring sweep; the count goes through emit_record"),
        ("layout::body::ViewContentFills", "view content fills: opened and closed by the memoized view's own run"),
        ("layout::body::ViewFills", "view fills: opened and closed by the memoized view's own run"),
        ("layout::body::ViewChildren", "view children: opened and closed by the memoized view's own run"),
        ("layout::body::HeldWidths", "held children: opened by the column's own first sweep and closed after its last"),
        ("layout::body::HeldCells", "held cells: opened and closed by each measuring sweep of the grid's cells"),
        (
            "layout::body::LineBreaks",
            "lines broken at the line length: frames the column's first sweep opens and closes; reports go through contribute",
        ),
        ("layout::body::CountedRows", "columns in no room: frames the row's counting sweep opens and closes; reports go through contribute"),
        (
            "layout::body::CutLabels",
            "cut labels: frames a measuring run and a spread row's placing sweep open and close; reports go through contribute",
        ),
        (
            "layout::body::RowsExtents",
            "the rows' label extent: opened by the column's own first sweep, reported by its own body's label group, closed before its second",
        ),
        ("layout::body::FirstLines", "first lines: opened and closed by the container's own measuring sweep; the line goes through emit_record"),
        ("layout::body::RowLines", "row lines: opened by each sweep of the row and closed after it; the line goes through emit_record"),
        ("layout::body::WrapRows", "wrapping rows' lines: opened by each sweep of the row and closed after it; the lines go through emit_record"),
        (
            "layout::body::FlowStarts",
            "flow starts: opened by each sweep of the body and closed by its first child in flow; a child reads its body's at its own start, and its measure key holds what it read",
        ),
        ("layout::body::Brackets", "bracket reports: opened by each sweep of the bracketed row and taken after its body"),
        (
            "layout::body::AskedWidths",
            "asked widths: emptied by each sweep of the body and taken after it; what the container asks for goes through emit_record",
        ),
        ("layout::body::Cursors", "grid and spread cursors: opened and closed by the body's own run"),
        ("layout::body::ShrinkReports", "shrink reports: opened and closed by the row's own first sweep; the widths go through emit_record"),
        ("layout::body::LeastReports", "least reports: opened and closed by the row's own least sweep; the widths go through emit_record"),
        ("layout::body::FillLeasts", "fill leasts: opened and closed by the row's own first sweep; the sum goes through contribute"),
        ("layout::body::RowShortfalls", "shortfalls: asked and taken by the container around the row in the same measuring sweep"),
        ("runtime::reads::Runs", "measuring runs of the read record: opened and closed by each run; reads go through contribute"),
        ("contract::steps::id::IdPass", "id registration: a measuring run keeps the ids it uses out of the pass (keeping_ids)"),
        // Read in measuring runs; written by real runs, the frame hooks or the host.
        ("runtime::env::ViewportEnvs", "env per viewport: installs the run restores, and reads"),
        ("runtime::env::system::Source", "OS appearance: read; written by install, the input hook and the host's reader"),
        ("runtime::frame::FrameState", "frame state: read"),
        ("runtime::frame::ViewportRecord", "viewport record: read"),
        ("runtime::frame::Prunes", "per-viewport record prunes: cache; a record type registers the same prune whichever run first uses it"),
        ("runtime::windows::Shared", "window shells: read"),
        ("runtime::windows::Record", "window records: read"),
        ("runtime::windows::hit::Exclusive", "exclusive windows: read"),
        ("runtime::env::shell::RevealedRects", "revealed rects: read; registered in real runs only"),
        ("runtime::focus::State", "focus: read; stops register in real runs only"),
        ("runtime::keys::Stage", "key stage: read"),
        ("primitives::sensing::Arenas", "arenas: read; members join in real runs only"),
        ("runtime::pointer::", "pointer state: read; sensing is skipped in measuring runs"),
        ("runtime::wheel::State", "wheel: read"),
        ("runtime::drag::", "drag board and targets: read; targets register in real runs"),
        (
            "runtime::inputs::Generations",
            "framework input generations: a replay decided in a measuring run compares them; observing syncs the values a real run of the pass sees",
        ),
        ("runtime::overlay::", "overlays: read; opens and closes are effects skipped in measuring runs"),
        ("contract::overlay::popups::Popups", "popups: read"),
        ("runtime::replay::Recorder", "run records: opened and closed by real runs; registrations journal there only while one is open"),
        (
            "runtime::lazy::Store",
            "lazy extents: the kept extent of content out of view, its own mechanism; a pass a kept transcript serves decides in its real run, which compares each row by its backstop",
        ),
        ("runtime::derived::Store", "derived values: a pure function of their key, so a value a measuring run builds is the one a real run builds"),
        ("contract::steps::scroll_owner::", "scroll reveals and moves: read; taken through take_queued"),
        (
            "contract::items::request::RenameRequests",
            "rename requests: peeked by the items read so the renamed row stays in the view; taken in real runs only",
        ),
        ("contract::body::scroll::Jumps", "scroll jumps: taken through take_queued"),
        ("runtime::edit::CancelAll", "edit cancels: read; a measuring run ends nothing"),
        ("runtime::commands::board::Board", "commands: read; registration and publishing are effects skipped in measuring runs"),
        (
            "runtime::memory::FactRecord<craft_ui_contract::runtime::commands::ShownFact>",
            "where commands were shown: last pass's, read; registered by real runs only (a measuring run is not parted)",
        ),
        (
            "shell::app_shell::dialogs::Hosts",
            "dialog hosts: one handle per window, made on first use; dialogs open on clicks, which only real runs sense",
        ),
        ("runtime::memory::Registry", "component memory: a measuring run writes only to its peek stage"),
        ("runtime::egui::access::Reported", "access reports: read; reports are written by real runs"),
        ("runtime::access::live::Announced", "live announcements: read"),
        ("runtime::toast::Queue", "toasts: read"),
        ("runtime::cursor::State", "cursor: read"),
        ("runtime::motion::Wanted", "motion: repaint wishes, read only to ask for a repaint; the real run adds the same"),
        ("runtime::ime::Engine", "IME: read"),
        ("runtime::sampler::", "samplers: read"),
        ("runtime::egui::input_filter::", "input filter: read"),
        ("runtime::egui::injected::Injected", "injected input: read"),
        ("runtime::egui::fixture::WindowFocus", "fixture window focus: read"),
        ("contract::tooltip::Grace", "tooltip grace: read"),
        ("runtime::egui::widgets::noted::Noted", "noted widgets: read"),
        ("runtime::egui::painted::Elisions", "elisions: written where text paints, which a measuring run does not"),
        ("Stamped<std::collections::hash::set::HashSet<egui::id::Id>>", "per-pass id sets: read"),
        // Caches: equal inputs give equal values, whichever run fills them.
        ("primitives::text::TextMemo", "text layouts: a bounded cache keyed by the layout inputs and egui's font-cache generation"),
        ("style::cache::StyleCache", "style cache"),
        (
            "contract::cx::measure::KeptMeasures",
            "kept measures: cache keyed by the component, the caller's key, the proposal, room, scope, resolved props and egui's font-cache revision",
        ),
        ("style::replacements::Frozen", "frozen style replacements: cache"),
        ("runtime::env::tokens::RootTokenCache", "root tokens: cache"),
        ("runtime::env::host_words::HostWords", "host words: cache"),
        ("runtime::env::host_words::host_format::System", "host number format: cache"),
        ("runtime::env::host_words::host_dates::System", "host dates: cache"),
        ("runtime::env::host_words::overlaid_words::Overlays", "overlaid words: cache keyed by the inherited words and the rows over them"),
        ("fonts::stack::install::State", "installed fonts: cache"),
        ("primitives::textures::Loaded", "textures: cache"),
        (
            "primitives::textures::store::Stores",
            "texture stores: cache; a key's picture at a revision is the same whichever run asks, renders or uploads it",
        ),
        ("primitives::textures::loader::Pools", "texture loaders: cache; one per salt, made on first use, and the store's uploads"),
        ("primitives::textures::thumbnails::Hubs", "thumbnails: cache; one per salt, made on first use, and its per-frame render budget"),
        ("fonts::document::Registry", "document faces: cache; a face loads the same whichever run asks, and its repaint request is harmless"),
        (
            "fonts::document::Kept",
            "what document faces' callers remember of the faces they drew: a cache of the registry's ready faces; a measuring run records what its real run draws",
        ),
        ("runtime::egui::fonts::Providers", "font providers and the served faces: cache; a face is served the same whichever run asks"),
        ("runtime::egui::fonts::Steps", "fonts plugin begin-pass steps: cache; a step added twice runs once"),
        ("runtime::env::InstalledJobs", "the jobs install was given: set once at install, only read after"),
        // Testing logs.
        ("runtime::measure::", "measuring-run counts and the skipped-effect log (testing)"),
        ("runtime::pass_state::Parked", "pass state between passes: moved into the thread and back, not read"),
        ("testing::style::StyleRecord", "style log (testing)"),
        ("runtime::inspect::Log", "inspection log"),
    ];

    /// Raises one of the depths for as long as it lives: a panic that unwinds out of the run lowers it too, so a later
    /// frame on the same thread (the next trial a test harness runs there) is not counted inside the run.
    #[cfg(feature = "testing")]
    struct Raised(&'static std::thread::LocalKey<std::cell::Cell<u32>>);

    #[cfg(feature = "testing")]
    impl Raised {
        fn new(depth: &'static std::thread::LocalKey<std::cell::Cell<u32>>) -> Self {
            depth.with(|depth| depth.set(depth.get() + 1));
            Raised(depth)
        }
    }

    #[cfg(feature = "testing")]
    impl Drop for Raised {
        fn drop(&mut self) {
            self.0.with(|depth| depth.set(depth.get() - 1));
        }
    }

    /// Runs `f` inside a measuring run (`measure::run`).
    pub(crate) fn measuring<R>(f: impl FnOnce() -> R) -> R {
        #[cfg(feature = "testing")]
        let _raised = Raised::new(&MEASURING);
        f()
    }

    /// Runs `f` as part of an emit or a replay: what it touches is handed forward through layout memory.
    pub(crate) fn emitting<R>(f: impl FnOnce() -> R) -> R {
        #[cfg(feature = "testing")]
        let _raised = Raised::new(&EMITTING);
        f()
    }

    /// A service of type `S` is touched.
    #[cfg(feature = "testing")]
    #[expect(clippy::panic, reason = "the guard exists to stop a measuring run that reads a service outside the recorded paths")]
    pub(crate) fn touch<S>() {
        if !crate::runtime::egui::fixture::driving() || MEASURING.with(std::cell::Cell::get) == 0 || EMITTING.with(std::cell::Cell::get) > 0 {
            return;
        }
        let name = std::any::type_name::<S>();
        // A measuring run touches its services many times; the substring search over the list runs once per name.
        let classified = SEEN.with(|seen| {
            *seen.borrow_mut().entry((name.as_ptr() as usize, name.len())).or_insert_with(|| CLASSIFIED.iter().any(|(ty, _)| name.contains(ty)))
        });
        if classified {
            return;
        }
        if std::env::var_os("CRAFT_UI_GUARD_LOG").is_some() {
            eprintln!("craft-ui guard: {name}");
            return;
        }
        panic!("a measuring run touched the service {name} outside layout_memory::emit_record and contribute");
    }
}
