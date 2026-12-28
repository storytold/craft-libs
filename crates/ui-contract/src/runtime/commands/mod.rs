//! The command board: the registry and typed sets, per-frame state, the queue, firing and the gate (spec 11).

pub(crate) mod board;
mod clipboard;
mod library;
mod registry;

pub use clipboard::{ClipContent, ClipError, ClipItem, ClipboardHandle};
pub use craft_behavior::EditCommand;
pub use craft_keymap::{Binding, CommandDef, CommandKind, CommandRef, CommandScope, Dispatch, ModalRule, Platform, Scope, Trigger, TypingRule};
pub use library::ChromeCommand;
pub use library::{EditCommands, NavCommand, QuitCommand, ToolWindowCommand, WindowCommand};
pub(crate) use library::{WindowShortcut, yields_default};
pub use registry::CommandDefError;
#[doc(hidden)]
pub use registry::{SetEntry, sets};
#[cfg(feature = "suite")]
pub(crate) use registry::{StorySelection, configure_story_sets, with_story_sets};

pub use board::binds_scoped;
#[cfg(feature = "testing")]
#[doc(hidden)]
pub use board::clear_focus_vantage;
#[doc(hidden)]
pub use board::declare_child;
#[doc(hidden)]
pub use board::focus_within;
pub use board::keymap;
#[doc(hidden)]
pub use board::note_page_root;
#[doc(hidden)]
pub use board::note_unfocused_keys_layer;
#[cfg(feature = "testing")]
pub(crate) use board::observe_fired;
pub(crate) use board::publish as publish_for;
pub(crate) use board::take as take_for_instance;
#[doc(hidden)]
pub use board::{
    FollowHeld, HeldDown, HeldRuns, bound_around, follow_held, held_down, keymap_generation, note_held_runs, publish_around, take_around,
};
pub(crate) use board::{app_runs_now, binds_now, binds_on_canvas, hold_runs_now, runs_now, typing_keeps};
pub(crate) use board::{
    begin, edit_chords, end, install, note_focus, register_instance, set_input, take_declined, take_delivered, take_dimmed, take_fired,
    window_shortcuts,
};
#[cfg(feature = "testing")]
#[doc(hidden)]
pub use board::{chord_text_builds, keymap_builds};
pub(crate) use board::{fire_bound, fire_resolved, resolve_bound, resolve_scoped};
pub(crate) use board::{keymap_built, queued_for};
pub use board::{take_key_fired, take_leading_key_fired};

use crate::contract::{MemoKey, MemoProps, PlainData, Revision, Tracked};
use crate::runtime::egui::areas::{self, LayerKey};
use crate::runtime::egui::pass;
use crate::runtime::env::Label;
use crate::runtime::memory::Facts;
use crate::runtime::overlay;
use crate::runtime::{RecordShift, Shift};
use craft_behavior::CommandFlags;
use craft_behavior::edit_history::Step;
use craft_keymap::{Chord, Overrides};
use egui::{Context, Id, ViewportId};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

/// Commands an app defines at run time (plug-ins, its tool list), each in the app scope ([`Scope::app`]) or in a panel
/// scope. They join the linked command sets: their chords fire them into `FrameOutput.fired`, and surfaces resolve
/// their label, icon, kind and chord. A panel-scope command fires only while the keyboard is inside a container whose
/// `command_scope` is that scope. An id a linked set already defines stays that set's, and its def there adds the app's
/// default bindings, with [`Dispatch::App`] when the def says the app runs the keys itself: the chord still shows and
/// the key stage matches nothing, so the app's own key handling runs it. A def that leaves the dispatch at the keymap's
/// adds its keys and leaves the set's dispatch as the set gave it.
#[derive(Clone)]
pub struct AppCatalog {
    defs: Arc<[CommandDef]>,
    index: Arc<HashMap<String, usize>>,
    generation: u64,
    /// The default chords the app gives a linked set's command in place of the set's own (`replace_defaults`).
    replaced: Arc<[(String, Vec<Binding>)]>,
    /// Which chords fire while a text component has the keyboard (`typing_rule`); `None` keeps the keymap's default.
    typing: Option<TypingRule>,
    /// App-catalog command ids that read the clipboard when pasted (`CommandInput::paste_reads_clipboard`).
    clipboard_readers: Arc<[String]>,
}

impl AppCatalog {
    /// A catalog of `defs`; `generation` changes when the app's rows do. Refuses two defs with one id (`Duplicate`) and a
    /// def in a context scope, one a linked set holds by a momentary key or types in (`NotApp`): no instance carries a
    /// context scope, so the app could never fire it.
    pub fn new(defs: Vec<CommandDef>, generation: u64) -> Result<Self, CommandDefError> {
        let mut index = HashMap::with_capacity(defs.len());
        let contexts = context_scopes();
        for (at, def) in defs.iter().enumerate() {
            if contexts.contains(def.scope.as_str()) {
                return Err(CommandDefError::NotApp { command: def.command.id.clone() });
            }
            registry::index_id(&mut index, &def.command.key_text(), at)?;
        }
        Ok(AppCatalog {
            defs: defs.into(),
            index: Arc::new(index),
            generation,
            replaced: Arc::from([]),
            typing: None,
            clipboard_readers: Arc::from([]),
        })
    }

    /// Gives the linked set's command `id` the default chords `bindings` in place of the set's own; an empty list drops
    /// them. A component's chord that the app means for its own command (a canvas's `Ctrl+=` zoom where Word's
    /// `Ctrl+=` is Subscript) is dropped here, so the app's binding takes the key. They are defaults: the user's
    /// overrides still replace them, and resetting a command returns to them. A later call for the same id replaces
    /// the earlier one. An id no linked set defines is ignored; an app command's defaults are its def's.
    #[must_use]
    pub fn replace_defaults(mut self, id: impl Into<String>, bindings: Vec<Binding>) -> Self {
        let id = id.into();
        let mut replaced: Vec<(String, Vec<Binding>)> = self.replaced.iter().filter(|(at, _)| *at != id).cloned().collect();
        replaced.push((id, bindings));
        self.replaced = replaced.into();
        self
    }

    /// Sets which chords fire while a text component has the keyboard. The keymap's default,
    /// [`TypingRule::CommandKeysOnly`], leaves Alt chords to the text; an app whose document editor fires Alt+letter
    /// commands while the person types (a word processor's Alt+Q) gives [`TypingRule::PlainKeysWait`]. It holds for
    /// every text component of the app's windows; a binding in an active context still always works.
    #[must_use]
    pub fn typing_rule(mut self, rule: TypingRule) -> Self {
        self.typing = Some(rule);
        self
    }

