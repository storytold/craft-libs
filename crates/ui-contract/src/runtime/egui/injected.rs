//! Injected input: pointer moves, clicks, keys and text an automation client asks for, and the event builders
//! injected input and the trials' fixture share.
//!
//! A request appends frames of events to its viewport's queue. The input hook (`input_hook`) of each frame's first
//! pass appends the next frame, so a move, a press, a release and a key's down and up land on separate passes as real
//! input does, and pass through the same input stages. A step stays in flight until a pass of its viewport has run. The
//! target changes when the focus changed since a step whose pass has not run was injected, and when the application
//! withdraws the viewport's input because its document or layout changed (`withdraw`). A change withdraws only what it
//! makes stale: a request aimed at a screen point (a pointer move, button, wheel or file drop), whose point now means
//! another place, and a node action whose node is gone. Keys, text and input-method steps go to the focus current when
//! they run, as a user's next key does, and a node action to its node. Screen points are egui points.
//!
//! A pointer step can carry the pen's reading ([`InjectedPointer`]): its pass reads it in place of the tablet's
//! (`pen`), so its moves and its press pair with it as with a tablet reading. A held key with no key event
//! (`inject_hold`) is a step of its own: no key stage or shortcut sees it, and only a reader that asks (`holds`)
//! does, from the pass of its hold to the pass of its release (the tool host's `ToolInput::hold`). Such keys end
//! where the lane drops input: a withdrawal, a focus loss, a cancel, the end of the session.
//!
//! A file hover (`inject_files` without a drop) is held as a press is: every pass of its viewport reads the paths as
//! `hovered_files`, the state a window's OS drag gives each frame, until a drop, a release of the files or of
//! everything, a focus loss, or the end of the session. It is never turned into an event.

use std::collections::{HashMap, VecDeque};

use craft_behavior::{PointerButton, PointerSample};
use craft_keymap::{Chord, Key, Mods};
use egui::{Context, Event, Id, Modifiers, Pos2, Vec2, ViewportId};

use super::access::{AccessTree, Declared, NodeKey};
use super::memory::Service;
use super::{pass, repaint};

/// One frame's events.
pub(crate) type Frame = Vec<Event>;

/// The pointer moving to `pos`.
pub(crate) fn pointer_moved(pos: Pos2) -> Event {
    Event::PointerMoved(pos)
}

/// `button` going down or up at `pos` with `modifiers`.
pub(crate) fn button(pos: Pos2, button: egui::PointerButton, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton { pos, button, pressed, modifiers }
}

/// A key press with `modifiers`. Keys carry their `physical_key`, which the shortcut dispatcher's position
/// fallback reads.
pub(crate) fn key_press(key: egui::Key, modifiers: Modifiers) -> Event {
    Event::Key { key, physical_key: Some(key), pressed: true, repeat: false, modifiers }
}

/// The auto-repeat of a held `key`.
pub(crate) fn key_repeat(key: egui::Key, modifiers: Modifiers) -> Event {
    Event::Key { key, physical_key: Some(key), pressed: true, repeat: true, modifiers }
}

/// A key release.
pub(crate) fn key_release(key: egui::Key, modifiers: Modifiers) -> Event {
    Event::Key { key, physical_key: Some(key), pressed: false, repeat: false, modifiers }
}

/// The modifiers held from this event on.
pub(crate) fn modifiers_changed(modifiers: Modifiers) -> Event {
    Event::ModifiersChanged(modifiers)
}

/// Typed text.
pub(crate) fn text_event(text: &str) -> Event {
    Event::Text(text.to_owned())
}

/// A move to `pos`, then `count` times a press and a release of `button` carrying the held `modifiers`, one frame each.
#[cfg(feature = "testing")]
pub(crate) fn click_frames(pos: Pos2, pressed_button: egui::PointerButton, count: u32, modifiers: Modifiers) -> Vec<Frame> {
    let mut frames = vec![vec![pointer_moved(pos)]];
    for _ in 0..count {
        frames.push(vec![button(pos, pressed_button, true, modifiers)]);
        frames.push(vec![button(pos, pressed_button, false, modifiers)]);
    }
    frames
}

/// `text` as one event in one frame.
pub(crate) fn text_frames(text: &str) -> Vec<Frame> {
    vec![vec![text_event(text)]]
}

/// A wheel turn of `delta` in `unit` with `modifiers`, as a mouse wheel reports it.
pub(crate) fn wheel(unit: egui::MouseWheelUnit, delta: Vec2, modifiers: Modifiers) -> Event {
    Event::MouseWheel { unit, delta, phase: egui::TouchPhase::Move, modifiers, source: egui::MouseWheelSource::Wheel }
}

/// What injected input holds down in a viewport: the modifiers, buttons and keys, where the pointer is, the keys
/// held with no key event, and the files held over the window.
#[derive(Clone, Debug, Default, PartialEq)]
struct Held {
    mods: Modifiers,
    buttons: Vec<egui::PointerButton>,
    keys: Vec<egui::Key>,
    pos: Option<Pos2>,
    /// The keys [`inject_hold`] holds: no event carries them.
    silent: Vec<Key>,
    /// The paths of the held file hover; empty when no file is held over the window.
    files: Vec<std::path::PathBuf>,
}

impl Held {
    /// The state after `step`.
    fn apply(&mut self, step: &Step) {
        match step.hold {
            Some(Hold::Down(key)) if !self.silent.contains(&key) => self.silent.push(key),
            Some(Hold::Up(key)) => self.silent.retain(|held| *held != key),
            _ => {}
        }
        // A drop ends the hover; a hover step holds its paths, and one with none lets the hover go.
        if let Some(files) = &step.files {
            self.files = if files.dropped { Vec::new() } else { files.paths.clone() };
        }
        for event in &step.events {
            match event {
                Event::PointerMoved(pos) => self.pos = Some(*pos),
                Event::PointerButton { pos, button, pressed, .. } => {
                    self.pos = Some(*pos);
                    self.buttons.retain(|held| held != button);
                    if *pressed {
                        self.buttons.push(*button);
                    }
                }
                Event::Key { key, pressed, .. } => {
                    self.keys.retain(|held| held != key);
                    if *pressed {
                        self.keys.push(*key);
                    }
                }
                Event::ModifiersChanged(mods) => self.mods = *mods,
                _ => {}
            }
        }
    }

    /// Whether a button or key is down.
    fn holds(&self) -> bool {
        !self.buttons.is_empty() || !self.keys.is_empty()
    }
}

/// A key a step holds down or lets go of with no key event.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hold {
    Down(Key),
    Up(Key),
}

/// One step of injected input: a frame of events, how long the step stays in flight after its pass (a hover that
/// rests before the reply), the pen's reading its pass reads, the key it holds or lets go of with no event, and the
/// request that queued it ([`last_request`]).
#[derive(Clone, Debug, Default)]
struct Step {
    events: Frame,
    rest: f64,
    pen: Option<PointerSample>,
    hold: Option<Hold>,
    /// Files the step hovers over the window, or drops.
    pub files: Option<InjectedFiles>,
    /// The serial of the request that queued the step ([`Injected::requests`]).
    request: u64,
    /// Position within that request: cancellation of one step must not claim another.
    ordinal: usize,
    /// The step's request is aimed at a screen point ([`Step::at_point`] of any of its steps): a target change
    /// withdraws it.
    aimed: bool,
    /// The node an access-tree action addresses, and how a failure names it.
    node: Option<(NodeKey, String)>,
}

impl Step {
    fn id(&self) -> StepId {
        StepId { request: self.request, ordinal: self.ordinal }
    }

