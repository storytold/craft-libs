//! The board: state by `(command, instance)`, the instances of each scope, the queue, resolution, firing and the
//! dispatcher that turns the key stage's shortcut events into fired commands (spec 11.3).

use super::{
    AppCatalog, CommandChain, CommandGate, CommandInput, CommandScope, CommandSet, CommandState, EditCommands, FirePhase, FireSource, Fired,
    GateDecision, PlayedKeys, QuitCommand, ResolvedCommand, Scope, ToolWindowCommand, WindowShortcut, registry, yields_default,
};
use crate::contract::Revision;
use crate::runtime::egui::sizing::{Rerun, request_discard};
use crate::runtime::egui::{pass, repaint};
use crate::runtime::env::Env;
use crate::runtime::focus::EditSet;
#[cfg(feature = "testing")]
use crate::runtime::measure::Resolve;
use crate::runtime::pass_state;
use crate::runtime::reads::{self, BindKey};
use crate::runtime::{focus, frame, keys, lazy, measure, overlay, replay, sampler};
use craft_behavior::{CommandFlags, EditCommand, KeyOwner, OwnerClass, pick_instance};
use craft_keymap::{
    Active, Chord, CommandDef, CommandKind, CommandRef, Dispatch, Hit, KeyInput, Keymap, Layout, Matcher, ModalRule, Overrides, Platform, Press,
    PressKind, Problem, ScopeKind, Scopes, Trigger, TypingRule,
};
use egui::{Context, Id, ViewportId};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

type StateKey = (u32, Option<Id>);
/// The key of an app-scope state: the command number and, for a ref with params, its `CommandRef::key`.
type AppStateKey = (u32, Option<String>);

/// How a command with `ModalRule::Declared` reaches into the top modal layer.
#[derive(Clone, Copy)]
enum Declaration {
    /// An instance publishes the command's state.
    Instance(Id),
    /// The focused component takes the command as an edit; `inactive` when the edit does nothing now
    /// (`KeyUse::inactive`), so the command resolves disabled.
    Focused { inactive: bool },
}

/// The registered instances in registration order, which `pick_instance` ranks by, with their positions by id.
#[derive(Default)]
struct Instances {
    list: Vec<Instance>,
    at: HashMap<Id, usize>,
}

impl Instances {
    fn get(&self, id: Id) -> Option<&Instance> {
        self.at.get(&id).map(|at| &self.list[*at])
    }

    fn iter(&self) -> std::slice::Iter<'_, Instance> {
        self.list.iter()
    }

    /// Registers `instance`, keeping the place of one already registered under the same id. Returns whether a
    /// resolution can see the difference: the id is new or was dead, or its scope, viewport or layer changed.
    fn upsert(&mut self, instance: Instance) -> bool {
        match self.at.get(&instance.id) {
            Some(at) => {
                let held = &self.list[*at];
                // A held instance that missed a pass is dead until it registers again: its return is seen too.
                let seen = held.stamp + 1 < instance.stamp
                    || held.scope != instance.scope
                    || held.viewport != instance.viewport
                    || held.layer != instance.layer;
                self.list[*at] = instance;
                seen
            }
            None => {
                self.at.insert(instance.id, self.list.len());
                self.list.push(instance);
                true
            }
        }
    }

    /// Keeps the instances `keep` accepts, in their order.
    fn retain(&mut self, mut keep: impl FnMut(&Instance) -> bool) {
        self.list.retain(|instance| keep(instance));
        self.at = self.list.iter().enumerate().map(|(at, instance)| (instance.id, at)).collect();
    }

    fn contains(&self, id: Id) -> bool {
        self.at.contains_key(&id)
    }
}

/// A container instance that receives scoped commands.
struct Instance {
    id: Id,
    scope: CommandScope,
    viewport: ViewportId,
    /// The pass of its viewport that last registered it.
    stamp: u64,
    /// The layer whose body it ran in, when it ran in one.
    layer: Option<Id>,
}

struct KeymapCache {
    keymap: Arc<Keymap>,
    platform: Platform,
    overrides: Option<Arc<Overrides>>,
    /// The generation of the app catalog the keymap joined, `None` for none.
    generation: Option<u64>,
    /// Whether hold bindings count in the keymap.
    holds: bool,
    /// The chords bound to the edit commands, which the input hook removes from the raw input when the focused
    /// component lists the command.
    edit_chords: Arc<[(EditCommand, Chord)]>,
    /// The chords bound to the window's keys, which the input hook takes before any component.
    window_shortcuts: Arc<[(WindowShortcut, Chord)]>,
    /// `BuiltKeymap::shown_text`.
    shown_text: Arc<HashMap<Chord, Arc<str>>>,
}

/// A momentary command whose key is down: its release fires the command again.
struct Held {
    down: HeldDown,
    command: CommandRef,
    target: Option<Id>,
    /// Whether a hold binding of the key fired the press (`Fired::from_hold`).
    from_hold: bool,
    /// What the key runs since the modifiers changed ([`note_held_runs`]), `None` for `command`.
    runs: HeldRuns,
    /// Whether the hold still follows the modifiers ([`follow_held`]): a later press of another command of its set takes
    /// over from this one, as its tool does.
    followed: bool,
}

/// Who says what a held key of an instance runs as the modifiers change ([`follow_held`]).
#[derive(Clone)]
struct Follower {
    at: Id,
    around: CommandChain,
    /// Whether a command is one of the set it follows.
    holds: fn(&CommandRef) -> bool,
    follow: FollowHeld,
}

/// What a held key runs since the modifiers changed: the modifiers that changed it and the id of the command it runs,
/// if any. `None` while it runs the command its press fired.
#[doc(hidden)]
pub type HeldRuns = Option<(craft_keymap::Mods, Option<&'static str>)>;

/// What the key of the press runs with the given modifiers, for a reader of the held commands at an instance
/// ([`follow_held`]). It takes the reader, the chain around it, the press, the last answer and the modifiers. The press is
/// `None` once a later press of another command of the set took over from it.
#[doc(hidden)]
pub type FollowHeld = fn(&Context, Id, &CommandChain, Option<&HeldDown>, HeldRuns, craft_keymap::Mods) -> HeldRuns;

/// The press that started a held command ([`held_down`]).
#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct HeldDown {
    /// The key that is down, as its release names it.
    pub key: craft_keymap::Key,
    /// Which press of the key it is ([`keys::press_in`]), `None` for one that is already over.
    pub press: Option<u64>,
    /// The window the key went down in: the command can go to an instance in another one.
    pub viewport: ViewportId,
    /// The key of the binding the press matched: on some layouts not `key`, which is the physical key.
    pub bound: craft_keymap::Key,
    /// The modifiers of the binding the press matched.
    pub mods: craft_keymap::Mods,
    /// Whether the press completed a double press.
    pub double: bool,
    /// The keymap the press matched in.
    pub keymap: Arc<Keymap>,
}

/// A key down that has a hold binding: its release or its deadline settles whether it was a tap or a hold. Interaction
/// state like `Board::held`, set from a pass's own key events.
struct HoldWait {
    key: craft_keymap::Key,
    /// What the hold runs once the delay passes with the key down.
    hold: Hit,
    /// When the key went down, by its own input time.
    since: f64,
    /// The hold delay at the press: a later change of the app's delay does not move this wait.
    delay: f64,
    /// What a release before the delay runs.
    tap: Option<Hit>,
    /// The keymap the press matched in.
    keymap: Arc<Keymap>,
    viewport: ViewportId,
}

#[derive(Default)]
pub(crate) struct Board {
    registry: Arc<registry::Registry>,
    /// The commands the app defines at run time, from this frame's input.
    app: Option<AppCatalog>,
    keymap: Option<KeymapCache>,
    /// How many keymaps the board built: the keymap's generation (`runtime::inputs::Input::Keymap`).
    keymaps: u64,
    gate: Option<CommandGate>,
    /// The gate's answers under its current key, by command key (`CommandRef::key`). The gate is a `fn` of its props,
    /// so the board asks it once per command until the key moves, whichever readers, passes and frames resolve it.
    gate_answers: HashMap<String, GateDecision>,
    /// Command ids by number, so a state lookup allocates nothing.
    numbers: HashMap<String, u32>,
    /// The app-scope states of the app's `Tracked<CommandStates>`, by command number, and the revision they are of.
    app_states: HashMap<AppStateKey, CommandState>,
    app_revision: Option<Revision>,
    /// The state each instance last published, kept while the instance is live: a settled or kept region does not run
    /// to publish again, and its instance's state holds until it publishes another or leaves (`end`). An instance
    /// that registers in a pass without publishing a state it held has stopped publishing it: the state goes at that
    /// pass's end.
    published: HashMap<StateKey, CommandState>,
    /// The state keys published in the running pass of their instance's viewport.
    published_now: HashSet<StateKey>,
    /// The revision of each state key that has changed: the value of `state_seq` when it last did.
    revisions: HashMap<StateKey, u64>,
    /// Moves with every state change.
    state_seq: u64,
    /// The state keys that changed, with the `state_seq` of each change, since the oldest wake of a kept table.
    state_log: Vec<(u64, StateKey)>,
    /// The generations of the inputs every resolution reads and of the focus vantage.
    gens: Gens,
    /// Scoped commands waiting for their instance.
    queue: Vec<Fired>,
    /// App-scope commands for the next `FrameOutput`, with the viewport and pass that fired them.
    out: Vec<(ViewportId, u64, Fired)>,
    /// The latest point-bearing clipboard request in each viewport.
    pending_pastes: HashMap<ViewportId, Fired>,
    /// The app's `CommandInput::paste_reads_clipboard`.
    paste_reads_clipboard: bool,
    /// The app's `CommandInput::played_keys` for this frame.
    played: Option<PlayedKeys>,
    /// App-scope commands a key pressed while only their own state disabled them, for the next `FrameOutput`.
    declined: Vec<Fired>,
    /// The commands instances took since the last `FrameOutput`, in order.
    delivered: Vec<Fired>,
    /// The key presses since the last `FrameOutput` that ran nothing because their chord binds only disabled commands.
    dimmed: Vec<Fired>,
    instances: Instances,
    /// The focused component of each viewport's last step 12 and the instances around it.
    chains: HashMap<ViewportId, (Id, CommandChain)>,
    /// The focused component and its chain before the one in `chains`, per viewport; while the focus is in the menus
    /// or on a menu bar, the stop it returns to once they close, whose scopes a shortcut pressed there matches in.
    before: HashMap<ViewportId, (Id, CommandChain)>,
    /// Where the commands of the running pass are judged from: the key focus and the modal layers.
    here: Vantage,
    /// The window that had the keys at the last pass: a surface with no component of its own judges from it
    /// (`key_vantage`), so the resolutions made for another window go stale when it moves.
    key_window: Option<ViewportId>,
    /// Each viewport's own vantage facts.
    views: HashMap<ViewportId, View>,
    matcher: Matcher,
    held: Vec<Held>,
    /// The follower of the held keys of each instance that has one.
    followers: HashMap<Id, Follower>,
    /// The key whose tap or hold is still to be decided.
    hold_wait: Option<HoldWait>,
    /// The app's hold delay in seconds, from this frame's input.
    hold_delay: f64,
    /// The top modal layer's root container of each viewport that has one.
    modal_roots: HashMap<ViewportId, Id>,
    /// The root of the page region the window's shell shows, per viewport: where keys with nothing focused also go.
    page_roots: HashMap<ViewportId, Id>,
    /// The window layer of each viewport whose body takes the keys pressed there with nothing focused
    /// (`note_unfocused_keys_layer`).
    key_layers: HashMap<ViewportId, Id>,
    /// The states published this pass, and the pass before, by an instance inside the top modal layer.
    modal_published: HashSet<StateKey>,
    modal_published_last: HashSet<StateKey>,
    /// The canvas a modal layer keeps open (`runtime::sampler`): its scope's commands reach it while the focus is in
    /// the dialog.
    held_open: Option<Id>,
    /// Bound command ids that no set registers, already logged.
    unknown: HashSet<String>,
    /// App catalog ids that a linked set also defines, already logged.
    shadowed: HashSet<String>,
    /// What each reader was shown, by viewport (`read`).
    shown: HashMap<ViewportId, Shown>,
    /// The scope each child scope is declared inside: an instance of the child is also an instance of the parent.
    parents: HashMap<&'static str, &'static str>,
    /// The commands fired since the testing kit last took them (`observe_fired`); `None` until it first does.
    #[cfg(feature = "testing")]
    observed: Option<Vec<CommandRef>>,
    /// App commands kept for independent story readers; frame output remains owned by the host.
    #[cfg(feature = "testing")]
    story_commands: Vec<(u64, Fired)>,
    #[cfg(feature = "testing")]
    story_sequence: u64,
}

/// Whether a resolution finds the same state under `a` and `b`: no state is the default one.
fn same_state(a: Option<&CommandState>, b: Option<&CommandState>) -> bool {
    a.cloned().unwrap_or_default() == b.cloned().unwrap_or_default()
}

/// Who read a command's resolution: the vantage it is resolved from again.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Reader {
    /// A surface with no component of its own (`resolve_global`): the key focus of the window that has the keys, which
    /// is the running pass's unless a window other than the running one has them (a native menu's click runs from the
    /// root's pass).
    Global,
    /// A surface that opens no layer and keeps no focus of its own (the palette's docked face), from the window as
    /// the key focus leaves it, without the edits the focused stop takes and with no instance around the focus
    /// answering for an edit command (`resolve_windowed`).
    Windowed,
    /// A surface that closes before its command runs, from the window under the layer (`resolve_beneath`).
    Beneath(Id),
    /// A component, against the instances around it (`resolve_bound`).
    Chain(CommandChain),
    /// A component inside the menu `.0` (`resolve_bound`): against the innermost instance around it, judged from where
    /// focus goes once the menus close (its edits and modal facts), which also gives the instance when none is around it.
    InMenu(Id, CommandChain),
}

impl Reader {
    /// The reader's kind, for the testing check's message.
    #[cfg(feature = "testing")]
    fn kind(&self) -> &'static str {
        match self {
            Reader::Global => "global",
            Reader::Windowed => "windowed",
            Reader::Beneath(_) => "beneath-layer",
            Reader::Chain(_) => "component",
            Reader::InMenu(..) => "in-menu",
        }
    }

    /// The layer or menu whose vantage this reader is judged from, which the reader goes with when it closes.
    fn layer(&self) -> Option<Id> {
        match self {
            Reader::Beneath(layer) | Reader::InMenu(layer, _) => Some(*layer),
            _ => None,
        }
    }
}

/// The generations of what resolutions read beside states and the gate, across the viewports.
#[derive(Clone, Copy, Default, PartialEq)]
struct Gens {
    /// Read by every resolution: the keymap, the app catalog and the registry, the scope parents, the instances and
    /// their liveness, and the modal facts (open layers, their roots, the states published inside them, the held-open
    /// canvas).
    shared: u64,
    /// Read by a resolution that picks an instance: the instances around the focus in every viewport.
    focus: u64,
}

/// The generations of one viewport's own vantage facts.
#[derive(Clone, Copy, Default, PartialEq)]
struct ViewGens {
    /// Read by every resolution in the viewport: a dialog owns the keys at its focus, and the host translates the
    /// labels.
    keys: u64,
    /// Read by a resolution that picks an instance or reaches by focus: the chain last focused in the viewport and the
    /// instances of its focus chain inside the top modal layer.
    focus: u64,
    /// Read by a resolution the focused stop answered: the edits that stop takes and those of them that do nothing now.
    edits: u64,
}

/// One viewport's vantage facts as its last `begin` set them, and their generations. A viewport's `begin` compares
/// with its own, so two windows never move each other's.
#[derive(Default)]
struct View {
    /// The chain of the last pass in which any component of the viewport held key focus.
    last_focused: Vec<Id>,
    inside_modal: Vec<Id>,
    dialog_keys: bool,
    /// The focused stop's edits and those of them that do nothing now. The focus record changes only in an end hook,
    /// so the value `begin` reads holds for the pass.
    edits: Option<(EditSet, EditSet)>,
    /// The generation of the host the viewport's labels are translated with (`Host::generation`; `None` without one).
    host: Option<u64>,
    gens: ViewGens,
}
/// A press's double-press matcher, its time, and whether a binding's command accepts the press where it lands.
type ChordMatch<'a> = (&'a mut Matcher, f64, bool, &'a dyn Fn(&CommandRef) -> bool);

/// What a resolution read besides the board's own generation and the gate.
#[derive(Default)]
struct Reads {
    /// It picked an instance for a source with no component of its own, or reached by the focus.
    focus: bool,
    /// The focused stop answered for the command, or was asked: it read that stop's edits.
    edits: bool,
}

/// The inputs a kept resolution was made from: it holds while each is unchanged.
#[derive(Clone, PartialEq)]
struct ResolveKey {
    shared: u64,
    /// The viewport's keys generation.
    keys: u64,
    /// The focus generations, across the viewports and the viewport's own, when the resolution read the focus.
    focus: Option<(u64, u64)>,
    /// The state key read and its revision.
    state: Option<(StateKey, u64)>,
    /// The gate's key and its answer, with a gate.
    gate: Option<(u128, GateDecision)>,
    /// The viewport's edits generation, when the resolution read the focused stop's edits.
    edits: Option<u64>,
    /// The vantage of a reader under a layer or inside a menu (`None` inside: no stop to return to).
    vantage: Option<Option<Vantage>>,
    /// The command's number, which a resolution the focused stop answered is noted under.
    number: u32,
}

impl ResolveKey {
    /// The key a region that showed the resolution read it under: the state's, else the focused stop's answer.
    fn bind(&self) -> Option<BindKey> {
        match (self.state, self.edits) {
            (Some(((number, instance), _)), _) => Some(BindKey::Command(number, instance)),
            (None, Some(_)) => Some(BindKey::FocusedEdit(self.number)),
            (None, None) => None,
        }
    }
}

/// A resolution a reader was shown, and what it was made from.
struct Kept {
    resolved: Arc<ResolvedCommand>,
    key: ResolveKey,
}

/// The inputs as a viewport's last wake saw them.
#[derive(Clone, Copy, Default, PartialEq)]
struct Woke {
    gens: Gens,
    view: ViewGens,
    state_seq: u64,
    gate: Option<u128>,
}

/// A kept resolution and who it was kept for.
struct Entry {
    reader: Reader,
    kept: Kept,
}

/// What each reader of a viewport was shown, with indexes from each input to the entries that read it, so a wake walks
/// only the entries whose inputs moved.
#[derive(Default)]
struct Shown {
    entries: HashMap<u64, Entry>,
    next: u64,
    /// By reader and command number (a command's parameter variants share the number).
    by_reader: HashMap<Reader, HashMap<u32, Vec<u64>>>,
    /// By the state key read.
    by_state: HashMap<StateKey, HashSet<u64>>,
    /// The entries that read the focus generations.
    by_focus: HashSet<u64>,
    /// The entries that read the focused stop's edits.
    by_edits: HashSet<u64>,
    /// The entries of readers under a layer or inside a menu, or judged from the window with the keys, whose vantage
    /// every wake reads again.
    layered: HashSet<u64>,
    /// The inputs at the last wake.
    woke: Option<Woke>,
}

impl Shown {
    fn index(&mut self, id: u64) {
        let Some(entry) = self.entries.get(&id) else { return };
        let key = &entry.kept.key;
        if let Some((state, _)) = key.state {
            self.by_state.entry(state).or_default().insert(id);
        }
        if key.focus.is_some() {
            self.by_focus.insert(id);
        }
        if key.edits.is_some() {
            self.by_edits.insert(id);
        }
        // A reader judged from another window than the running one (`key_vantage`) reads that vantage again too.
        if entry.reader.layer().is_some() || key.vantage.is_some() {
            self.layered.insert(id);
        }
    }

    fn unindex(&mut self, id: u64) {
        let Some(entry) = self.entries.get(&id) else { return };
        if let Some((state, _)) = entry.kept.key.state
            && let Some(ids) = self.by_state.get_mut(&state)
        {
            ids.remove(&id);
            if ids.is_empty() {
                self.by_state.remove(&state);
            }
        }
        self.by_focus.remove(&id);
        self.by_edits.remove(&id);
        self.layered.remove(&id);
    }

    /// The entry `reader` keeps for `command`.
    fn find(&self, reader: &Reader, number: u32, command: &CommandRef) -> Option<u64> {
        let ids = self.by_reader.get(reader)?.get(&number)?;
        ids.iter().copied().find(|id| self.entries.get(id).is_some_and(|entry| *entry.kept.resolved.command == *command))
    }

    /// Keeps `kept` for `reader`, in place of what it kept for the same command.
    fn keep(&mut self, reader: Reader, number: u32, kept: Kept) {
        match self.find(&reader, number, &kept.resolved.command) {
            Some(id) => self.replace(id, kept),
            None => {
                let id = self.next;
                self.next += 1;
                self.by_reader.entry(reader.clone()).or_default().entry(number).or_default().push(id);
                self.entries.insert(id, Entry { reader, kept });
                self.index(id);
            }
        }
    }

    /// `kept` in place of entry `id`'s, indexed under its inputs.
    fn replace(&mut self, id: u64, kept: Kept) {
        self.unindex(id);
        if let Some(entry) = self.entries.get_mut(&id) {
            entry.kept = kept;
        }
        self.index(id);
    }

    /// Drops the entries `drop` names.
    fn drop_where(&mut self, mut drop: impl FnMut(&Entry) -> bool) {
        let gone: Vec<u64> = self.entries.iter().filter(|(_, entry)| drop(entry)).map(|(id, _)| *id).collect();
        for id in gone {
            self.unindex(id);
            if let Some(entry) = self.entries.remove(&id) {
                let number = entry.kept.key.number;
                if let Some(by_number) = self.by_reader.get_mut(&entry.reader) {
                    if let Some(ids) = by_number.get_mut(&number) {
                        ids.retain(|at| *at != id);
                        if ids.is_empty() {
                            by_number.remove(&number);
                        }
                    }
                    if by_number.is_empty() {
                        self.by_reader.remove(&entry.reader);
                    }
                }
            }
        }
    }
}

/// Whether `key` still holds under the board's `gens`, the viewport's `view` generations, `revisions`, the current
/// `gate` answer and the reader's `vantage`. A gate whose key moved but whose answer is the same keeps the resolution,
/// under the new key.
fn holds(
    key: &mut ResolveKey,
    gens: Gens,
    view: ViewGens,
    revisions: &HashMap<StateKey, u64>,
    gate: Option<(u128, GateDecision)>,
    vantage: Option<&Option<Vantage>>,
) -> bool {
    let same = key.shared == gens.shared
        && key.keys == view.keys
        && key.focus.is_none_or(|focus| focus == (gens.focus, view.focus))
        && key.edits.is_none_or(|edits| edits == view.edits)
        && key.state.is_none_or(|(state, revision)| revisions.get(&state).copied().unwrap_or(0) == revision)
        && key.vantage.as_ref() == vantage;
    let gate = match (key.gate, gate) {
        (kept, now) if kept == now => true,
        (Some((_, kept)), Some((now, answer))) if kept == answer => {
            key.gate = Some((now, answer));
            true
        }
        _ => false,
    };
    same && gate
}

/// Whether `id` is an open layer of `viewport` whose keys are a dialog's: the root of a dialog an instance chain runs
/// through.
fn is_dialog_layer(ctx: &Context, viewport: ViewportId, id: Id) -> bool {
    overlay::entry_in(ctx, viewport, id).is_some_and(|entry| entry.keys == OwnerClass::Dialog)
}