    /// Marks the command `id` as reading the clipboard when pasted ([`CommandInput::paste_reads_clipboard`]): when
    /// fired at the app without paste content from a menu, toolbar button, keytip or palette while
    /// [`CommandInput::paste_reads_clipboard`] is on, the runtime asks the platform for the clipboard and delivers the
    /// command with [`Fired::pasted`]; when fired by a paste chord, it carries the paste event's content in
    /// [`Fired::pasted`] (and [`FrameOutput::declined`](crate::runtime::frame::FrameOutput::declined) when disabled).
    #[must_use]
    pub fn paste_reads_clipboard(mut self, id: impl Into<String>) -> Self {
        let id = id.into();
        if !self.clipboard_readers.iter().any(|existing| existing == &id) {
            let mut readers = self.clipboard_readers.to_vec();
            readers.push(id);
            self.clipboard_readers = readers.into();
        }
        self
    }

    /// Whether `id` was marked as reading the clipboard via [`Self::paste_reads_clipboard`].
    pub(crate) fn reads_clipboard(&self, id: &str) -> bool {
        self.clipboard_readers.iter().any(|reader| reader == id)
    }

    /// The default chords the app gives the linked set's command `id`, when it replaced them.
    pub(crate) fn replaced_defaults(&self, id: &str) -> Option<&[Binding]> {
        self.replaced.iter().find(|(at, _)| at == id).map(|(_, bindings)| bindings.as_slice())
    }

    /// The typing rule the app set.
    pub(crate) fn typing(&self) -> Option<TypingRule> {
        self.typing
    }

    /// The app's version of the catalog. The board rebuilds the keymap when it differs from the last frame's, and never
    /// compares the definitions, so an app gives a new generation exactly when its rows change.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// The catalog's rows in the order the app gave them, each with its scope (the app scope or a panel scope), kind
    /// and default bindings, as a shortcuts list reads them.
    pub fn defs(&self) -> &[CommandDef] {
        &self.defs
    }

    /// The def with the command's key, else the def with the bare id.
    pub(crate) fn get(&self, command: &CommandRef) -> Option<&CommandDef> {
        let at = self.index.get(command.key_text().as_ref()).or_else(|| self.index.get(command.id.as_str()))?;
        self.defs.get(*at)
    }
}

/// The context scopes of the linked sets: those their momentary commands hold and those they type in.
fn context_scopes() -> HashSet<&'static str> {
    let sets = registry::sets();
    sets.iter().flat_map(|set| set.typing.into_iter().chain((set.holds)().into_iter().map(|(_, held)| held))).map(|scope| scope.name()).collect()
}

/// A typed set of commands, written by `#[derive(CommandSet)]`.
pub trait CommandSet: Copy + Send + Sync + 'static {
    /// The scope the set's commands belong to.
    const SCOPE: CommandScope;

    /// The set's keys are those of a text component, meant for typing (`#[command(typing)]`): its scope is a keymap
    /// context, active while an instance of it is around the focus, so its keys come before every other scope's and
    /// work while the component types, as a type tool's formatting keys do.
    const TYPING: bool = false;

    /// The command of this set that `command` names.
    fn from_ref(command: &CommandRef) -> Option<Self>;

    #[doc(hidden)]
    fn id(self) -> &'static str;

    #[doc(hidden)]
    fn defs() -> Result<Vec<CommandDef>, CommandDefError>;

    /// The commands that have no default binding on a platform, as `(id, platform)`.
    #[doc(hidden)]
    fn no_default_on() -> Vec<(&'static str, Platform)>;

    /// The commands a focused component takes as an `Intent::Edit`, as `(id, edit)`: the `edit` option of the
    /// command's attribute.
    #[doc(hidden)]
    fn edits() -> Vec<(&'static str, EditCommand)>;

    /// The momentary commands whose held key makes a scope's keys work, as `(id, scope)`: the `holds` option of the
    /// command's attribute.
    #[doc(hidden)]
    fn holds() -> Vec<(&'static str, CommandScope)>;

    /// The defaults of one platform, as `(id, platform, binding)`: on that platform they replace the command's other
    /// defaults.
    #[doc(hidden)]
    fn platform_defaults() -> Result<Vec<(&'static str, Platform, Binding)>, CommandDefError>;
}

/// A command a surface or a key fired, as the instance or the app takes it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Fired {
    /// The command.
    pub command: CommandRef,
    /// The scope instance the command was routed to; `None` for app-scope commands.
    pub target: Option<Id>,
    /// Where it came from.
    pub source: FireSource,
    /// The key phase that fired it.
    pub phase: FirePhase,
    /// Tools of one group share the chord: the app picks the next one.
    pub cycle: bool,
    /// The chord pressed was a bound chord of the command with Alt added, and the command opted in.
    pub alt_variant: bool,
    /// A hold binding of the key (`Hold L`) fired it, whatever ended the key's wait: its deadline, its release, another
    /// key or a modifier change. The release of a momentary or tool command carries what its press did. `false` for the
    /// key's other bindings, a tap that settles a wait among them, and for the other sources.
    pub from_hold: bool,
    /// The input time, in seconds of egui's input clock, of the event that fired it: for a key, when its press or
    /// release arrived, also when the runtime held the event back to a later frame; the pass time for the other
    /// sources. A key's hold is the time between its press and its release, however late a frame runs them.
    pub time: f64,
    /// The modifiers the firing input carried: a key's chord, a component's activation, the frame's held modifiers for
    /// an injected activation. Automation and the palette carry none.
    pub mods: craft_keymap::Mods,
    /// For a key, the place of its event among the pass's events, which the editor inputs of the pass share, so an
    /// editor runs the command between the inputs typed before and after it (`Cx::editor_steps`). `None` for the other
    /// sources and for a key whose hold settles by its deadline or a modifier change, or whose window lost focus.
    pub place: Option<usize>,
    /// The clipboard's content, for a paste the platform delivered with its event (the clipboard event that stands for
    /// the paste chord) when no focused component lists Paste: the command that event fires carries it, so the app
    /// pastes what the event held in the pass it runs the command. `None` for every other command, and for a paste
    /// whose content the app reads from the clipboard itself.
    pub pasted: Option<ClipContent>,
    /// The screen point supplied when requesting this paste, if any.
    pub paste_at: Option<egui::Pos2>,
}

impl Fired {
    /// `command` fired from `source` in `phase` at the input time `time`, for the app scope (no target), without a group
    /// cycle, the Alt variant, a hold binding or paste content.
    pub fn new(command: CommandRef, source: FireSource, phase: FirePhase, time: f64) -> Fired {
        Fired {
            command,
            target: None,
            source,
            phase,
            cycle: false,
            alt_variant: false,
            from_hold: false,
            time,
            mods: craft_keymap::Mods::NONE,
            place: None,
            pasted: None,
            paste_at: None,
        }
    }

    /// The command with `mods` as the modifiers its firing input carried.
    pub fn mods(self, mods: craft_keymap::Mods) -> Fired {
        Fired { mods, ..self }
    }
}

/// Where a fired command came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum FireSource {
    /// A shortcut.
    Key,
    /// A menu row.
    Menu,
    /// The command palette.
    Palette,
    /// A component the pointer or the keyboard activated.
    Pointer,
    /// An automation script.
    Automation,
    /// An AccessKit action on a part of a component.
    Access,
    /// A keytip badge, sequence or digit.
    Keytip,
}

/// The phase of the key press that fired a command.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirePhase {
    /// The press.
    Press,
    /// A repeat of a held key allowed by the receiving viewport's command repeat policy.
    Repeat,
    /// The release of a momentary command's or a tool's key: a momentary command ends here, and a spring-loaded tool
    /// gives back the previous one.
    Release,
}