    fn has_pointer(&self) -> bool {
        self.events.iter().any(|event| matches!(event, Event::PointerMoved(_) | Event::PointerButton { .. }))
    }

    /// Whether input of this step, handed to the input, is still held for the next frame, by the ownership its held
    /// events carry: an equal event of the user's is not this step's.
    fn held_back(&self, held: &HeldBack) -> bool {
        if self.has_pointer() { held.pointer } else { held.steps.contains(&self.id()) }
    }

    /// Whether the step acts at a screen point: a pointer move, a button, a wheel turn, or files hovered or dropped.
    fn at_point(&self) -> bool {
        self.files.is_some()
            || self.events.iter().any(|event| matches!(event, Event::PointerMoved(_) | Event::PointerButton { .. } | Event::MouseWheel { .. }))
    }

    /// How a failure names the node the step addresses, when `tree` no longer has it. With no tree kept the node
    /// counts as there.
    fn gone_node(&self, tree: Option<&AccessTree>) -> Option<&str> {
        let (key, named) = self.node.as_ref()?;
        tree.is_some_and(|tree| tree.data_of(*key).is_none()).then_some(named.as_str())
    }

    /// Whether a target change makes the step stale: its request is aimed at a point, or its node is gone.
    fn stale(&self, tree: Option<&AccessTree>) -> bool {
        self.aimed || self.gone_node(tree).is_some()
    }
}

/// Files an injected step hovers over a window, or drops there.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct InjectedFiles {
    /// The paths of the files; a hover step with none lets the held hover go.
    pub paths: Vec<std::path::PathBuf>,
    /// Whether the step drops the files; otherwise it holds them over the window.
    pub dropped: bool,
}

impl From<Frame> for Step {
    fn from(events: Frame) -> Self {
        Self { events, ..Self::default() }
    }
}

/// Identity assigned while a request's concrete steps enter the lane, never inferred from events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StepId {
    request: u64,
    ordinal: usize,
}

/// Ownership certified only for the records this hook actually appended. The ordinal stream
/// counts pointer records and modifier announcements, which preparation preserves in order.
pub(crate) struct AppendedStep {
    id: StepId,
    pub(crate) records: std::ops::Range<usize>,
    /// Its other events ([`other_record`]), counted the same way. Preparation can fold these (an Alt code), so it
    /// brings the range up to date.
    pub(crate) others: std::ops::Range<usize>,
}

impl AppendedStep {
    pub(crate) fn id(&self) -> StepId {
        self.id
    }

    pub(crate) fn at(&self, ordinal: usize) -> Option<StepId> {
        self.records.contains(&ordinal).then_some(self.id)
    }

    pub(crate) fn other_at(&self, ordinal: usize) -> Option<StepId> {
        self.others.contains(&ordinal).then_some(self.id)
    }

    /// The ownership of `step`, whose events lie in `events` from `at` on.
    fn of(step: &Step, events: &[Event], at: usize) -> Self {
        let end = (at + step.events.len()).min(events.len());
        let range = |counts: fn(&Event) -> bool| {
            let count = |events: &[Event]| events.iter().filter(|event| counts(event)).count();
            count(&events[..at])..count(&events[..end])
        };
        Self { id: step.id(), records: range(owned_record), others: range(other_record) }
    }
}

pub(crate) struct HookInput {
    pub(crate) follow: bool,
    pub(crate) appended: Option<AppendedStep>,
}

pub(crate) fn owned_record(event: &Event) -> bool {
    matches!(event, Event::PointerMoved(_) | Event::PointerButton { .. } | Event::ModifiersChanged(_))
}

/// An event ownership counts apart from the [`owned_record`] ones: a key, text, wheel, IME or access event. A pointer
/// hold drops `PointerGone`, which no step carries, so it is not counted.
pub(crate) fn other_record(event: &Event) -> bool {
    !owned_record(event) && !matches!(event, Event::PointerGone)
}

/// The steps of one request, written from what is held before it. A request names the modifiers held during it:
/// they are announced with its first step when they differ from the held ones.
struct Request {
    held: Held,
    steps: Vec<Step>,
}

impl Request {
    fn new(held: Held) -> Self {
        Self { held, steps: Vec::new() }
    }

    /// Adds a step of `events`, announcing `mods` first when they differ from the held ones.
    fn step(&mut self, mods: Modifiers, events: impl IntoIterator<Item = Event>) -> &mut Step {
        self.step_with(mods, events, None)
    }

    /// Adds a step of `events` that carries `files`, announcing `mods` first when they differ from the held ones.
    fn step_with(&mut self, mods: Modifiers, events: impl IntoIterator<Item = Event>, files: Option<InjectedFiles>) -> &mut Step {
        let announce = (self.held.mods != mods).then(|| modifiers_changed(mods));
        let events: Frame = announce.into_iter().chain(events).collect();
        let step = Step { files, ..Step::from(events) };
        self.held.apply(&step);
        let at = self.steps.len();
        self.steps.push(step);
        &mut self.steps[at]
    }

    /// Adds a step with no event that holds `hold`'s key down or lets it go.
    fn hold(&mut self, hold: Hold) {
        let step = Step { hold: Some(hold), ..Step::default() };
        self.held.apply(&step);
        self.steps.push(step);
    }

    /// Adds a step with no event that hovers, drops or lets go of files.
    fn files(&mut self, mods: Modifiers, files: InjectedFiles) {
        self.step_with(mods, [], Some(files));
    }

    /// A move to `at` unless the pointer is there, with `mods` announced and the pen's reading `pen`.
    fn move_to(&mut self, at: Pos2, mods: Modifiers, pen: Option<PointerSample>) {
        if self.held.pos != Some(at) || self.held.mods != mods {
            self.step(mods, [pointer_moved(at)]).pen = pen;
        }
    }

    /// Returns the modifiers to none when the request leaves nothing held.
    fn release_mods_unless_holding(&mut self) {
        if !self.held.holds() && self.held.mods != Modifiers::NONE {
            self.step(Modifiers::NONE, []);
        }
    }

    /// Returns the modifiers to none in the last step, after its events, when the request leaves nothing held.
    fn release_mods_with_last_step(&mut self) {
        if self.held.holds() || self.held.mods == Modifiers::NONE {
            return;
        }
        let released = modifiers_changed(Modifiers::NONE);
        self.held.mods = Modifiers::NONE;
        match self.steps.last_mut() {
            Some(step) => step.events.push(released),
            None => self.steps.push(Step::from(vec![released])),
        }
    }
}

/// The egui button for `button`; none for a button egui has no counterpart for.
fn egui_button(button: PointerButton) -> Option<egui::PointerButton> {
    match button {
        PointerButton::Primary => Some(egui::PointerButton::Primary),
        PointerButton::Secondary => Some(egui::PointerButton::Secondary),
        PointerButton::Middle => Some(egui::PointerButton::Middle),
        PointerButton::Extra1 => Some(egui::PointerButton::Extra1),
        PointerButton::Extra2 => Some(egui::PointerButton::Extra2),
        _ => None,
    }
}

/// What a button or key release names: one button, one key, or everything held (the modifiers too).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Released {
    /// One pointer button.
    Button(PointerButton),
    /// One key.
    Key(Key),
    /// The held file hover, ended without a drop.
    Files,
    /// Every held button and key (also those held with no key event), the held modifiers and the held file hover.
    All,
}

/// The input of a viewport held for its next frame (H0 and the key stage).
struct HeldBack {
    /// Whether it includes pointer records an injected step owns.
    pointer: bool,
    /// The injected steps that own an event of it.
    steps: Vec<StepId>,
}