/// The edits of the stop that holds key focus in `viewport`, and those of them that do nothing now.
fn focused_edits(ctx: &Context, viewport: ViewportId) -> Option<(EditSet, EditSet)> {
    focus::record(ctx, viewport).keys.map(|keys| (keys.edits, keys.inactive))
}

/// Notes, in the read record, that the running code showed a resolution under `key` (a state's, or the focused stop's
/// answer): a settled memoized view that showed it runs when `begin` resolves the command from the same reader to something
/// else (a state, the gate, a modal layer, an instance or the stop's edits changed), and a change published after it in
/// the pass runs the pass again.
fn note_read(ctx: &Context, key: Option<BindKey>) {
    let Some(key) = key else { return };
    reads::note(ctx, key, Id::NULL, measure::active(ctx), &[]);
}

/// Where a resolution judges a command from: the modal facts and the focus. The board's own is the key focus of the
/// running pass; a surface that closes before its command runs (the palette) judges from the window under it.
#[derive(Clone, Default, PartialEq)]
struct Vantage {
    /// The window the command comes from; `None` is the running pass's. An input hook reads the keys of a child window
    /// while its parent's pass still runs, and a native menu's click or an automation command runs from the root's pass
    /// for the window that has the keys.
    viewport: Option<ViewportId>,
    /// A modal layer blocks a window.
    modal_open: bool,
    /// A system dialog blocks the whole app, including command surfaces with no component chain.
    external_modal: bool,
    /// A dialog owns the keys at the focus.
    dialog_keys: bool,
    /// The instances the focus's commands reach (`Board::with_whole_dialog`), from the root of the modal layer the focus
    /// is in to the innermost: `ModalRule::Blocked` does not block these for a source with no component of its own. Empty
    /// while the focus is outside every modal layer.
    inside_modal: Vec<Id>,
    /// The instances the focus is in, outermost first, per viewport, without those `Board::with_whole_dialog` adds.
    focused: Vec<(ViewportId, Vec<Id>)>,
    /// The edit commands the focused stop takes; `None` reads them from the stop that holds key focus when the
    /// command resolves.
    edits: Option<EditSet>,
    /// Those of `edits` that do nothing now, read with them.
    inactive: Option<EditSet>,
    /// An edit command is the app's: no instance around the focus answers for it, and it is delivered untargeted. Set
    /// by a surface that gives up the key focus before its command runs (`windowed`).
    app_edits: bool,
}

impl Vantage {
    /// The window whose own focus and instances come first.
    fn origin(&self, ctx: &Context) -> ViewportId {
        self.viewport.unwrap_or_else(|| pass::current_viewport(ctx))
    }
}

fn with<R>(ctx: &Context, f: impl FnOnce(&mut Board) -> R) -> R {
    pass_state::with::<Board, _>(ctx, f)
}

/// What a reader's lookup found.
enum Lookup {
    /// A kept resolution whose inputs are unchanged, and the key it was read under.
    Fresh(Arc<ResolvedCommand>, Option<BindKey>),
    /// A kept resolution some input of which changed.
    Stale,
    /// None.
    Missing,
}

#[cfg(feature = "suite")]
pub(crate) mod viewport_tests {
    use super::{Board, Instance, Vantage};
    use crate::runtime::commands::CommandScope;
    use crate::runtime::egui::memory;
    use crate::testing::{Frames, trial};
    use egui::ViewportId;

    #[trial]
    fn a_scoped_command_prefers_the_viewport_that_received_it() {
        let mut frames = Frames::new();
        let left = ViewportId::from_hash_of("left document");
        let right = ViewportId::from_hash_of("right document");
        let left_canvas = memory::unique("left canvas");
        let right_canvas = memory::unique("right canvas");
        let right_panel = memory::unique("right panel");
        let left_tools = memory::unique("left tools");
        let right_tools = memory::unique("right tools");
        let canvas = CommandScope::new("test.canvas");
        let panel = CommandScope::new("test.panel");
        let tools = CommandScope::new("test.tools");
        let mut board = Board::default();
        for (id, scope, viewport) in [
            (left_canvas, canvas, left),
            (right_canvas, canvas, right),
            (right_panel, panel, right),
            (left_tools, tools, left),
            (right_tools, tools, right),
        ] {
            board.instances.upsert(Instance { id, scope, viewport, stamp: 0, layer: None });
        }
        let from = Vantage { focused: vec![(left, vec![left_canvas]), (right, vec![right_panel, right_canvas])], ..Default::default() };

        for (viewport, expected, own_tools) in [(left, left_canvas, left_tools), (right, right_canvas, right_tools)] {
            // The same window with its focus moved off every instance.
            board.views.entry(viewport).or_default().last_focused = vec![expected];
            let mut off = from.clone();
            off.focused.iter_mut().filter(|(at, _)| *at == viewport).for_each(|(_, chain)| chain.clear());
            let mut in_panel = from.clone();
            in_panel.focused.iter_mut().filter(|(at, _)| *at == viewport).for_each(|(_, chain)| *chain = vec![own_tools]);
            frames.frame_in_viewport(viewport, Vec::new(), |ui| {
                assert_eq!(board.pick(ui.ctx(), canvas.name(), &off), Some(expected), "the last-focused canvas beats another window's chain");
                assert_eq!(board.pick(ui.ctx(), canvas.name(), &from), Some(expected));
                assert_eq!(board.pick(ui.ctx(), panel.name(), &from), Some(right_panel), "a scope in another viewport remains reachable");
                // Focus in a scoped panel: its chain has replaced the last-focused one.
                board.views.entry(viewport).or_default().last_focused = vec![own_tools];
                assert_eq!(board.pick(ui.ctx(), canvas.name(), &in_panel), Some(expected), "this window's canvas beats another window's chain");
                // A canvas in the other window holds a momentary tool open: it beats this window's last-focused and own
                // instances, but not the focus of this window.
                let held = if viewport == left { right_canvas } else { left_canvas };
                board.held_open = Some(held);
                assert_eq!(board.pick(ui.ctx(), canvas.name(), &off), Some(held), "a held-open canvas in another window beats this window's own");
                assert_eq!(board.pick(ui.ctx(), canvas.name(), &from), Some(expected), "the focus of this window beats a held-open canvas");
                board.held_open = None;
            });
        }
    }
}

impl Board {
    /// Notes that the state under `key` changed: the readers of it resolve again.
    fn bump_state(&mut self, key: StateKey) {
        self.state_seq += 1;
        self.revisions.insert(key, self.state_seq);
        self.state_log.push((self.state_seq, key));
    }

    /// The gate's key and its answer for `command`, asking it once per command under each key.
    fn gate_answer(&mut self, command: &CommandRef) -> Option<(u128, GateDecision)> {
        let gate = self.gate.as_ref()?;
        let answer = match self.gate_answers.get(command.key_text().as_ref()) {
            Some(answer) => *answer,
            None => {
                let answer = gate.decision(command);
                self.gate_answers.insert(command.key(), answer);
                answer
            }
        };
        Some((gate.key(), answer))
    }

    /// The generations of `viewport`'s own vantage facts.
    fn view_gens(&self, viewport: ViewportId) -> ViewGens {
        self.views.get(&viewport).map_or_else(ViewGens::default, |view| view.gens)
    }

    /// What `reader` of `viewport` was shown of `command`, judged from `vantage` (a layered reader's). `edits` is the
    /// focused stop's edits now: a resolution that read them is stale once an end hook moved them, before the next
    /// `begin` moves the edits generation (a read between passes).
    fn lookup(
        &mut self,
        viewport: ViewportId,
        reader: &Reader,
        command: &CommandRef,
        vantage: Option<&Option<Vantage>>,
        edits: Option<(EditSet, EditSet)>,
    ) -> Lookup {
        let Some(&number) = self.numbers.get(command.id.as_str()) else { return Lookup::Missing };
        let gate = self.gate_answer(command);
        let view = self.view_gens(viewport);
        let edits_moved = self.views.get(&viewport).is_some_and(|kept| kept.edits != edits);
        let Some(shown) = self.shown.get_mut(&viewport) else { return Lookup::Missing };
        let Some(id) = shown.find(reader, number, command) else { return Lookup::Missing };
        let Some(entry) = shown.entries.get_mut(&id) else { return Lookup::Missing };
        let edits_hold = !edits_moved || entry.kept.key.edits.is_none();
        if holds(&mut entry.kept.key, self.gens, view, &self.revisions, gate, vantage) && edits_hold {
            Lookup::Fresh(Arc::clone(&entry.kept.resolved), entry.kept.key.bind())
        } else {
            Lookup::Stale
        }
    }

    /// Keeps `resolved`, made from `key`, as what `reader` of `viewport` was shown.
    fn keep(&mut self, viewport: ViewportId, reader: Reader, resolved: Arc<ResolvedCommand>, key: ResolveKey) {
        let number = key.number;
        self.shown.entry(viewport).or_default().keep(reader, number, Kept { resolved, key });
    }

    fn live(&self, ctx: &Context, instance: &Instance) -> bool {
        instance.stamp + 1 >= pass::pass_nr(ctx, instance.viewport)
    }

    fn live_instances(&self, ctx: &Context, scope: &str) -> Vec<Id> {
        self.instances.iter().filter(|i| self.within(i.scope.name(), scope) && self.live(ctx, i)).map(|i| i.id).collect()
    }

    /// Whether an instance of `scope` is also an instance of `ancestor`: they are one scope, or `ancestor` is among
    /// the scopes `scope` was declared a child of.
    fn within(&self, scope: &str, ancestor: &str) -> bool {
        let mut at = scope;
        for _ in 0..=self.parents.len() {
            if at == ancestor {
                return true;
            }
            match self.parents.get(at) {
                Some(parent) => at = parent,
                None => return false,
            }
        }
        false
    }

    /// `scope` and the scopes it was declared a child of, innermost first.
    fn lineage(&self, scope: &'static str) -> Vec<&'static str> {
        let mut out = vec![scope];
        while let Some(parent) = self.parents.get(out[out.len() - 1]).copied().filter(|parent| !out.contains(parent)) {
            out.push(parent);
        }
        out
    }

    /// The innermost instance in `chain` that receives the commands of `scope`.
    fn innermost(&self, chain: &CommandChain, scope: &str) -> Option<Id> {
        chain.innermost_where(|of| self.within(of, scope))
    }

    /// The instance of `scope` a command routed to `at` goes to: `at` when it is an instance of the scope itself (a
    /// canvas), else the innermost instance in `around`, the chain of the context `at` was shown in.
    fn instance_around(&self, at: Id, around: &CommandChain, scope: &str) -> Option<Id> {
        let own = self.instances.get(at).is_some_and(|i| self.within(i.scope.name(), scope));
        if own { Some(at) } else { self.innermost(around, scope) }
    }

    /// The keymap and the scopes a key matches in while `chain` (outermost first) has the keys.
    fn key_scopes(&self, chain: &[Id]) -> Option<KeyScopes> {
        let keymap = self.keymap.as_ref().map(|cache| Arc::clone(&cache.keymap))?;
        let scopes = self.scopes_around(chain);
        let typing = scopes.iter().copied().filter(|scope| self.registry.is_typing_scope(scope)).collect();
        Some(KeyScopes { keymap, scopes, held: self.held_scopes(None), typing })
    }

    /// Where keys go when no stop takes them: an open key layer, or the window and its page.
    fn unfocused_key_chain(&self, ctx: &Context, viewport: ViewportId, shell: Option<Id>, key_layer: Option<Id>) -> Vec<Id> {
        match key_layer {
            Some(layer) => {
                self.instances.iter().filter(|i| i.viewport == viewport && i.layer == Some(layer) && self.live(ctx, i)).map(|i| i.id).collect()
            }
            None => shell.into_iter().chain(self.page_roots.get(&viewport).copied()).collect(),
        }
    }

    /// Whether the instance that took the press of `held` still shows, or the application took it. A hold of an instance
    /// that went away acts on nothing until the instance is back.
    fn reaches_holder(&self, held: &Held) -> bool {
        held.target.is_none_or(|id| self.instances.contains(id))
    }

    /// The scopes whose keys work now: those of the momentary commands whose key is held, and of the command each key
    /// runs since the modifiers changed. The scopes that the key `but` holds are left out.
    fn held_scopes(&self, but: Option<craft_keymap::Key>) -> Vec<&'static str> {
        let others = self.held.iter().filter(|held| Some(held.down.key) != but && self.reaches_holder(held));
        let ids = others.flat_map(|held| [Some(held.command.id.as_str()), held.runs.and_then(|(_, id)| id)]);
        ids.flatten().filter_map(|id| self.registry.held_scope(id)).collect()
    }

    /// Whether the commands of `scope` go to the application: the app scope's, and a held scope's, which no instance
    /// is ever of.
    fn to_app(&self, scope: &str) -> bool {
        is_app(scope) || self.registry.is_held_scope(scope)
    }

    fn is_live(&self, ctx: &Context, id: Id) -> bool {
        self.instances.get(id).is_some_and(|i| self.live(ctx, i))
    }

    /// The definition of `command`: the linked sets' by id, else the frame's app catalog's.
    fn def(&self, command: &CommandRef) -> Option<&CommandDef> {
        self.registry.get(&command.id).or_else(|| self.app.as_ref()?.get(command))
    }

    /// Whether `command` is the frame's app catalog's own: no linked set defines it.
    fn in_app_catalog(&self, command: &CommandRef) -> bool {
        self.registry.get(&command.id).is_none() && self.app.as_ref().is_some_and(|app| app.get(command).is_some())
    }

    /// The scope name of `command`; commands no definition names belong to the application.
    fn scope_of(&self, command: &CommandRef) -> &str {
        self.def(command).map_or(CommandScope::APP.name(), |def| def.scope.as_str())
    }

    /// The app's state of `command`: the one set for its params, else the one set for its bare id.
    fn app_state(&self, number: u32, command: &CommandRef) -> Option<&CommandState> {
        params_key(command).and_then(|key| self.app_states.get(&(number, Some(key)))).or_else(|| self.app_states.get(&(number, None)))
    }

    fn state_key(&self, command: &CommandRef, instance: Option<Id>) -> Option<StateKey> {
        self.numbers.get(command.id.as_str()).map(|&number| (number, instance))
    }

    fn number(&mut self, id: &str) -> u32 {
        match self.numbers.get(id) {
            Some(&number) => number,
            None => {
                let number = u32::try_from(self.numbers.len()).unwrap_or(u32::MAX);
                self.numbers.insert(id.to_owned(), number);
                number
            }
        }
    }

    /// The instance a source with no component of its own delivers `scope`'s commands to.
    fn pick(&self, ctx: &Context, scope: &str, from: &Vantage) -> Option<Id> {
        let viewport = from.origin(ctx);
        // Other windows retain their focus chains. Use those only if the originating
        // window has no instance of this scope and no held-open canvas matches.
        let around = |own: bool| {
            let chains = from.focused.iter().filter(move |(at, _)| (*at == viewport) == own);
            chains.flat_map(|(at, chain)| self.with_whole_dialog(ctx, *at, chain.clone()))
        };
        let last = self.views.get(&viewport).map_or(&[][..], |view| view.last_focused.as_slice());
        let live = self.live_instances(ctx, scope);
        // A focused scoped panel replaces the last-focused chain, so this window's instances rank by themselves too,
        // the first registered highest.
        let own = live.iter().rev().filter(|id| self.instances.get(**id).is_some_and(|i| i.viewport == viewport));
        // Lowest rank first: `pick_instance` searches from the end.
        let shown = own.chain(last).chain(self.held_open.iter()).copied();
        let ranked: Vec<Id> = around(false).chain(shown).chain(around(true)).collect();
        pick_instance(&live, &ranked, &[])
    }

    /// The non-app scopes around the focus, innermost first. An instance of a child scope also brings the scopes it
    /// is declared inside, after every enclosing instance's own: the keymap ranks by this order, and a panel around the
    /// focus is nearer than a scope the focused one was only declared inside.
    fn scopes_around(&self, chain: &[Id]) -> Vec<&'static str> {
        let mut scopes: Vec<&'static str> = chain.iter().rev().filter_map(|id| self.instances.get(*id)).map(|i| i.scope.name()).collect();
        for own in scopes.clone() {
            for parent in self.lineage(own).into_iter().skip(1) {
                if !scopes.contains(&parent) {
                    scopes.push(parent);
                }
            }
        }
        scopes.retain(|scope| !is_app(scope));
        scopes
    }

    /// `chain` of `viewport` (outermost first) with the instances whose keys work in the whole dialog around them
    /// (`CommandSet::WHOLE_DIALOG`), for its innermost dialog: right after the dialog, so every nearer scope takes a
    /// key first, and the first registered nearest, as in `pick`.
    fn with_whole_dialog(&self, ctx: &Context, viewport: ViewportId, mut chain: Vec<Id>) -> Vec<Id> {
        let Some(at) = chain.iter().rposition(|id| is_dialog_layer(ctx, viewport, *id)) else { return chain };
        let dialog = Some(chain[at]);
        let joins = |i: &&Instance| i.layer == dialog && self.registry.is_whole_dialog_scope(i.scope.name()) && self.live(ctx, i);
        let mut joined: Vec<Id> = self.instances.iter().filter(joins).map(|i| i.id).filter(|id| !chain.contains(id)).collect();
        joined.reverse();
        chain.splice(at + 1..at + 1, joined);
        chain
    }

    /// The instances of `chain` (outermost first) inside the top modal layer: its root and the instances within it.
    /// Empty when the chain is outside every modal layer.
    fn inside_modal_of(chain: &[Id], is_root: impl Fn(Id) -> bool) -> Vec<Id> {
        chain.iter().position(|id| is_root(*id)).map_or_else(Vec::new, |at| chain[at..].to_vec())
    }

    fn is_modal_root(&self, id: Id) -> bool {
        self.modal_roots.values().any(|root| *root == id)
    }

    /// The vantage of a key in `viewport` before `begin` has refreshed `here`: the focus is in the instances `chain`,
    /// outermost first, `external_modal` tells whether a system dialog is open now, and `dialog_keys` whether a dialog
    /// owns the keys at the recorded focus (`FocusedRecord::dialog`; the viewport's own flag is the last `begin`'s, from
    /// before that pass moved the focus).
    fn vantage_at(&self, ctx: &Context, viewport: ViewportId, chain: Vec<Id>, external_modal: bool, dialog_keys: bool) -> Vantage {
        // `here` holds the running pass's; `modal_open` stays, a modal layer in any window blocks them all.
        let mut from = Vantage { viewport: Some(viewport), external_modal, dialog_keys, ..self.here.clone() };
        from.inside_modal = Board::inside_modal_of(&self.with_whole_dialog(ctx, viewport, chain.clone()), |id| self.is_modal_root(id));
        match from.focused.iter_mut().find(|(at, _)| *at == viewport) {
            Some((_, focused)) => *focused = chain,
            None => from.focused.push((viewport, chain)),
        }
        from
    }

    /// Where `command` goes when a source with no component of its own fires it: `None` for an app-scope command,
    /// else the picked instance, which may not exist.
    fn target_of(&self, ctx: &Context, command: &CommandRef, from: &Vantage) -> (bool, Option<Id>) {
        let scope = self.scope_of(command);
        let app = self.to_app(scope);
        (app, if app { None } else { self.pick(ctx, scope, from) })
    }

    /// Who answers for `command` ahead of the app: an instance inside the top modal layer that published its state,
    /// else the focused component when it takes the command as an edit (inside a modal layer, only when the focus
    /// is in it), else, outside the modal layers, the innermost instance around the focus that published its state
    /// (a slide list's Select All with the focus in the list), within the modeless dialog the focus is in.
    fn declaring(&self, ctx: &Context, command: &CommandRef, from: &Vantage, reads: &mut Reads) -> Option<Declaration> {
        reads.focus = true;
        let dialog_open = from.modal_open || from.dialog_keys;
        let number = *self.numbers.get(command.id.as_str())?;
        let published = self.modal_published.iter().chain(&self.modal_published_last).find(|(published, _)| *published == number);
        if let Some(id) = published.and_then(|(_, id)| *id).filter(|_| dialog_open) {
            return Some(Declaration::Instance(id));
        }
        let viewport = from.origin(ctx);
        let around = || {
            let (_, chain) = from.focused.iter().find(|(at, _)| *at == viewport).filter(|_| !from.modal_open)?;
            // In a modeless dialog that owns the keys, the instances inside it answer (an editor window's Select All),
            // never those it was declared inside, which lie behind it.
            let chain = self.with_whole_dialog(ctx, viewport, chain.clone());
            let chain = if from.dialog_keys { &chain[chain.iter().rposition(|id| is_dialog_layer(ctx, viewport, *id))?..] } else { &chain[..] };
            let published = |id: &&Id| self.published.contains_key(&(number, Some(**id)));
            chain.iter().rev().find(published).map(|id| Declaration::Instance(*id))
        };
        let Some(edit) = self.registry.edit_of(&command.id) else { return around() };
        // A surface that gave up the focus has no focused part and no instance around it that answers for an edit.
        if from.app_edits {
            return None;
        }
        let keys = match from.edits {
            Some(edits) => Some((edits, from.inactive.unwrap_or(EditSet::NONE))),
            None => {
                reads.edits = true;
                focused_edits(ctx, viewport)
            }
        };
        let in_reach = !dialog_open || !from.inside_modal.is_empty();
        let Some((edits, inactive)) = keys.filter(|_| in_reach) else { return around() };
        let inactive = inactive.contains(edit);
        // An Undo or Redo the focused part has no step for goes where `fall_through` sends it (the declaring instance
        // or the app command), so that target answers for it and its state enables the command: a toolbar Undo stays
        // enabled while the app can undo though the field cannot. Cut, Copy and Delete with nothing selected stay the
        // part's and disabled.
        let falls_through = inactive && matches!(edit, EditCommand::Undo | EditCommand::Redo);
        if !falls_through && edits.contains(edit) {
            return Some(Declaration::Focused { inactive });
        }
        around()
    }

    /// `command` as seen by `instance`, or by the app for an app-scope command, from `from`, before the gate, and the
    /// key of the state it read (`None` when the focused component answers for the command).
    fn resolve(
        &self,
        ctx: &Context,
        command: &CommandRef,
        instance: Option<Id>,
        reach: Reach<'_>,
        from: &Vantage,
        reads: &mut Reads,
    ) -> (ResolvedCommand, Option<StateKey>) {
        let def = self.def(command);
        let app = self.to_app(self.scope_of(command));
        let instance = if app { None } else { instance };
        let dialog_open = from.modal_open || from.dialog_keys;
        // A command no set registers is never blocked.
        let rule = def.map(|def| def.modal);
        // The instance inside the top modal that declares the command, which then answers for it.
        let declaring = (rule == Some(ModalRule::Declared)).then(|| self.declaring(ctx, command, from, reads)).flatten();
        // The declaring instance answers for the command: it is where the command is delivered. The focused component
        // answers for itself, so the app's state of the command does not apply.
        let instance = match declaring {
            Some(Declaration::Instance(id)) => Some(id),
            _ => instance,
        };
        let key = match declaring {
            Some(Declaration::Instance(id)) => self.numbers.get(command.id.as_str()).map(|&number| (number, Some(id))),
            Some(Declaration::Focused { .. }) => None,
            // The app's states (`CommandInput::states`) enable its catalog's commands; the instance only routes them.
            None if self.in_app_catalog(command) => self.state_key(command, None),
            None => self.state_key(command, instance),
        };
        // An app-scope state is the app's held one; an instance's is the one it last published.
        let state = match key {
            Some((number, None)) => self.app_state(number, command),
            Some(key) => self.published.get(&key),
            None => None,
        };
        let flags = state.map_or(CommandFlags::DEFAULT, CommandState::flags);
        // The focused part answers for a declared edit's flags, but its title and icon stay the app's, so the edit's
        // label does not change language with the focus (#3569). The hint stays the part's: the app's hint describes
        // the app's own enable state, which the part's flags override.
        let app_number = matches!(declaring, Some(Declaration::Focused { .. })).then(|| self.numbers.get(command.id.as_str()).copied()).flatten();
        let shown = state.or_else(|| app_number.and_then(|number| self.app_state(number, command)));
        // The resolution reads the app's held state, so a change to it invalidates the kept resolution.
        let key = key.or(app_number.map(|number| (number, None)));
        let reached = declaring.is_some()
            || instance.is_some_and(|id| match reach {
                Reach::Focus => {
                    reads.focus = true;
                    from.inside_modal.contains(&id)
                }
                Reach::Chain(chain) => chain.ids().skip_while(|at| !self.is_modal_root(*at)).any(|at| at == id),
            });
        let modal = !dialog_open
            || match rule {
                None | Some(ModalRule::Always) => true,
                // A modeless dialog that owns the keys has no modal root to reach into. The canvas a modal layer
                // holds open is the one instance outside it that its view commands reach.
                Some(ModalRule::InDialogs) => app || !from.modal_open || reached || instance.is_some_and(|id| Some(id) == self.held_open),
                // `Blocked` and `Declared`.
                Some(_) => reached,
            };
        let live = app || instance.is_some_and(|id| self.is_live(ctx, id));
        let available = live && !matches!(declaring, Some(Declaration::Focused { inactive: true }));
        let refused = from.external_modal || !modal || !available;
        // A system dialog covers every command surface. Within the app, only a component outside the modal's chain
        // sits behind that modal layer.
        let behind_modal = flags.enabled
            && available
            && ((from.external_modal && modal)
                || (from.modal_open && !modal && matches!(reach, Reach::Chain(chain) if !chain.ids().any(|at| self.is_modal_root(at)))));
        let chords = self.keymap.as_ref().map(|cache| cache.keymap.shown_chords(command)).unwrap_or_default();
        let chord = chords.first().copied();
        let chord_text = chord.and_then(|chord| self.keymap.as_ref()?.shown_text.get(&chord).cloned());
        let resolved = ResolvedCommand {
            label: shown
                .and_then(|s| s.title_ref().cloned())
                .unwrap_or_else(|| def.map_or_else(|| Arc::from(command.id.as_str()), |def| translated(ctx, &command.id, &def.label))),
            catalog_label: def.map(|def| Arc::from(def.label.as_str())),
            icon: shown.and_then(|s| s.icon_ref().cloned()).or_else(|| def.and_then(|def| def.icon.clone())),
            chord,
            chord_text,
            chords,
            enabled: flags.enabled && !refused,
            refused,
            checked: flags.checked,
            marked: state.is_some_and(CommandState::is_marked),
            hint: state.and_then(|s| s.hint_ref().cloned()),
            hint_alone: state.is_some_and(CommandState::is_hint_alone),
            kind: def.map_or(CommandKind::Command, |def| def.kind.clone()),
            edit: self.registry.edit_of(&command.id).is_some(),
            command: Arc::new(command.clone()),
            behind_modal,
            instance,
        };
        (resolved, key)
    }
}