/// What the app or an instance says about a command this frame.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct CommandState {
    flags: CommandFlags,
    title: Option<Arc<str>>,
    icon: Option<Cow<'static, str>>,
    hint: Option<Arc<str>>,
    hint_alone: bool,
    marked: bool,
}

impl CommandState {
    /// An enabled, unchecked-less state with the command's own label.
    pub fn new() -> Self {
        CommandState::default()
    }

    /// Whether the command can fire.
    #[must_use]
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.flags.enabled = enabled;
        self
    }

    /// The checked state of a toggle or radio command.
    #[must_use]
    pub fn checked(mut self, checked: bool) -> Self {
        self.flags.checked = Some(checked);
        self
    }

    /// Whether the command's content has something to show, such as comments on a panel. A rail marks the command's
    /// button while the command is not checked (the panel is closed); the marker's description is the command's `hint`.
    #[must_use]
    pub fn marked(mut self, marked: bool) -> Self {
        self.marked = marked;
        self
    }

    /// A label for this frame in place of the command's own, such as "Undo Move".
    #[must_use]
    pub fn title(mut self, title: impl Into<Arc<str>>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// An icon for this frame in place of the command's own, by catalogue name or registered app set name.
    #[must_use]
    pub fn icon(mut self, icon: impl Into<Cow<'static, str>>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// The accessible description and second tooltip line.
    #[must_use]
    pub fn hint(mut self, hint: impl Into<Arc<str>>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Opt-in: on a control whose label shows whole and that has no tooltip of its own, the hint is the whole tooltip,
    /// with the chord after it, in place of the label and chord over the hint (the default).
    #[must_use]
    pub fn hint_alone(mut self, alone: bool) -> Self {
        self.hint_alone = alone;
        self
    }

    /// Whether the command can fire, as [`enabled`](Self::enabled) set it.
    pub fn is_enabled(&self) -> bool {
        self.flags.enabled
    }

    /// The checked state [`checked`](Self::checked) set; `None` for a command that is not a toggle or radio.
    pub fn is_checked(&self) -> Option<bool> {
        self.flags.checked
    }

    pub(crate) fn is_marked(&self) -> bool {
        self.marked
    }

    pub(crate) fn flags(&self) -> CommandFlags {
        self.flags
    }

    /// The title that replaces the command's label while the state is in force ("Undo Typing"), if any.
    pub fn title_ref(&self) -> Option<&Arc<str>> {
        self.title.as_ref()
    }

    pub(crate) fn icon_ref(&self) -> Option<&Cow<'static, str>> {
        self.icon.as_ref()
    }

    pub(crate) fn hint_ref(&self) -> Option<&Arc<str>> {
        self.hint.as_ref()
    }

    pub(crate) fn is_hint_alone(&self) -> bool {
        self.hint_alone
    }
}

/// A command as a surface shows and fires it.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct ResolvedCommand {
    /// The state's title, else the command's label in the host's language (the label is the English key), else its id.
    pub label: Arc<str>,
    /// The command's catalogue label (the registry's), whatever title the state sets; `None` for a command the
    /// registry does not define.
    pub catalog_label: Option<Arc<str>>,
    /// The icon name: the state's icon, else the command's own.
    pub icon: Option<Cow<'static, str>>,
    /// The chord surfaces show: the first single-press binding that runs the command ([`chord`]).
    pub chord: Option<Chord>,
    /// `chord` as the platform writes it, from the table the keymap builds with its bindings.
    pub chord_text: Option<Arc<str>>,
    /// The state ANDed with the gate, the modal rule and the instance's liveness.
    pub enabled: bool,
    /// The checked state of a toggle or radio command.
    pub checked: Option<bool>,
    /// The command's content has something to show; the marker's description is `hint`.
    pub marked: bool,
    /// The accessible description and second tooltip line.
    pub hint: Option<Arc<str>>,
    /// The hint is the whole tooltip of a control whose label shows whole ([`CommandState::hint_alone`]).
    pub hint_alone: bool,
    /// What the command is.
    pub kind: CommandKind,
    /// The command is an edit a focused component takes as its own (it has an `EditCommand` link): a control bound to
    /// it keeps the focus where it is on a press, so the edit reaches the focused component.
    pub edit: bool,
    /// Shared by every fact that shows this resolution, so a settled view's facts copy no command.
    pub(crate) command: Arc<CommandRef>,
    /// Something besides the command's own state refuses it: the gate, the modal rule, the instance's liveness or a
    /// focused component whose edit does nothing now. A key whose app-scope command its state alone disables is
    /// declined (`FrameOutput::declined`); a refused one is not.
    pub(crate) refused: bool,
    /// A modal layer or the app's modal gate alone refuses the command. Under
    /// [`ModalBackdrop::Clear`](crate::style::ModalBackdrop::Clear) the control keeps its look; it still does not fire.
    pub(crate) behind_modal: bool,
    #[doc(hidden)]
    pub instance: Option<Id>,
}