impl HeldBack {
    fn of(ctx: &Context, viewport: ViewportId) -> Self {
        Self { pointer: crate::runtime::frame::held_injected_pointer(ctx, viewport), steps: crate::runtime::frame::held_steps(ctx, viewport) }
    }
}

/// A step handed to the input and waiting for its pass.
struct Flight {
    step: Step,
    /// The viewport's pass count when the step was injected.
    pass: u64,
    focus: Option<Id>,
    /// The step is in this hook's raw input, rather than only in H0's tagged held records.
    raw_in_pass: bool,
    /// A pointer step acts only in a pass that actually delivers its tagged records after H0.
    pointer_pass: Option<u64>,
    /// The input time the step's rest ends at, when it rests.
    until: Option<f64>,
    /// What was held before the step: the state again when the step is withdrawn.
    before: Held,
    /// Where the step's events start in the raw input they were appended to.
    at: usize,
    /// How many events the step has once the input is prepared: the Alt-code fold takes a digit out and types a character.
    prepared: usize,
}

impl Flight {
    /// Where the step's events are in `events`, the input of a pass the integration skipped and preserved: the place
    /// they were appended at, so an equal event of the user's before or after them is not taken for the step's.
    fn preserved_in(&self, events: &[Event]) -> Option<usize> {
        let step = &self.step.events;
        let there = events.get(self.at..self.at + step.len()).is_some_and(|run| !run.is_empty() && *run == step[..]);
        there.then_some(self.at)
    }

    fn has_not_run(&self, pass_nr: u64) -> bool {
        if self.step.has_pointer() { self.pointer_pass.is_none() } else { self.pass >= pass_nr }
    }

    fn in_pass(&self, nr: u64) -> bool {
        if self.step.has_pointer() { self.pointer_pass == Some(nr) } else { self.pass == nr }
    }

    fn pointer_delivered(&mut self, nr: u64) {
        if self.step.has_pointer() {
            self.pass = nr;
            self.pointer_pass = Some(nr);
            self.raw_in_pass = false;
        }
    }
}

#[derive(Default)]
struct Lane {
    queue: VecDeque<Step>,
    flight: Option<Flight>,
    /// The request of the latest step handed to the input: a withdrawal keeps the rest of it once that step's pass ran.
    running: Option<u64>,
    /// The application withdrew the lane's input ([`withdraw`]); the next input hook carries it out ([`retarget`]).
    withdrawn: bool,
}

/// The queues of injected input, one per viewport that has any, and what injected input holds in each viewport.
#[derive(Default)]
struct Injected {
    lanes: HashMap<ViewportId, Lane>,
    /// What the steps handed to the input hold, per viewport; it outlives the lanes.
    held: HashMap<ViewportId, Held>,
    /// The frame of each viewport's first input hook of its latest frame, with the viewport's pass count then. It
    /// outlives the lanes: a request queued while a frame's first pass runs (an app's control step runs inside its
    /// pass) makes a lane that frame's first hook never saw. A hook whose pass the integration skipped ran no pass, so
    /// the next hook of that frame is still its first.
    hooked: HashMap<ViewportId, (u64, u64)>,
    /// How many requests were queued: the serial of the latest. Each request gets the next one, also one that
    /// queues no step.
    requests: u64,
    withdrawn: bool,
    /// The requests that lost steps to the withdrawals since [`take_withdrawn`].
    withdrawn_requests: Vec<u64>,
    /// How a failure names the node of a node action withdrawn because its node is gone ([`take_gone`]).
    gone: Option<String>,
    /// The Caps Lock state injected input sets in place of the platform's.
    caps_lock: Option<bool>,
}

impl Injected {
    fn lane(&mut self, viewport: ViewportId) -> &mut Lane {
        self.lanes.entry(viewport).or_default()
    }

    /// What `viewport` holds once its queued steps have run.
    fn projected(&self, viewport: ViewportId) -> Held {
        let mut held = self.held.get(&viewport).cloned().unwrap_or_default();
        for step in self.lanes.get(&viewport).into_iter().flat_map(|lane| &lane.queue) {
            held.apply(step);
        }
        held
    }

    /// Drops the steps in flight whose pass has run and that do not rest, and the lanes left empty. `passes` holds
    /// each lane's viewport pass count and the input it holds for the next frame. A resting step ends in the input hook,
    /// which reads the input time; so does a step whose input is still held ([`Step::held_back`]), including across a
    /// discard rerun and a pass-end idle poll: it runs in a later pass, which the step's request waits for.
    fn settle(&mut self, passes: &[(ViewportId, u64, HeldBack)]) {
        for (viewport, nr, held) in passes {
            if let Some(lane) = self.lanes.get_mut(viewport)
                && lane.flight.as_ref().is_some_and(|flight| flight.pass < *nr && flight.until.is_none() && !flight.step.held_back(held))
            {
                lane.flight = None;
            }
        }
        self.lanes.retain(|_, lane| lane.flight.is_some() || !lane.queue.is_empty());
    }
}

/// Withdraws the step in flight of `viewport`, whose pass has not run, and the queue behind it: the integration's
/// preserved copy of the step leaves `events`, and what was held before the step is held again, except the keys held
/// with no event, whose releases went with the queue.
fn withdraw_flight(injected: &mut Injected, viewport: ViewportId, events: &mut Vec<Event>) {
    let Some(lane) = injected.lanes.remove(&viewport) else { return };
    injected.withdrawn_requests.extend(lane.flight.iter().map(|flight| &flight.step).chain(&lane.queue).map(|step| step.request));
    if let Some(flight) = lane.flight {
        remove_event_run(events, &flight.step.events);
        injected.held.insert(viewport, flight.before);
    }
    if let Some(held) = injected.held.get_mut(&viewport) {
        held.silent.clear();
    }
    injected.withdrawn = true;
}

/// Carries out a change of `viewport`'s input target before its pass `pass_nr`, which has the focus `focused`: the
/// requests the change makes stale ([`Step::stale`]) leave the lane, and the rest stays queued. A stale step handed to
/// the input whose pass has not run leaves `events` (the integration's preserved copy), what was held before it is
/// held again, and the rest of its request goes with it. Once a step's pass has run, the rest of that request still
/// runs (a click's own release, when its press opened a menu). Anything dropped counts as withdrawn; a node action
/// dropped because its node is gone also names the node ([`take_gone`]).
fn retarget(
    injected: &mut Injected,
    viewport: ViewportId,
    pass_nr: u64,
    focused: Option<Id>,
    tree: Option<&AccessTree>,
    events: &mut Vec<Event>,
) -> Option<StepId> {
    let lane = injected.lanes.get_mut(&viewport)?;
    let mut discard_held_pointer = None;
    let mut gone = None;
    let mut stale: Vec<u64> = Vec::new();
    let unrun = lane.flight.as_ref().is_some_and(|flight| flight.has_not_run(pass_nr));
    if unrun && let Some(flight) = lane.flight.take_if(|flight| flight.step.stale(tree)) {
        discard_held_pointer = flight.step.has_pointer().then(|| flight.step.id());
        gone = flight.step.gone_node(tree).map(str::to_owned);
        // A deferred pointer step is removed from H0's tagged buffer. An equal event
        // in this hook's raw input can belong to the physical pointer.
        if discard_held_pointer.is_none() || (flight.pass == pass_nr && flight.raw_in_pass) {
            remove_event_run(events, &flight.step.events);
        }
        injected.held.insert(viewport, flight.before);
        stale.push(flight.step.request);
    } else if let Some(flight) = lane.flight.as_mut().filter(|_| unrun) {
        // The step goes to the focus it now has.
        flight.focus = focused;
    }
    let running = lane.running.filter(|request| !stale.contains(request));
    for step in &lane.queue {
        if Some(step.request) != running && !stale.contains(&step.request) && step.stale(tree) {
            gone = gone.or_else(|| step.gone_node(tree).map(str::to_owned));
            stale.push(step.request);
        }
    }
    lane.queue.retain(|step| !stale.contains(&step.request));
    if lane.flight.is_none() && lane.queue.is_empty() {
        injected.lanes.remove(&viewport);
    }
    if !stale.is_empty() {
        injected.withdrawn = true;
        injected.withdrawn_requests.extend(stale);
        injected.gone = gone.or(injected.gone.take());
    }
    discard_held_pointer
}