fn is_app(scope: &str) -> bool {
    scope == CommandScope::APP.name()
}

/// The key of `command`'s app state when it carries params: `None` for a bare id, which answers every ref of its id.
fn params_key(command: &CommandRef) -> Option<String> {
    let key = command.key_text();
    (key != command.id.as_str()).then(|| key.into_owned())
}

/// The window's key matching: the keymap and the scopes a key matches in, innermost first. The key stage, the
/// routing question whether a scoped command takes a key (`binds_scoped`) and a key automation holds at a canvas
/// (`bound_around`) all match through it.
#[derive(Clone)]
struct KeyScopes {
    keymap: Arc<Keymap>,
    scopes: Vec<&'static str>,
    /// The held scopes ([`Board::held_scopes`]): the keymap's contexts, whose keys come before every scope's.
    held: Vec<&'static str>,
    /// The typing scopes among `scopes` (`CommandSet::TYPING`): contexts of the keymap too, active while typing.
    typing: Vec<&'static str>,
}

impl KeyScopes {
    /// Whether the command's own scope is reached. A panel command in the app catalog cannot use another panel's
    /// fallthrough binding when the keyboard is outside that panel.
    fn reaches(&self, board: &Board, command: &CommandRef) -> bool {
        let scope = board.scope_of(command);
        !board.in_app_catalog(command) || board.to_app(scope) || self.scopes.contains(&scope)
    }

    /// Runs `f` with the active scopes and the outer ones a press matches in, with `typing` when a text field has the
    /// keys. A held scope's keys stay with the text while typing; a typing scope's keys are the text component's own.
    fn matching<R>(&self, typing: bool, f: impl FnOnce(&Active<'_>, &[&str]) -> R) -> R {
        let (panel, outer) = self.scopes.split_first().map_or((None, &[][..]), |(panel, outer)| (Some(*panel), outer));
        let held: &[&'static str] = if typing { &[] } else { &self.held };
        let contexts: Vec<&str> = self.typing.iter().chain(held).copied().collect();
        f(&Active { panel, contexts: &contexts, typing }, outer)
    }

    /// What a press of `input` runs, read through `layout`. With `matcher`, the press's time and whether it is a held
    /// key's repeat, a press counts toward a double press; without, it is matched on its own. With a matcher, a binding
    /// of a command `accept` refuses (disabled where the press lands) is passed over for the press's next binding.
    fn press(&self, layout: &Layout, input: &KeyInput, typing: bool, matcher: Option<ChordMatch<'_>>) -> Option<Hit> {
        self.matching(typing, |active, outer| match matcher {
            Some((matcher, now, repeat, accept)) => matcher.press_where(layout, &self.keymap, &Press { input, repeat, now, active, outer }, accept),
            None => Matcher::single(layout, &self.keymap, input, active, outer),
        })
    }

    /// What a hold of `input`'s key runs, when a hold binding applies.
    fn hold(&self, layout: &Layout, input: &KeyInput, typing: bool) -> Option<Hit> {
        // PLAN: assumed `Matcher::hold(layout, keymap, input, active, outer) -> Option<Hit>` (kb.C13f, shortcuts-w3)
        self.matching(typing, |active, outer| Matcher::hold(layout, &self.keymap, input, active, outer))
    }

    /// Whether Alt with one of `command`'s chords runs its variant (`CommandDef::has_alt_variant`).
    fn has_alt_variant(&self, command: &CommandRef) -> bool {
        self.keymap.bindable(command).is_some_and(|def| def.has_alt_variant)
    }

    /// Whether a press of the Alt chord `chord`, `typing` or not, runs the Alt variant of a command bound to the chord
    /// without Alt, among the commands `reaches` takes, as the matcher finds it when nothing is bound to `chord` itself:
    /// a command `runs` refuses (a disabled one) is passed over. Without `enabled`, the variant of a disabled command
    /// counts too, where no enabled command is nearer.
    fn finds_variant(
        &self,
        chord: &Chord,
        typing: bool,
        enabled: bool,
        reaches: &dyn Fn(&CommandRef) -> bool,
        runs: &dyn Fn(&CommandRef) -> bool,
    ) -> bool {
        if typing && !self.keymap.typing_rule().fires(chord, self.keymap.platform()) {
            return false;
        }
        let plain = without_alt(chord);
        self.matching(typing, |active, outer| {
            let active = Active { typing: false, ..*active };
            let finds = |accept: &dyn Fn(&CommandRef) -> bool| match self.keymap.lookup_where(&plain, false, &active, outer, accept) {
                craft_keymap::Lookup::Run(command) => self.has_alt_variant(&command),
                _ => false,
            };
            finds(&|command| reaches(command) && runs(command))
                || (!enabled && finds(&|command| reaches(command) && (self.has_alt_variant(command) || runs(command))))
        })
    }
}

/// `chord` with its Alt released.
fn without_alt(chord: &Chord) -> Chord {
    Chord::new(craft_keymap::Mods { alt: false, ..chord.mods }, chord.key)
}

/// A press of `chord` known only by its key, as injected key events carry it: the typed key at its own position.
fn chord_input(chord: &Chord) -> KeyInput {
    KeyInput::new(chord.mods).with_typed(chord.key).with_physical(chord.key)
}

/// Loads the linked command sets; the stories' sets only with `stories`.
pub(crate) fn install(ctx: &Context, stories: bool) -> Result<(), registry::CommandDefError> {
    let registry = registry::Registry::shared(stories)?;
    with(ctx, |board| {
        board.registry = registry;
        board.gens.shared += 1;
    });
    Ok(())
}

/// A keymap with the chords it binds to the edit commands and to the window's keys.
#[derive(Clone)]
pub(crate) struct BuiltKeymap {
    keymap: Arc<Keymap>,
    edit_chords: Arc<[(EditCommand, Chord)]>,
    window_shortcuts: Arc<[(WindowShortcut, Chord)]>,
    /// The text of every chord the keymap shows, written once when the keymap is built.
    shown_text: Arc<HashMap<Chord, Arc<str>>>,
}

/// The keymap of `defs` on `platform` under `overrides`, with the system chords reserved, the app's typing rule when it
/// set one, and hold bindings counting when `holds`.
fn keymap_of(
    defs: Vec<CommandDef>,
    scopes: Scopes,
    platform: Platform,
    overrides: Option<&Arc<Overrides>>,
    typing: Option<TypingRule>,
    holds: bool,
) -> Keymap {
    let mut keymap = Keymap::new(defs, scopes, platform).with_reserved(craft_keymap::reserved::system(platform));
    if let Some(rule) = typing {
        keymap = keymap.with_typing_rule(rule);
    }
    keymap.set_holds(holds);
    if let Some(overrides) = overrides {
        keymap.set_overrides((**overrides).clone());
    }
    keymap
}

#[cfg(feature = "testing")]
thread_local! {
    static CHORD_TEXT_BUILDS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many chord texts this thread's keymap builds have written: one per distinct shown chord per build, never one
/// per report.
#[cfg(feature = "testing")]
#[doc(hidden)]
pub fn chord_text_builds() -> u64 {
    CHORD_TEXT_BUILDS.with(std::cell::Cell::get)
}

#[cfg(feature = "testing")]
thread_local! {
    static KEYMAP_BUILDS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many keymaps this thread has built: a frame builds one only when the platform, the overrides or the app
/// catalog's generation differ from the last built one's.
#[cfg(feature = "testing")]
#[doc(hidden)]
pub fn keymap_builds() -> u64 {
    KEYMAP_BUILDS.with(std::cell::Cell::get)
}

/// The keymap of `registry` and the app catalog `app` on `platform` under `overrides`, and the chords it binds to the
/// edit commands and to the window's keys. A catalog command whose id the registry has keeps the registry's
/// definition, and the catalog's default bindings join the registry's after them (an app's alternate keys, such as
/// F2/F3/F4 for Cut/Copy/Paste). The catalog's [`Dispatch`] joins too only when it says the app runs the keys itself,
/// so a set that already says so keeps it: an app that runs a linked set's command from its own key handling says so on
/// its def for the id, and the set's chord then shows without the key stage taking it.
///
/// A yielding library command's default chord (a window shortcut's, Quit's: `yields_default`) that another command also
/// binds is that command's: the library command loses it, so the app's binding beats the framework's default. One the
/// overrides name keeps what they give it.
fn build_keymap(
    registry: &registry::Registry,
    app: Option<&AppCatalog>,
    platform: Platform,
    overrides: Option<&Arc<Overrides>>,
    holds: bool,
) -> BuiltKeymap {
    #[cfg(feature = "testing")]
    KEYMAP_BUILDS.with(|builds| builds.set(builds.get() + 1));
    // A held scope and a typing scope are contexts of the keymap: their keys work while they are active, before any
    // panel's, and a typing scope's while typing too.
    let mut scopes = Scopes::new();
    for def in registry.defs() {
        if registry.is_held_scope(def.scope.as_str()) || registry.is_typing_scope(def.scope.as_str()) {
            scopes = scopes.with_context(def.scope.as_str());
        } else if !def.scope.is_app() {
            scopes = scopes.with_panel(def.scope.as_str());
        }
    }
    let app_defs: Vec<CommandDef> =
        app.map(|app| app.defs().iter().filter(|def| registry.get(&def.command.id).is_none()).cloned().collect()).unwrap_or_default();
    // `AppCatalog::new` refuses a context scope, so an app def's scope is the app's or a panel's.
    for def in app_defs.iter().filter(|def| !def.scope.is_app()) {
        scopes = scopes.with_panel(def.scope.as_str());
    }
    // The window-shortcut yield below reads the registry's definitions only.
    let joined = |defs: &[CommandDef]| -> Vec<CommandDef> { defs.iter().chain(&app_defs).cloned().collect() };
    let mut defs = registry.defs_for(platform);
    if let Some(app) = app {
        // The app's defaults for a linked set's command replace the set's, before the app's alternate keys join them.
        for def in &mut defs {
            if let Some(bindings) = app.replaced_defaults(&def.command.id) {
                def.defaults = bindings.to_vec();
            }
        }
        // Two commands are equal when their binding keys are.
        let mut index = HashMap::with_capacity(defs.len());
        for (at, def) in defs.iter().enumerate() {
            index.entry(def.command.key()).or_insert(at);
        }
        for extra in app.defs() {
            if let Some(def) = index.get(extra.command.key_text().as_ref()).and_then(|&at| defs.get_mut(at)) {
                // An app that runs the set's command itself says so on its def for the id: the set's def follows, so the
                // chord shows and the key stage leaves the key alone. A def that leaves the dispatch at the keymap's adds
                // its keys and leaves the set's dispatch alone, which a set running its own keys keeps.
                if extra.dispatch == Dispatch::App {
                    def.dispatch = Dispatch::App;
                }
                for binding in &extra.defaults {
                    if !def.defaults.contains(binding) {
                        def.defaults.push(binding.clone());
                    }
                }
            }
        }
    }
    let typing = app.and_then(AppCatalog::typing);
    let mut keymap = keymap_of(joined(defs.as_slice()), scopes.clone(), platform, overrides, typing, holds);
    let overridden = |def: &CommandDef| overrides.is_some_and(|overrides| overrides.get(&def.command.id).is_some());
    let yielded: Vec<(CommandRef, Trigger)> = defs
        .iter()
        .filter(|def| yields_default(&def.command) && !overridden(def))
        .flat_map(|def| keymap.conflicts_with(&def.command))
        .filter(|conflict| !yields_default(&conflict.b.0))
        .map(|conflict| (conflict.a.0, conflict.chord))
        .collect();
    if !yielded.is_empty() {
        for def in &mut defs {
            def.defaults
                .retain(|binding| !yielded.iter().any(|(command, chord)| *command == def.command && binding.trigger.effective(platform) == *chord));
        }
        keymap = keymap_of(joined(defs.as_slice()), scopes, platform, overrides, typing, holds);
    }
    // An override whose key names no command binds nothing and leaves that command's defaults in place; a misspelt id in
    // an app's own table otherwise fails without a trace.
    for problem in keymap.problems() {
        if let Problem::UnknownCommand { key } = problem {
            log::warn!("shortcut override `{key}` names no command and binds nothing");
        }
    }
    let window_shortcuts = keymap
        .catalog()
        .iter()
        // A command the app runs itself has no key of the window's: the input hook leaves its chords in the raw input.
        .filter(|def| def.dispatch != Dispatch::App)
        .filter_map(|def| WindowShortcut::of(&def.command).map(|key| (key, &def.command)))
        .flat_map(|(key, command)| {
            keymap.bindings(command).into_iter().filter_map(|binding| binding.trigger.single_chord()).map(move |chord| (key, chord))
        })
        .collect();
    let edit_chords = keymap
        .catalog()
        .iter()
        .filter(|def| def.dispatch != Dispatch::App)
        .filter_map(|def| registry.edit_of(&def.command.id).map(|edit| (edit, &def.command)))
        // Delete's keys (Delete, Backspace) stay a focused text part's own deletion, which also deletes one character.
        .filter(|(edit, _)| *edit != EditCommand::Delete)
        .flat_map(|(edit, command)| {
            // Only the platform's own text-editing chords: an app's alternate key (F4 for Paste) is a command key,
            // which the typing rule decides on, as a text field elsewhere on the platform ignores it.
            keymap
                .bindings(command)
                .into_iter()
                .filter_map(|binding| binding.trigger.single_chord())
                .filter(|chord| craft_keymap::text_editing_chords(platform).contains(&chord.effective(platform)))
                .map(move |chord| (edit, chord))
        })
        .collect();
    let mut shown_text = HashMap::new();
    for def in keymap.catalog() {
        if let Some(chord) = keymap.shown_chord(&def.command) {
            shown_text.entry(chord).or_insert_with(|| {
                #[cfg(feature = "testing")]
                CHORD_TEXT_BUILDS.with(|builds| builds.set(builds.get() + 1));
                Arc::from(chord.display(platform))
            });
        }
    }
    BuiltKeymap { keymap: Arc::new(keymap), edit_chords, window_shortcuts, shown_text: Arc::new(shown_text) }
}

/// Builds or reuses a keymap owned by this exact command registry: one with no catalog, no overrides and holds off is
/// built once per platform.
fn keymap_for(
    registry: &Arc<registry::Registry>,
    app: Option<&AppCatalog>,
    platform: Platform,
    overrides: Option<&Arc<Overrides>>,
    holds: bool,
) -> BuiltKeymap {
    if app.is_some() || overrides.is_some() || holds {
        return build_keymap(registry, app, platform, overrides, holds);
    }
    let mut kept = registry.keymaps.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((_, built)) = kept.iter().find(|(on, _)| *on == platform) {
        return built.clone();
    }
    let built = build_keymap(registry, None, platform, None, false);
    kept.push((platform, built.clone()));
    built
}

/// Declares that an instance of `child` also receives the commands of `parent`, and that its shortcuts rank inside the
/// parent's. The workspace scope of a full-window dialog is a child of the view scope.
#[doc(hidden)]
pub fn declare_child(ctx: &Context, child: CommandScope, parent: CommandScope) {
    with(ctx, |board| {
        if board.parents.insert(child.name(), parent.name()) != Some(parent.name()) {
            board.gens.shared += 1;
        }
    });
}

/// The innermost instance in `chain` that receives the commands of `scope`: an instance of the scope or of a child of it.
pub(crate) fn innermost(ctx: &Context, chain: &CommandChain, scope: &str) -> Option<Id> {
    with(ctx, |board| board.innermost(chain, scope))
}

/// The platform the keymap and the chords shown are read for.
fn platform(ctx: &Context) -> Platform {
    crate::runtime::windows::os_of(ctx)
}

/// Before each frame: the app's states are read again
/// when their revision moved, the gate and the catalog are this frame's, and the keymap follows the user's overrides
/// and the catalog's generation. The readers of an input that changed run from `begin`, which resolves again what each
/// was shown.
pub(crate) fn set_input(ctx: &Context, input: &CommandInput) {
    let platform = platform(ctx);
    let generation = input.catalog.as_ref().map(AppCatalog::generation);
    let holds = input.holds.is_some();
    let shadowed = with(ctx, |board| {
        if board.modal_published_last.iter().any(|key| !board.modal_published.contains(key)) {
            board.gens.shared += 1;
        }
        board.modal_published_last = std::mem::take(&mut board.modal_published);
        let revision = input.states.as_ref().map(|(revision, _)| *revision);
        if revision != board.app_revision {
            board.app_revision = revision;
            let mut states = HashMap::new();
            for (command, state) in input.states.iter().flat_map(|(_, states)| states.iter()) {
                states.insert((board.number(&command.id), params_key(command)), state.clone());
            }
            let changed: Vec<u32> = states
                .iter()
                .filter(|(key, state)| board.app_states.get(*key) != Some(*state))
                .map(|(key, _)| key.0)
                .chain(board.app_states.keys().filter(|key| !states.contains_key(*key)).map(|key| key.0))
                .collect();
            board.app_states = states;
            for number in changed {
                board.bump_state((number, None));
            }
        }
        if input.gate.as_ref().map(CommandGate::key) != board.gate.as_ref().map(CommandGate::key) {
            board.gate_answers.clear();
        }
        board.gate = input.gate.clone();
        board.app = input.catalog.clone();
        board.hold_delay = input.holds.unwrap_or_default();
        // Turning holds off ends a wait: its key's hold no longer exists.
        if !holds {
            board.hold_wait = None;
        }
        board.paste_reads_clipboard = input.paste_reads_clipboard;
        board.played = input.played.clone();
        let stale = board.keymap.as_ref().is_none_or(|cache| {
            cache.platform != platform
                || cache.generation != generation
                || cache.holds != holds
                || match (&cache.overrides, &input.overrides) {
                    // An app may hand its overrides anew on every frame: only a change of entries builds a keymap.
                    (Some(a), Some(b)) => !Arc::ptr_eq(a, b) && **a != **b,
                    (None, None) => false,
                    _ => true,
                }
        });
        let mut shadowed = Vec::new();
        if stale {
            let BuiltKeymap { keymap, edit_chords, window_shortcuts, shown_text } =
                keymap_for(&board.registry, input.catalog.as_ref(), platform, input.overrides.as_ref(), holds);
            board.keymap = Some(KeymapCache {
                keymap,
                platform,
                overrides: input.overrides.clone(),
                generation,
                holds,
                edit_chords,
                window_shortcuts,
                shown_text,
            });
            board.gens.shared += 1;
            board.keymaps += 1;
            for def in input.catalog.as_ref().map_or(&[][..], AppCatalog::defs) {
                if board.registry.get(&def.command.id).is_some() && board.shadowed.insert(def.command.id.clone()) {
                    shadowed.push(def.command.id.clone());
                }
            }
        }
        shadowed
    });
    for id in shadowed {
        log::warn!("the app catalog defines {id}, which a linked command set defines: the set's definition is the command's");
    }
}

/// Tells the app of a key press `hit` that ran nothing because its command `resolved` is disabled, when the app's own
/// state of an app-scope command (`app`) is all that disables it, so the app can say why nothing ran
/// (`FrameOutput::declined`). A refusal by the gate, the modal rule or a declaring instance's state is not the app's to
/// explain. A declined Paste carries the pass's `pasted` content, as a fired one does, for an app that answers the key
/// with a paste of its own.
fn decline(ctx: &Context, hit: Hit, app: bool, resolved: &ResolvedCommand, time: f64, pasted: Option<&super::ClipContent>) {
    if resolved.enabled || !app || resolved.instance.is_some() || resolved.refused {
        return;
    }
    let pasted = pasted.filter(|_| with(ctx, |board| board.registry.edit_of(&hit.command.id) == Some(EditCommand::Paste))).cloned();
    let declined = Fired {
        command: hit.command,
        target: None,
        source: FireSource::Key,
        phase: FirePhase::Press,
        cycle: hit.cycle.len() > 1,
        alt_variant: hit.alt_variant,
        from_hold: hit.trigger.is_hold(),
        shortcut_chord: hit.trigger.chord(),
        mods: hit.trigger.mods(),
        time,
        place: None,
        pasted,
        paste_at: None,
    };
    with(ctx, |board| board.declined.push(declined));
}

/// The chords the keymap binds to the edit commands, which the input hook removes from the raw input when the
/// focused component lists the command.
pub(crate) fn edit_chords(ctx: &Context) -> Arc<[(EditCommand, Chord)]> {
    with(ctx, |board| board.keymap.as_ref().map(|cache| Arc::clone(&cache.edit_chords)).unwrap_or_default())
}

/// The generation of the window's keymap without noting a read: it moves each time a new keymap is built.
pub(crate) fn keymap_built(ctx: &Context) -> u64 {
    with(ctx, |board| board.keymaps)
}

/// The generation of the window's keymap, for a key that holds what is derived from its chords: it moves each time a
/// new keymap is built. The caller's view reads the keymap, so a change of it runs the view.
pub fn keymap_generation(ctx: &Context) -> u64 {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Keymap);
    keymap_built(ctx)
}

/// Whether the queue holds a command for one of `instances`: only a run of the view they registered in takes it.
pub(crate) fn queued_for(ctx: &Context, instances: &[Id]) -> bool {
    !instances.is_empty() && with(ctx, |board| board.queue.iter().any(|fired| fired.target.is_some_and(|target| instances.contains(&target))))
}

/// The bindings the window's keymap gives `command`; none before the first frame builds one.
pub(crate) fn bindings(ctx: &Context, command: &CommandRef) -> Vec<craft_keymap::Binding> {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Keymap);
    with(ctx, |board| board.keymap.as_ref().map(|cache| cache.keymap.bindings(command)).unwrap_or_default())
}

/// The chord the window's keymap shows for `command` (`Keymap::shown_chord`); none before the first frame builds one.
pub(crate) fn chord(ctx: &Context, command: &CommandRef) -> Option<Chord> {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Keymap);
    with(ctx, |board| board.keymap.as_ref().and_then(|cache| cache.keymap.shown_chord(command)))
}

/// The chords a tooltip lists for `command` (`Keymap::shown_chords`); none before the first frame builds a keymap.
pub(crate) fn chords(ctx: &Context, command: &CommandRef) -> Arc<[Chord]> {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Keymap);
    with(ctx, |board| board.keymap.as_ref().map(|cache| cache.keymap.shown_chords(command)).unwrap_or_default())
}