impl ResolvedCommand {
    /// Whether a control bound to the command shows enabled under the app's `backdrop`: its enabled state, or, under
    /// [`ModalBackdrop::Clear`](crate::style::ModalBackdrop::Clear), the state before the modal rule or a modal gate
    /// refuses it. Whether the command fires is `enabled`.
    pub fn shows_enabled(&self, backdrop: crate::style::ModalBackdrop) -> bool {
        self.enabled || (self.behind_modal && backdrop == crate::style::ModalBackdrop::Clear)
    }
}

/// What the app's gate allows a command to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum GateDecision {
    /// The command follows its ordinary state and routing rules.
    Allow,
    /// The command resolves disabled and does not fire.
    Block,
    /// The command does not fire while a modal surface has input. Under a clear backdrop its control keeps its look.
    Modal,
}

/// The app's one gate over commands: a dialog is open, a workspace is not ready, a recorder has the keys or an
/// operation is pending. A command the gate refuses does not fire.
///
/// The gate is a `fn` of its props, as a memoized view's `show` is: the props hold everything the gate reads, so the
/// runtime asks it once per command while the props' key stays the same, and again only when it changes.
#[derive(Clone)]
pub struct CommandGate {
    key: u128,
    decide: Arc<dyn Fn(&CommandRef) -> GateDecision + Send + Sync>,
}

impl CommandGate {
    /// A gate that lets through the commands `allows` accepts under `props`.
    pub fn new<P: MemoProps + Send + Sync + 'static>(props: P, allows: fn(&P, &CommandRef) -> bool) -> Self {
        Self::with_rule(props, allows, |allowed| if allowed { GateDecision::Allow } else { GateDecision::Block })
    }

    /// A gate that can distinguish modal input blocking from commands that should also appear disabled.
    pub fn with_decision<P: MemoProps + Send + Sync + 'static>(props: P, decide: fn(&P, &CommandRef) -> GateDecision) -> Self {
        Self::with_rule(props, decide, |decision| decision)
    }

    fn with_rule<P, R>(props: P, rule: fn(&P, &CommandRef) -> R, decision: fn(R) -> GateDecision) -> Self
    where
        P: MemoProps + Send + Sync + 'static,
        R: 'static,
    {
        let mut key = MemoKey::new();
        key.feed_hash(&std::any::TypeId::of::<(P, R)>());
        key.write(&(rule as usize).to_le_bytes());
        props.key(&mut key);
        CommandGate { key: key.finish(), decide: Arc::new(move |command| decision(rule(&props, command))) }
    }

    /// The key of the gate's props and `fn`: equal keys give equal answers.
    pub(crate) fn key(&self) -> u128 {
        self.key
    }

    pub(crate) fn decision(&self, command: &CommandRef) -> GateDecision {
        (self.decide)(command)
    }
}

/// The app-scope command states an app holds, in a [`Tracked`] it hands to [`CommandInput::states`] every frame. The
/// runtime reads them again only when the revision moves.
#[derive(Clone, Default, PlainData)]
pub struct CommandStates {
    #[plain_data(assume = "command refs and states are plain values; the list is copied on write")]
    states: Arc<Vec<(CommandRef, CommandState)>>,
    /// The positions in `states` of each command id's entries, so a lookup compares only the entries with its id.
    #[plain_data(assume = "ids and positions are plain values; the map is copied on write")]
    by_id: Arc<HashMap<String, Vec<usize>>>,
}

impl CommandStates {
    /// No states.
    pub fn new() -> Self {
        CommandStates::default()
    }

    /// Gives `command` `state`, in place of the state it had.
    pub fn set(&mut self, command: impl Into<CommandRef>, state: CommandState) {
        let command = command.into();
        match self.position(&command) {
            Some(at) => {
                if let Some((_, held)) = Arc::make_mut(&mut self.states).get_mut(at) {
                    *held = state;
                }
            }
            None => {
                let states = Arc::make_mut(&mut self.states);
                Arc::make_mut(&mut self.by_id).entry(command.id.clone()).or_default().push(states.len());
                states.push((command, state));
            }
        }
    }

    /// Removes the state of `command`, which then resolves with its own label, enabled.
    pub fn remove(&mut self, command: &CommandRef) -> Option<CommandState> {
        let at = self.position(command)?;
        let by_id = Arc::make_mut(&mut self.by_id);
        by_id.retain(|_, positions| {
            positions.retain(|&p| p != at);
            for p in positions.iter_mut().filter(|p| **p > at) {
                *p -= 1;
            }
            !positions.is_empty()
        });
        Some(Arc::make_mut(&mut self.states).remove(at).1)
    }

    /// The state of `command`.
    pub fn get(&self, command: &CommandRef) -> Option<&CommandState> {
        self.states.get(self.position(command)?).map(|(_, state)| state)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = &(CommandRef, CommandState)> {
        self.states.iter()
    }

    /// Where `command`'s entry is in `states`: among the entries with its id, the one equal to it.
    fn position(&self, command: &CommandRef) -> Option<usize> {
        self.by_id.get(command.id.as_str())?.iter().copied().find(|&at| {
            #[cfg(feature = "testing")]
            STATE_COMPARISONS.with(|n| n.set(n.get() + 1));
            self.states.get(at).is_some_and(|(held, _)| held == command)
        })
    }
}

impl PartialEq for CommandStates {
    fn eq(&self, other: &CommandStates) -> bool {
        self.states == other.states
    }
}

impl fmt::Debug for CommandStates {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CommandStates").field("states", &self.states).finish()
    }
}