/// Removes one contiguous run equal to `step` from `events` (the integration preserves events of a pass it
/// skipped). A no-op when the run is not present.
fn remove_event_run(events: &mut Vec<Event>, step: &[Event]) {
    if let Some(at) = event_run(events, step) {
        events.drain(at..at + step.len());
    }
}

/// Where the first contiguous run equal to `step` starts in `events`.
fn event_run(events: &[Event], step: &[Event]) -> Option<usize> {
    if step.is_empty() {
        return None;
    }
    events.windows(step.len()).position(|window| window == step)
}

/// The input hook's first step: appends the next queued step of `input.viewport_id` to `input.events`. Returns
/// ownership of records actually appended and whether a pass must follow because steps remain queued. A step that rests holds the queue until the
/// input time passes its rest, and asks for the pass that ends it. A window focus loss in the input ends what injected
/// input does there: egui forgets held buttons, keys and modifiers at a focus loss, so the step in flight is withdrawn,
/// the queue dropped and nothing counts as held.
pub(crate) fn input_hook(ctx: &Context, input: &mut egui::RawInput) -> HookInput {
    let viewport = input.viewport_id;
    let (pass_nr, focused) = (pass::pass_nr(ctx, viewport), crate::runtime::focus::record(ctx, viewport).focused);
    let frame = pass::frame_nr(ctx, viewport);
    let blurred = input.events.iter().any(|event| matches!(event, Event::WindowFocused(false)));
    let held = HeldBack::of(ctx, viewport);
    let takes_held = crate::runtime::frame::takes_held(ctx, viewport, frame);
    let held_pointer = held.pointer;
    let retargets = |lane: &Lane| lane.withdrawn || lane.flight.as_ref().is_some_and(|flight| flight.has_not_run(pass_nr) && flight.focus != focused);
    // A target change reads the kept tree for the nodes its node actions address.
    let changed = Service::<Injected>::run(ctx, |injected| injected.lanes.get(&viewport).is_some_and(retargets));
    let tree = changed.then(|| super::access::kept_tree(ctx, viewport)).flatten();
    let mut wake = None;
    let mut discard_held_pointer = None;
    let mut discard_held_keys = None;
    let mut appended = None;
    let follow = Service::<Injected>::run(ctx, |injected| {
        let rerun = injected.hooked.get(&viewport).is_some_and(|&(hooked, passes)| hooked == frame && passes < pass_nr);
        if !rerun {
            injected.hooked.insert(viewport, (frame, pass_nr));
        }
        if blurred {
            let unrun = injected.lanes.get(&viewport).and_then(|lane| lane.flight.as_ref()).is_some_and(|flight| flight.pass >= pass_nr);
            if unrun {
                withdraw_flight(injected, viewport, &mut input.events);
            } else if let Some(lane) = injected.lanes.remove(&viewport) {
                // A step whose rest the focus loss cuts short, or whose events are still held, is not done either. Held
                // keys and text go with the queue; held pointer records still arrive, as after a cancel.
                let unfinished =
                    |flight: &&Flight| flight.until.is_some_and(|until| input.time.is_none_or(|now| now < until)) || flight.step.held_back(&held);
                let cut = lane.flight.as_ref().filter(unfinished).map(|flight| &flight.step);
                discard_held_keys = cut.filter(|step| !step.has_pointer()).map(Step::id);
                if cut.is_some() || !lane.queue.is_empty() {
                    injected.withdrawn = true;
                    injected.withdrawn_requests.extend(cut.into_iter().chain(&lane.queue).map(|step| step.request));
                }
            }
            injected.held.remove(&viewport);
            return false;
        }
        // The held hover is state the OS would give every frame of its drag, not an event: each pass of the viewport,
        // a second pass of a frame too, reads it, which applies nothing twice. A step this pass takes gives its own
        // files over it (`give_files`).
        if let Some(held) = injected.held.get(&viewport).filter(|held| !held.files.is_empty()) {
            input.hovered_files = hovered(&held.files);
        }
        if injected.lanes.get(&viewport).is_some_and(retargets) {
            if let Some(lane) = injected.lanes.get_mut(&viewport) {
                lane.withdrawn = false;
            }
            discard_held_pointer = retarget(injected, viewport, pass_nr, focused, tree.as_ref(), &mut input.events);
        }
        let Some(lane) = injected.lanes.get_mut(&viewport) else { return false };
        if let Some(flight) = &mut lane.flight {
            if flight.pass < pass_nr {
                if let (Some(until), Some(now)) = (flight.until, input.time)
                    && now < until
                {
                    wake = Some(until - now);
                    return false;
                }
                // Pending tagged records can be split again by H0. Keep their step in flight,
                // but let pointer_delivered mark only the records this pass actually receives.
                if flight.step.has_pointer() && held_pointer {
                    return !lane.queue.is_empty();
                }
                // A non-pointer step acts in the pass that gets its held events: the next frame's first. A rerun of the
                // frame that held them gets none and leaves the step in flight.
                if !flight.step.has_pointer() && flight.step.held_back(&held) {
                    if takes_held {
                        flight.pass = pass_nr;
                        flight.raw_in_pass = false;
                    }
                    return !lane.queue.is_empty();
                }
                lane.flight = None;
            } else {
                // The integration skipped the step's pass and preserved its events: they are still the step's.
                if flight.raw_in_pass && !flight.step.has_pointer() {
                    appended = flight.preserved_in(&input.events).map(|at| AppendedStep::of(&flight.step, &input.events, at));
                }
                return !lane.queue.is_empty();
            }
        }
        if rerun {
            // Input enters a frame's first pass only: a later pass of the frame takes no step, whether or not the
            // first one took one, so what a step does reaches the passes that may still rerun for it. The step in
            // flight still ends, or is withdrawn, as above.
            return !lane.queue.is_empty();
        }
        // Cancellation or retargeting can leave tagged input without its original flight.
        // Drain those records before a replacement flight can claim their delivery or supply its pen sample.
        if held_pointer {
            return !lane.queue.is_empty();
        }
        if let Some(step) = lane.queue.pop_front() {
            let at = input.events.len();
            input.events.extend(step.events.iter().cloned());
            appended = Some(AppendedStep::of(&step, &input.events, at));
            if let Some(files) = &step.files {
                give_files(input, files);
            }
            let until = (step.rest > 0.0).then_some(input.time).flatten().map(|now| now + step.rest);
            let held = injected.held.entry(viewport).or_default();
            let before = held.clone();
            held.apply(&step);
            lane.running = Some(step.request);
            lane.flight = Some(Flight {
                prepared: step.events.len(),
                step,
                pass: pass_nr,
                focus: focused,
                raw_in_pass: true,
                pointer_pass: None,
                until,
                before,
                at,
            });
            return !lane.queue.is_empty();
        }
        false
    });
    if let Some(step) = discard_held_pointer {
        crate::runtime::frame::discard_held_injected_step(ctx, viewport, step);
    }
    if let Some(step) = discard_held_keys {
        crate::runtime::frame::take_held_step(ctx, viewport, step);
    }
    if let Some(seconds) = wake {
        repaint::request_after(ctx, viewport, seconds);
    }
    HookInput { follow, appended }
}