/// The window's own keymap: the registry scopes, the app catalog, the window shortcuts and the app's overrides, as the
/// board resolves keys with it; none before the first frame builds one.
pub fn keymap(ctx: &Context) -> Option<Arc<Keymap>> {
    with(ctx, |board| board.keymap.as_ref().map(|cache| Arc::clone(&cache.keymap)))
}

/// The command that holds `chord` in the window's keymap (`Keymap::holder`); none before the first frame builds one.
pub(crate) fn holder(ctx: &Context, chord: &Chord) -> Option<CommandRef> {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Keymap);
    with(ctx, |board| board.keymap.as_ref().and_then(|cache| cache.keymap.holder(chord)))
}

/// Whether a press of `chord` in `viewport` can run something: a command the window's keymap binds it to in a scope
/// around the viewport's recorded focus, matched as the key stage matches a press outside typing, is enabled with
/// the current external modal flag. An Alt chord runs the Alt variant of a command bound to it without Alt too
/// (`CommandDef::has_alt_variant`); that is matched as typing where a text component has the keys, whose typing rule can
/// keep the chord. A binding in a scope that is not around the focus (a typing scope with no editor shown) runs nothing.
/// Notes no reader.
pub(crate) fn runs_now(ctx: &Context, viewport: ViewportId, chord: &Chord) -> bool {
    binds_where(ctx, viewport, chord, true)
}

/// Whether a text component that has the keys keeps a press of `chord` from the app's commands, as the dispatcher
/// decides it for a shortcut while typing: the component does not leave command keys to the app
/// (`KeyUse::command_keys`, `command_keys`) or `chord` is none, and the app's typing rule on the keymap's platform
/// (`AppCatalog::typing_rule`) does not let `chord` fire. `false` before the board has a keymap, which binds nothing.
pub(crate) fn typing_keeps(ctx: &Context, chord: &Chord, command_keys: bool) -> bool {
    with(ctx, |board| {
        board.keymap.as_ref().is_some_and(|cache| {
            let platform = cache.keymap.platform();
            !(command_keys && TypingRule::CommandKeysOnly.fires(chord, platform)) && !cache.keymap.typing_rule().fires(chord, platform)
        })
    })
}

/// Whether the window's keymap binds `chord` in `viewport` to a command in a scope around the focus of the viewport's
/// last pass, matched as [`runs_now`] matches it, whether or not that command is enabled. Notes no reader.
pub(crate) fn binds_now(ctx: &Context, viewport: ViewportId, chord: &Chord) -> bool {
    binds_where(ctx, viewport, chord, false)
}

/// Whether a press of `chord` in `viewport` is matched as one while typing, as the dispatcher decides it: a text component
/// has the keys, and it does not leave the chord to the app (`KeyUse::command_keys`).
fn matched_as_typing(ctx: &Context, viewport: ViewportId, chord: &Chord, platform: Platform) -> bool {
    let command_keys = focus::with_viewport(ctx, viewport, |state| state.record.keys.is_some_and(|keys| keys.command_keys));
    focus::typing(ctx, viewport) && !(command_keys && TypingRule::CommandKeysOnly.fires(chord, platform))
}

/// Whether `chord` in `viewport` matches a binding of a command whose scope the focus reaches, in a scope around the
/// focus ([`key_scopes_at_focus`]), or runs the Alt variant of one; with `enabled`, only of a command enabled there.
fn binds_where(ctx: &Context, viewport: ViewportId, chord: &Chord, enabled: bool) -> bool {
    let Some((keys, from)) = key_scopes_at_focus(ctx, viewport) else { return false };
    let reaches = |command: &CommandRef| with(ctx, |board| keys.reaches(board, command));
    let runs = |command: &CommandRef| resolve_from(ctx, command, Some(&from)).0.enabled;
    let accept = |command: &CommandRef| reaches(command) && (!enabled || runs(command));
    keys.matching(false, |active, outer| !matches!(keys.keymap.lookup_where(chord, false, active, outer, &accept), craft_keymap::Lookup::None))
        || (chord.mods.alt && {
            let typing = matched_as_typing(ctx, viewport, chord, keys.keymap.platform());
            keys.finds_variant(chord, typing, enabled, &reaches, &runs)
        })
}

/// Whether the window's keymap binds a single press of `chord` in `viewport` in a scope that applies to its document canvas
/// `canvas`, whether or not the command is enabled: a scope that applies to the focus ([`scope_applies`]), or one the canvas
/// is itself an instance of, which it is with nothing focused too. A binding that would run only through panel fallthrough
/// (another panel's key) does not count. A command the app runs itself ([`Dispatch::App`]) counts too: the lookup matches
/// none of its chords, and the app reads the press. An Alt chord counts for the Alt variant it runs, as in [`runs_now`];
/// it runs none while another panel's enabled command is bound to the Alt chord itself. Notes no reader.
pub(crate) fn binds_on_canvas(ctx: &Context, viewport: ViewportId, canvas: Id, chord: &Chord) -> bool {
    let Some((keys, from)) = key_scopes_at_focus(ctx, viewport) else { return false };
    let own = with(ctx, |board| board.scopes_around(&[canvas]));
    let keymap = &keys.keymap;
    let platform = keymap.platform();
    keys.matching(false, |active, outer| {
        let applies_to = |command: &CommandRef, want: Chord| {
            let want = want.effective(platform);
            let home = with(ctx, |board| keys.reaches(board, command).then(|| board.def(command).map_or_else(Scope::app, |def| def.scope.clone())));
            home.is_some_and(|home| {
                keymap.bindings(command).iter().any(|binding| {
                    let scope = binding.scope.as_ref().unwrap_or(&home);
                    binding.trigger.single_chord().is_some_and(|chord| chord.effective(platform) == want)
                        && (scope_applies(keymap.scopes(), scope, active, outer) || own.contains(&scope.as_str()))
                })
            })
        };
        let applies = |command: &CommandRef| applies_to(command, *chord);
        !matches!(keymap.lookup_where(chord, false, active, outer, &applies), craft_keymap::Lookup::None)
            || keymap.catalog().iter().any(|def| def.dispatch == Dispatch::App && applies(&def.command))
            || (chord.mods.alt && {
                let applies = |command: &CommandRef| applies_to(command, without_alt(chord));
                let runs = |command: &CommandRef| resolve_from(ctx, command, Some(&from)).0.enabled;
                // The matcher runs an enabled command bound to the Alt chord itself before any variant. One found here
                // is another panel's.
                let exact = |command: &CommandRef| with(ctx, |board| keys.reaches(board, command)) && runs(command);
                matches!(keymap.lookup_where(chord, false, active, outer, &exact), craft_keymap::Lookup::None)
                    && keys.finds_variant(chord, matched_as_typing(ctx, viewport, chord, platform), false, &applies, &runs)
            })
    })
}

/// Whether `scope` applies to the focus that `active` and `outer` describe: the application scope, the focused panel, a panel
/// around it (`outer`), a panel it shares shortcuts with, or an active context. Not another panel, whose keymap binding
/// runs only through panel fallthrough.
fn scope_applies(scopes: &Scopes, scope: &Scope, active: &Active<'_>, outer: &[&str]) -> bool {
    let name = scope.as_str();
    match scopes.kind(scope) {
        ScopeKind::Application => true,
        ScopeKind::Context => active.contexts.contains(&name),
        ScopeKind::Panel => active.panel == Some(name) || outer.contains(&name) || active.panel.is_some_and(|panel| scopes.shares(panel, name)),
    }
}

/// Whether a press of `chord` in `viewport` belongs to an enabled command the app runs itself ([`Dispatch::App`]): one that
/// binds the chord with a single press in a scope that applies to the focus the viewport's last pass ended with: the
/// application scope, the focused panel, a panel around it, one it shares shortcuts with, or an active context. Another
/// panel's binding does not apply, though panel fallthrough would let it run a keymap command. The keymap matches none of
/// those chords (the input hook leaves them in the raw input for the app), so `runs_now` never counts them. Notes no reader.
pub(crate) fn app_runs_now(ctx: &Context, viewport: ViewportId, chord: &Chord) -> bool {
    let Some((keys, from)) = key_scopes_at_focus(ctx, viewport) else { return false };
    let keymap = &keys.keymap;
    let platform = keymap.platform();
    let want = chord.effective(platform);
    keys.matching(false, |active, outer| {
        keymap.catalog().iter().filter(|def| def.dispatch == Dispatch::App).any(|def| {
            keymap.bindings(&def.command).iter().any(|binding| {
                binding.trigger.single_chord().is_some_and(|chord| chord.effective(platform) == want)
                    && scope_applies(keymap.scopes(), binding.scope.as_ref().unwrap_or(&def.scope), active, outer)
            }) && resolve_from(ctx, &def.command, Some(&from)).0.enabled
        })
    })
}

/// Whether the key stage can start a hold of this key in the viewport's recorded focus. The raw-input hook needs
/// this before deciding whether a top-row Alt+digit belongs to the hold or to Alt-code entry.
pub(crate) fn hold_runs_now(ctx: &Context, viewport: ViewportId, layout: &Layout, input: &KeyInput) -> bool {
    if focus::typing(ctx, viewport) || overlay::top_modal_in(ctx, viewport).is_some() {
        return false;
    }
    let Some((keys, from)) = key_scopes_at_focus(ctx, viewport) else { return false };
    let Some(hit) = keys.hold(layout, input, false) else { return false };
    with(ctx, |board| keys.reaches(board, &hit.command)) && resolve_from(ctx, &hit.command, Some(&from)).0.enabled
}

fn key_scopes_at_focus(ctx: &Context, viewport: ViewportId) -> Option<(KeyScopes, Vantage)> {
    let external_modal = frame::external_modal_open(ctx);
    let focus::FocusedRecord { focused, dialog, .. } = focus::record(ctx, viewport);
    let unfocused = focused.is_none().then(|| {
        let layer = with(ctx, |board| board.key_layers.get(&viewport).copied()).filter(|&layer| overlay::is_open(ctx, layer));
        (frame::shell_root(ctx, viewport), layer)
    });
    // The focus the last pass recorded (`note_focus`), as `begin` reads it, not the chain `begin` last copied into `here`: a
    // pass that moved the focus has ended before the next input hook runs, and `begin` copies only after the hook. A focus
    // inside a menu or on the bar returns to another stop for a shortcut (`Returning`), whose chain is the one the shortcut
    // matches in, found in `before` or `chains` as `begin` finds it.
    let returning = focused.and_then(|focused| Returning::of(ctx, focused));
    with(ctx, |board| {
        let recorded: Option<Vec<Id>> = match returning {
            Some(back) => [board.before.get(&viewport), board.chains.get(&viewport)]
                .into_iter()
                .flatten()
                .find(|(id, _)| *id == back.id())
                .map(|(_, chain)| chain.ids().collect()),
            None => board.chains.get(&viewport).filter(|(id, _)| Some(*id) == focused).map(|(_, chain)| chain.ids().collect()),
        };
        let chain = if let Some((shell, layer)) = unfocused {
            match board.modal_roots.get(&viewport) {
                Some(root) => vec![*root],
                None => board.unfocused_key_chain(ctx, viewport, shell, layer),
            }
        } else {
            recorded.unwrap_or_else(|| board.here.focused.iter().find(|(at, _)| *at == viewport).map(|(_, chain)| chain.clone()).unwrap_or_default())
        };
        let keys = board.key_scopes(&board.with_whole_dialog(ctx, viewport, chain.clone()))?;
        Some((keys, board.vantage_at(ctx, viewport, chain, external_modal, dialog)))
    })
}

/// The chords bound to the window's keys, which the input hook takes before any component.
pub(crate) fn window_shortcuts(ctx: &Context) -> Arc<[(WindowShortcut, Chord)]> {
    with(ctx, |board| board.keymap.as_ref().map(|cache| Arc::clone(&cache.window_shortcuts)).unwrap_or_default())
}

/// Appends an app command to the host output and the independent story journal.
fn push_app(board: &mut Board, viewport: ViewportId, pass_nr: u64, fired: Fired) {
    #[cfg(feature = "testing")]
    {
        board.story_sequence = board.story_sequence.wrapping_add(1);
        board.story_commands.push((board.story_sequence, fired.clone()));
        if board.story_commands.len() > 1024 {
            board.story_commands.drain(..512);
        }
    }
    board.out.push((viewport, pass_nr, fired));
}

/// Reads app commands since a story's cursor without taking the host's frame output.
#[cfg(feature = "testing")]
pub(crate) fn story_commands(ctx: &Context, cursor: &mut Option<u64>) -> Vec<Fired> {
    with(ctx, |board| {
        let commands = cursor
            .map_or_else(Vec::new, |after| board.story_commands.iter().filter(|(seq, _)| *seq > after).map(|(_, fired)| fired.clone()).collect());
        *cursor = Some(board.story_sequence);
        commands
    })
}

/// The app-scope commands fired since the last call.
pub(crate) fn take_fired(ctx: &Context) -> Vec<Fired> {
    with(ctx, |board| std::mem::take(&mut board.out).into_iter().map(|(_, _, fired)| fired).collect())
}

/// Takes the app-scope commands fired by key events in the running viewport's pass, leaving non-key commands,
/// other viewports' or passes' commands, `QuitCommand` and `ToolWindowCommand` in the frame output, which acts on
/// them. Each taken command is recorded as delivered.
pub fn take_key_fired(ctx: &Context) -> Vec<Fired> {
    take_key_fired_from(ctx, false)
}

/// Takes the app-scope commands fired by key events in the running viewport's pass, as [`take_key_fired`] does, but
/// only from the front of the frame output's pending commands, which hold every viewport's and every pass's commands
/// since the last `frame::take_output`. The take stops at the first command [`take_key_fired`] would leave: a non-key
/// command, another viewport's or an earlier pass's command, `QuitCommand`, `ToolWindowCommand`, or a key command
/// with no place among the pass's events (a hold that settled by its deadline or a modifier change, a release after
/// the window lost focus). That command and every command after it stay pending in the order they fired, so a host
/// that runs the taken commands at once runs them before every command left pending, as they fired. A later
/// [`take_key_fired`] in the same pass, such as a canvas editor's `ToolPass::editor_steps`, still takes the key-fired
/// commands after that point. Returns nothing in a measuring run. Each taken command is recorded as delivered.
pub fn take_leading_key_fired(ctx: &Context) -> Vec<Fired> {
    take_key_fired_from(ctx, true)
}

/// [`take_key_fired`], or with `leading` [`take_leading_key_fired`].
fn take_key_fired_from(ctx: &Context, leading: bool) -> Vec<Fired> {
    if crate::runtime::measure::active(ctx) {
        return Vec::new();
    }
    let viewport = pass::current_viewport(ctx);
    let pass_nr = pass::pass_nr(ctx, viewport);
    with(ctx, |board| {
        let takeable = |(entry_viewport, entry_pass, fired): &(ViewportId, u64, Fired)| {
            *entry_viewport == viewport
                && *entry_pass == pass_nr
                && fired.source == FireSource::Key
                && fired.place.is_some()
                && QuitCommand::from_ref(&fired.command).is_none()
                && ToolWindowCommand::from_ref(&fired.command).is_none()
        };
        let taken: Vec<Fired> = if leading {
            let run = board.out.iter().take_while(|entry| takeable(entry)).count();
            board.out.drain(..run).map(|(_, _, fired)| fired).collect()
        } else {
            board.out.extract_if(.., |entry| takeable(entry)).map(|(_, _, fired)| fired).collect()
        };
        board.delivered.extend(taken.iter().cloned());
        taken
    })
}

/// The commands fired since the last call, whatever they were routed to, and from now on records them: the testing
/// kit's story observer takes them around each pass of a story. Nothing is recorded before the first call.
#[cfg(feature = "testing")]
pub(crate) fn observe_fired(ctx: &Context) -> Vec<CommandRef> {
    with(ctx, |board| board.observed.replace(Vec::new()).unwrap_or_default())
}

/// The app-scope commands a key press fired while only the app's own command state disabled them, since the last
/// call.
pub(crate) fn take_declined(ctx: &Context) -> Vec<Fired> {
    with(ctx, |board| std::mem::take(&mut board.declined))
}

/// The commands instances took since the last call.
pub(crate) fn take_delivered(ctx: &Context) -> Vec<Fired> {
    with(ctx, |board| std::mem::take(&mut board.delivered))
}

/// The key presses that hit only disabled commands since the last call.
pub(crate) fn take_dimmed(ctx: &Context) -> Vec<Fired> {
    with(ctx, |board| std::mem::take(&mut board.dimmed))
}

/// Whether the component that holds key focus sits inside the instance `id`.
#[doc(hidden)]
pub fn focus_within(ctx: &Context, id: Id) -> bool {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Focus);
    with(ctx, |board| board.here.focused.iter().any(|(_, chain)| chain.contains(&id)))
}

/// Whether the container instance `id` ran, or was replayed, in the latest pass of its viewport; during a pass of that
/// viewport, also when it ran in the pass before.
pub(crate) fn instance_shows(ctx: &Context, id: Id) -> bool {
    with(ctx, |board| board.instances.get(id).is_some_and(|instance| board.live(ctx, instance)))
}

/// Simulates a focus change after the command board's previous begin hook.
#[cfg(feature = "testing")]
#[doc(hidden)]
pub fn clear_focus_vantage(ctx: &Context) {
    with(ctx, |board| {
        board.here.inside_modal.clear();
        for (_, chain) in &mut board.here.focused {
            chain.clear();
        }
    });
}

/// Records that the container `id` is an instance of `scope` in the running pass of its viewport.
pub(crate) fn register_instance(ctx: &Context, scope: CommandScope, id: Id) {
    register_in(ctx, scope, id, overlay::drawing_parent(ctx));
}

/// `register_instance` in the layer `layer`, which a replay of the registration keeps.
fn register_in(ctx: &Context, scope: CommandScope, id: Id, layer: Option<Id>) {
    crate::runtime::replay::journal(ctx, || (scope, id, layer), |ctx, &(scope, id, layer)| register_in(ctx, scope, id, layer));
    crate::runtime::replay::note_instance(ctx, id);
    let viewport = pass::current_viewport(ctx);
    let stamp = pass::pass_nr(ctx, viewport);
    with(ctx, |board| {
        if board.instances.upsert(Instance { id, scope, viewport, stamp, layer }) {
            board.gens.shared += 1;
        }
    });
}

/// Records the instances around the component `id`, which holds key focus in the running pass of its viewport. The
/// next begin hook of the viewport reads the chain of the component its focus record names. While the focus moves
/// inside the open menus, or onto a menu bar and into its menus, the component it left stays in `before` only when
/// it is where the focus returns to (`Returning`): rows passed over, the bar and submenu openers never replace it.
pub(crate) fn note_focus(ctx: &Context, id: Id, chain: &CommandChain) {
    let viewport = pass::current_viewport(ctx);
    let moved = with(ctx, |board| board.chains.get(&viewport).is_none_or(|(held, _)| *held != id));
    let returns = moved.then(|| Returning::of(ctx, id)).flatten().map(Returning::id);
    with(ctx, |board| {
        if let Some(old) = board.chains.insert(viewport, (id, chain.clone()))
            && old.0 != id
            && returns.is_none_or(|to| to == old.0)
        {
            board.before.insert(viewport, old);
        }
    });
}

pub(crate) fn set_modal_open(ctx: &Context, open: bool, viewport: ViewportId, root: Option<Id>) {
    with(ctx, |board| {
        let held = match root {
            Some(root) => board.modal_roots.insert(viewport, root),
            None => board.modal_roots.remove(&viewport),
        };
        if board.here.modal_open != open || held != root {
            board.gens.shared += 1;
        }
        board.here.modal_open = open;
    });
}

/// Records `root` as the page region `viewport` shows (`AppShell::page`): a key pressed with nothing focused reaches
/// the page's command scope beside the window's.
#[doc(hidden)]
pub fn note_page_root(ctx: &Context, viewport: ViewportId, root: Id) {
    with(ctx, |board| {
        board.page_roots.insert(viewport, root);
    });
}

/// Records the layer whose body is running as the window layer of the running viewport that takes the keys pressed
/// there with nothing focused (`ViewportWindow::takes_unfocused_keys`): the instances in its body take them, ahead of
/// the window's shell and page, as long as the layer stays open.
#[doc(hidden)]
pub fn note_unfocused_keys_layer(ctx: &Context) {
    if let Some(layer) = overlay::drawing_parent(ctx) {
        note_key_layer(ctx, layer);
    }
}

/// `note_unfocused_keys_layer` for the layer `layer`, which a replay of the note keeps.
fn note_key_layer(ctx: &Context, layer: Id) {
    crate::runtime::replay::journal(ctx, || layer, |ctx, &layer| note_key_layer(ctx, layer));
    let viewport = pass::current_viewport(ctx);
    with(ctx, |board| {
        board.key_layers.insert(viewport, layer);
    });
}

/// The root of the top modal layer of `viewport`, if one is open.
pub(crate) fn modal_root(ctx: &Context, viewport: ViewportId) -> Option<Id> {
    with(ctx, |board| board.modal_roots.get(&viewport).copied())
}

/// Which instances a resolution counts as inside the top modal layer, where `ModalRule::InDialogs` and `Blocked`
/// commands reach.
#[derive(Clone, Copy)]
enum Reach<'a> {
    /// A source with no component of its own (a menu, a shortcut): the instances around the key focus.
    Focus,
    /// A component: the instances around it, so a control inside a modal reaches the instances it sits in wherever
    /// the focus is.
    Chain(&'a CommandChain),
}

/// The vantage of the window under the modal layer `layer`, as it is once the layer closes (`vantage_under`).
fn beneath(ctx: &Context, layer: Id) -> Vantage {
    vantage_under(ctx, layer, focus::return_stop(ctx, layer))
}

/// The board's own vantage with the edits of the focused stop taken away, and no instance around the focus answering
/// for an edit command: the window as a surface that gives up the focus before its command runs sees it. An edit
/// command is the app's there, with the app's state and no target; the other commands keep the instances around the
/// focus.
fn windowed(ctx: &Context) -> Vantage {
    with(ctx, |board| Vantage { edits: Some(EditSet::NONE), inactive: Some(EditSet::NONE), app_edits: true, ..board.here.clone() })
}