#[cfg(feature = "testing")]
thread_local! {
    static STATE_COMPARISONS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// How many held commands this thread's [`CommandStates`] lookups have compared with the command looked up.
#[cfg(feature = "testing")]
#[doc(hidden)]
pub fn command_state_comparisons() -> u64 {
    STATE_COMPARISONS.with(std::cell::Cell::get)
}

/// App-scope command state for this frame, set from app state before the pass.
#[derive(Clone, Default)]
#[non_exhaustive]
pub struct CommandInput {
    pub(crate) states: Option<(Revision, CommandStates)>,
    pub(crate) overrides: Option<Arc<Overrides>>,
    pub(crate) gate: Option<CommandGate>,
    pub(crate) catalog: Option<AppCatalog>,
    pub(crate) holds: Option<f64>,
    pub(crate) shortcut_repeats: Option<(ViewportId, Arc<[String]>)>,
    pub(crate) paste_reads_clipboard: bool,
    pub(crate) played: Option<PlayedKeys>,
}

/// The keys an app plays as its own input this frame, such as an instrument played from the computer keyboard: a bare
/// press (no Cmd, Ctrl, Alt or Shift) or repeat the predicate takes fires no shortcut, so it stays in
/// [`keys::unclaimed_events`](crate::runtime::keys::unclaimed_events) for the app to play. Chords with a modifier, and
/// keys the predicate does not take, run their commands as before. The predicate gets the key the layout typed and,
/// when the platform reports one, the key at the same position on a US keyboard (egui's `physical_key`; none for a key
/// sent by name).
#[derive(Clone)]
pub struct PlayedKeys(Arc<dyn Fn(egui::Key, Option<egui::Key>) -> bool + Send + Sync>);

impl PlayedKeys {
    /// The keys `plays` takes, given the typed key and the physical key.
    pub fn new(plays: impl Fn(egui::Key, Option<egui::Key>) -> bool + Send + Sync + 'static) -> Self {
        PlayedKeys(Arc::new(plays))
    }

    /// Whether the app plays the key that typed `typed` at the position `physical`.
    pub fn plays(&self, typed: egui::Key, physical: Option<egui::Key>) -> bool {
        (self.0)(typed, physical)
    }
}

impl fmt::Debug for PlayedKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PlayedKeys")
    }
}

impl CommandInput {
    /// No state, no overrides and no gate.
    pub fn new() -> Self {
        CommandInput::default()
    }

    /// The app-scope command states the app holds. The runtime keeps the revision and reads the states again only
    /// when it moves.
    #[must_use]
    pub fn states(mut self, states: &Tracked<CommandStates>) -> Self {
        self.states = Some((states.revision(), (**states).clone()));
        self
    }

    /// The user's binding overrides; the keymap is rebuilt when the `Arc` changes.
    #[must_use]
    pub fn overrides(mut self, overrides: Arc<Overrides>) -> Self {
        self.overrides = Some(overrides);
        self
    }

    /// Turns hold bindings on with the app's hold delay in seconds, `Some(delay)`; `None`, the default, turns them off.
    /// The keymap is rebuilt when this changes.
    #[must_use]
    pub fn holds(mut self, delay: Option<f64>) -> Self {
        self.holds = delay;
        self
    }

    /// Overrides the root shortcut-repeat setting for one viewport for the coming frame.
    ///
    /// A non-empty list enables repeats of the winning command when its id is listed, even when
    /// the root setting is off. An empty list disables repeats in that viewport. A viewport with
    /// no override uses the root setting. Calling this method again replaces the prior viewport
    /// and list on this input.
    #[must_use]
    pub fn shortcut_repeats(mut self, viewport: ViewportId, command_ids: Arc<[String]>) -> Self {
        self.shortcut_repeats = Some((viewport, command_ids));
        self
    }

    /// The frame's app catalog; the keymap is rebuilt when the platform, the overrides or the catalog's generation change.
    #[must_use]
    pub fn catalog(mut self, catalog: AppCatalog) -> Self {
        self.catalog = Some(catalog);
        self
    }

    /// The one gate over commands. The runtime asks it once per command while the gate's props keep their key, whichever
    /// components, passes and frames resolve the command.
    #[must_use]
    pub fn gate(mut self, gate: CommandGate) -> Self {
        self.gate = Some(gate);
        self
    }

    /// Whether [`EditCommands::Paste`] (and any app command marked with [`AppCatalog::paste_reads_clipboard`]), fired
    /// at the app by a menu row, a toolbar button or the palette, first asks the platform for the clipboard and reaches
    /// the app with the clipboard's content, as ⌘V does. Off (the default), it reaches the app at once with no content
    /// and the app reads its clipboard itself. The platform is asked in the pass that fires the command, unless another
    /// request waits in the same viewport or input there is held for a later frame: then it is asked later, in queue
    /// order.
    #[must_use]
    pub fn paste_reads_clipboard(mut self, on: bool) -> Self {
        self.paste_reads_clipboard = on;
        self
    }

    /// The keys the app plays as its own input this frame ([`PlayedKeys`]): their bare presses fire no shortcut. Hand
    /// it each frame the app plays them; a frame without it plays none.
    #[must_use]
    pub fn played_keys(mut self, keys: PlayedKeys) -> Self {
        self.played = Some(keys);
        self
    }
}

/// The chain of container instances that receive scoped commands, innermost last. A private inherited field of
/// the env.
#[doc(hidden)]
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct CommandChain(Arc<[(CommandScope, Id)]>);

crate::stays!(CommandChain, CommandState, CommandRef, CommandScope);

impl CommandChain {
    pub(crate) fn pushed(&self, scope: CommandScope, id: Id) -> Self {
        CommandChain(self.0.iter().copied().chain([(scope, id)]).collect())
    }

    /// The innermost instance of `scope`.
    #[doc(hidden)]
    pub fn innermost(&self, scope: &str) -> Option<Id> {
        self.0.iter().rev().find(|(s, _)| s.name() == scope).map(|(_, id)| *id)
    }

    /// The innermost instance of any scope.
    pub(crate) fn innermost_any(&self) -> Option<Id> {
        self.0.last().map(|(_, id)| *id)
    }

    /// The innermost instance whose scope name `is`.
    pub(crate) fn innermost_where(&self, mut is: impl FnMut(&str) -> bool) -> Option<Id> {
        self.0.iter().rev().find(|(s, _)| is(s.name())).map(|(_, id)| *id)
    }

    pub(crate) fn ids(&self) -> impl Iterator<Item = Id> + '_ {
        self.0.iter().map(|(_, id)| *id)
    }
}

/// How the contexts reach the board. Sealed: only the pipeline's contexts implement it.
#[doc(hidden)]
pub trait CommandAccess: crate::runtime::memory::sealed::Sealed {
    /// The egui context.
    fn command_ctx(&self) -> &Context;
    /// The instances above this context.
    fn command_chain(&self) -> &CommandChain;
    /// The component this context belongs to, when it has an id of its own.
    fn command_owner(&self) -> Option<Id>;
}