/// Queues the steps `request` writes from what `viewport` holds once its queue has run, marked with the request's
/// number, and asks for a pass of it.
fn queue(ctx: &Context, viewport: ViewportId, request: impl FnOnce(&mut Request)) {
    Service::<Injected>::run(ctx, |injected| {
        let mut writing = Request::new(injected.projected(viewport));
        request(&mut writing);
        injected.requests = injected.requests.wrapping_add(1);
        let serial = injected.requests;
        let aimed = writing.steps.iter().any(Step::at_point);
        injected.lane(viewport).queue.extend(writing.steps.into_iter().enumerate().map(|(ordinal, step)| Step {
            request: serial,
            ordinal,
            aimed,
            ..step
        }));
    });
    repaint::request_of(ctx, viewport);
}

/// The egui modifiers of `mods` on the running platform.
fn platform_modifiers(ctx: &Context, mods: Mods) -> Modifiers {
    mods.to_egui(craft_keymap::egui::platform(ctx))
}

/// `at` when it is a point a window could report: a window never delivers a NaN or infinite pointer, so injected
/// input never passes one to egui.
fn finite(at: Pos2) -> Option<Pos2> {
    at.is_finite().then_some(at)
}

/// Queues a pointer move to `at` with `mods` held; the modifiers stay held after it. A button held by earlier
/// injected input stays down, so the move drags. With `rest` (seconds) the move's step stays in flight until the
/// pointer has rested that long: a hover that rests before the reply. A non-finite `at` queues nothing.
pub(crate) fn inject_move(ctx: &Context, viewport: ViewportId, at: Pos2, mods: Mods, rest: f64) {
    let Some(at) = finite(at) else { return };
    let mods = platform_modifiers(ctx, mods);
    queue(ctx, viewport, |request| request.step(mods, [pointer_moved(at)]).rest = rest.max(0.0));
}

/// Queues a move to `at`, then `count` presses and releases of `button`, with `mods` held. The first press is a step of
/// its own; each later press goes in the step of the release before it, so the presses are one step apart, as in a
/// quick real double click, and a client that paces its steps (one a quarter second, say) still gets a click count of
/// `count`. The last release is a step of its own. With `hold` the last press stays down (and the modifiers held) until a release;
/// otherwise the modifiers are let go after the last release. A button egui has no counterpart, or a non-finite `at`,
/// queues nothing.
pub(crate) fn inject_click(ctx: &Context, viewport: ViewportId, at: Pos2, button: PointerButton, count: u32, mods: Mods, hold: bool) {
    let (Some(pressed_button), Some(at)) = (egui_button(button), finite(at)) else { return };
    let mods = platform_modifiers(ctx, mods);
    queue(ctx, viewport, |request| {
        request.move_to(at, mods, None);
        if count > 0 {
            request.step(mods, [self::button(at, pressed_button, true, mods)]);
        }
        for _ in 2..=count {
            request.step(mods, [self::button(at, pressed_button, false, mods), self::button(at, pressed_button, true, mods)]);
        }
        if count > 0 && !hold {
            request.step(mods, [self::button(at, pressed_button, false, mods)]);
        }
        request.release_mods_unless_holding();
    });
}

/// Queues `key` pressed with `mods` held. Without `hold` it is released in the next step, and the modifiers in that
/// same step after it when nothing else stays down, as a quick chord lets go of them: a chord takes two passes, so
/// chords sent one after another each arrive in their own pair of frames. With `hold` both stay down until a release.
pub(crate) fn inject_key(ctx: &Context, viewport: ViewportId, key: Key, mods: Mods, hold: bool) {
    let (key, mods) = Chord::new(mods, key).to_egui_input(craft_keymap::egui::platform(ctx));
    queue(ctx, viewport, |request| {
        request.step(mods, [key_press(key, mods)]);
        if !hold {
            request.step(mods, [key_release(key, mods)]);
            request.release_mods_with_last_step();
        }
    });
}

/// Queues a move to `at`, then a wheel turn of `delta` in `unit`, with `mods` held; the modifiers stay held after it. A
/// non-finite `at` or `delta` queues nothing.
pub(crate) fn inject_wheel(ctx: &Context, viewport: ViewportId, at: Pos2, delta: Vec2, unit: egui::MouseWheelUnit, mods: Mods) {
    let Some(at) = finite(at).filter(|_| delta.is_finite()) else { return };
    let mods = platform_modifiers(ctx, mods);
    queue(ctx, viewport, |request| {
        request.move_to(at, mods, None);
        request.step(mods, [wheel(unit, delta, mods)]);
    });
}

/// Origin bits for this hook's pointer events, before raw-input normalization. The injected run is the
/// last matching run: an identical physical event preceding the appended step remains physical.
/// Held events keep these bits in `Arrived` when the one-press stage defers them.
pub(crate) fn physical_pointer_events(ctx: &Context, input: &egui::RawInput) -> Vec<bool> {
    let nr = pass::pass_nr(ctx, input.viewport_id);
    Service::<Injected>::run(ctx, |injected| {
        let step =
            injected.lanes.get(&input.viewport_id).and_then(|lane| lane.flight.as_ref()).filter(|flight| flight.pass == nr && flight.raw_in_pass);
        pointer_event_origins(&input.events, step.map(|flight| flight.step.events.as_slice()))
    })
}

fn pointer_event_origins(events: &[Event], injected: Option<&[Event]>) -> Vec<bool> {
    let run = injected
        .filter(|step| !step.is_empty())
        .and_then(|step| events.windows(step.len()).rposition(|window| window == step).map(|at| at..at + step.len()));
    events
        .iter()
        .enumerate()
        .filter(|(_, event)| matches!(event, Event::PointerMoved(_) | Event::PointerButton { .. }))
        .map(|(at, _)| !run.as_ref().is_some_and(|run| run.contains(&at)))
        .collect()
}

/// Whether injected input holds `button` down in `viewport`, from the step that pressed it to the one that releases it
/// (between steps no event carries the hold).
pub(crate) fn held_button(ctx: &Context, viewport: ViewportId, button: egui::PointerButton) -> bool {
    Service::<Injected>::run(ctx, |injected| injected.held.get(&viewport).is_some_and(|held| held.buttons.contains(&button)))
}

/// Whether injected input holds the key that types `key` down in `viewport` with a key event, from the step that pressed
/// it to the one that releases it.
pub(crate) fn held_key(ctx: &Context, viewport: ViewportId, key: egui::Key) -> bool {
    Service::<Injected>::run(ctx, |injected| injected.held.get(&viewport).is_some_and(|held| held.keys.contains(&key)))
}