/// The vantage of a component inside the menu `menu`, as it is once the menus close: from the stop focus then goes
/// to (`focus::out_of_menus`), under the chain's outermost menu. `None` when the walk finds no stop.
fn out_of_menu(ctx: &Context, menu: Id) -> Option<Vantage> {
    let out = focus::out_of_menus(ctx, Some(menu))?;
    let rec = focus::stop_rec(ctx, out.to)?;
    let scopes = focus::scope_chain(ctx, &rec);
    Some(vantage_under(ctx, out.root, Some((rec, scopes))))
}

/// The vantage of the window under the layer `layer` once it closes, with focus on `stop` (and its scope chain): the
/// modal layers below `layer` and in other viewports, and the stop, with the instances around it and the edits it
/// takes.
fn vantage_under(ctx: &Context, layer: Id, stop: Option<(focus::StopRec, Vec<Id>)>) -> Vantage {
    let viewport = pass::current_viewport(ctx);
    let (modal_open, root) = overlay::beneath(ctx, layer);
    let dialog_keys = keys::owner_at(ctx, stop.as_ref().map(|(rec, _)| rec), stop.as_ref().map_or(&[][..], |(_, scopes)| scopes), Some(layer))
        == KeyOwner::Class(OwnerClass::Dialog);
    let (edits, inactive) = stop.as_ref().map_or((EditSet::NONE, EditSet::NONE), |(rec, _)| (rec.stop.keys.edits, rec.stop.keys.inactive));
    let returns = stop.map(|(rec, _)| rec.stop.key().0);
    with(ctx, |board| {
        let chain: Vec<Id> = returns
            .and_then(|id| [board.chains.get(&viewport), board.before.get(&viewport)].into_iter().flatten().find(|(held, _)| *held == id))
            .map(|(_, chain)| chain.ids().collect())
            .unwrap_or_default();
        // Nothing to return to inside a modal: the modal's root takes the commands, as in `begin`.
        let chain = if chain.is_empty() && returns.is_none() { root.into_iter().collect() } else { chain };
        let inside_modal = Board::inside_modal_of(&board.with_whole_dialog(ctx, viewport, chain.clone()), |id| Some(id) == root);
        Vantage {
            viewport: None,
            modal_open,
            external_modal: board.here.external_modal,
            dialog_keys,
            inside_modal,
            focused: vec![(viewport, chain)],
            edits: Some(edits),
            inactive: Some(inactive),
            app_edits: false,
        }
    })
}

/// Command `id`'s set `label`, the English key, in the language of the running viewport's host: the host's command
/// words (`Host::commands`, as the shortcuts dialog reads them), else its catalogs' `@id` row for `id`, then the
/// plain row for `label`; English without a host or a row for it.
fn translated(ctx: &Context, id: &str, label: &str) -> Arc<str> {
    let Some(host) = Env::host_of(ctx) else { return Arc::from(label) };
    let said = host.commands().label(id, label);
    if said != label {
        return Arc::from(said);
    }
    Arc::from(host.i18n().map_or(label, |i18n| i18n.tid(host.lang(), id, label)))
}

/// `command` as seen by `instance` (`None` for the app) from `from` (`None`: the key focus of the running pass), with
/// the gate applied, and the inputs it was made from; `reads` holds what the caller read to find the instance.
fn resolve_in(
    ctx: &Context,
    command: &CommandRef,
    instance: Option<Id>,
    reach: Reach<'_>,
    from: Option<&Vantage>,
    mut reads: Reads,
) -> (ResolvedCommand, ResolveKey) {
    let (resolved, key, first_unknown) = with(ctx, |board| {
        let first_unknown = board.def(command).is_none() && board.unknown.insert(command.id.clone());
        // A command no state named yet has a key too, so a state given later reaches the regions that read it.
        board.number(&command.id);
        let (mut resolved, state) = board.resolve(ctx, command, instance, reach, from.unwrap_or(&board.here), &mut reads);
        let gate = board.gate_answer(command);
        if let Some((_, decision)) = gate.filter(|(_, decision)| *decision != GateDecision::Allow) {
            resolved.behind_modal = decision == GateDecision::Modal && (resolved.enabled || resolved.behind_modal);
            resolved.enabled = false;
            resolved.refused = true;
        }
        let view = board.view_gens(pass::current_viewport(ctx));
        let key = ResolveKey {
            shared: board.gens.shared,
            keys: view.keys,
            focus: reads.focus.then_some((board.gens.focus, view.focus)),
            state: state.map(|state| (state, board.revisions.get(&state).copied().unwrap_or(0))),
            gate,
            edits: reads.edits.then_some(view.edits),
            vantage: None,
            number: board.numbers.get(command.id.as_str()).copied().unwrap_or(u32::MAX),
        };
        (resolved, key, first_unknown)
    });
    if first_unknown {
        log::warn!("the command {} is in no registered command set: it is an app command with its id as its label", command.id);
    }
    (resolved, key)
}

/// `command` for a surface with no component of its own: against the instance that `fire` would target, judged from
/// the same window (`key_vantage`).
pub(crate) fn resolve_global(ctx: &Context, command: &CommandRef) -> Arc<ResolvedCommand> {
    read(ctx, Reader::Global, command)
}

/// `command` for a surface with no component of its own that closes before its command runs, from the window under
/// the modal layer `layer` (`beneath`).
pub(crate) fn resolve_beneath(ctx: &Context, layer: Id, command: &CommandRef) -> Arc<ResolvedCommand> {
    read(ctx, Reader::Beneath(layer), command)
}

/// `command` for a surface with no component of its own that opens no layer and gives up the key focus before its command
/// runs (the palette's docked face): from the window without the edit commands the focused stop takes, so a search
/// field's selection does not decide whether Cut or Copy is enabled, and without the instances around the focus that
/// declare an edit command, so an edit command is the app's, with its state and no target.
pub(crate) fn resolve_windowed(ctx: &Context, command: &CommandRef) -> Arc<ResolvedCommand> {
    read(ctx, Reader::Windowed, command)
}

/// Step 1: the bound command of a component, resolved against its own instance. A component outside every instance
/// of the command's scope (a Navigator's Zoom In beside the canvas) reaches the instance a menu row of the command
/// reaches. A component inside a menu resolves it in its own chain for the instance (a panel menu's Float reaches the
/// group whose button opened it, focused or not), judged from the stop focus returns to once the menus close, which
/// gives the edits, the modal facts and the instance when the chain holds none (Cut in a text field's edit menu follows
/// the field's selection; an Edit menu row reaches the field that held focus); its activation fires that resolution.
pub(crate) fn resolve_bound(ctx: &Context, chain: &CommandChain, command: &CommandRef) -> Arc<ResolvedCommand> {
    let reader = match focus::running_menu(ctx) {
        Some(menu) => Reader::InMenu(menu, chain.clone()),
        None => Reader::Chain(chain.clone()),
    };
    read(ctx, reader, command)
}

/// `command` as `reader` is shown it, noted as its read: the kept resolution while its inputs are unchanged, else a new
/// one, kept.
fn read(ctx: &Context, reader: Reader, command: &CommandRef) -> Arc<ResolvedCommand> {
    #[cfg(feature = "testing")]
    measure::count_command_read(ctx);
    // The resolved command carries the chord the keymap shows, kept or made now.
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Keymap);
    let viewport = pass::current_viewport(ctx);
    let vantage = vantage_of(ctx, &reader);
    let edits = focused_edits(ctx, viewport);
    let found = with(ctx, |board| board.lookup(viewport, &reader, command, vantage.as_ref(), edits));
    let (resolved, bind) = match found {
        Lookup::Fresh(resolved, bind) => (resolved, bind),
        found => {
            #[cfg(feature = "testing")]
            measure::count_resolve(ctx, if matches!(found, Lookup::Stale) { Resolve::Again } else { Resolve::New });
            let _ = found;
            let (resolved, key) = resolve_as(ctx, &reader, command, vantage);
            let (resolved, bind) = (Arc::new(resolved), key.bind());
            with(ctx, |board| board.keep(viewport, reader, Arc::clone(&resolved), key));
            (resolved, bind)
        }
    };
    note_read(ctx, bind);
    resolved
}

/// The vantage a layered reader is judged from: the window under its layer, or where focus goes once its menus close
/// (`None` when no stop is there). A global reader is judged from the window with the keys when that is not the
/// running pass's (`key_vantage`), as `fire` is. `None` for the other readers, which are judged from the board's own.
fn vantage_of(ctx: &Context, reader: &Reader) -> Option<Option<Vantage>> {
    match reader {
        Reader::Beneath(layer) => Some(Some(beneath(ctx, *layer))),
        Reader::InMenu(menu, _) => Some(out_of_menu(ctx, *menu)),
        Reader::Global => key_vantage(ctx).map(Some),
        Reader::Windowed | Reader::Chain(_) => None,
    }
}

/// `command` from the vantage of `reader` (`vantage`, from `vantage_of`), and the inputs it was made from. The
/// readers' first resolution and the one `begin` makes again both come from here.
fn resolve_as(ctx: &Context, reader: &Reader, command: &CommandRef, vantage: Option<Option<Vantage>>) -> (ResolvedCommand, ResolveKey) {
    let from = vantage.as_ref().and_then(Option::as_ref);
    let (resolved, mut key) = match reader {
        Reader::Global | Reader::Beneath(_) => resolve_from(ctx, command, from),
        Reader::Windowed => resolve_from(ctx, command, Some(&windowed(ctx))),
        Reader::Chain(chain) => resolve_chain(ctx, command, chain, None),
        Reader::InMenu(_, chain) => resolve_chain(ctx, command, chain, from),
    };
    key.vantage = vantage;
    (resolved, key)
}

/// The instance a source with no component of its own delivers `command` to from `from`, noting in `reads` that it
/// read the focus when it picked one.
fn target_read(ctx: &Context, board: &Board, command: &CommandRef, from: &Vantage, reads: &mut Reads) -> (bool, Option<Id>) {
    let (app, instance) = board.target_of(ctx, command, from);
    reads.focus |= !app;
    (app, instance)
}

/// `command` against the instances of `chain`, judged from `from` (`None`: the board's own vantage).
fn resolve_chain(ctx: &Context, command: &CommandRef, chain: &CommandChain, from: Option<&Vantage>) -> (ResolvedCommand, ResolveKey) {
    let mut reads = Reads::default();
    let instance = with(ctx, |board| {
        board.innermost(chain, board.scope_of(command)).or_else(|| target_read(ctx, board, command, from.unwrap_or(&board.here), &mut reads).1)
    });
    resolve_in(ctx, command, instance, Reach::Chain(chain), from, reads)
}

fn resolve_from(ctx: &Context, command: &CommandRef, from: Option<&Vantage>) -> (ResolvedCommand, ResolveKey) {
    let mut reads = Reads::default();
    let (_, instance) = with(ctx, |board| target_read(ctx, board, command, from.unwrap_or(&board.here), &mut reads));
    resolve_in(ctx, command, instance, Reach::Focus, from, reads)
}

/// `command` resolved once, for a key press or a fire: nothing keeps it.
fn resolve_once(ctx: &Context, command: &CommandRef, instance: Option<Id>, reach: Reach<'_>, from: Option<&Vantage>) -> ResolvedCommand {
    #[cfg(feature = "testing")]
    measure::count_resolve(ctx, Resolve::New);
    resolve_in(ctx, command, instance, reach, from, Reads::default()).0
}

/// fx.F23: resolves again what a reader of `viewport` was shown when an input of it changed since the viewport's last
/// wake, from that reader's own vantage under this pass's gate, states, modal facts and instances, and notes an edit of
/// the key each was read under when its resolution differs in any shown part (label, chord, enabled, checked, marked,
/// hint), so a settled memoized view that shows it runs; the entry keeps the new resolution. Readers of regions that did not
/// run keep their entries: a settled memoized view is the reader this exists for. It walks only the entries whose inputs
/// moved, through the table's indexes: every entry when a generation all of them read moved (the shared one, the
/// viewport's keys, the gate), else the readers of the focus, of the focused stop's edits and of each changed state,
/// and the readers under a layer or in a menu, whose vantage it reads again. A second pass of a frame compares against
/// what the first pass's runs were shown, so it wakes only the readers whose resolution the first pass changed (a modal
/// layer it opened or closed), once.
fn wake_shown(ctx: &Context, viewport: ViewportId) {
    let taken = with(ctx, |board| {
        let now =
            Woke { gens: board.gens, view: board.view_gens(viewport), state_seq: board.state_seq, gate: board.gate.as_ref().map(CommandGate::key) };
        let shown = board.shown.get(&viewport)?;
        let woke = shown.woke;
        if woke == Some(now) && shown.layered.is_empty() {
            return None;
        }
        let all = woke.is_none_or(|woke| woke.gens.shared != now.gens.shared || woke.view.keys != now.view.keys || woke.gate != now.gate);
        let mut walk: HashSet<u64> = if all { shown.entries.keys().copied().collect() } else { shown.layered.clone() };
        if let Some(woke) = woke.filter(|_| !all) {
            if (woke.gens.focus, woke.view.focus) != (now.gens.focus, now.view.focus) {
                walk.extend(&shown.by_focus);
            }
            if woke.view.edits != now.view.edits {
                walk.extend(&shown.by_edits);
            }
            for (_, state) in board.state_log.iter().filter(|(seq, _)| *seq > woke.state_seq) {
                walk.extend(shown.by_state.get(state).into_iter().flatten());
            }
        }
        Some((now, walk, board.shown.remove(&viewport)?))
    });
    let Some((now, walk, mut table)) = taken else { return };
    let mut changed = Vec::new();
    // A reader beneath a layer or inside a menu that is no longer shown is gone with it.
    table.drop_where(|entry| entry.reader.layer().is_some_and(|layer| !overlay::is_open(ctx, layer)));
    let mut vantages: HashMap<Id, Option<Option<Vantage>>> = HashMap::new();
    for id in walk {
        let Some(entry) = table.entries.get_mut(&id) else { continue };
        #[cfg(feature = "testing")]
        measure::count_wake_walk(ctx);
        let vantage = match entry.reader.layer() {
            Some(layer) => vantages.entry(layer).or_insert_with(|| vantage_of(ctx, &entry.reader)).clone(),
            None => vantage_of(ctx, &entry.reader),
        };
        let fresh = with(ctx, |board| {
            let gate = board.gate_answer(&entry.kept.resolved.command);
            holds(&mut entry.kept.key, board.gens, board.view_gens(viewport), &board.revisions, gate, vantage.as_ref())
        });
        if fresh {
            continue;
        }
        #[cfg(feature = "testing")]
        measure::count_resolve(ctx, Resolve::Again);
        let (resolved, key) = resolve_as(ctx, &entry.reader, &entry.kept.resolved.command, vantage);
        let was = entry.kept.key.bind();
        let resolved = if resolved == *entry.kept.resolved {
            Arc::clone(&entry.kept.resolved)
        } else {
            changed.extend(was);
            changed.extend(key.bind().filter(|bind| Some(*bind) != was));
            Arc::new(resolved)
        };
        table.replace(id, Kept { resolved, key });
    }
    table.woke = Some(now);
    with(ctx, |board| {
        // Resolutions read nothing into the table while it is out of the board; keep any that arrived all the same.
        if let Some(added) = board.shown.remove(&viewport) {
            for (_, entry) in added.entries {
                let number = entry.kept.key.number;
                table.keep(entry.reader, number, entry.kept);
            }
        }
        if !table.entries.is_empty() {
            board.shown.insert(viewport, table);
        }
    });
    for key in changed {
        lazy::note_edit(ctx, key);
    }
}

/// Testing check, every 100th pass of a viewport: every kept resolution of `viewport` equals a full resolution from its
/// reader, and every kept gate answer equals the gate's answer asked again apart from the cache. A difference is an
/// input the keys miss.
#[cfg(feature = "testing")]
fn check_kept(ctx: &Context, viewport: ViewportId) {
    let Some(table) = with(ctx, |board| board.shown.remove(&viewport)) else { return };
    for entry in table.entries.values() {
        if entry.reader.layer().is_some_and(|layer| !overlay::is_open(ctx, layer)) {
            continue;
        }
        let command = &entry.kept.resolved.command;
        measure::count_resolve(ctx, Resolve::Checked);
        let (fresh, _) = resolve_as(ctx, &entry.reader, command, vantage_of(ctx, &entry.reader));
        assert!(
            fresh == *entry.kept.resolved,
            "the kept resolution of {} for a {} reader differs from a full resolve: kept {:?}, resolved {fresh:?}",
            command,
            entry.reader.kind(),
            entry.kept.resolved,
        );
        let (cached, gate) = with(ctx, |board| (board.gate_answers.get(command.key_text().as_ref()).copied(), board.gate.clone()));
        if let (Some(cached), Some(gate)) = (cached, gate) {
            assert!(cached == gate.decision(command), "the kept gate answer for {command} differs from the gate's");
        }
    }
    with(ctx, |board| {
        board.shown.insert(viewport, table);
    });
}

/// Step-1 resolution for a context in `chain`; `None` when the command's scope has no instance in the chain.
pub(crate) fn resolve_scoped(ctx: &Context, chain: &CommandChain, command: &CommandRef) -> Option<Arc<ResolvedCommand>> {
    let (found, app) = with(ctx, |board| {
        let scope = board.scope_of(command);
        (board.innermost(chain, scope).is_some(), board.to_app(scope))
    });
    if !app && !found {
        return None;
    }
    Some(resolve_bound(ctx, chain, command))
}

fn queue(ctx: &Context, fired: Fired) {
    #[cfg(feature = "testing")]
    with(ctx, |board| {
        if let Some(observed) = &mut board.observed {
            observed.push(fired.command.clone());
        }
    });
    // A command run from a menu or the palette whose key the focused component claims reaches it as that key, as the
    // key's press does (a button's is the button's command, even while a canvas gesture claims every key); an edit
    // command goes to the focused component that lists it; otherwise it goes to the instance that declared it or, with
    // none, stays an app command.
    if fired.phase != FirePhase::Release && matches!(fired.source, FireSource::Menu | FireSource::Palette) {
        let chords: Vec<Chord> = bindings(ctx, &fired.command)
            .into_iter()
            .filter(|binding| !binding.trigger.is_double())
            .filter_map(|binding| binding.trigger.chord())
            .collect();
        if keys::fire_claimed(ctx, &chords) {
            return;
        }
    }
    if fired.phase != FirePhase::Release
        && let Some(edit) = with(ctx, |board| board.registry.edit_of(&fired.command.id))
        && keys::queue_edit(ctx, edit, super::EditOrigin { from_hold: fired.from_hold, shortcut_chord: fired.shortcut_chord })
    {
        return;
    }
    // An app that reads the clipboard through the board (`CommandInput::paste_reads_clipboard`) gets a Paste fired at
    // it from a menu, a button or the palette with the clipboard's content: the platform is asked in this pass, and
    // the paste it delivers fires the command (`deliver_requested_paste`).
    let reads_clipboard = fired.phase != FirePhase::Release
        && fired.target.is_none()
        && fired.pasted.is_none()
        && fired.source != FireSource::Key
        && with(ctx, |board| board.paste_reads_clipboard && board.registry.edit_of(&fired.command.id) == Some(EditCommand::Paste));
    if reads_clipboard {
        with(ctx, |board| {
            board.pending_pastes.insert(pass::current_viewport(ctx), fired);
        });
        crate::runtime::egui::clipboard::request_paste(ctx);
        return;
    }
    // An app catalog's command goes to the app (`FrameOutput.fired`), with the instance it was routed to as its target.
    let to_app = with(ctx, |board| fired.target.is_none() || board.in_app_catalog(&fired.command));
    // A command a chord fires at the app sees the focused field's typed text: its draft commits in this pass, before
    // the app reads it. A command the focused part or an instance takes itself keeps the draft; a release runs none.
    if to_app && fired.source == FireSource::Key && fired.phase != FirePhase::Release {
        focus::commit_focused(ctx);
    }
    let viewport = pass::current_viewport(ctx);
    let pass_nr = pass::pass_nr(ctx, viewport);
    with(ctx, |board| push_routed(board, viewport, pass_nr, fired));
    // A scoped entry is taken next pass, so the root viewport runs one.
    repaint::request_of(ctx, ViewportId::ROOT);
}

/// An undo or redo a text part or editor had nothing to do for goes to the instance that declares the command or,
/// with none, to the app command of the same id (11.3), when it is enabled there as its key would be: the gate and the
/// modal rule hold, so an undo in a dialog's field never undoes the document under the dialog. When `place` is `Some`,
/// the fired entry keeps the originating key event's place so focused editors interleave it in event order. The entry
/// also keeps the original keyboard binding when one fired the command at the focused component.
pub(crate) fn fall_through(ctx: &Context, command: craft_behavior::EditCommand, place: Option<usize>, origin: super::EditOrigin) {
    let Some(command) = EditCommands::of(command) else { return };
    let command = CommandRef::from(command);
    // The focused component already declined the command: it answers for it no more.
    let from = with(ctx, |board| Vantage { edits: Some(EditSet::NONE), inactive: Some(EditSet::NONE), ..board.here.clone() });
    let (app, instance) = with(ctx, |board| board.target_of(ctx, &command, &from));
    if !app && instance.is_none() {
        return;
    }
    let resolved = resolve_once(ctx, &command, instance, Reach::Focus, Some(&from));
    if !resolved.enabled {
        return;
    }
    // A command a modal layer's instance declares is delivered to that instance, whichever scope it is of.
    let target = resolved.instance;
    let fired = Fired {
        target,
        place,
        from_hold: origin.from_hold,
        shortcut_chord: origin.shortcut_chord,
        ..Fired::new(command, FireSource::Key, FirePhase::Press, pass::now(ctx))
    };
    let viewport = pass::current_viewport(ctx);
    let pass_nr = pass::pass_nr(ctx, viewport);
    with(ctx, |board| push_routed(board, viewport, pass_nr, fired));
    repaint::request_of(ctx, ViewportId::ROOT);
}

/// Step 17: the command of a component that was activated and enabled.
pub(crate) fn fire_bound(ctx: &Context, command: &ResolvedCommand, mods: craft_keymap::Mods) {
    fire_resolved(ctx, command, FireSource::Pointer, mods);
}

/// Queues `command` for its instance with `source`; false when disabled.
pub(crate) fn fire_resolved(ctx: &Context, command: &ResolvedCommand, source: FireSource, mods: craft_keymap::Mods) -> bool {
    if !command.enabled || frame::external_modal_open(ctx) || !crate::runtime::measure::effect(ctx, "board::fire_resolved") {
        return false;
    }
    queue(
        ctx,
        Fired { target: command.instance, ..Fired::new(CommandRef::clone(&command.command), source, FirePhase::Press, pass::now(ctx)) }.mods(mods),
    );
    true
}

pub(crate) fn fire_from(ctx: &Context, command: &CommandRef, source: FireSource) -> bool {
    let from = key_vantage(ctx);
    fire_in(ctx, command, source, from.as_ref())
}