/// The chapter-11 context trait that `Cx`, `BodyCx` and `ItemCx` implement. "This instance" is the innermost
/// container at or above the context whose `ContainerProps.command_scope` is the command's scope.
pub trait Commands: CommandAccess {
    /// The one clipboard path.
    fn clipboard(&self) -> ClipboardHandle {
        ClipboardHandle::new(self.command_ctx(), self.command_owner())
    }

    /// This frame's state of a scoped command, for this instance. Publishing an app-scope command here is a
    /// debug assertion.
    fn publish(&mut self, command: impl Into<CommandRef>, state: CommandState) {
        board::publish(self.command_ctx(), self.command_chain(), &command.into(), state);
    }

    /// The next command of set `S` routed to this instance this pass; each is taken once, so a discard pass does
    /// not repeat it.
    fn take_command<S: CommandSet>(&mut self) -> Option<(S, Fired)> {
        let chain = self.command_chain();
        let ctx = self.command_ctx();
        if S::SCOPE != CommandScope::APP {
            return board::take(ctx, board::innermost(ctx, chain, S::SCOPE.name()), false, S::from_ref);
        }
        // An app-scope command an instance declares (`ModalRule::Declared`) is delivered to that instance, the
        // innermost one around the context that published it. The rest go to the app instance.
        chain
            .innermost_any()
            .and_then(|declaring| board::take(ctx, Some(declaring), false, S::from_ref))
            .or_else(|| board::take(ctx, board::innermost(ctx, chain, S::SCOPE.name()), true, S::from_ref))
    }

    /// Declares Undo and Redo on the innermost instance around this context, enabled as `can_undo` and `can_redo`
    /// say, and takes the next of them fired at it this pass. A body with its own history calls it in a `while let`
    /// loop and steps that history: inside a modal layer Undo and Redo reach the instance that declares them, after a
    /// focused text field that has a step of its own to take (11.3).
    fn take_step(&mut self, can_undo: bool, can_redo: bool) -> Option<Step> {
        fn step(command: &CommandRef) -> Option<Step> {
            match EditCommands::from_ref(command)? {
                EditCommands::Undo => Some(Step::Undo),
                EditCommands::Redo => Some(Step::Redo),
                _ => None,
            }
        }
        self.publish(EditCommands::Undo, CommandState::new().enabled(can_undo));
        self.publish(EditCommands::Redo, CommandState::new().enabled(can_redo));
        let (ctx, chain) = (self.command_ctx(), self.command_chain());
        chain
            .innermost_any()
            .and_then(|declaring| board::take(ctx, Some(declaring), false, step))
            .or_else(|| board::take(ctx, board::innermost(ctx, chain, CommandScope::APP.name()), true, step))
            .map(|(step, _)| step)
    }

    /// `command` as this context shows it: the label, icon and chord with the scoped bindings of the scopes above
    /// the context, and the enabled state of its instance. `None` when the command is scoped and no instance of its
    /// scope is above the context.
    fn resolve_command(&self, command: impl Into<CommandRef>) -> Option<Arc<ResolvedCommand>> {
        board::resolve_scoped(self.command_ctx(), self.command_chain(), &command.into())
    }
}

/// Fires `command` from a surface that has no component of its own: a menu, the palette or automation. Scoped
/// commands go to the window that has the keys (the running viewport when it is that window; a native menu's click
/// runs from the root's pass, whichever window the user works in): the live instance that contains its key focus, else
/// the canvas that holds a momentary tool open (the app has one such canvas, and it can be in any viewport: a dialog in
/// its own window reaches the canvas it holds open), else the one that contained the focus of that window most
/// recently, else the first live one of that window. Only when none of these is an instance of the scope does the
/// command go to one in another viewport: the one around that viewport's focus first, and when no focus chain holds an
/// instance, the first live instance of any viewport. A command that an instance inside the top modal layer declares
/// (`ModalRule::Declared`) goes to that instance in place of all of these, in whichever viewport it is: the instance
/// that answers for the command receives it. Returns whether the command was queued: a disabled command, or a scoped
/// command with no live instance, is not.
pub fn fire(ctx: &Context, command: impl Into<CommandRef>, source: FireSource) -> bool {
    if !crate::runtime::measure::effect(ctx, "commands::fire") {
        return false;
    }
    board::fire_from(ctx, &command.into(), source)
}

/// Requests the platform clipboard for `command` (for example an app paste variant such as keep-text-only or
/// merge-formatting, or a fallback when the system clipboard cannot be opened); a clipboard delivery in this viewport
/// then fires `command` with its [`Fired::pasted`] content and `source`. Accepted requests are delivered in queue
/// order: only the first in line has asked the platform, a clipboard delivery fires that one, and the next then asks for
/// itself. A request with no answer in four seconds is dropped, and the next one asks for itself. Input that cancels a
/// read (a key or pointer press, Copy, Cut, an IME commit or lost focus) after the platform was asked drops every
/// request still waiting, except a first one whose paste arrived ahead of that input; it also drops requests not yet sent
/// because input is held for a later frame. Returns `false` when the command cannot run in the current scope or is
/// disabled.
///
/// A paste event does not say which read it answers, so limits remain. V pressed while Ctrl (Cmd) is already held, or a
/// bare Paste key, reaches egui only as the paste itself, which goes to the waiting request. A browser answers no
/// `RequestPaste`, so there the user's next paste within four seconds goes to it. A request for another viewport counts
/// as sent when the requesting pass ends, so input that viewport had not yet read can cancel it, and the answer then
/// pastes as an ordinary paste. A `Copy` or `Cut` the app itself requested earlier in the same pass can cancel it too.
pub fn request_paste(ctx: &Context, command: impl Into<CommandRef>, source: FireSource) -> bool {
    if !crate::runtime::measure::effect(ctx, "commands::request_paste") {
        return false;
    }
    board::request_paste(ctx, &command.into(), source)
}

/// Requests a paste at a screen point; the delivered command carries the point with its content. A clipboard
/// delivery in this viewport completes the request, which waits in line and is dropped as [`request_paste`]'s are. A new
/// point replaces one still waiting there; one that has asked the platform keeps its answer, and the new one asks next.
pub fn request_paste_at(ctx: &Context, at: egui::Pos2) {
    if crate::runtime::measure::effect(ctx, "commands::request_paste_at") {
        board::request_paste_at(ctx, at);
    }
}