/// Queues the release of what `released` names, at `at` (a move there first) or where the pointer is. Releasing
/// everything lets the modifiers and the held file hover go too; releasing the files ends the hover with no drop.
/// Nothing held queues nothing. A non-finite `at` releases where the pointer is.
pub(crate) fn inject_release(ctx: &Context, viewport: ViewportId, at: Option<Pos2>, released: Released) {
    queue(ctx, viewport, |request| {
        let mods = request.held.mods;
        let buttons: Vec<egui::PointerButton> = match released {
            Released::Button(button) => egui_button(button).into_iter().filter(|b| request.held.buttons.contains(b)).collect(),
            Released::All => request.held.buttons.clone(),
            Released::Key(_) | Released::Files => Vec::new(),
        };
        let keys: Vec<egui::Key> = match released {
            Released::Key(key) => Some(key.to_egui()).into_iter().filter(|k| request.held.keys.contains(k)).collect(),
            Released::All => request.held.keys.clone(),
            Released::Button(_) | Released::Files => Vec::new(),
        };
        // The hover ends with no drop: a hover step with no path lets it go.
        if matches!(released, Released::Files | Released::All) && !request.held.files.is_empty() {
            request.files(mods, InjectedFiles { paths: Vec::new(), dropped: false });
        }
        let at = at.and_then(finite).or(request.held.pos);
        if let Some(at) = at
            && !buttons.is_empty()
        {
            request.move_to(at, mods, None);
        }
        for pressed_button in buttons {
            let pos = at.unwrap_or_default();
            request.step(mods, [self::button(pos, pressed_button, false, mods)]);
        }
        for key in keys {
            request.step(mods, [key_release(key, mods)]);
        }
        if released == Released::All {
            for key in request.held.silent.clone() {
                request.hold(Hold::Up(key));
            }
            if mods != Modifiers::NONE {
                request.step(Modifiers::NONE, []);
            }
        }
    });
}

/// One pointer step an automation client drives as a device would, with the modifiers held and, for a pen, its
/// reading, which the step's pass reads in place of the tablet's.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub enum InjectedPointer {
    /// `button` goes down at `at`, after a move there when the injected pointer is elsewhere. A button injected input
    /// holds already queues nothing.
    #[non_exhaustive]
    Down {
        /// The button.
        button: PointerButton,
        /// The pointer.
        at: Pos2,
        /// The modifiers held.
        mods: Mods,
        /// The pen's reading; `None` for a mouse.
        pen: Option<PointerSample>,
    },
    /// The pointer moves to `at`; a button held by injected input drags.
    #[non_exhaustive]
    Move {
        /// The pointer.
        at: Pos2,
        /// The modifiers held.
        mods: Mods,
        /// The pen's reading; `None` for a mouse.
        pen: Option<PointerSample>,
        /// Seconds the pointer must rest at `at` before the step counts as processed; 0 for none.
        rest: f64,
    },
    /// Every button injected input holds comes up at `at`, after a move there; the modifiers go with them when no
    /// button or key stays down. Nothing held queues nothing.
    #[non_exhaustive]
    Up {
        /// The pointer.
        at: Pos2,
        /// The modifiers held.
        mods: Mods,
    },
}

impl InjectedPointer {
    /// `button` goes down at `at` with `mods` held and the pen's reading `pen`.
    pub const fn down(button: PointerButton, at: Pos2, mods: Mods, pen: Option<PointerSample>) -> Self {
        InjectedPointer::Down { button, at, mods, pen }
    }

    /// The pointer moves to `at` with `mods` held and the pen's reading `pen`.
    pub const fn move_to(at: Pos2, mods: Mods, pen: Option<PointerSample>) -> Self {
        InjectedPointer::Move { at, mods, pen, rest: 0.0 }
    }

    /// The pointer moves to `at` with `mods` held and the pen's reading `pen`, and the step counts as processed once
    /// the pointer has rested there `rest` seconds.
    pub const fn move_resting(at: Pos2, mods: Mods, pen: Option<PointerSample>, rest: f64) -> Self {
        InjectedPointer::Move { at, mods, pen, rest }
    }

    /// Every injected button comes up at `at` with `mods` held.
    pub const fn up(at: Pos2, mods: Mods) -> Self {
        InjectedPointer::Up { at, mods }
    }
}

/// Queues `step` for `viewport`, one pass per event. A button egui has no counterpart, or a non-finite point of a
/// press or move, queues nothing; a release at a non-finite point releases where the pointer is.
pub(crate) fn inject_pointer(ctx: &Context, viewport: ViewportId, step: InjectedPointer) {
    match step {
        InjectedPointer::Down { button, at, mods, pen } => {
            let (Some(pressed_button), Some(at)) = (egui_button(button), finite(at)) else { return };
            let mods = platform_modifiers(ctx, mods);
            queue(ctx, viewport, |request| {
                // A window never sends a press of a button that is down already.
                if request.held.buttons.contains(&pressed_button) {
                    return;
                }
                request.move_to(at, mods, pen);
                request.step(mods, [self::button(at, pressed_button, true, mods)]).pen = pen;
            });
        }
        InjectedPointer::Move { at, mods, pen, rest } => {
            let Some(at) = finite(at) else { return };
            let mods = platform_modifiers(ctx, mods);
            queue(ctx, viewport, |request| {
                let step = request.step(mods, [pointer_moved(at)]);
                step.pen = pen;
                step.rest = rest.max(0.0);
            });
        }
        InjectedPointer::Up { at, mods } => {
            let mods = platform_modifiers(ctx, mods);
            queue(ctx, viewport, |request| {
                let buttons = request.held.buttons.clone();
                if buttons.is_empty() {
                    return;
                }
                let at = finite(at).or(request.held.pos);
                if let Some(at) = at {
                    request.move_to(at, mods, None);
                }
                for pressed_button in buttons {
                    request.step(mods, [self::button(at.unwrap_or_default(), pressed_button, false, mods)]);
                }
                request.release_mods_unless_holding();
            });
        }
    }
}

/// Queues a step with no event that holds `key` down (`down`) or lets it go: only [`holds`] reads it. A key held
/// already, or one let go that is not held, queues nothing.
pub(crate) fn inject_hold(ctx: &Context, viewport: ViewportId, key: Key, down: bool) {
    queue(ctx, viewport, |request| {
        if request.held.silent.contains(&key) != down {
            request.hold(if down { Hold::Down(key) } else { Hold::Up(key) });
        }
    });
}

/// The keys injected input holds in `viewport` with no key event ([`inject_hold`]), as of its running pass.
pub(crate) fn holds(ctx: &Context, viewport: ViewportId) -> Vec<Key> {
    Service::<Injected>::run(ctx, |injected| injected.held.get(&viewport).map(|held| held.silent.clone()).unwrap_or_default())
}

/// Queues `text` as typed text.
pub(crate) fn inject_text(ctx: &Context, viewport: ViewportId, text: &str) {
    queue(ctx, viewport, |request| {
        for frame in text_frames(text) {
            let mods = request.held.mods;
            request.step(mods, frame);
        }
    });
}

/// Queues the hover of `paths` over `at` (a move there first; with no `at` the pointer stays) and, with `drop`, their
/// drop in the following step. Without `drop` the hover is held until a drop, a release of the files or of
/// everything, a focus loss or the end of the session. `drop` with no path drops the held hover; with nothing held,
/// no path queues nothing. A non-finite `at` queues nothing.
pub(crate) fn inject_files(ctx: &Context, viewport: ViewportId, at: Option<Pos2>, paths: Vec<std::path::PathBuf>, drop: bool) {
    if at.is_some_and(|at| finite(at).is_none()) {
        return;
    }
    queue(ctx, viewport, |request| {
        let mods = request.held.mods;
        // With no path, a drop drops the held hover, and anything else has nothing to hover.
        let (paths, hover) = if paths.is_empty() { (request.held.files.clone(), false) } else { (paths, true) };
        if paths.is_empty() || !(hover || drop) {
            return;
        }
        if let Some(at) = at {
            request.move_to(at, mods, None);
        }
        if hover {
            request.files(mods, InjectedFiles { paths: paths.clone(), dropped: false });
        }
        if drop {
            request.files(mods, InjectedFiles { paths, dropped: true });
        }
    });
}

/// The paths of the file hover injected input holds in `viewport`, as of its running pass; empty when none.
pub(crate) fn injected_files(ctx: &Context, viewport: ViewportId) -> Vec<std::path::PathBuf> {
    Service::<Injected>::run(ctx, |injected| injected.held.get(&viewport).map(|held| held.files.clone()).unwrap_or_default())
}