/// Where a source with no component of its own (a native menu's click, the palette, automation) judges a command from
/// while the running pass is not the window that has the keys: the click runs from the root's pass, the window the user
/// works in is another. `None` when the running pass is that window, where the board's own vantage holds. The window's
/// own dialog and modal facts are its own; the edits stay the running pass's, which is where an edit command is queued.
fn key_vantage(ctx: &Context) -> Option<Vantage> {
    let viewport = crate::runtime::windows::WindowHost::of(ctx).key_window();
    if viewport == pass::current_viewport(ctx) {
        return None;
    }
    let (edits, inactive) = focused_edits(ctx, pass::current_viewport(ctx)).unwrap_or((EditSet::NONE, EditSet::NONE));
    with(ctx, |board| {
        let view = board.views.get(&viewport);
        Some(Vantage {
            viewport: Some(viewport),
            dialog_keys: view.is_some_and(|view| view.dialog_keys),
            inside_modal: view.map(|view| view.inside_modal.clone()).unwrap_or_default(),
            edits: board.here.edits.or(Some(edits)),
            inactive: board.here.inactive.or(Some(inactive)),
            ..board.here.clone()
        })
    })
}

pub(crate) fn request_paste_at(ctx: &Context, at: egui::Pos2) {
    let command = CommandRef::from(EditCommands::Paste);
    let (app, instance) = with(ctx, |board| board.target_of(ctx, &command, &board.here));
    if !app && instance.is_none() {
        return;
    }
    let resolved = resolve_once(ctx, &command, instance, Reach::Focus, None);
    if !resolved.enabled {
        return;
    }
    let target = resolved.instance;
    let fired = Fired { target, paste_at: Some(at), ..Fired::new(command, FireSource::Pointer, FirePhase::Press, pass::now(ctx)) };
    with(ctx, |board| {
        board.pending_pastes.insert(pass::current_viewport(ctx), fired);
    });
    crate::runtime::egui::clipboard::request_paste(ctx);
}

pub(crate) fn has_pending_paste(ctx: &Context, viewport: ViewportId) -> bool {
    with(ctx, |board| board.pending_pastes.contains_key(&viewport))
}

pub(crate) fn deliver_requested_paste(ctx: &Context, viewport: ViewportId, content: super::ClipContent) {
    let pass_nr = pass::pass_nr(ctx, viewport);
    with(ctx, |board| {
        if let Some(mut fired) = board.pending_pastes.remove(&viewport) {
            fired.pasted = Some(content);
            push_routed(board, viewport, pass_nr, fired);
        }
    });
    repaint::request_of(ctx, ViewportId::ROOT);
}

fn push_routed(board: &mut Board, viewport: ViewportId, pass_nr: u64, fired: Fired) {
    if fired.target.is_none() || board.in_app_catalog(&fired.command) {
        push_app(board, viewport, pass_nr, fired);
    } else {
        board.queue.push(fired);
    }
}

/// `fire_from` for a surface that closes before its command runs, from the window under the modal layer `layer`
/// (`beneath`).
pub(crate) fn fire_beneath(ctx: &Context, layer: Id, command: &CommandRef, source: FireSource) -> bool {
    let from = beneath(ctx, layer);
    fire_in(ctx, command, source, Some(&from))
}

/// `fire_from` for a surface that gives up the key focus first (`focus::release_keyboard_now`), judged as
/// [`resolve_windowed`] shows it.
pub(crate) fn fire_windowed(ctx: &Context, command: &CommandRef, source: FireSource) -> bool {
    let from = windowed(ctx);
    fire_in(ctx, command, source, Some(&from))
}

fn fire_in(ctx: &Context, command: &CommandRef, source: FireSource, from: Option<&Vantage>) -> bool {
    let (app, instance) = with(ctx, |board| board.target_of(ctx, command, from.unwrap_or(&board.here)));
    if !app && instance.is_none() {
        return false;
    }
    let resolved = resolve_once(ctx, command, instance, Reach::Focus, from);
    if !resolved.enabled {
        return false;
    }
    // A command a modal layer's instance declares is delivered to that instance, whichever scope it is of: the
    // instance that answers for it is the one that receives it, not the one the pick chose.
    let target = resolved.instance;
    // A command fired from no component of the window (a native menu, the palette) closes the open popups, as a key's
    // command and a menu pick do, except the popup its instance is in and the popups it was opened from.
    let inside: Vec<Id> = with(ctx, |board| target.and_then(|target| board.instances.get(target)?.layer).into_iter().collect());
    overlay::close_popups_outside(ctx, &inside);
    queue(ctx, Fired { target, ..Fired::new(command.clone(), source, FirePhase::Press, pass::now(ctx)) });
    true
}

/// Publishes `state` of `command` for the innermost instance in `chain`. A state other than the one resolved so far in
/// the frame is an edit of it: a settled memoized view that read it runs, and so does the pass, when something read it
/// earlier in the pass.
///
/// A publish is a board effect, which a measuring run skips as it skips registration: the real run of the same content
/// publishes, and its edit check sees the reads the measuring runs made.
pub(crate) fn publish(ctx: &Context, chain: &CommandChain, command: &CommandRef, state: CommandState) {
    publish_at(ctx, None, chain, command, state);
}

/// Publishes `state` of `command` for the instance of its scope at `at` (a canvas that is one itself) or, when `at` is
/// no instance of it, for the innermost instance in `around`: the instance [`take_around`] takes the command from.
#[doc(hidden)]
pub fn publish_around(ctx: &Context, at: Id, around: &CommandChain, command: &CommandRef, state: CommandState) {
    publish_at(ctx, Some(at), around, command, state);
}

fn publish_at(ctx: &Context, at: Option<Id>, chain: &CommandChain, command: &CommandRef, state: CommandState) {
    if !measure::effect(ctx, "commands::publish") {
        return;
    }
    replay::journal(
        ctx,
        || (at, chain.clone(), command.clone(), state.clone()),
        |ctx, (at, chain, command, state)| publish_at(ctx, *at, chain, command, state.clone()),
    );
    let changed = with(ctx, |board| {
        let scope = board.scope_of(command);
        let declared = board.def(command).is_some_and(|def| def.modal == ModalRule::Declared);
        debug_assert!(
            !is_app(scope) || declared,
            "{command} is an app-scope command: its state comes from `FrameInput.commands`, unless the command is declared by an instance"
        );
        // A declared app-scope command is published by the innermost instance around the caller, inside whichever
        // modal layer it sits in.
        let instance = match at {
            _ if is_app(scope) => chain.innermost_any(),
            Some(at) => board.instance_around(at, chain, scope),
            None => board.innermost(chain, scope),
        };
        let instance = instance?;
        let number = board.number(&command.id);
        let key = (number, Some(instance));
        // The pass that publishes is the one that knows the layers around the caller.
        let in_modal = chain.ids().any(|id| board.is_modal_root(id));
        if in_modal && board.modal_published.insert(key) && !board.modal_published_last.contains(&key) {
            board.gens.shared += 1;
        }
        let changed = !same_state(board.published.get(&key), Some(&state));
        board.published.insert(key, state);
        board.published_now.insert(key);
        if changed {
            board.bump_state(key);
        }
        changed.then_some((number, instance))
    });
    if let Some((number, instance)) = changed {
        let key = BindKey::Command(number, Some(instance));
        lazy::note_edit(ctx, key);
        if reads::earlier(ctx, key, instance).other {
            log::debug!(target: crate::runtime::egui::sizing::RERUN_LOG, "{instance:?} published a new state of {command}, read earlier in the pass");
            request_discard(ctx, Rerun::Edit);
        }
    }
}

/// The next command `from_ref` reads that is routed to `instance`. The instance of the app scope (an `AppShell`'s
/// region) takes the app commands of the frame that no earlier reader took; the rest stay for `FrameOutput.fired`.
pub(crate) fn take<S>(ctx: &Context, instance: Option<Id>, app: bool, from_ref: fn(&CommandRef) -> Option<S>) -> Option<(S, Fired)> {
    let instance = instance?;
    // Commands are for the real run: a copy would never run dry in the callers' `while let` loops.
    if crate::runtime::measure::active(ctx) {
        return None;
    }
    with(ctx, |board| {
        let fired = if app {
            let at = board.out.iter().position(|(_, _, fired)| from_ref(&fired.command).is_some())?;
            board.out.remove(at).2
        } else {
            let at = board.queue.iter().position(|fired| fired.target == Some(instance) && from_ref(&fired.command).is_some())?;
            board.queue.remove(at)
        };
        board.delivered.push(fired.clone());
        Some((from_ref(&fired.command)?, fired))
    })
}

/// Drops the queued commands routed to `instance` that `refused` names, which the instance cannot run now. They did not
/// run, so they are not recorded as delivered. A measuring run drops none.
pub(crate) fn discard(ctx: &Context, instance: Id, refused: impl Fn(&CommandRef) -> bool) {
    if !crate::runtime::measure::active(ctx) {
        with(ctx, |board| board.queue.retain(|fired| fired.target != Some(instance) || !refused(&fired.command)));
    }
}

/// The next command of set `S` routed to the instance of its scope at `at` (a canvas that is one itself) or, when
/// `at` is no instance of it, to the innermost instance in `around`, the chain of the context `at` was shown in.
#[doc(hidden)]
pub fn take_around<S: CommandSet>(ctx: &Context, at: Id, around: &CommandChain) -> Option<(S, Fired)> {
    let scope = S::SCOPE.name();
    let instance = with(ctx, |board| board.instance_around(at, around, scope));
    take(ctx, instance, is_app(scope), S::from_ref)
}

/// The press that holds down `command` of set `S` routed to the instance `take_around` takes from for `at` inside
/// `around`: it fired there and its release has not. The latest such press wins; `None` when no key holds it. A
/// canvas reads it to note the press that started its momentary tool, and to end a tool whose release never reached it
/// (the canvas did not run when the key went up, so nothing told it). An instance that shows again while the key is still
/// down has its hold back.
#[doc(hidden)]
pub fn held_down<S: CommandSet + PartialEq>(ctx: &Context, at: Id, around: &CommandChain, command: &S) -> Option<HeldDown> {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Keys);
    with(ctx, |board| {
        let instance = board.instance_around(at, around, S::SCOPE.name());
        let held = board.held.iter().rev().find(|held| held.target == instance && S::from_ref(&held.command).as_ref() == Some(command))?;
        Some(held.down.clone())
    })
}

/// Notes the command of set `S` that the held `key` runs at the instance `take_around` takes from for `at` inside
/// `around`, after the modifiers changed during its hold, with those modifiers; `None` for the command its press fired.
/// The scope that command holds then has its keys too. The key's release still ends the command its press fired. Every
/// other key that holds a command of `S` there runs that command only; with no `key`, all of them do.
#[doc(hidden)]
pub fn note_held_runs<S: CommandSet>(
    ctx: &Context,
    at: Id,
    around: &CommandChain,
    key: Option<craft_keymap::Key>,
    runs: Option<(craft_keymap::Mods, Option<S>)>,
) {
    with(ctx, |board| {
        let instance = board.instance_around(at, around, S::SCOPE.name());
        for held in board.held.iter_mut().filter(|held| held.target == instance && S::from_ref(&held.command).is_some()) {
            held.followed = Some(held.down.key) == key;
            held.runs = runs.filter(|_| held.followed).map(|(mods, command)| (mods, command.map(S::id)));
        }
    });
}

/// Has `follow` say what a key that holds a command of set `S` runs as the modifiers change, at the instance
/// `take_around` takes from for `at` inside `around`. The key stage runs before the reader's pass, so it asks for each key
/// pressed in between, with that key's own modifiers, and matches the key in the scope of the answer. `None` once the
/// instance runs the set no longer.
#[doc(hidden)]
pub fn follow_held<S: CommandSet>(ctx: &Context, at: Id, around: &CommandChain, follow: Option<FollowHeld>) {
    with(ctx, |board| {
        let Some(instance) = board.instance_around(at, around, S::SCOPE.name()) else { return };
        match follow {
            Some(follow) => {
                let holds = |command: &CommandRef| S::from_ref(command).is_some();
                board.followers.insert(instance, Follower { at, around: around.clone(), holds, follow });
            }
            None => {
                if let Some(follower) = board.followers.remove(&instance) {
                    for held in board.held.iter_mut().filter(|held| held.target == Some(instance) && (follower.holds)(&held.command)) {
                        held.runs = None;
                    }
                }
            }
        }
    });
}

/// [`Board::held_scopes`] for a key pressed in `viewport` with `mods`: each held key first takes the command it runs with
/// them ([`follow_held`]).
fn held_scopes_at(ctx: &Context, viewport: ViewportId, mods: craft_keymap::Mods) -> Vec<&'static str> {
    let followed: Vec<_> = with(ctx, |board| {
        let follow = |held: &Held| {
            let target = held.target.filter(|id| board.instances.get(*id).is_some_and(|instance| instance.viewport == viewport))?;
            let follower = board.followers.get(&target).filter(|follower| (follower.holds)(&held.command))?;
            Some((held.down.clone(), held.followed, held.runs, follower.clone()))
        };
        board.held.iter().filter_map(follow).collect()
    });
    for (down, followed, last, Follower { at, around, follow, .. }) in followed {
        let (key, runs) = (down.key, follow(ctx, at, &around, followed.then_some(&down), last, mods));
        with(ctx, |board| {
            if let Some(held) = board.held.iter_mut().find(|held| held.down.key == key) {
                held.runs = runs;
            }
        });
    }
    with(ctx, |board| board.held_scopes(None))
}

/// Once the held key `up` is released with `mods`, the latest other key that holds the same command there, as
/// [`held_down`] names it, follows the modifiers in its place if `up` followed them, and keeps what a drag keeps for `up`
/// either way. A key pressed later in the frame then finds the scope of what that key runs.
fn pass_hold_on(ctx: &Context, up: &Held, mods: craft_keymap::Mods) {
    let follower = with(ctx, |board| {
        let follower = up.target.and_then(|target| board.followers.get(&target))?;
        (follower.holds)(&up.command).then(|| follower.clone())
    });
    let Some(Follower { at, around, follow, .. }) = follower else { return };
    let runs = follow(ctx, at, &around, None, up.runs, mods);
    with(ctx, |board| {
        if let Some(held) = board.held.iter_mut().rev().find(|held| held.target == up.target && held.command == up.command) {
            held.followed |= up.followed;
            // A key pressed and let go during a drag has no answer of its own: the one before it keeps what the drag keeps.
            held.runs = runs.or(held.runs);
        }
    });
}

/// Whether `key` holds down a momentary or tool command of an instance that still shows, or of the application: its press
/// fired one and its release has not come yet.
pub(crate) fn holds_key(ctx: &Context, key: craft_keymap::Key) -> bool {
    with(ctx, |board| board.held.iter().any(|held| held.down.key == key && board.reaches_holder(held)))
}

/// Whether the press `shortcut` with the current focus runs an enabled momentary command at the canvas instance `at`:
/// the enabled hold binding of the key when one matches, else the enabled tap that wins in the scopes around the focus, a
/// double press before a single one. `earlier` holds the presses of the pass that reach the board before it, which count
/// toward the double press; the board's own matcher stays as it is.
pub(crate) fn holds_momentary(ctx: &Context, shortcut: &keys::Shortcut, earlier: &[keys::Shortcut], at: Id) -> bool {
    crate::runtime::replay::note_input(ctx, crate::runtime::inputs::Input::Keymap);
    let Some((keys, from)) = key_scopes_at_focus(ctx, pass::current_viewport(ctx)) else { return false };
    let accept = |command: &CommandRef| with(ctx, |board| keys.reaches(board, command)) && resolve_from(ctx, command, Some(&from)).0.enabled;
    let at_canvas = |winner: &CommandRef| {
        with(ctx, |board| {
            board.def(winner).is_some_and(|def| matches!(def.kind, CommandKind::Momentary))
                && board.instances.get(at).is_some_and(|instance| board.within(instance.scope.name(), board.scope_of(winner)))
                && board.target_of(ctx, winner, &from).1 == Some(at)
        }) && resolve_once(ctx, winner, Some(at), Reach::Focus, None).enabled
    };
    let layout = keys::layout_of(ctx);
    if !overlay::any_open(ctx, overlay::OpenFilter::Modal)
        && let Some(hit) = keys.hold(&layout, &shortcut.input, false).filter(|hit| accept(&hit.command))
    {
        return at_canvas(&hit.command);
    }
    let now = pass::now(ctx);
    let mut matcher = with(ctx, |board| board.matcher.clone());
    let mut tap = |press: &keys::Shortcut| keys.press(&layout, &press.input, false, Some((&mut matcher, press.at.unwrap_or(now), false, &accept)));
    for press in earlier {
        tap(press);
    }
    tap(shortcut).is_some_and(|hit| at_canvas(&hit.command))
}

/// The command of set `S` that `chord` runs at `at` (a canvas that is an instance of a scope itself) inside `around`:
/// the lookup for a key that is already down, so it runs what a fresh press of the key runs. The key is matched as the
/// key stage matches a press with `at` in focus (the viewport's layout, the keymap's scopes, panel fallthrough), on its
/// own since a held key completes no double press, and not while the focused component keeps the keys for typing;
/// the command goes where `take_around` takes it from. A binding of a command disabled there, the gate included, is
/// passed over. `start` is the press that holds the key down: the key is matched in that press's keymap, without the
/// scopes the key itself holds, since they were not active before it went down. `None` matches in the window's keymap with
/// every held scope.
#[doc(hidden)]
pub fn bound_around<S: CommandSet>(ctx: &Context, at: Id, around: &CommandChain, chord: &Chord, start: Option<&HeldDown>) -> Option<S> {
    let layout = keys::layout_of(ctx);
    let typing = focus::typing(ctx, pass::current_viewport(ctx));
    let mut keys = with(ctx, |board| {
        let mut chain: Vec<Id> = around.ids().collect();
        if !chain.contains(&at) {
            chain.push(at);
        }
        let mut keys = board.key_scopes(&chain)?;
        if let Some(start) = start {
            keys.held = board.held_scopes(Some(start.key));
        }
        Some(keys)
    })?;
    if let Some(start) = start {
        keys.keymap = Arc::clone(&start.keymap);
    }
    let accept = |command: &CommandRef| {
        let reached = with(ctx, |board| {
            let instance = || board.instance_around(at, around, board.scope_of(command)).or_else(|| board.target_of(ctx, command, &board.here).1);
            keys.reaches(board, command).then(instance)
        });
        reached.is_some_and(|instance| resolve_once(ctx, command, instance, Reach::Chain(around), None).enabled)
    };
    let hit = keys.press(&layout, &chord_input(chord), typing, Some((&mut Matcher::new(), pass::now(ctx), false, &accept)))?;
    S::from_ref(&hit.command)
}

/// Whether the keymap binds `chord` to an enabled scoped command of the focused component's command chain, matched
/// as the key stage matches the press. A key the focused stop would activate with is left to that command, and a
/// component that takes a key of its own only while no panel command takes it (a timeline stack's Insert) claims the
/// key only while this is `false`. As in the key stage, a disabled command leaves the chord to the next binding of it, in
/// a scope further out. The chain is the one the focused component recorded in its last pass.
pub fn binds_scoped(ctx: &Context, chord: &Chord) -> bool {
    let viewport = pass::current_viewport(ctx);
    let focus::FocusedRecord { focused, dialog, .. } = focus::record(ctx, viewport);
    let layout = keys::layout_of(ctx);
    let external_modal = frame::external_modal_open(ctx);
    let found = with(ctx, |board| {
        let focused: Vec<Id> = board.chains.get(&viewport).filter(|(id, _)| Some(*id) == focused).map(|(_, chain)| chain.ids().collect())?;
        let ids = board.with_whole_dialog(ctx, viewport, focused.clone());
        let chain = CommandChain::of(ids.iter().filter_map(|id| board.instances.get(*id)).map(|i| (i.scope, i.id)));
        Some((board.key_scopes(&ids)?, chain, board.vantage_at(ctx, viewport, focused, external_modal, dialog)))
    });
    let Some((keys, chain, from)) = found else { return false };
    let platform = keys.keymap.platform();
    // The lookup also ranks panels that share with the focused one and, with fallthrough, every other panel: only a
    // binding that holds in a scope around the focus counts. That is the command's own scope, or the scope the
    // binding names: an app command the app binds in a panel's scope (a Script panel's Shift+Right).
    let bound_around = |command: &CommandRef, trigger: &Trigger| {
        with(ctx, |board| {
            let home = board.scope_of(command);
            keys.keymap.bindings(command).iter().any(|binding| {
                let scope = binding.scope.as_ref().map_or(home, |scope| scope.as_str());
                binding.trigger.effective(platform) == *trigger && keys.scopes.contains(&scope)
            })
        })
    };
    // Key routing runs before the command board refreshes its focus vantage for this pass. Check the actual focused
    // chain, so a focus that just entered a modal can reach its own commands without opening the modal to outsiders.
    // The match itself passes over a disabled command, as the key stage's does: a disabled one that has no Alt variant
    // would otherwise hide a command further out that has one.
    let accept = |command: &CommandRef| {
        let reached = with(ctx, |board| {
            let instance = || board.innermost(&chain, board.scope_of(command)).or_else(|| board.target_of(ctx, command, &from).1);
            keys.reaches(board, command).then(instance)
        });
        reached.is_some_and(|instance| resolve_once(ctx, command, instance, Reach::Chain(&chain), Some(&from)).enabled)
    };
    let press = keys.press(&layout, &chord_input(chord), false, Some((&mut Matcher::new(), pass::now(ctx), false, &accept)));
    let Some(hit) = press else { return false };
    // An Alt variant runs the command bound to the chord without Alt.
    let variant = hit.trigger.chord().filter(|_| hit.alt_variant);
    let bound = variant.map_or(hit.trigger, |chord| Trigger::single(without_alt(&chord)));
    let trigger = bound.effective(platform);
    std::iter::once(&hit.command).chain(&hit.cycle).any(|command| bound_around(command, &trigger))
}

/// Where a shortcut pressed with focus in a menu or on a menu bar matches, and where a hit gives the focus back. The
/// shortcut leaves the menus and the bar: it matches in the scopes of the stop focus returns to once every menu
/// closes, as with the menus closed. A menu bar that took the focus (F10, then Ctrl+S, or F10, Down, then Ctrl+S)
/// passes it on to the stop it took the focus from. The key-run command then closes the open menus as any does.
#[derive(Clone, Copy)]
enum Returning {
    /// The stop a menu bar took the focus from, which `focus::give_back_bar` gives it back to.
    Bar(Id),
    /// The stop focus returns to once every menu around it closes.
    Stop(focus::StopKey),
}

impl Returning {
    /// Where a shortcut pressed with `focused` holding the focus goes: from a stop in a menu, where focus goes once
    /// the menus close (`focus::out_of_menus`); from the bar, on to the stop it took the focus from. `None` when the
    /// focus is in neither, or a menu opened with nothing focused.
    fn of(ctx: &Context, focused: Id) -> Option<Self> {
        focus::returning(ctx, focused).map(|(to, bar)| if bar { Self::Bar(to.0) } else { Self::Stop(to) })
    }

    /// The component whose command chain the shortcut matches in.
    fn id(self) -> Id {
        match self {
            Self::Bar(id) | Self::Stop((id, _)) => id,
        }
    }

    /// A hit gives the focus back, in this pass.
    fn give_back(self, ctx: &Context) {
        match self {
            Self::Bar(_) => {
                focus::give_back_bar(ctx);
            }
            Self::Stop(stop) => {
                focus::return_to(ctx, stop);
            }
        }
    }
}

/// The release of the momentary or tool command `held`, fired when its key goes up at `place` among the pass's events
/// or the window loses focus (the key's release then goes to another window).
fn release_fired(held: Held, mods: craft_keymap::Mods, time: f64, place: Option<usize>) -> Fired {
    Fired {
        command: held.command,
        target: held.target,
        source: FireSource::Key,
        phase: FirePhase::Release,
        cycle: false,
        alt_variant: false,
        from_hold: held.from_hold,
        shortcut_chord: Some(Chord::new(held.down.mods, held.down.bound)),
        mods,
        time,
        place,
        pasted: None,
        paste_at: None,
    }
}