/// `command` as a surface with no component of its own shows it: the label, icon, chord, enabled and checked state
/// and hint, against the instance that [`fire`] would deliver it to. A scoped command with no live instance
/// resolves disabled.
pub fn resolve(ctx: &Context, command: impl Into<CommandRef>) -> Arc<ResolvedCommand> {
    board::resolve_global(ctx, &command.into())
}

/// A resolver for the commands as the context of `ui` shows them, as [`Commands::resolve_command`] does for a
/// component's context: the label, icon, chord and state with the scoped bindings of the scopes above `ui`, `None`
/// for a scoped command with no instance above. For a memoized view, which has no component context to ask; the
/// answer is a tracked read of the command's state.
pub fn resolver_in(ui: &egui::Ui) -> impl Fn(CommandRef) -> Option<Arc<ResolvedCommand>> + 'static {
    let ctx = ui.ctx().clone();
    let chain = crate::runtime::env::Env::of(ui).view().command_chain().clone();
    move |command| board::resolve_scoped(&ctx, &chain, &command)
}

/// The keys `command` has in the runtime's keymap: its defaults under the user's overrides (`CommandInput`), on the
/// window's platform, double presses included. Empty before the first frame.
pub fn bindings(ctx: &Context, command: &CommandRef) -> Vec<Binding> {
    board::bindings(ctx, command)
}

/// The chord a surface shows for `command`: its first single-press binding in the runtime's keymap that runs it
/// where the binding applies, so a binding another command wins (a nearer scope, else catalog order) is never shown.
/// [`ResolvedCommand::chord`] is the same. `None` before the first frame.
pub fn chord(ctx: &Context, command: &CommandRef) -> Option<Chord> {
    board::chord(ctx, command)
}

/// The command a key `chord` belongs to for a surface that takes it whatever has focus, such as a system menu item:
/// the command a press runs with no panel focused, else one that binds it in a panel or context scope. `None` before
/// the first frame.
pub fn holder(ctx: &Context, chord: &Chord) -> Option<CommandRef> {
    board::holder(ctx, chord)
}

/// The commands shown at `rect` in `layer`, as a pass registered them: one bound component's command, or every command
/// a container holds. A container's commands share one fact, so a menu title that holds its menu's hundred commands
/// registers once per pass and a replay of the menu bar makes one registration per title, not one per command
/// (photocraft#15493).
#[derive(Clone, Debug, PartialEq)]
struct ShownFact {
    commands: ShownCommands,
    layer: LayerKey,
    rect: egui::Rect,
    label: Label,
    /// The clip a bound component must lie wholly inside.
    /// A holder retains its existing unconditional registration.
    clip: Option<crate::runtime::Clip>,
}

/// What a [`ShownFact`] shows: a bound component's command, or the commands a container holds.
#[derive(Clone, Debug, PartialEq)]
enum ShownCommands {
    Bound(Arc<CommandRef>),
    Held(Arc<[CommandRef]>),
}

impl ShownFact {
    /// Whether this registration is shown at its current place.
    fn is_shown(&self) -> bool {
        self.clip.is_none_or(|clip| clip.rect().contains_rect(self.rect))
    }

    /// Keep the visibility condition in the journal even when the
    /// component is clipped. A replay evaluates it at the new place.
    fn register(self, ctx: &Context) {
        crate::runtime::replay::journal(
            ctx,
            || self.clone(),
            |ctx, fact| {
                if fact.is_shown() {
                    Facts::register_unjournaled(ctx, fact.clone());
                }
            },
        );

        if self.is_shown() {
            Facts::register_unjournaled(ctx, self);
        }
    }

    /// Whether the fact shows `command`.
    fn shows(&self, command: &CommandRef) -> bool {
        match &self.commands {
            ShownCommands::Bound(bound) => **bound == *command,
            ShownCommands::Held(held) => held.contains(command),
        }
    }
}

/// A replay moves the rect and its clipping condition.
impl Shift for ShownFact {
    fn shifted(&self, by: &RecordShift) -> Self {
        ShownFact { rect: self.rect.shifted(by), clip: self.clip.shifted(by), ..self.clone() }
    }

    fn snapped(&self, to: &Self, within: f32) -> Self {
        ShownFact { rect: self.rect.snapped(&to.rect, within), clip: self.clip.snapped(&to.clip, within), ..self.clone() }
    }
}

/// Registers `commands` as shown for the next pass of the running viewport.
fn register_shown(ctx: &Context, layer: LayerKey, rect: egui::Rect, label: Label, commands: ShownCommands, clip: Option<crate::runtime::Clip>) {
    ShownFact { commands, layer, rect, label, clip }.register(ctx);
}

/// Records that a container at `rect` holds `commands`, for this pass and viewport. Not [`CommandInput::holds`], which
/// turns hold bindings on.
pub fn holds(ctx: &Context, layer: LayerKey, rect: egui::Rect, commands: &Arc<[CommandRef]>, label: Label) {
    if !commands.is_empty() {
        register_shown(ctx, layer, rect, label, ShownCommands::Held(Arc::clone(commands)), None);
    }
}

/// Records, for [`shown`], a control that shows a command it is not bound to, at `rect` in `ui`'s layer: the button of
/// a tool group, which wears the tool it shows. `behind` are the commands its popup holds, reported as a holder's.
/// Neither is reported while `ui`'s clip cuts the control off.
pub fn shows_group(ui: &egui::Ui, rect: egui::Rect, label: Label, face: &Arc<CommandRef>, behind: &Arc<[CommandRef]>) {
    let (ctx, layer, clip) = (ui.ctx(), ui.layer_id(), crate::runtime::Clip::new(ui.clip_rect()));
    if !behind.is_empty() {
        register_shown(ctx, layer, rect, label.clone(), ShownCommands::Held(Arc::clone(behind)), Some(clip));
    }
    register_shown(ctx, layer, rect, label, ShownCommands::Bound(Arc::clone(face)), Some(clip));
}

/// Records a bound component and the clip it must lie wholly inside.
/// A replay reevaluates that condition before registering the command
/// as shown for the pass and viewport.
pub(crate) fn note_shown(ctx: &Context, layer: LayerKey, rect: egui::Rect, label: Label, command: &Arc<CommandRef>, clip: egui::Rect) {
    register_shown(ctx, layer, rect, label, ShownCommands::Bound(Arc::clone(command)), Some(crate::runtime::Clip::new(clip)));
}