/// The hovered files a window's OS drag of `paths` reports.
fn hovered(paths: &[std::path::PathBuf]) -> Vec<egui::HoveredFile> {
    paths.iter().map(|path| egui::HoveredFile { path: Some(path.clone()), mime: String::new() }).collect()
}

/// Gives `input` the files of a step through the input a window's file drag fills: hovered files, or dropped ones,
/// which the window's drag session reads as from the OS. A hover step with no path leaves no file hovered.
fn give_files(input: &mut egui::RawInput, files: &InjectedFiles) {
    if files.dropped {
        input.hovered_files.clear();
        input
            .dropped_files
            .extend(files.paths.iter().map(|path| std::sync::Arc::new(super::files::DroppedPath(path.clone())) as egui::DroppedFileHandle));
    } else {
        input.hovered_files = hovered(&files.paths);
    }
}

/// Queues one AccessKit action request on `node` as one step, behind earlier injected input: a click, a focus, a
/// context menu or a scroll into view request, the actions that carry no data. Any other action queues nothing. The
/// step addresses its node: a target change drops it only when the node is gone, named by its number and its name in
/// the kept tree.
///
/// A click is followed by a step with no event. The click acts in its pass after the widgets drawn above its node, so
/// they show what it changed only in the next frame's first pass, which the empty step waits for: the request is
/// processed once everything drawn shows the click, as a pointer click's trailing steps (its release, its modifiers
/// let go) gave.
pub(crate) fn inject_access(ctx: &Context, viewport: ViewportId, node: NodeKey, action: Declared) {
    if !matches!(action, Declared::Click | Declared::Focus | Declared::ContextMenu | Declared::ScrollIntoView) {
        return;
    }
    let named = match super::access::kept_tree(ctx, viewport).as_ref().and_then(|tree| super::access::name(tree, node)) {
        Some(name) => format!("widget {} ({name:?})", node.raw()),
        None => format!("widget {}", node.raw()),
    };
    let request = accesskit::ActionRequest {
        action: action.action(),
        target_tree: accesskit::TreeId::ROOT,
        target_node: accesskit::NodeId(node.raw()),
        data: None,
    };
    queue(ctx, viewport, move |writing| {
        let mods = writing.held.mods;
        writing.step(mods, [Event::AccessKitActionRequest(request)]).node = Some((node, named));
        // A reveal moves the view at the scroll owner's next pass, so a step queued behind it waits for that pass.
        if matches!(action, Declared::Click | Declared::ScrollIntoView) {
            writing.step(mods, []);
        }
    });
}

/// Queues one IME event (a preedit or a commit) with the held modifiers, behind earlier injected input.
pub(crate) fn inject_ime(ctx: &Context, viewport: ViewportId, event: egui::ImeEvent) {
    queue(ctx, viewport, move |request| {
        let mods = request.held.mods;
        request.step(mods, [Event::Ime(event)]);
    });
}

/// Sets the Caps Lock state injected input holds in place of the platform's; `None` returns to the platform's.
pub(crate) fn set_caps_lock(ctx: &Context, on: Option<bool>) {
    Service::<Injected>::run(ctx, |injected| injected.caps_lock = on);
    ctx.request_repaint();
}

/// The Caps Lock state injected input holds, when it holds one.
pub(crate) fn caps_lock(ctx: &Context) -> Option<bool> {
    Service::<Injected>::run(ctx, |injected| injected.caps_lock)
}

/// Called after H0, key filtering and menu absorption, with the original records' provenance.
pub(crate) fn pointer_delivered(ctx: &Context, viewport: ViewportId, delivered: bool) {
    if !delivered {
        return;
    }
    let nr = pass::pass_nr(ctx, viewport);
    Service::<Injected>::run(ctx, |injected| {
        if let Some(flight) = injected.lanes.get_mut(&viewport).and_then(|lane| lane.flight.as_mut()) {
            flight.pointer_delivered(nr);
        }
    });
}

/// What `f` reads of the step the running pass's input carries, when it carries one.
fn with_running<R>(ctx: &Context, f: impl FnOnce(Option<&Step>) -> R) -> R {
    let viewport = pass::current_viewport(ctx);
    let nr = pass::pass_nr(ctx, viewport);
    Service::<Injected>::run(ctx, |injected| {
        f(injected.lanes.get(&viewport).and_then(|lane| lane.flight.as_ref()).filter(|flight| flight.in_pass(nr)).map(|flight| &flight.step))
    })
}

/// Notes how many events of `step` the prepared input of `viewport` has, before H0 holds any back.
pub(crate) fn note_prepared(ctx: &Context, viewport: ViewportId, step: StepId, events: usize) {
    Service::<Injected>::run(ctx, |injected| {
        if let Some(flight) = injected.lanes.get_mut(&viewport).and_then(|lane| lane.flight.as_mut()).filter(|flight| flight.step.id() == step) {
            flight.prepared = events;
        }
    });
}

/// Whether the running pass's input carries an injected step: the pass acts for an automation client.
pub(crate) fn in_pass(ctx: &Context) -> bool {
    with_running(ctx, |step| step.is_some())
}

/// The number of the request whose step the running pass's input carries, when it carries one ([`last_request`]).
pub(crate) fn running_request(ctx: &Context) -> Option<u64> {
    with_running(ctx, |step| step.map(|step| step.request))
}

/// Whether a step of request `request` still waits in any viewport: queued, resting, or handed to the input with events
/// held for the next frame (behind a real press, H0). A step whose events its pass got does not wait, so at the end of a pass
/// whose step was its request's last the request has run.
pub(crate) fn request_queued(ctx: &Context, request: u64) -> bool {
    let flies = |lane: &Lane| lane.flight.as_ref().is_some_and(|flight| flight.step.request == request);
    let rests = |lane: &Lane| flies(lane) && lane.flight.as_ref().is_some_and(|flight| flight.until.is_some());
    let (queued, flying) = Service::<Injected>::run(ctx, |injected| {
        let queued = injected.lanes.values().any(|lane| rests(lane) || lane.queue.iter().any(|step| step.request == request));
        let flying: Vec<ViewportId> = injected.lanes.iter().filter(|(_, lane)| flies(lane)).map(|(viewport, _)| *viewport).collect();
        (queued, flying)
    });
    queued
        || flying.into_iter().any(|viewport| {
            // Read outside the service, which holds the context's data while it runs.
            let held = HeldBack::of(ctx, viewport);
            Service::<Injected>::run(ctx, |injected| {
                injected.lanes.get(&viewport).and_then(|lane| lane.flight.as_ref()).is_some_and(|flight| flight.step.held_back(&held))
            })
        })
}

/// The number of the latest request queued: a request queued after it gets a higher one. Requests are numbered in
/// the order they are queued, across viewports; a request that queues no step still takes its number.
pub(crate) fn last_request(ctx: &Context) -> u64 {
    Service::<Injected>::run(ctx, |injected| injected.requests)
}

/// The pen's reading the running pass's injected step carries: the pass reads it in place of the tablet's.
pub(crate) fn pen(ctx: &Context) -> Option<PointerSample> {
    with_running(ctx, |step| step.and_then(|step| step.pen))
}