/// Drops the holds of instances that went away once the press that began them is over. Its release can reach another
/// component (a shortcut recorder keeps every key), so the board does not always hear of it.
fn drop_ended_holds(ctx: &Context) {
    let away: Vec<HeldDown> = with(ctx, |board| board.held.iter().filter(|held| !board.reaches_holder(held)).map(|held| held.down.clone()).collect());
    let over = |down: &HeldDown| down.press.is_none() || keys::press_in(ctx, down.viewport, down.key) != down.press;
    let ended: Vec<craft_keymap::Key> = away.into_iter().filter(over).map(|down| down.key).collect();
    if !ended.is_empty() {
        with(ctx, |board| {
            let instances = &board.instances;
            board.held.retain(|held| held.target.is_none_or(|id| instances.contains(id)) || !ended.contains(&held.down.key));
        });
    }
}

/// Ends the holds of the keys of `viewport` whose press is over although no release came to the board, for an instance
/// that shows or the application: another component kept the release, as in [`drop_ended_holds`]. Returns their
/// releases, to fire once the pass's own keys have run.
fn missed_releases(ctx: &Context, viewport: ViewportId, now: f64) -> Vec<Fired> {
    let shown: Vec<HeldDown> = with(ctx, |board| {
        let here = board.held.iter().filter(|held| held.down.viewport == viewport && board.reaches_holder(held));
        here.map(|held| held.down.clone()).collect()
    });
    // A press the board never numbered (a clipboard event stands for its chord) ends with its release only.
    let over = |down: &HeldDown| down.press.is_some() && keys::press_in(ctx, viewport, down.key) != down.press;
    let ended: Vec<craft_keymap::Key> = shown.into_iter().filter(over).map(|down| down.key).collect();
    if ended.is_empty() {
        return Vec::new();
    }
    let missed: Vec<Held> = with(ctx, |board| {
        let (missed, held) = std::mem::take(&mut board.held).into_iter().partition(|held| ended.contains(&held.down.key));
        board.held = held;
        missed
    });
    let mods = crate::runtime::pointer::mods_in(ctx, viewport);
    let release = |held: Held| {
        pass_hold_on(ctx, &held, mods);
        release_fired(held, mods, now, None)
    };
    missed.into_iter().map(release).collect()
}

/// H7: the key stage's shortcut events, matched against the keymap in the scopes around the focused component,
/// through the gate, to their commands. A key with a hold binding waits (`HoldWait`) for its release, the next event
/// or its deadline.
pub(crate) fn begin(ctx: &Context) {
    let viewport = pass::current_viewport(ctx);
    drop_ended_holds(ctx);
    let focused = focus::record(ctx, viewport).focused;
    let shortcuts = keys::take_shortcuts(ctx);
    let now = pass::now(ctx);
    let external_modal = frame::external_modal_open(ctx);
    let held_open = sampler::held_canvas(ctx);
    // A shortcut pressed in a menu or on a menu bar matches where the focus returns to once the menus close.
    let returning = focused.filter(|_| !shortcuts.keys.is_empty()).and_then(|focused| Returning::of(ctx, focused));
    let shell = frame::shell_root(ctx, viewport);
    let edits = focused_edits(ctx, viewport);
    let key_window = crate::runtime::windows::WindowHost::of(ctx).key_window();
    let host = Env::host_of(ctx).map(|host| host.generation());
    let key_layer = with(ctx, |board| board.key_layers.get(&viewport).copied());
    let key_layer = match key_layer {
        Some(layer) if overlay::is_open(ctx, layer) => Some(layer),
        Some(_) => {
            with(ctx, |board| board.key_layers.remove(&viewport));
            None
        }
        None => None,
    };
    let taken = with(ctx, |board| {
        // The window with the keys moved: what a surface with no component of its own was shown is judged again.
        if board.key_window.replace(key_window).is_some_and(|before| before != key_window) {
            board.gens.shared += 1;
        }
        if board.here.external_modal != external_modal {
            board.here.external_modal = external_modal;
            board.gens.shared += 1;
        }
        if board.held_open != held_open {
            board.held_open = held_open;
            board.gens.shared += 1;
        }
        let returned = returning
            .map(Returning::id)
            .and_then(|held| [board.before.get(&viewport), board.chains.get(&viewport)].into_iter().flatten().find(|(id, _)| *id == held))
            .map(|(_, chain)| chain.ids().collect());
        let chain: Vec<Id> = returned.unwrap_or_else(|| {
            board.chains.get(&viewport).filter(|(id, _)| Some(*id) == focused).map(|(_, chain)| chain.ids().collect()).unwrap_or_default()
        });
        // Nothing focused inside a modal: the modal's root takes the commands, as a plain Enter goes to its default button.
        let chain = match (chain.is_empty() && focused.is_none(), board.modal_roots.get(&viewport)) {
            (true, Some(root)) => vec![*root],
            _ => chain,
        };
        let view = board.views.entry(viewport).or_default();
        if !chain.is_empty() && view.last_focused != chain {
            view.last_focused.clone_from(&chain);
            view.gens.focus += 1;
        }
        // Nothing focused outside a modal: the window's shell root takes the commands, so a window command's key comes
        // before an app command's, and the page region's after it. Nothing holds focus there, so the chain last focused
        // stays.
        // A window layer that takes the unfocused keys takes them in its body's instances instead, as a modal's root does.
        let chain = if chain.is_empty() && focused.is_none() { board.unfocused_key_chain(ctx, viewport, shell, key_layer) } else { chain };
        match board.here.focused.iter_mut().find(|(v, _)| *v == viewport) {
            Some(entry) if entry.1 == chain => {}
            Some(entry) => {
                entry.1.clone_from(&chain);
                board.gens.focus += 1;
            }
            None => {
                board.here.focused.push((viewport, chain.clone()));
                board.gens.focus += 1;
            }
        }
        // The commands reach the whole dialog's instances too; `here.focused` holds only those the focus is in.
        let chain = board.with_whole_dialog(ctx, viewport, chain);
        // The viewport's own facts move its own generations; `here` holds the running viewport's for the pass.
        let inside_modal = Board::inside_modal_of(&chain, |id| board.is_modal_root(id));
        let view = board.views.entry(viewport).or_default();
        if view.dialog_keys != shortcuts.dialog {
            view.dialog_keys = shortcuts.dialog;
            view.gens.keys += 1;
        }
        // A command's label is translated with the viewport's host: another host (another language) shows it anew.
        if view.host != host {
            view.host = host;
            view.gens.keys += 1;
        }
        if view.inside_modal != inside_modal {
            view.inside_modal = inside_modal;
            view.gens.focus += 1;
        }
        if view.edits != edits {
            view.edits = edits;
            view.gens.edits += 1;
        }
        board.here.dialog_keys = view.dialog_keys;
        board.here.inside_modal.clone_from(&view.inside_modal);
        let waiting = board.hold_wait.as_ref().is_some_and(|wait| wait.viewport == viewport);
        if shortcuts.keys.is_empty() && shortcuts.mods.is_empty() && !shortcuts.focus_lost && !waiting {
            return None;
        }
        let mut keys = board.key_scopes(&chain)?;
        // The held-open canvas's scope is around the focus for matching: its commands fire from the dialog.
        let held_scope = held_open.and_then(|id| board.instances.get(id)).map(|i| i.scope.name()).filter(|scope| !is_app(scope));
        if let Some(scope) = held_scope
            && !keys.scopes.contains(&scope)
        {
            keys.scopes.push(scope);
        }
        Some((keys, std::mem::take(&mut board.matcher)))
    });
    // With this pass's vantage set, what the readers were shown is resolved again before any of them runs.
    wake_shown(ctx, viewport);
    #[cfg(feature = "testing")]
    if pass::pass_nr(ctx, viewport).is_multiple_of(100) {
        check_kept(ctx, viewport);
    }
    let Some((keys, mut matcher)) = taken else {
        // A release that another component kept is no shortcut of this pass.
        for fired in missed_releases(ctx, viewport, now) {
            queue(ctx, fired);
        }
        return;
    };
    let repeat_ids = frame::shortcut_repeat_ids(ctx, viewport);
    let repeats = repeat_ids.as_deref().map_or_else(|| Env::root_for(ctx, viewport).is_some_and(|env| env.shortcuts_repeat), |ids| !ids.is_empty());
    let modal_at_start = overlay::any_open(ctx, overlay::OpenFilter::Modal);
    let key_fired = |hit: Hit, target: Option<Id>, time: f64, place: Option<usize>| Fired {
        command: hit.command,
        target,
        source: FireSource::Key,
        phase: FirePhase::Press,
        cycle: hit.cycle.len() > 1,
        alt_variant: hit.alt_variant,
        from_hold: hit.trigger.is_hold(),
        shortcut_chord: hit.trigger.chord(),
        mods: hit.trigger.mods(),
        time,
        place,
        pasted: None,
        paste_at: None,
    };
    let (delay, mut wait, played) = with(ctx, |board| {
        let wait = if board.hold_wait.as_ref().is_some_and(|wait| wait.viewport == viewport) { board.hold_wait.take() } else { None };
        (board.hold_delay, wait, board.played.clone())
    });
    // A bare press of a key the app plays this frame is the app's input (`CommandInput::played_keys`), not a shortcut.
    let played = |input: &craft_keymap::KeyInput| {
        let craft_keymap::Mods { cmd, ctrl, alt, shift, .. } = input.mods;
        !(cmd || ctrl || alt || shift)
            && played.as_ref().is_some_and(|played| {
                input.typed.or(input.physical).is_some_and(|typed| played.plays(typed.to_egui(), input.physical.map(craft_keymap::Key::to_egui)))
            })
    };
    // A modal layer or a text field that has the keys ends the wait without firing: the key is no longer the shortcut's.
    // PLAN: a tool claim or an IME composition on the key also ends it; the claim stage (kb.C11c, shortcuts-w2) gives the board no signal for either yet.
    if modal_at_start || shortcuts.typing {
        wait = None;
    }
    // The fired press of `hit`, or `None` when its command is disabled now or blocked by a modal layer an earlier hit of
    // the pass opened (kb.C9). A momentary or tool command is kept with its key, whose release fires it again, and the
    // keymap the key's press matched in.
    let press = |hit: Hit, key: Option<(craft_keymap::Key, &Arc<Keymap>)>, time: f64, place: Option<usize>| -> Option<Fired> {
        let (blocked, holds_key) = with(ctx, |board| {
            board.def(&hit.command).map_or((false, false), |def| {
                (def.modal == ModalRule::Blocked, matches!(def.kind, CommandKind::Momentary | CommandKind::Tool { .. }))
            })
        });
        if blocked && !modal_at_start && overlay::any_open(ctx, overlay::OpenFilter::Modal) {
            return None;
        }
        let (app, instance) = with(ctx, |board| board.target_of(ctx, &hit.command, &board.here));
        let resolved = resolve_once(ctx, &hit.command, instance, Reach::Focus, None);
        if !resolved.enabled {
            decline(ctx, hit, app, &resolved, time, shortcuts.pasted.as_ref());
            return None;
        }
        // A command a modal layer's instance declares is delivered to that instance, whichever scope it is of.
        let target = resolved.instance;
        let nth = key.and_then(|(key, _)| keys::press_in(ctx, viewport, key));
        let pasted = with(ctx, |board| {
            if let Some((key, keymap)) = key.filter(|_| holds_key) {
                board.held.retain(|held| held.down.key != key);
                let down = HeldDown {
                    key,
                    press: nth,
                    viewport,
                    bound: hit.trigger.chord().map_or(key, |chord| chord.key),
                    mods: hit.trigger.mods(),
                    double: hit.trigger.press() == Some(PressKind::Double),
                    keymap: Arc::clone(keymap),
                };
                if let Some(follower) = target.and_then(|id| board.followers.get(&id)).filter(|follower| (follower.holds)(&hit.command)) {
                    for held in board.held.iter_mut().filter(|held| held.target == target && (follower.holds)(&held.command)) {
                        held.followed = false;
                    }
                }
                let from_hold = hit.trigger.is_hold();
                board.held.push(Held { down, command: hit.command.clone(), target, from_hold, runs: None, followed: true });
            }
            board.registry.edit_of(&hit.command.id) == Some(EditCommand::Paste)
        });
        let mut fired = key_fired(hit, target, time, place);
        fired.pasted = shortcuts.pasted.clone().filter(|_| pasted);
        Some(fired)
    };
    // Settles a wait by the time of the event that ends it: the hold when the key was down for the delay, else the tap.
    let settle = |wait: Option<HoldWait>, time: f64, place: Option<usize>| -> Option<Fired> {
        let wait = wait?;
        let hit = if time - wait.since >= wait.delay { Some(wait.hold) } else { wait.tap }?;
        press(hit, Some((wait.key, &wait.keymap)), time, place)
    };
    // A binding whose command is disabled where the press lands (a window command with no floating window, a canvas's
    // view command it does not offer) is passed over: the press runs the next binding of its chord, in an outer scope,
    // or of its next chord candidate, as if the disabled one were unbound.
    // An app catalog's panel-scope binding works only while the keyboard is inside a container of its scope (sh.C9):
    // elsewhere the keymap's panel fallthrough would run it, so it counts as unbound there.
    let reached = |command: &CommandRef| with(ctx, |board| keys.reaches(board, command));
    let enabled = |command: &CommandRef| {
        if !reached(command) {
            return false;
        }
        let (_, instance) = with(ctx, |board| board.target_of(ctx, command, &board.here));
        resolve_in(ctx, command, instance, Reach::Focus, None, Reads::default()).0.enabled
    };
    // The keymap and scopes `shortcut` matches in: the held scopes are those of its own place among the pass's events, so
    // a hold that an earlier one started, ended or changed with its modifiers counts.
    let keys_at = |shortcut: &keys::Shortcut| KeyScopes { held: held_scopes_at(ctx, viewport, shortcut.input.mods), ..keys.clone() };
    // The hold binding of `shortcut`'s key, reached as a press's is: elsewhere it is unbound and the key taps.
    let hold_of = |keys: &KeyScopes, shortcut: &keys::Shortcut, typing: bool| {
        keys.hold(&shortcuts.layout, &shortcut.input, typing).filter(|hit| reached(&hit.command))
    };
    // Whether a text component has the keys for `shortcut`'s press; one that lets command keys through leaves their
    // presses to the app's commands.
    let typing_at = |shortcut: &keys::Shortcut| {
        let command_key = shortcuts.command_keys
            && shortcuts
                .layout
                .candidates(&shortcut.input)
                .first()
                .is_some_and(|chord| TypingRule::CommandKeysOnly.fires(chord, keys.keymap.platform()));
        shortcuts.typing && !shortcut.canvas && !command_key
    };
    let (mut fired, mut dimmed) = (Vec::new(), Vec::new());
    let mut changes = shortcuts.mods.iter().map(|(index, _)| *index).peekable();
    for (index, shortcut) in shortcuts.keys.iter().enumerate() {
        // A change of Cmd, Ctrl or Alt before this key settles the wait first.
        while changes.next_if(|change| *change <= index).is_some() {
            fired.extend(settle(wait.take(), now, None));
        }
        // When the key event arrived: a frame may run it later, and a double press and a hold read the key's own times.
        let time = shortcut.at.unwrap_or(now);
        let key = shortcut.input.physical.or(shortcut.input.typed);
        if shortcut.phase != FirePhase::Release && played(&shortcut.input) {
            continue;
        }
        match shortcut.phase {
            FirePhase::Release => {
                if wait.as_ref().is_some_and(|wait| Some(wait.key) == key) {
                    fired.extend(settle(wait.take(), time, Some(shortcut.place)));
                }
                let held = with(ctx, |board| {
                    let at = key.and_then(|key| board.held.iter().position(|held| held.down.key == key))?;
                    let up = board.held.remove(at);
                    // An instance that does not show has nobody to take the release.
                    board.reaches_holder(&up).then_some(up)
                });
                if let Some(held) = &held {
                    pass_hold_on(ctx, held, shortcut.input.mods);
                }
                fired.extend(held.map(|held| release_fired(held, shortcut.input.mods, time, Some(shortcut.place))));
            }
            FirePhase::Repeat => {
                if !repeats {
                    continue;
                }
                // An enabled repeat runs its chord's command again. It neither completes a double press nor settles a
                // wait. A momentary or tool command keeps the key its press held. A waiting key or a key with an enabled
                // hold binding does not repeat.
                let typing = typing_at(shortcut);
                let keys = keys_at(shortcut);
                let hold = hold_of(&keys, shortcut, typing).is_some_and(|hold| enabled(&hold.command));
                if wait.as_ref().is_some_and(|wait| Some(wait.key) == key) || hold {
                    continue;
                }
                let tap = keys.press(&shortcuts.layout, &shortcut.input, typing, Some((&mut matcher, time, true, &enabled)));
                // A refused winner must not fall through to another binding.
                let tap = tap.filter(|hit| repeat_ids.as_deref().is_none_or(|ids| ids.contains(&hit.command.id)));
                // A key that holds a momentary command repeats that command only: with the modifiers changed during the
                // hold, or after a double press, the repeat's chord may name a command whose press never ran.
                let tap = tap.filter(|hit| {
                    with(ctx, |board| {
                        !board.held.iter().any(|held| {
                            Some(held.down.key) == key
                                && board.reaches_holder(held)
                                && held.command != hit.command
                                && board.def(&held.command).is_some_and(|def| matches!(def.kind, CommandKind::Momentary))
                        })
                    })
                });
                // A momentary command that only a repeat fired (its instance showed once the key was down already) is held by
                // the key from here on, so its release ends it.
                let starts = |hit: &Hit| {
                    key.filter(|key| {
                        !holds_key(ctx, *key)
                            && with(ctx, |board| board.def(&hit.command).is_some_and(|def| matches!(def.kind, CommandKind::Momentary)))
                    })
                };
                let repeated = tap.and_then(|tap| {
                    let started = starts(&tap).map(|key| (key, &keys.keymap));
                    press(tap, started, time, Some(shortcut.place))
                });
                if let Some(repeated) = repeated {
                    // A host that reads the keys nothing took (`keys::leftover_events`) leaves this repeat to the command. A
                    // repeat that fires nothing goes the way of its press: the command's while a fired press holds the
                    // key, else left over, as a declined press is.
                    keys::note_fired(ctx, &shortcut.input, true);
                    fired.push(Fired { phase: FirePhase::Repeat, ..repeated });
                }
            }
            FirePhase::Press => {
                // Another key's press settles the wait first: keys act in the order they went down.
                fired.extend(settle(wait.take(), time, Some(shortcut.place)));
                let typing = typing_at(shortcut);
                let keys = keys_at(shortcut);
                // A hold binding the keyboard's place does not reach is unbound there (`hold_of`).
                let hold = key.filter(|_| !typing && !modal_at_start).and_then(|key| hold_of(&keys, shortcut, typing).map(|hold| (key, hold)));
                // A hold binding whose command is disabled where the press lands is passed over as a disabled press
                // binding is: nothing waits on the key, and the press runs the key's enabled tap, or is left over where
                // the key's other bindings are disabled too. The hold's command is then the one the app hears of below.
                let (hold, disabled) = match hold {
                    Some((key, hold)) if enabled(&hold.command) => (Some((key, hold)), None),
                    Some((_, hold)) => (None, Some(hold)),
                    None => (None, None),
                };
                let tap = keys.press(&shortcuts.layout, &shortcut.input, typing, Some((&mut matcher, time, false, &enabled)));
                match (hold, tap) {
                    (Some((key, hold)), tap) => {
                        // The wait fires the tap or the hold for this key in a later event or pass: a host that reads
                        // the keys nothing took (`keys::leftover_events`) leaves the press, its repeats and its release to it.
                        keys::note_fired(ctx, &shortcut.input, false);
                        wait = Some(HoldWait { key, hold, since: time, delay, tap, keymap: Arc::clone(&keys.keymap), viewport });
                    }
                    (None, Some(tap)) => {
                        if let Some(pressed) = press(tap, key.map(|key| (key, &keys.keymap)), time, Some(shortcut.place)) {
                            // A host that reads the keys nothing took (`keys::leftover_events`) leaves this press to the command.
                            keys::note_fired(ctx, &shortcut.input, false);
                            fired.push(pressed);
                        }
                    }
                    // A chord that binds only disabled commands runs nothing; the app hears of the first one, to say
                    // why it did not run as a menu row's hint does, and may receive it as declined. A key whose only
                    // binding is a disabled hold hears of that hold at its press, as of a disabled press binding, where
                    // before only a press held past the delay was declined.
                    (None, None) => {
                        let tapped = keys.press(&shortcuts.layout, &shortcut.input, typing, None).filter(|hit| reached(&hit.command));
                        if let Some(hit) = tapped.or(disabled) {
                            let (app, instance) = with(ctx, |board| board.target_of(ctx, &hit.command, &board.here));
                            let resolved = resolve_once(ctx, &hit.command, instance, Reach::Focus, None);
                            decline(ctx, hit.clone(), app, &resolved, time, shortcuts.pasted.as_ref());
                            dimmed.push(key_fired(hit, instance, time, Some(shortcut.place)));
                        }
                    }
                }
            }
        }
    }
    for _ in changes {
        fired.extend(settle(wait.take(), now, None));
    }
    // The key's release goes to another window: a momentary command ends and a wait drops.
    if shortcuts.focus_lost {
        wait = None;
        let held: Vec<Held> = with(ctx, |board| {
            let held = std::mem::take(&mut board.held);
            held.into_iter().filter(|held| board.reaches_holder(held)).collect()
        });
        fired.extend(held.into_iter().map(|held| release_fired(held, craft_keymap::Mods::NONE, now, None)));
    }
    fired.extend(missed_releases(ctx, viewport, now));
    // The deadline is a time event: only the first pass of a frame, which has elapsed time, fires it.
    if let Some(due) = wait.as_ref().map(|wait| wait.since + wait.delay) {
        if now < due {
            frame::request_repaint_after(ctx, due - now);
        } else if frame::running(ctx).is_some_and(|pass| pass.elapsed > 0.0) {
            fired.extend(wait.take().and_then(|wait| press(wait.hold, Some((wait.key, &wait.keymap)), now, None)));
        }
    }
    with(ctx, |board| {
        board.matcher = matcher;
        board.dimmed.append(&mut dimmed);
        if wait.is_some() {
            board.hold_wait = wait;
        }
    });
    let pressed = fired.iter().any(|fired| fired.phase == FirePhase::Press);
    if pressed && let Some(returning) = returning {
        returning.give_back(ctx);
    }
    // A command a key runs closes the open popups (menus, dropdowns, lists), as a menu pick does, except the popup
    // whose content declares the command's scope (a tour card's own arrows) and the popups it was opened from.
    if pressed {
        let inside: Vec<Id> = with(ctx, |board| {
            fired
                .iter()
                .filter(|fired| fired.phase == FirePhase::Press)
                .filter_map(|fired| fired.target)
                .filter_map(|target| board.instances.get(target)?.layer)
                .collect()
        });
        overlay::close_popups_outside(ctx, &inside);
    }
    for fired in fired {
        queue(ctx, fired);
    }
}