/// How many shown-command registrations the running viewport's last pass made: one per bound component and one per
/// container, whatever it holds.
#[cfg(feature = "testing")]
#[doc(hidden)]
pub fn shown_registrations(ctx: &Context) -> usize {
    Facts::<ShownFact>::with_last_pass(ctx, <[ShownFact]>::len)
}

/// The commands the bound components of the running viewport's last pass showed, in registration order: the values
/// the facts hold, so two passes that copied no command give the same allocations.
#[cfg(feature = "testing")]
#[doc(hidden)]
pub fn shown_commands(ctx: &Context) -> Vec<Arc<CommandRef>> {
    Facts::<ShownFact>::with_last_pass(ctx, |facts| {
        facts
            .iter()
            .filter_map(|fact| match &fact.commands {
                ShownCommands::Bound(command) => Some(Arc::clone(command)),
                ShownCommands::Held(_) => None,
            })
            .collect()
    })
}

/// Where `command` was shown in the last pass: a bound component's clipped rect or a holder's rect. `None` unless it
/// was wholly in view and not under another window.
pub fn shown(ctx: &Context, command: &CommandRef) -> Option<Shown> {
    shown_all(ctx, command).into_iter().next()
}

/// Every place [`shown`] can answer with, in registration order: a menu command that a panel's button runs too is shown
/// by the button and held by its menu's title.
pub fn shown_all(ctx: &Context, command: &CommandRef) -> Vec<Shown> {
    let viewport = pass::current_viewport(ctx);
    let top_cover = overlay::top_modal_in(ctx, viewport).and_then(|top| top.cover);
    // A fact inside the canvas a stack of modals keeps open is under none of their covers; elsewhere only the top
    // modal's cover is left out.
    let clear = crate::runtime::sampler::clear_covers(ctx, viewport);
    let scrims = |rect: egui::Rect| -> Vec<areas::LayerKey> {
        let mut scrims: Vec<areas::LayerKey> = top_cover.into_iter().collect();
        if let Some((_, covers)) = clear.as_ref().filter(|(canvas, _)| canvas.contains_rect(rect)) {
            scrims.extend(covers.iter().copied());
        }
        scrims
    };
    // The rects over a fact are read outside the facts' record, which `with_last_pass` holds.
    let showing: Vec<ShownFact> = Facts::<ShownFact>::with_last_pass(ctx, |facts| facts.iter().filter(|fact| fact.shows(command)).cloned().collect());
    showing
        .into_iter()
        .filter(|fact| !areas::rects_over(ctx, fact.layer, &scrims(fact.rect)).iter().any(|over| over.intersects(fact.rect)))
        .map(|fact| Shown { rect: fact.rect, viewport, label: fact.label, holder: matches!(fact.commands, ShownCommands::Held(_)) })
        .collect()
}

/// Where a command was shown, from [`shown`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Shown {
    /// The rect it was shown in.
    pub rect: egui::Rect,
    /// The viewport it was shown in.
    pub viewport: ViewportId,
    /// The label it was shown with.
    pub label: crate::runtime::env::Label,
    /// Whether the rect is a holder's rather than a bound component's.
    pub holder: bool,
}

/// `command` as [`resolve`] shows it, from the window under the modal layer whose body is running, as that window is
/// once the layer closes: for a surface that closes before its command runs (the command palette), whose own layer
/// does not block the command. Outside a modal layer it is [`resolve`].
#[doc(hidden)]
pub fn resolve_beneath(ctx: &Context, command: impl Into<CommandRef>) -> Arc<ResolvedCommand> {
    match crate::runtime::overlay::modal_drawing(ctx) {
        Some(layer) => board::resolve_beneath(ctx, layer, &command.into()),
        None => resolve(ctx, command),
    }
}

/// Fires `command` as [`fire`] does, from the window under the modal layer whose body is running, as
/// [`resolve_beneath`] judges it, for a surface that closes that layer with the pick. Focus returns from the layer
/// first, so the command reaches the stop focus returns to, as a menu pick's does.
#[doc(hidden)]
pub fn fire_beneath(ctx: &Context, command: impl Into<CommandRef>, source: FireSource) -> bool {
    if !crate::runtime::measure::effect(ctx, "commands::fire") {
        return false;
    }
    match crate::runtime::overlay::modal_drawing(ctx) {
        Some(layer) => {
            crate::runtime::focus::return_from_pick(ctx, crate::runtime::focus::PickedIn::Layer(layer));
            board::fire_beneath(ctx, layer, &command.into(), source)
        }
        None => board::fire_from(ctx, &command.into(), source),
    }
}

/// `command` as [`resolve`] shows it, from the window as it is once the focused component has given up the key focus
/// (`focus::release_keyboard_now`): the edit commands that component takes, and the instances around it that declare an
/// edit command, do not decide whether the command is enabled; an edit command is the app's.
/// For a surface that opens no layer and fires its command in the pass that gives up the focus (the command palette's
/// docked face).
#[doc(hidden)]
pub fn resolve_windowed(ctx: &Context, command: impl Into<CommandRef>) -> Arc<ResolvedCommand> {
    board::resolve_windowed(ctx, &command.into())
}

/// Fires `command` as [`fire`] does, judged as [`resolve_windowed`] shows it. The caller gives up the key focus first
/// (`focus::release_keyboard_now`), so an edit command is offered to no component and no declaring instance, and reaches
/// the window.
#[doc(hidden)]
pub fn fire_windowed(ctx: &Context, command: impl Into<CommandRef>, source: FireSource) -> bool {
    if !crate::runtime::measure::effect(ctx, "commands::fire") {
        return false;
    }
    board::fire_windowed(ctx, &command.into(), source)
}

/// Declares that a modal layer is open in some viewport, so `ModalRule::Blocked` commands do not fire outside it;
/// `root` is the top modal layer of `viewport`, if it has one.
pub(crate) fn modal_root(ctx: &Context, viewport: ViewportId) -> Option<Id> {
    board::modal_root(ctx, viewport)
}

pub(crate) fn set_modal_open(ctx: &Context, open: bool, viewport: ViewportId, root: Option<Id>) {
    board::set_modal_open(ctx, open, viewport, root);
}

/// An undo or redo a text part or editor had nothing to do for goes to the app command of the same id (11.3),
/// with whether a hold binding fired it (`Fired::from_hold`).
pub(crate) fn fall_through(ctx: &Context, command: craft_behavior::EditCommand, place: Option<usize>, from_hold: bool) {
    board::fall_through(ctx, command, place, from_hold);
}