/// Withdraws the stale injected input of `viewport`: the application's document or layout changed. The keys held with
/// no event end at once. The viewport's next input hook carries out the rest ([`retarget`]): the requests aimed at a
/// point and the node actions whose node is gone leave the lane, and keys, text and the other node actions stay; after
/// a step whose pass has run, the rest of that step's request still runs (a key press's own release, when the press
/// opened a dialog). Anything dropped counts as withdrawn ([`take_withdrawn`]). The application withdraws from its raw
/// input hook, which runs right before the framework's, so every request queued before that hook is judged with the
/// rest.
pub(crate) fn withdraw(ctx: &Context, viewport: ViewportId) {
    Service::<Injected>::run(ctx, |injected| {
        if let Some(lane) = injected.lanes.get_mut(&viewport) {
            lane.withdrawn = true;
        }
        if let Some(held) = injected.held.get_mut(&viewport) {
            held.silent.clear();
        }
    });
}

/// Drops every queue and step in flight, and the keys held with no event; true when anything was pending. The buttons
/// and keys the delivered steps hold stay held until a release. Events of a step in flight that are held for the next
/// frame (behind a real press, H0) are dropped too, so a cancelled key or text never arrives; what a wholly undelivered
/// step held is let go, and its digits leave the Alt code under way. Held pointer records still arrive, with their
/// injected origin.
pub(crate) fn cancel(ctx: &Context) -> bool {
    let (pending, flights) = Service::<Injected>::run(ctx, |injected| {
        let pending = injected.lanes.values().any(|lane| lane.flight.is_some() || !lane.queue.is_empty());
        let flights: Vec<(ViewportId, Flight)> =
            injected.lanes.drain().filter_map(|(viewport, lane)| lane.flight.map(|flight| (viewport, flight))).collect();
        injected.gone = None;
        (pending, flights)
    });
    // Outside the service, which holds the context's data while it runs.
    let mut undelivered = Vec::new();
    for (viewport, flight) in flights.into_iter().filter(|(_, flight)| !flight.step.has_pointer()) {
        let dropped = crate::runtime::frame::take_held_step(ctx, viewport, flight.step.id());
        if dropped > 0 && dropped == flight.prepared {
            super::input::forget_alt_code_step(ctx, viewport, flight.step.id());
            undelivered.push((viewport, flight.before));
        }
    }
    Service::<Injected>::run(ctx, |injected| {
        injected.held.extend(undelivered);
        for held in injected.held.values_mut() {
            held.silent.clear();
        }
    });
    pending
}

/// Ends the injection session of the context: drops every queue and step in flight ([`cancel`]), queues the release of
/// everything held in each viewport where injected input holds a button, a key, a modifier or a file hover, and
/// returns Caps Lock to the platform's. The releases run on the viewports' next passes; `cancel` alone leaves the
/// delivered steps' keys and hover held.
pub(crate) fn end(ctx: &Context) {
    cancel(ctx);
    let holding: Vec<ViewportId> = Service::<Injected>::run(ctx, |injected| {
        injected
            .held
            .iter()
            .filter(|(_, held)| held.holds() || held.mods != Modifiers::NONE || !held.files.is_empty())
            .map(|(viewport, _)| *viewport)
            .collect()
    });
    for viewport in holding {
        inject_release(ctx, viewport, None, Released::All);
    }
    set_caps_lock(ctx, None);
}

/// Whether nothing is queued and no step awaits its pass or its rest: the application may answer its waiters.
pub(crate) fn idle(ctx: &Context) -> bool {
    settled(ctx, None)
}

/// [`idle`] asked at the end of the running pass, after its UI: the step that pass carried counts as run, so the
/// reply goes out with the pass that ran it and not one pass later. A pass egui will run again (`request_discard`)
/// does not count: the pass that runs again draws what the step did. Outside a pass it is [`idle`].
pub(crate) fn idle_at_pass_end(ctx: &Context) -> bool {
    let ending = crate::runtime::frame::running(ctx).filter(|_| !ctx.will_discard()).map(|facts| facts.viewport);
    settled(ctx, ending)
}

/// Whether egui runs the running pass again (`request_discard`), so the pass after it draws what an injected step did.
pub(crate) fn pass_reruns(ctx: &Context) -> bool {
    crate::runtime::frame::running(ctx).is_some() && ctx.will_discard()
}

/// Settles the steps whose pass has run, `ending`'s running pass included, and says whether nothing is left. A drag
/// the input released whose drop waits for the next pass is not done: a reply in the release's pass would let a
/// following request read the app before the drop.
fn settled(ctx: &Context, ending: Option<ViewportId>) -> bool {
    let viewports: Vec<ViewportId> = Service::<Injected>::run(ctx, |injected| injected.lanes.keys().copied().collect());
    let passes: Vec<(ViewportId, u64, HeldBack)> = viewports
        .into_iter()
        .map(|viewport| {
            let nr = pass::pass_nr(ctx, viewport).saturating_add(u64::from(ending == Some(viewport)));
            (viewport, nr, HeldBack::of(ctx, viewport))
        })
        .collect();
    let empty = Service::<Injected>::run(ctx, |injected| {
        injected.settle(&passes);
        injected.lanes.is_empty()
    });
    empty && !crate::runtime::drag::awaiting_delivery(ctx)
}

/// Whether a step was withdrawn since the last call.
pub(crate) fn take_withdrawn(ctx: &Context) -> bool {
    Service::<Injected>::run(ctx, |injected| {
        injected.withdrawn_requests.clear();
        std::mem::take(&mut injected.withdrawn)
    })
}

/// Whether request `request` lost a step to a withdrawal since the last [`take_withdrawn`].
pub(crate) fn request_withdrawn(ctx: &Context, request: u64) -> bool {
    Service::<Injected>::run(ctx, |injected| injected.withdrawn_requests.contains(&request))
}

/// How a failure names the node of a node action withdrawn since the last call because its node is gone.
pub(crate) fn take_gone(ctx: &Context) -> Option<String> {
    Service::<Injected>::run(ctx, |injected| injected.gone.take())
}

/// The input of one hook call for `viewport` with no pass behind it: the events the hook appends. Stands in for
/// the integration handing input to a pass it then skips.
#[cfg(feature = "testing")]
pub fn hook_without_pass(ctx: &Context, viewport: ViewportId) -> Vec<Event> {
    let mut input = egui::RawInput { viewport_id: viewport, ..egui::RawInput::default() };
    let _ = input_hook(ctx, &mut input);
    input.events
}

/// Moves the focus the end hook recorded for `viewport` to the component `id` with no pass, as the application does
/// between handing input over and its pass.
#[cfg(feature = "testing")]
pub fn move_focus_without_pass(ctx: &Context, viewport: ViewportId, id: Id) {
    crate::runtime::focus::with_viewport(ctx, viewport, |state| state.record.focused = Some(id));
}

#[cfg(feature = "suite")]
pub(crate) mod ownership_tests {
    use super::{Event, ViewportId, input_hook};
    use crate::testing::{Frames, trial};

    /// The integration skips a pass and preserves its input: the step keeps its own event there, not the user's equal
    /// one before it, so a cancel does not drop what the user typed.
    #[trial]
    fn a_preserved_step_keeps_its_own_event_beside_an_equal_one() {
        let mut frames = Frames::new();
        frames.idle(2, |_| {});
        let ctx = frames.ctx.clone();
        crate::runtime::windows::WindowHost::of(&ctx).inject_text(ViewportId::ROOT, "x");
        let mut input = egui::RawInput { events: vec![Event::Text("x".into())], ..egui::RawInput::default() };
        for pass in ["the pass that took the step", "the pass that replays it"] {
            let owned = input_hook(&ctx, &mut input).appended.map(|step| step.others);
            assert_eq!(input.events.len(), 2, "{pass}: the user's text and the step's");
            assert_eq!(owned, Some(1..2), "{pass}: the step owns the second one");
        }
    }
}