/// The end hook: instances that stopped registering are gone, and so are the commands queued for them and the readers
/// inside them.
pub(crate) fn end(ctx: &Context) {
    let viewport = pass::current_viewport(ctx);
    let lapsed = with(ctx, |board| {
        let live = pass::live_viewports(ctx);
        let alive: Vec<bool> = board.instances.iter().map(|i| board.live(ctx, i) && live.contains(&i.viewport)).collect();
        // An instance of this viewport this pass did not register is dead from the viewport's next pass: resolutions
        // see it.
        let dies = board.instances.iter().zip(&alive).any(|(i, alive)| *alive && i.viewport == viewport && i.stamp < pass::pass_nr(ctx, viewport));
        let gone: HashSet<Id> = board.instances.iter().zip(&alive).filter(|(_, alive)| !**alive).map(|(i, _)| i.id).collect();
        // The revisions of a removed instance's states go in the same step as a shared move, which makes every entry
        // that holds one stale first.
        if !gone.is_empty() {
            board.revisions.retain(|(_, instance), _| instance.is_none_or(|id| !gone.contains(&id)));
            board.published.retain(|(_, instance), _| instance.is_none_or(|id| !gone.contains(&id)));
        }
        // An instance of this viewport that ran this pass (it registered, in a run or a replay of its region) and did
        // not publish a state it held has stopped publishing it: a conditional publisher's state does not outlive it.
        let pass_nr = pass::pass_nr(ctx, viewport);
        let ran_now = |id: Id| board.instances.get(id).is_some_and(|i| i.viewport == viewport && i.stamp == pass_nr);
        let lapsed: Vec<StateKey> =
            board.published.keys().filter(|key| !board.published_now.contains(*key) && key.1.is_some_and(ran_now)).copied().collect();
        for key in &lapsed {
            board.published.remove(key);
            board.bump_state(*key);
        }
        let instances = &board.instances;
        board.published_now.retain(|(_, instance)| instance.and_then(|id| instances.get(id)).is_some_and(|i| i.viewport != viewport));
        if dies || !gone.is_empty() {
            board.gens.shared += 1;
        }
        let mut keep = alive.iter();
        board.instances.retain(|_| keep.next().copied().unwrap_or(false));
        let instances = &board.instances;
        let ids = |id: Id| instances.contains(id);
        board.queue.retain(|fired| fired.target.is_some_and(ids));
        // A window that closed with a key down sends no release. A hold outlasts the instance that took it (`Board::reaches_holder`).
        board.held.retain(|held| live.contains(&held.down.viewport));
        board.followers.retain(|id, _| ids(*id));
        if board.hold_wait.as_ref().is_some_and(|wait| !live.contains(&wait.viewport)) {
            board.hold_wait = None;
        }
        board.chains.retain(|viewport, _| live.contains(viewport));
        board.before.retain(|viewport, _| live.contains(viewport));
        board.views.retain(|viewport, _| live.contains(viewport));
        board.here.focused.retain(|(viewport, _)| live.contains(viewport));
        board.shown.retain(|viewport, table| {
            table.drop_where(|entry| match &entry.reader {
                Reader::Chain(chain) | Reader::InMenu(_, chain) => chain.innermost_any().is_some_and(|id| !ids(id)),
                _ => false,
            });
            live.contains(viewport) && !table.entries.is_empty()
        });
        // The state log keeps the changes no kept table has woken past.
        let oldest = board.shown.values().map(|table| table.woke.map_or(0, |woke| woke.state_seq)).min();
        match oldest {
            Some(oldest) => board.state_log.retain(|(seq, _)| *seq > oldest),
            None => board.state_log.clear(),
        }
        lapsed
    });
    for (number, instance) in lapsed {
        lazy::note_edit(ctx, BindKey::Command(number, instance));
    }
}

#[cfg(feature = "suite")]
pub(crate) mod raw_focus_tests {
    use super::{
        AppCatalog, Chord, CommandChain, CommandDef, CommandInput, CommandRef, CommandScope, CommandState, Context, Dispatch, FireSource, Instance,
        Layout, ModalRule, Trigger, ViewportId, app_runs_now, binds_scoped, chord_input, fire_from, focus, hold_runs_now, install, register_instance,
        resolve_global, runs_now, set_input, with,
    };
    use crate::testing::trial;

    #[trial]
    fn raw_hold_eligibility_uses_recorded_instance_state() {
        let result = raw_shortcut_eligibility(true, false);
        assert!(result.is_ok(), "{result:?}");
    }

    #[trial]
    fn raw_app_eligibility_uses_recorded_instance_state() {
        let result = raw_shortcut_eligibility(false, true);
        assert!(result.is_ok(), "{result:?}");
    }

    #[trial]
    fn raw_keymap_eligibility_uses_recorded_instance_state() {
        let result = raw_shortcut_eligibility(false, false);
        assert!(result.is_ok(), "{result:?}");
    }

    #[trial]
    fn an_alt_chord_counts_as_bound_to_the_variant_it_runs() {
        let result = alt_variants_count();
        assert!(result.is_ok(), "{result:?}");
    }

    /// Checks `runs_now`, `binds_now` and `binds_on_canvas` for Alt chords that only a command's Alt variant answers.
    fn alt_variants_count() -> Result<(), String> {
        use crate::runtime::egui::memory::unique;
        use craft_keymap::{Key, Mods};

        const ADJUST: &str = "rawVariant.adjust";
        const PLAIN: &str = "rawVariant.plain";
        const TOOL: &str = "rawVariant.tool";
        const INNER: &str = "rawVariant.inner";
        const OUTER: &str = "rawVariant.outer";
        const SECOND: &str = "rawVariant.second";
        let ctx = Context::default();
        install(&ctx, false).map_err(|error| format!("{error:?}"))?;
        let scope = CommandScope::new("rawVariant.panel");
        let panel = scope.scope().ok_or("invalid scope")?;
        let app = craft_keymap::Scope::app();
        let def = |id: &str, scope: &craft_keymap::Scope, mods: Mods, key: Key| {
            CommandDef::new(id, id, scope.clone()).with_default(craft_keymap::Binding::new(Trigger::single(Chord::new(mods, key))))
        };
        let in_group = |def: CommandDef| def.with_kind(craft_keymap::CommandKind::Tool { group: Some("rawVariant".to_owned()) }).with_alt_variant();
        let defs = vec![
            def(ADJUST, &app, Mods::CMD, Key::L).with_alt_variant(),
            def(PLAIN, &app, Mods::CMD, Key::K),
            def(TOOL, &app, Mods::NONE, Key::O).with_alt_variant(),
            def(INNER, &panel, Mods::CMD, Key::J),
            def(OUTER, &app, Mods::CMD, Key::J).with_alt_variant(),
            in_group(def("rawVariant.first", &app, Mods::CMD, Key::U)),
            in_group(def(SECOND, &app, Mods::CMD, Key::U)),
        ];
        let catalog = AppCatalog::new(defs, 1).map_err(|error| format!("{error:?}"))?;
        let (id, stop) = (unique("panel"), unique("focus"));
        register_instance(&ctx, scope, id);
        focus::with_viewport(&ctx, ViewportId::ROOT, |state| state.record.focused = Some(stop));
        with(&ctx, |board| board.chains.insert(ViewportId::ROOT, (stop, CommandChain::default().pushed(scope, id))));

        let alt_cmd = Mods { alt: true, ..Mods::CMD };
        /// What is disabled, whether a text component has the keys, the chord, whether it runs and whether it is bound.
        type Case<'a> = (&'a [&'a str], bool, Mods, Key, bool, bool);
        let cases: &[Case<'_>] = &[
            (&[], false, alt_cmd, Key::L, true, true),
            (&[ADJUST], false, alt_cmd, Key::L, false, true),
            (&[], false, alt_cmd, Key::K, false, false),
            (&[], false, Mods::ALT, Key::O, true, true),
            // An enabled inner command without a variant keeps the Alt chord from the outer one; a disabled one does not.
            (&[], false, alt_cmd, Key::J, false, false),
            (&[INNER], false, alt_cmd, Key::J, true, true),
            (&[INNER, OUTER], false, alt_cmd, Key::J, false, true),
            // Two tools that share a key cycle, and a cycle has no variant; with one disabled the other runs alone.
            (&[], false, alt_cmd, Key::U, false, false),
            (&[SECOND], false, alt_cmd, Key::U, true, true),
            // Alt+O types a character in a text field, where the typing rule lets only command chords run.
            (&[], true, Mods::ALT, Key::O, false, false),
            (&[], true, alt_cmd, Key::L, true, true),
            (&[ADJUST], true, alt_cmd, Key::L, false, true),
        ];
        for &(disabled, typing, mods, key, runs, binds) in cases {
            let mut states = crate::runtime::commands::CommandStates::new();
            for id in disabled {
                states.set(*id, CommandState::new().enabled(false));
            }
            set_input(&ctx, &CommandInput::new().catalog(catalog.clone()).states(&crate::contract::Tracked::new(states)));
            let keys = typing.then(|| focus::KeyUse::of(crate::contract::Input::Text));
            focus::with_viewport(&ctx, ViewportId::ROOT, |state| state.record.keys = keys);
            let chord = Chord::new(mods, key);
            let actual = (
                runs_now(&ctx, ViewportId::ROOT, &chord),
                super::binds_now(&ctx, ViewportId::ROOT, &chord),
                super::binds_on_canvas(&ctx, ViewportId::ROOT, unique("canvas"), &chord),
            );
            assert_eq!(actual, (runs, binds, binds), "{chord:?} with {disabled:?} disabled, typing: {typing}");
        }
        Ok(())
    }

    #[trial]
    fn a_canvas_keeps_an_alt_chord_another_panel_binds_over_a_variant() {
        let result = exact_binding_before_a_variant();
        assert!(result.is_ok(), "{result:?}");
    }

    /// Checks `runs_now` and `binds_on_canvas` for an Alt chord that a panel's command is bound to itself, while an
    /// application command bound to the chord without Alt has a variant. The panel's command goes before the variant.
    fn exact_binding_before_a_variant() -> Result<(), String> {
        use crate::runtime::commands::{CommandSet as _, WindowCommand};
        use crate::runtime::egui::memory::unique;
        use craft_keymap::{Binding, Key, Mods, Scope};
        use egui::Id;

        const STEP: &str = "rawExact.step";
        let ctx = Context::default();
        install(&ctx, false).map_err(|error| format!("{error:?}"))?;
        let chord = Chord::new(Mods { alt: true, ..Mods::CMD }, Key::Up);
        let step =
            CommandDef::new(STEP, "Step", Scope::app()).with_default(Binding::new(Trigger::single(super::without_alt(&chord)))).with_alt_variant();
        let catalog = AppCatalog::new(vec![step], 1)
            .map_err(|error| format!("{error:?}"))?
            .replace_defaults(WindowCommand::Move.id(), vec![Binding::new(Trigger::single(chord))]);
        let [panel, canvas] = [unique("panel"), unique("canvas")];
        register_instance(&ctx, WindowCommand::SCOPE, panel);
        let chain = CommandChain::default().pushed(WindowCommand::SCOPE, panel);
        // Whether the panel's command and the application's are enabled, the canvas the press is for, whether the press
        // runs something and whether the canvas leaves it.
        let cases: [(bool, bool, Id, bool, bool); 5] = [
            (true, true, canvas, true, false),
            (true, false, canvas, true, false),
            (false, true, canvas, true, true),
            (false, false, canvas, false, true),
            // The canvas is the panel itself, so the panel's binding is the canvas's own.
            (true, true, panel, true, true),
        ];
        for (exact, variant, canvas, runs, binds) in cases {
            let mut states = crate::runtime::commands::CommandStates::new();
            states.set(STEP, CommandState::new().enabled(variant));
            set_input(&ctx, &CommandInput::new().catalog(catalog.clone()).states(&crate::contract::Tracked::new(states)));
            super::publish(&ctx, &chain, &CommandRef::new(WindowCommand::Move.id()), CommandState::new().enabled(exact));
            let actual = (runs_now(&ctx, ViewportId::ROOT, &chord), super::binds_on_canvas(&ctx, ViewportId::ROOT, canvas, &chord));
            assert_eq!(actual, (runs, binds), "panel's enabled: {exact}, app's enabled: {variant}, canvas is the panel: {}", canvas == panel);
        }
        Ok(())
    }

    #[trial]
    fn a_held_scope_s_alt_variant_waits_while_typing() {
        let result = held_variant_while_typing();
        assert!(result.is_ok(), "{result:?}");
    }

    /// A held scope's keys stay with the text while typing (`KeyScopes::matching`), so a variant bound only there runs
    /// nothing in a text field, also under a typing rule that lets Alt chords run.
    fn held_variant_while_typing() -> Result<(), String> {
        use craft_keymap::{Key, Keymap, Mods, Platform, Scope, Scopes, TypingRule};

        const HELD: &str = "rawHeld.keys";
        let scope = Scope::new(HELD).ok_or("invalid scope")?;
        let def = CommandDef::new("rawHeld.command", "Command", scope)
            .with_default(craft_keymap::Binding::new(Trigger::single(Chord::new(Mods::NONE, Key::O))))
            .with_alt_variant();
        let keymap = Keymap::new(vec![def], Scopes::new().with_context(HELD), Platform::Mac).with_typing_rule(TypingRule::PlainKeysWait);
        let keys = super::KeyScopes { keymap: std::sync::Arc::new(keymap), scopes: Vec::new(), held: vec![HELD], typing: Vec::new() };
        let chord = Chord::new(Mods::ALT, Key::O);
        let found = [false, true].map(|typing| keys.finds_variant(&chord, typing, true, &|_| true, &|_| true));
        assert_eq!(found, [true, false], "outside typing the held scope's variant runs");
        Ok(())
    }

    #[trial]
    fn a_scoped_command_a_modal_instance_declares_goes_to_that_instance() {
        let result = declared_in_another_window();
        assert!(result.is_ok(), "{result:?}");
    }

    #[trial]
    fn a_command_fired_from_the_root_pass_goes_to_the_window_that_has_the_keys() {
        let result = fired_from_the_root_pass();
        assert!(result.is_ok(), "{result:?}");
    }

    fn fired_from_the_root_pass() -> Result<(), String> {
        use crate::runtime::egui::input::RawInput;
        use crate::runtime::egui::memory::unique;

        let command = CommandRef::new("keyWindow.command");
        let scope = CommandScope::new("keyWindow.canvas");
        let ctx = Context::default();
        install(&ctx, false).map_err(|error| format!("{error:?}"))?;
        let def = CommandDef::new(command.clone(), "Command", scope.scope().ok_or("invalid scope")?);
        let catalog = AppCatalog::new(vec![def], 1).map_err(|error| format!("{error:?}"))?;
        set_input(&ctx, &CommandInput::new().catalog(catalog));
        // A native menu's click runs from the root's pass; the user works in the child window, whose canvas has the focus.
        let [root_canvas, child_canvas] = [unique("root canvas"), unique("child canvas")];
        let child = ViewportId::from_hash_of("child document");
        register_instance(&ctx, scope, root_canvas);
        with(&ctx, |board| {
            board.instances.upsert(Instance { id: child_canvas, scope, viewport: child, stamp: 0, layer: None });
            board.here.focused = vec![(ViewportId::ROOT, vec![root_canvas]), (child, vec![child_canvas])];
        });
        for (focused, expected) in [(child, child_canvas), (ViewportId::ROOT, root_canvas)] {
            let mut input = RawInput::default();
            for viewport in [ViewportId::ROOT, child] {
                input.viewports.insert(viewport, egui::ViewportInfo { focused: Some(viewport == focused), ..Default::default() });
            }
            with(&ctx, |board| board.out.clear());
            let (mut fired, mut shown) = (false, None);
            // The read comes first, as a menu's row is shown before its click; its kept resolution must not outlive the window
            // that had the keys.
            let mut output = ctx.run_ui(input, |ui| {
                shown = resolve_global(ui.ctx(), &command).instance;
                fired = fire_from(ui.ctx(), &command, FireSource::Menu);
            });
            output.textures_delta.clear();
            assert!(fired, "the command is enabled");
            assert_eq!(shown, Some(expected), "a menu row is shown against the canvas the click reaches, focused={focused:?}");
            let targets = with(&ctx, |board| board.out.iter().map(|(_, _, fired)| fired.target).collect::<Vec<_>>());
            assert_eq!(targets, vec![Some(expected)], "the canvas in the window with the keys receives the command, focused={focused:?}");
        }
        Ok(())
    }

    fn declared_in_another_window() -> Result<(), String> {
        use crate::runtime::egui::memory::unique;

        let command = CommandRef::new("declared.command");
        let scope = CommandScope::new("declared.panel");
        let ctx = Context::default();
        install(&ctx, false).map_err(|error| format!("{error:?}"))?;
        let def = CommandDef::new(command.clone(), "Command", scope.scope().ok_or("invalid scope")?).with_modal(ModalRule::Declared);
        let catalog = AppCatalog::new(vec![def], 1).map_err(|error| format!("{error:?}"))?;
        set_input(&ctx, &CommandInput::new().catalog(catalog));
        // This window has an instance of the scope the focus is not in; the focused instance in the other window is the
        // one inside the top modal layer, and it declares the command.
        let [own, modal] = [unique("own"), unique("modal")];
        let other = ViewportId::from_hash_of("window with the modal layer");
        register_instance(&ctx, scope, own);
        with(&ctx, |board| {
            board.instances.upsert(Instance { id: modal, scope, viewport: other, stamp: 0, layer: None });
            let number = board.number(&command.id);
            board.published.insert((number, Some(modal)), CommandState::new().enabled(true));
            board.modal_published.insert((number, Some(modal)));
            board.here.modal_open = true;
            board.here.focused = vec![(other, vec![modal])];
        });
        assert!(fire_from(&ctx, &command, FireSource::Automation), "the declaring instance enables the command");
        let targets = with(&ctx, |board| board.out.iter().map(|(_, _, fired)| fired.target).collect::<Vec<_>>());
        assert_eq!(targets, vec![Some(modal)], "the instance that answers for the command receives it, not this window's");
        Ok(())
    }

    fn raw_shortcut_eligibility(hold: bool, app: bool) -> Result<(), String> {
        use crate::runtime::egui::memory::unique;

        let command = CommandRef::new("rawFocus.command");
        let chord = Chord::new(craft_keymap::Mods::ALT, craft_keymap::Key::Num1);
        let ctx = Context::default();
        install(&ctx, false).map_err(|error| format!("{error:?}"))?;
        let scope = CommandScope::new("rawFocus.panel");
        let trigger = if hold { Trigger::hold(chord) } else { Trigger::single(chord) };
        let def = CommandDef::new(command.clone(), "Command", scope.scope().ok_or("invalid scope")?)
            .with_modal(ModalRule::Declared)
            .with_dispatch(if app { Dispatch::App } else { Dispatch::Keymap })
            .with_default(craft_keymap::Binding::new(trigger));
        let catalog = AppCatalog::new(vec![def], 1).map_err(|error| format!("{error:?}"))?;
        let commands = CommandInput::new().catalog(catalog).holds(Some(0.3));
        set_input(&ctx, &commands);
        let [a, b] = [unique("disabled"), unique("enabled")];
        for (id, enabled) in [(a, false), (b, true)] {
            register_instance(&ctx, scope, id);
            with(&ctx, |board| {
                let number = board.number(&command.id);
                board.published.insert((number, Some(id)), CommandState::new().enabled(enabled));
            });
        }
        for (old, recorded, enabled) in [(Some(a), b, true), (Some(b), a, false), (None, b, true)] {
            let stop = unique("focus");
            focus::with_viewport(&ctx, ViewportId::ROOT, |state| state.record.focused = Some(stop));
            with(&ctx, |board| {
                board.here.focused = old.map_or_else(Vec::new, |old| vec![(ViewportId::ROOT, vec![old])]);
                board.chains.insert(ViewportId::ROOT, (stop, CommandChain::default().pushed(scope, recorded)));
            });
            let actual = if hold {
                hold_runs_now(&ctx, ViewportId::ROOT, &Layout::default(), &chord_input(&chord))
            } else if app {
                app_runs_now(&ctx, ViewportId::ROOT, &chord)
            } else {
                runs_now(&ctx, ViewportId::ROOT, &chord)
            };
            assert_eq!(actual, enabled, "eligibility follows the recorded instance, hold={hold}");
            // The keymap gives a scoped key to a command only for a press, and not for one the app runs itself.
            assert_eq!(binds_scoped(&ctx, &chord), enabled && !hold && !app, "a control yields its key by the recorded instance");
        }
        // The raw hook sees the new frame input before `begin` refreshes the board.
        for (stale, open) in [(true, false), (false, true), (false, false)] {
            crate::runtime::frame::set_input(
                &ctx,
                crate::runtime::frame::FrameInput::new(Default::default()).commands(commands.clone()).external_modal(open),
            );
            with(&ctx, |board| board.here.external_modal = stale);
            let actual = if hold {
                hold_runs_now(&ctx, ViewportId::ROOT, &Layout::default(), &chord_input(&chord))
            } else if app {
                app_runs_now(&ctx, ViewportId::ROOT, &chord)
            } else {
                runs_now(&ctx, ViewportId::ROOT, &chord)
            };
            assert_eq!(actual, !open, "the current external modal controls eligibility, hold={hold}");
            assert_eq!(binds_scoped(&ctx, &chord), !open && !hold && !app, "a control keeps its key under a system dialog");
        }
        focus::with_viewport(&ctx, ViewportId::ROOT, |state| state.record.keys = Some(focus::KeyUse::of(crate::contract::Input::Editor)));
        assert!(!hold_runs_now(&ctx, ViewportId::ROOT, &Layout::default(), &chord_input(&chord)), "typing keeps its digits");
        focus::with_viewport(&ctx, ViewportId::ROOT, |state| state.record.keys = None);

        // The panel remains live after its focused child disappears. Its stale chain must
        // lose ownership before the next input hook, even before `begin` updates `here`.
        focus::with_viewport(&ctx, ViewportId::ROOT, |state| state.record.focused = None);
        with(&ctx, |board| board.here.focused = vec![(ViewportId::ROOT, vec![b])]);
        let matches = || {
            if hold {
                hold_runs_now(&ctx, ViewportId::ROOT, &Layout::default(), &chord_input(&chord))
            } else if app {
                app_runs_now(&ctx, ViewportId::ROOT, &chord)
            } else {
                runs_now(&ctx, ViewportId::ROOT, &chord)
            }
        };
        assert!(!matches(), "an unfocused key belongs to the window, not the old panel, hold={hold}");
        with(&ctx, |board| board.page_roots.insert(ViewportId::ROOT, b));
        assert!(matches(), "unfocused keys reach an active page scope, hold={hold}");

        // A child window's input hook runs while its parent's pass does: its own enabled instance answers, not the parent's.
        let child = ViewportId::from_hash_of("child window");
        let stop = unique("child focus");
        focus::with_viewport(&ctx, child, |state| state.record.focused = Some(stop));
        with(&ctx, |board| {
            board.instances.upsert(Instance { id: b, scope, viewport: child, stamp: 0, layer: None });
            board.chains.insert(child, (stop, CommandChain::default().pushed(scope, b)));
            board.here.focused = vec![(child, vec![b]), (ViewportId::ROOT, vec![a])];
        });
        let runs = || {
            if hold {
                hold_runs_now(&ctx, child, &Layout::default(), &chord_input(&chord))
            } else if app {
                app_runs_now(&ctx, child, &chord)
            } else {
                runs_now(&ctx, child, &chord)
            }
        };
        assert!(runs(), "a key in a child window reaches that window's instance, hold={hold}");
        // A dialog that owns the keys of one window: only that window's keys stay in it.
        with(&ctx, |board| board.here.dialog_keys = true);
        assert!(runs(), "the parent's dialog does not take the child window's keys, hold={hold}");
        // The focus record tells it, before `begin` copies the owner of the keys to the board.
        with(&ctx, |board| board.here.dialog_keys = false);
        focus::with_viewport(&ctx, child, |state| state.record.dialog = true);
        assert!(!runs(), "the child window's own dialog does, hold={hold}");
        Ok(())
    }
}
