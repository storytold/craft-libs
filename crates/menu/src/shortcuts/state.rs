//! The dialog's persistent state and every action it takes, as calls on [`EditSession`],
//! [`Recorder`], [`editor::holders`] and [`Profiles`].

use std::collections::{BTreeSet, HashMap, HashSet};

use craft_keymap::editor::{self, ClickRecorded, DOUBLE_PRESS, EditSession, Recorded, Recorder};
use craft_keymap::import::{self, ForeignEntry, ForeignSet, ImportOptions, ImportPlan, ImportReport, Start};
use craft_keymap::profiles::{Builtins, ProfileError, Profiles, set_name};
use craft_keymap::{
    AssignError, Assigned, Binding, BindingError, Chord, CommandRef, Holder, Key, Keymap, Overrides, ParseError, Platform, Policy, Scope, Trigger,
};
use craft_ui::primitives::ChordText;
use craft_ui::runtime::pointer::RecordedClick;

use super::keyboard::KeyboardState;
use super::page::{BindingEdit, ShortcutEdit};
use super::pages::TabSet;
use super::rows::{self, AreaEntry, AreaId, Built, Filter, RowCache, View};
use super::words::{Say, around_chord};
use super::{CellEdit, ClickCells, ConflictMode, HoldSetting, JSON_FORMAT, Layout, Options, Outcome, summary};

/// What the dialog edits this frame.
pub(crate) struct Env<'e> {
    pub keymap: &'e mut Keymap,
    pub sets: Option<(&'e mut Profiles, &'e Builtins<'e>)>,
    pub options: &'e Options,
    pub tabs: Option<&'e mut dyn TabSet>,
    pub text: &'e Say,
    /// The app's Hold Shortcuts setting; `None`: the dialog has no hold parts.
    pub holds: Option<&'e mut HoldSetting>,
    /// The dialog's automation key, which its parts are keyed under (`<key>.search`, `<key>.import`).
    pub key: Option<std::sync::Arc<str>>,
    /// The app's own controls under the set row ([`ShortcutsDialog::under_sets`](super::ShortcutsDialog::under_sets)).
    pub under_sets: Option<&'e mut dyn FnMut(&mut egui::Ui)>,
}

/// `draw` with the closure's lifetime cut to the borrow: `Env` is invariant in its lifetime.
pub(crate) fn shorten_draw<'s, 'a: 's>(draw: &'s mut (dyn FnMut(&mut egui::Ui) + 'a)) -> &'s mut (dyn FnMut(&mut egui::Ui) + 's) {
    draw
}

/// The labels that more than one of the commands has.
pub(crate) fn shared_labels<'a>(labeled: impl IntoIterator<Item = (&'a CommandRef, &'a str)>) -> HashSet<&'a str> {
    let mut first: HashMap<&str, &CommandRef> = HashMap::new();
    let mut shared = HashSet::new();
    for (command, label) in labeled {
        if *first.entry(label).or_insert(command) != command {
            shared.insert(label);
        }
    }
    shared
}

/// Joins the commands' names. A command with the same name twice is named once; two commands of one name are both named.
pub(crate) fn join_names<'a>(named: impl IntoIterator<Item = (&'a CommandRef, String)>) -> String {
    let mut seen = HashSet::new();
    let once = named.into_iter().filter(|(command, name)| seen.insert((command.key(), name.clone())));
    once.map(|(_, name)| name).collect::<Vec<_>>().join(", ")
}

impl Env<'_> {
    /// A built-in set's displayed label, or the stored name for all other sets.
    pub(crate) fn set_label(&self, name: &str) -> String {
        if self.sets.as_ref().is_some_and(|(profiles, builtins)| !profiles.sets().contains_key(name) && Profiles::is_builtin(name, builtins))
            && let Some(label) = self.options.builtin_set_labels.get(name).filter(|label| !label.trim().is_empty())
        {
            return label.clone();
        }
        name.to_owned()
    }

    /// The same collision-resolved label used by the main set picker.
    pub(crate) fn shown_set_label(&self, name: &str) -> String {
        self.sets
            .as_ref()
            .and_then(|(profiles, builtins)| {
                super::sets::picker_labels(self, &profiles.names(builtins), None).into_iter().find(|(key, _)| key == name).map(|(_, label)| label)
            })
            .unwrap_or_else(|| self.set_label(name))
    }

    /// The automation key of the dialog's part `part`, when the dialog has a key.
    pub(crate) fn part_key(&self, part: &str) -> Option<std::sync::Arc<str>> {
        self.key.as_deref().map(|key| craft_ui::runtime::access::part_key(key, part))
    }

    pub(crate) fn has_app_tab(&self, id: Option<&str>) -> bool {
        id.is_some_and(|id| self.tabs.as_ref().is_some_and(|tabs| (0..tabs.len()).any(|i| tabs.describe(i).is_some_and(|(tab, _)| tab == id))))
    }

    fn chord_text(&self, t: &Trigger) -> String {
        self.text.trigger(t, self.keymap.platform())
    }

    fn label(&self, command: &CommandRef) -> String {
        self.keymap.bindable(command).map_or_else(|| command.id.clone(), |b| self.text.command(b))
    }

    /// The menus of the command's main path, joined; empty for a command without menus.
    pub(crate) fn menus(&self, command: &CommandRef) -> String {
        let submenus = self.keymap.bindable(command).map(|b| rows::submenus_below(&rows::main_path(b), 0, self.text));
        submenus.unwrap_or_default().join(rows::PATH_SEPARATOR)
    }

    /// Names each command with its menus when another command in the list has the same label.
    pub(crate) fn command_names(&self, commands: &[&CommandRef]) -> Vec<String> {
        let labels: Vec<String> = commands.iter().map(|command| self.label(command)).collect();
        let shared = shared_labels(commands.iter().copied().zip(labels.iter().map(String::as_str)));
        commands
            .iter()
            .zip(&labels)
            .map(|(command, label)| {
                let menus = if shared.contains(label.as_str()) { self.menus(command) } else { String::new() };
                if menus.is_empty() { label.clone() } else { [menus.as_str(), label.as_str()].join(rows::PATH_SEPARATOR) }
            })
            .collect()
    }

    /// Whether the field's command already has its effective trigger in the same scope.
    pub(crate) fn field_already_assigned(&self, field: &FieldChord) -> bool {
        let Some(command) = self.keymap.bindable(&field.command) else { return false };
        let platform = self.keymap.platform();
        let trigger = field.binding.trigger.effective(platform);
        let scope = field.binding.scope_or(&command.scope);
        self.keymap
            .bindings(&field.command)
            .iter()
            .any(|binding| binding.trigger.effective(platform) == trigger && binding.scope_or(&command.scope) == scope)
    }

    /// The names of the field's holders, and those of its shadows. A shadow in another scope than the field's shortcut
    /// has that scope after its name, and that both work; one in the same scope shares the shortcut and has its name
    /// alone.
    pub(crate) fn field_names(&self, field: &FieldChord) -> (Vec<String>, Vec<String>) {
        let commands: Vec<&CommandRef> = field.commands().collect();
        let mut names = self.command_names(&commands);
        let shadows = names.split_off(field.holders.len());
        let home = |command: &CommandRef| self.keymap.bindable(command).map_or_else(Scope::app, |b| b.scope.clone());
        let own_home = home(&field.command);
        let own = field.binding.scope_or(&own_home);
        let shadows = field.shadows.iter().zip(shadows).map(|(h, label)| {
            let home = home(&h.command);
            let scope = h.binding.scope_or(&home);
            if scope == own {
                return label;
            }
            fill!(self, label_scope_both_work, ("label", &label), ("scope", &self.text.scope_name(self.keymap.scopes(), scope)))
        });
        (names, shadows.collect())
    }

    /// Joins the holders' names, each with the scope its shortcut names.
    pub(crate) fn holder_labels(&self, holders: &[Holder]) -> String {
        let commands: Vec<&CommandRef> = holders.iter().map(|h| &h.command).collect();
        let named = holders.iter().zip(self.command_names(&commands)).map(|(h, label)| {
            let name = match &h.binding.scope {
                Some(scope) => fill!(self, label_scope, ("label", &label), ("scope", &self.text.scope_name(self.keymap.scopes(), scope))),
                None => label,
            };
            (&h.command, name)
        });
        join_names(named)
    }

    /// The window title and the summary's heading: [`Options::title`], else the dialog's own words.
    pub(crate) fn title(&self) -> String {
        self.options.title.clone().unwrap_or_else(|| self.text.words().keyboard_shortcuts.as_str().to_owned())
    }

    /// The name edits of a built-in set are saved under: [`Options::custom_set_name`], else the dialog's own words.
    pub(crate) fn custom_set_name(&self) -> String {
        self.options.custom_set_name.clone().unwrap_or_else(|| self.text.words().custom.as_str().to_owned())
    }
}

/// Where a recording goes.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Target {
    /// A row's shortcut cell: replaces `old`, or adds when `None`. Commits at once, or with [`CellEdit::Pending`]
    /// waits in the cell as [`PendingCell`].
    Cell { command: CommandRef, old: Option<Binding> },
    /// A row's hold cell: the chord recorded becomes a hold that replaces the hold `old`, or adds one when `None`.
    /// Commits at once.
    HoldCell { command: CommandRef, old: Option<Binding> },
    /// A row's Mouse cell ([`ClickCells::Column`](super::ClickCells::Column)): the click recorded replaces the click
    /// `old`, or adds one when `None`. Commits at once.
    ClickCell { command: CommandRef, old: Option<Binding> },
    /// An existing binding in the detail pane. Commits a replacement in the binding's scope.
    Detail { command: CommandRef, old: Binding },
    /// The detail pane's New Shortcut field: the chord waits for Assign.
    Field { command: CommandRef },
    /// Search by key: the chord's text becomes the query.
    Search,
    /// The import review's undecided key code `code` (`key:N`): the key pressed, without modifiers, answers it.
    Code { code: String },
}

impl Target {
    pub(crate) fn command(&self) -> Option<&CommandRef> {
        match self {
            Target::Cell { command, .. }
            | Target::HoldCell { command, .. }
            | Target::ClickCell { command, .. }
            | Target::Detail { command, .. }
            | Target::Field { command } => Some(command),
            Target::Search | Target::Code { .. } => None,
        }
    }

    pub(crate) fn is_hold(&self) -> bool {
        match self {
            Target::HoldCell { .. } => true,
            Target::Detail { old, .. } => old.trigger.is_hold(),
            _ => false,
        }
    }

    /// A single press waits for a second one ([`Options::double_press`]) only where a double press means something:
    /// a hold or a code takes the chord alone.
    fn takes_double(&self) -> bool {
        !self.is_hold() && !matches!(self, Target::Code { .. } | Target::ClickCell { .. })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Recording {
    pub target: Target,
    /// With [`Options::double_press`]: a single press waiting [`DOUBLE_PRESS`] for its second press.
    pub waiting: Option<(Trigger, f64)>,
    /// The recorder field has been shown since the recording began, so it took key focus.
    pub started: bool,
    /// A click cell refused a press of more than [`Click::MAX_INPUTS`](craft_keymap::Click::MAX_INPUTS) inputs and
    /// still waits for a button.
    pub too_many: bool,
}

/// [`CellEdit::Pending`]: the chord pressed into a row's shortcut cell, waiting there to be committed.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PendingCell {
    /// The cell it was pressed into: a [`Target::Cell`].
    pub target: Target,
    pub binding: Binding,
    /// The commands that hold the chord now: committing takes it from them.
    pub holders: Vec<Holder>,
    /// The warning shown while it waits: who holds it, or the app's note on a free chord.
    pub text: Option<String>,
    /// The chord's text, as the cell shows it.
    pub chord: String,
    /// Use Default put it there: committing gives the command its defaults.
    pub reset: bool,
}

/// The New Shortcut field's chord, waiting for Assign.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FieldChord {
    pub command: CommandRef,
    pub binding: Binding,
    /// Commands whose bindings would clash ("Currently assigned to").
    pub holders: Vec<Holder>,
    /// Commands with the same trigger that do not clash: in another scope ("both work"), or sharing it in the same one.
    pub shadows: Vec<Holder>,
}

impl FieldChord {
    /// The commands of the holders, then those of the shadows.
    pub(crate) fn commands(&self) -> impl Iterator<Item = &CommandRef> {
        self.holders.iter().chain(&self.shadows).map(|h| &h.command)
    }
}

/// The conflict bar, for one pending chord.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ConflictBar {
    pub revision: u64,
    pub command: CommandRef,
    pub old: Option<Binding>,
    pub binding: Binding,
    pub holders: Vec<Holder>,
    pub can_steal: bool,
    pub can_keep: bool,
    before: Option<ConflictBasis>,
    /// "{chord} is used by {label}".
    pub text: String,
}

impl ConflictBar {
    pub(crate) fn notice_text(&self, env: &Env) -> String {
        if self.before.is_some() { self.text.clone() } else { around_chord(env.text.rtl(), &self.text, &env.chord_text(&self.binding.trigger)) }
    }
}

/// The existing bindings and home scopes that an automation conflict was opened against.
#[derive(Clone, Debug, PartialEq)]
struct ConflictBasis {
    bindings: Vec<Vec<Binding>>,
    scopes: Vec<Option<Scope>>,
    platform: Platform,
}

impl ConflictBasis {
    fn of(keymap: &Keymap, command: &CommandRef, holders: &[Holder]) -> Self {
        let scopes = std::iter::once(command)
            .chain(holders.iter().map(|holder| &holder.command))
            .map(|command| keymap.bindable(command).map(|entry| entry.scope.clone()))
            .collect();
        let bindings = std::iter::once(command).chain(holders.iter().map(|holder| &holder.command)).map(|command| keymap.bindings(command)).collect();
        Self { bindings, scopes, platform: keymap.platform() }
    }
}

/// A line under the table after an action.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Message {
    pub text: String,
    /// Nothing changed: shown as a warning.
    pub refused: bool,
    /// Offers Go to Conflict.
    pub goto: Option<CommandRef>,
    /// Offers Undo (where the footer has none under `Options::single_undo`).
    pub undo: bool,
    /// The chord text inside `text`, which stays where it is when the text around it changes sides.
    pub chord: Option<String>,
}

/// A set selected by name and origin.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SetTarget {
    name: String,
    user_set: bool,
}

impl SetTarget {
    pub(crate) fn new(env: &Env, name: String) -> Self {
        let user_set = env.sets.as_ref().is_some_and(|(p, _)| p.sets().contains_key(&name));
        Self { name, user_set }
    }

    fn exists(&self, env: &Env) -> bool {
        env.sets.as_ref().is_some_and(|(p, b)| if self.user_set { p.sets().contains_key(&self.name) } else { Profiles::is_builtin(&self.name, b) })
    }
}

/// What to do after the Save changes prompt.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Then {
    Switch(SetTarget),
    /// `saves`: the form came from Save on a built-in set, so Cancel keeps the new set.
    NewSet {
        name: String,
        based_on: Option<SetTarget>,
        saves: bool,
    },
    Import,
    /// The set this step named is gone.
    Gone,
}

impl Then {
    fn check_target(&mut self, env: &Env) {
        match self {
            Self::Switch(target) | Self::NewSet { based_on: Some(target), .. } if !target.exists(env) => *self = Self::Gone,
            _ => {}
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Prompt {
    /// "Restore every default shortcut in this set?"
    ResetAll,
    /// "Delete the set “{set}”?"
    DeleteSet { set: String, gone: bool },
    /// "Save changes to “{set}”?" with Save, Don't Save and Cancel.
    SaveChanges { set: String, then: Then },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Answer {
    /// Save, or confirm.
    Yes,
    /// Don't Save.
    No,
    Cancel,
}

/// A foreign set under review.
#[derive(Clone, Debug)]
pub(crate) struct Review {
    pub set: ForeignSet,
    pub options: ImportOptions,
    pub plan: ImportPlan,
    /// The new set's name.
    pub name: String,
    /// After Import as New Set: the set's name and the report.
    pub done: Option<(String, ImportReport)>,
    /// Whether each entry of the set is imported, one flag per `set.entries`.
    pub included: Vec<bool>,
    /// The search over label, path and key text.
    pub search: String,
}

impl Review {
    /// The entry of the set named `item` at `line`: what a report row stands for.
    pub(crate) fn entry_at(&self, item: &str, line: Option<usize>) -> Option<usize> {
        self.set.entries.iter().position(|e| e.item() == item && e.line == line)
    }

    /// Plans the set again after a change of its options or of the entries left out.
    fn replan(&mut self, keymap: &Keymap) {
        self.plan = plan_included(&self.set, &self.included, keymap, &self.options);
    }
}

/// The plan of the entries of `set` that `included` keeps; an entry left out is planned as if the set lacked it.
fn plan_included(set: &ForeignSet, included: &[bool], keymap: &Keymap, options: &ImportOptions) -> ImportPlan {
    if included.iter().all(|on| *on) {
        return import::plan(set, keymap, options);
    }
    let mut kept = set.clone();
    kept.entries = set.entries.iter().enumerate().filter(|(i, _)| included.get(*i).copied().unwrap_or(true)).map(|(_, e)| e.clone()).collect();
    import::plan(&kept, keymap, options)
}

/// The set row's inline form: New Set… or Rename….
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SetForm {
    pub kind: SetFormKind,
    pub name: String,
    /// The name field takes key focus on the form's first frame.
    pub focus: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SetFormKind {
    /// Creates a new shortcut set.
    New {
        /// `None`: based on the current shortcuts.
        based_on: Option<SetTarget>,
        /// The set picked in Based on was gone at some point since: Create refuses until another one is picked.
        gone: bool,
        /// Opened by Save on a built-in set: the new set holds its edits, and Cancel keeps it.
        saves: bool,
    },
    /// Renames an existing shortcut set.
    Rename {
        /// The set the form was opened for, also when the app makes another set active meanwhile.
        from: String,
        /// That set was gone at some point since: the form renames no set, also when another one has the name now.
        gone: bool,
    },
}

/// What Cancel goes back to: the dialog as it opened, or its shortcuts and sets as the last Save left them.
#[derive(Clone, Debug)]
pub(super) struct Opened {
    pub(super) profiles: Option<Profiles>,
    pub(super) overrides: Overrides,
    /// The hold setting as the app gave it, when it gave one.
    holds: Option<HoldSetting>,
    /// Whether Save stored something since the dialog opened.
    saved: bool,
}

/// Which way [`UndoButtons::Toggle`](super::UndoButtons::Toggle)'s button steps the last change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Toggle {
    Undo,
    Redo,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    New,
    Open,
    Closed,
}

/// Where the area shown came from, which says what happens when Show does not list it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AreaFrom {
    /// Not picked from Show yet, or Show had no entry to move to: the next entry Show has is taken.
    Nowhere,
    /// An entry of Show. When it goes, the dialog moves to another one.
    Show,
    /// [`DialogState::go_to`] a command outside every entry: it stays until the user picks an entry.
    GoTo,
}

/// The dialog's state between frames. Keep it while [`is_open`](Self::is_open) is true.
#[derive(Clone, Debug)]
pub struct DialogState {
    phase: Phase,
    opened: Option<Opened>,
    session: Option<EditSession>,
    recorder: Recorder,
    pub(crate) selected: Option<CommandRef>,
    /// Scroll the selected row into view on the next frame.
    pub(crate) reveal: bool,
    /// A reveal asked for after the table drew (from the key list beside it), which the table takes the next time it draws.
    pub(crate) reveal_next: bool,
    pub(crate) areas: Vec<AreaEntry>,
    pub(crate) area: AreaId,
    area_from: AreaFrom,
    pub(crate) filter: Filter,
    pub(crate) query: String,
    /// Match Case is ticked ([`Options::match_case`]).
    pub(crate) match_case: bool,
    /// The query is a chord recorded by Search by key, so it finds bindings even with Match Case ticked.
    pub(crate) query_by_key: bool,
    pub(crate) collapsed: BTreeSet<String>,
    /// The menus of an entry listed as a tree ([`Area::tree`](super::Area::tree)) opened while no search is typed: they
    /// start closed. With a search typed every menu over a hit shows open, and `collapsed` holds the ones closed.
    pub(crate) tree_open: BTreeSet<String>,
    /// The header opened or closed last, which keeps the table's lead while the rows under it come and go.
    pub(crate) toggled: Option<String>,
    /// The detail pane's Context: `None` is the command's home scope.
    pub(crate) context: Option<Scope>,
    pub(crate) recording: Option<Recording>,
    /// [`CellEdit::Pending`]: the chord waiting in a shortcut cell.
    pub(crate) pending: Option<PendingCell>,
    /// The command of the open shortcut cell, when an entry of Show listed it at the last pass or when a chord was put
    /// into the cell since. It stays while the row is on screen after the rules took it out of Show.
    cell_in_show: Option<CommandRef>,
    pub(crate) field: Option<FieldChord>,
    pub(crate) conflict: Option<ConflictBar>,
    conflict_revision: u64,
    pub(crate) prompt: Option<Prompt>,
    pub(crate) message: Option<Message>,
    pub(crate) review: Option<Review>,
    rows: RowCache,
    changed: bool,
    outcome: Option<Outcome>,
    /// [`UndoButtons::Toggle`](super::UndoButtons::Toggle): which way its button steps the last change, `None` while
    /// there is no change it may step.
    last_change: Option<Toggle>,
    // ---- The view's own state ----
    /// The chip of the selected row that Enter and Delete act on.
    pub(crate) chip: usize,
    /// With a line per shortcut, the binding of the selected line: the line is found by it while the binding stays,
    /// so a shortcut an undo brings back above it doesn't move the selection to another shortcut. `None`: by `chip`.
    pub(crate) chip_binding: Option<Binding>,
    /// The row of the selected command's current keys picked for Remove in [`Layout::CommandLists`].
    pub(crate) keys_pick: Option<usize>,
    /// Typed entry in the detail pane, and the parse error shown under it.
    pub(crate) typing: Option<String>,
    /// The typed-entry field takes key focus on its first pass.
    pub(crate) typing_focus: bool,
    pub(crate) type_error: Option<String>,
    pub(crate) set_form: Option<SetForm>,
    pub(crate) keyboard: KeyboardState,
    /// The app tab shown (its [`DialogTab::id`]); `None` is Keyboard Shortcuts.
    pub(crate) tab: Option<&'static str>,
    /// The active set's name as of the last frame.
    pub(crate) set: Option<String>,
    /// The app gave the dialog its hold setting as of the last frame.
    pub(crate) holds_shown: bool,
    /// A press still waiting in a shortcut cell was refused when the cell was left (focus moved away, another row was
    /// selected): the next OK stays open to show why. A new recording drops it.
    pub(crate) left_refused: bool,
    // ---- Report mode ([`ShortcutsPage`](super::ShortcutsPage)) ----
    /// The write functions report each edit instead of making it: the host owns the keymap and applies the edits.
    reporting: bool,
    /// The edits reported since the page last drained them, in the order they were made.
    reported: Vec<ShortcutEdit>,
    /// Reset All was pressed since the page last drained the reports.
    reset_reported: bool,
}

impl Default for DialogState {
    fn default() -> DialogState {
        DialogState::new()
    }
}

impl DialogState {
    /// A dialog about to open; it takes its snapshot on the first frame.
    pub fn new() -> DialogState {
        DialogState {
            phase: Phase::New,
            opened: None,
            session: None,
            recorder: Recorder::new(),
            selected: None,
            reveal: false,
            reveal_next: false,
            areas: Vec::new(),
            area: AreaId::All,
            area_from: AreaFrom::Nowhere,
            filter: Filter::All,
            query: String::new(),
            match_case: false,
            query_by_key: false,
            collapsed: BTreeSet::new(),
            tree_open: BTreeSet::new(),
            toggled: None,
            context: None,
            recording: None,
            pending: None,
            cell_in_show: None,
            field: None,
            conflict: None,
            conflict_revision: 0,
            prompt: None,
            message: None,
            review: None,
            rows: RowCache::default(),
            changed: false,
            outcome: None,
            last_change: None,
            chip: 0,
            chip_binding: None,
            keys_pick: None,
            typing: None,
            typing_focus: false,
            type_error: None,
            set_form: None,
            keyboard: KeyboardState::default(),
            tab: None,
            set: None,
            holds_shown: false,
            left_refused: false,
            reporting: false,
            reported: Vec::new(),
            reset_reported: false,
        }
    }

    /// Puts the state in report mode for good: no write function edits the keymap or the edit session any more, each
    /// reports what it would do for [`take_reports`](Self::take_reports) instead.
    pub(crate) fn report_edits(&mut self) {
        self.reporting = true;
    }

    /// The edits reported since the last call, in order, and whether Reset All was pressed; nothing stays for the next
    /// call, so a pass reports only what it did.
    pub(crate) fn take_reports(&mut self) -> (Vec<ShortcutEdit>, bool) {
        (std::mem::take(&mut self.reported), std::mem::take(&mut self.reset_reported))
    }

    /// Reports `to` for `command` in report mode.
    fn report_edit(&mut self, command: &CommandRef, to: BindingEdit) {
        self.reported.push(ShortcutEdit { command: command.clone(), to });
    }

    /// A chord pressed into a shortcut cell waits there for Accept. Report mode has no Accept, so its chords never
    /// wait.
    fn holds_pending(&self, env: &Env) -> bool {
        !self.reporting && env.options.cell_edit == CellEdit::Pending
    }

    /// Opens on the app tab whose [`DialogTab`](super::DialogTab) id is `tab`; an id no tab has opens on Keyboard
    /// Shortcuts.
    #[must_use]
    pub fn with_tab(mut self, tab: &'static str) -> DialogState {
        self.tab = Some(tab);
        self
    }

    /// Whether the first frame has run.
    pub(crate) fn begun(&self) -> bool {
        self.phase != Phase::New
    }

    /// Records the active set's name and whether the hold setting is shown, for [`DialogState::snapshot`].
    pub(crate) fn sync_set(&mut self, env: &Env) {
        self.set = env.sets.as_ref().map(|(p, b)| p.active_name(b).to_string());
        self.holds_shown = env.holds.is_some();
    }

    /// Shows an app tab (`None`: Keyboard Shortcuts); a chord being recorded is dropped.
    pub(crate) fn set_tab(&mut self, tab: Option<&'static str>) {
        if self.tab != tab {
            self.stop_recording();
            self.pending = None;
            self.tab = tab;
        }
    }

    /// An app tab's body changed something.
    pub(crate) fn app_tab_changed(&mut self) {
        self.changed = true;
    }

    /// False once the dialog has closed with OK or Cancel and reported its last outcome: drop the
    /// state then. After a Cancel that undid edits it stays true for the frame that reports
    /// [`Outcome::Changed`].
    pub fn is_open(&self) -> bool {
        self.phase != Phase::Closed || self.changed
    }

    /// Whether the dialog is drawn: not yet closed with OK or Cancel.
    pub(crate) fn is_showing(&self) -> bool {
        self.phase != Phase::Closed
    }

    /// While true the app also pauses native menu key equivalents.
    pub fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    /// Selects a command and scrolls to it, as when the dialog opens from "Edit Shortcut…".
    pub fn select(&mut self, command: &CommandRef) {
        if self.selected.as_ref() != Some(command) {
            self.chip_binding = None;
        }
        self.selected = Some(command.clone());
        self.reveal = true;
        self.context = None;
        self.field = None;
    }

    /// Shows `text`, already translated, as a warning under the table until the user dismisses it
    /// or the next action's message replaces it: for the app's own errors while the dialog is
    /// open, such as an import file it could not read.
    pub fn show_error(&mut self, text: impl Into<String>) {
        self.message = Some(Message { text: text.into(), refused: true, goto: None, undo: false, chord: None });
    }

    // ---- Frame ----

    /// Each pass that shows the dialog: [`begin`](Self::begin), then what the app's rules and options changed since the
    /// last pass. A call from outside a pass begins only, since it may come without the options the dialog shows with.
    pub(crate) fn begin_shown(&mut self, env: &mut Env) {
        self.begin(env);
        if self.phase == Phase::Open {
            let area = self.area.clone();
            self.sync_areas(env);
            self.leave_gone_cell(env, self.area != area);
        }
    }

    /// The first frame: snapshot for Cancel, the keymap's holds as the setting says, an edit session, the Show entries.
    pub(crate) fn begin(&mut self, env: &mut Env) {
        if self.phase != Phase::New {
            return;
        }
        self.phase = Phase::Open;
        let holds = env.holds.as_deref().cloned();
        if let Some(setting) = &holds {
            env.keymap.set_holds(setting.on);
        }
        self.opened =
            Some(Opened { profiles: env.sets.as_ref().map(|(p, _)| (**p).clone()), overrides: env.keymap.overrides().clone(), holds, saved: false });
        self.session = Some(EditSession::begin(env.keymap));
        self.sync_areas(env);
        self.sync_set(env);
    }

    /// Reads the Show entries. When Show does not list the shown area, because the dialog opens without All Commands in
    /// Show or because the area's entry went, the dialog moves to the area that lists the selected command, else the
    /// first. A page has no Show to come back with, so it stays on the area it shows once Show has listed that one; a
    /// page that opened while Show had no entry takes the first entry Show gets.
    fn sync_areas(&mut self, env: &Env) {
        self.areas = rows::areas(env.keymap, env.options, env.text);
        if self.shows_entry() {
            self.area_from = AreaFrom::Show;
            return;
        }
        match self.area_from {
            AreaFrom::GoTo => return,
            AreaFrom::Show if self.reporting => return,
            AreaFrom::Show | AreaFrom::Nowhere => {}
        }
        let selected = self.selected.as_ref().and_then(|command| env.keymap.bindable(command));
        let home = selected.and_then(|b| self.areas.iter().find(|area| rows::lists(&area.id, b, env.options)));
        // The selected command's row is somewhere else in the area it moved to, maybe in a closed group.
        if home.is_some() {
            self.reveal = true;
            self.collapsed.clear();
        }
        match home.or(self.areas.first()) {
            Some(area) => {
                self.area = area.id.clone();
                self.area_from = AreaFrom::Show;
            }
            None => self.area_from = AreaFrom::Nowhere,
        }
    }

    /// Whether the shown area is an entry of Show.
    fn shows_entry(&self) -> bool {
        self.areas.iter().any(|area| area.id == self.area)
    }

    /// Whether an entry of Show lists `command`.
    fn shows_command(&self, env: &Env, command: &CommandRef) -> bool {
        env.keymap.bindable(command).is_some_and(|b| self.areas.iter().any(|area| rows::lists(&area.id, b, env.options)))
    }

    /// Ends the recording in a row's cell, as leaving the cell does, once the dialog `moved` to another area or the
    /// app's options took that cell out of the shown one: the cell is gone, so it cannot report that it lost focus. A
    /// chord that waits in a row the rules took out of every area of Show and off the screen is dropped: no cell could
    /// show what committing it does.
    fn leave_gone_cell(&mut self, env: &mut Env, moved: bool) {
        let lists = |area: &AreaId, command: &CommandRef| env.keymap.bindable(command).is_some_and(|b| rows::lists(area, b, env.options));
        let click_column = env.options.clicks == ClickCells::Column;
        let gone = match self.recording.as_ref().map(|recording| &recording.target) {
            // A click has its chip in the Mouse column while there is one.
            Some(Target::Cell { command, old }) => {
                moved || !lists(&self.area, command) || click_column && old.as_ref().is_some_and(|old| old.trigger.is_click())
            }
            Some(Target::HoldCell { command, .. }) => moved || !lists(&self.area, command),
            Some(Target::ClickCell { command, .. }) => moved || !lists(&self.area, command) || !click_column,
            _ => false,
        };
        let target = self.pending.as_ref().map(|pending| &pending.target).or(self.recording.as_ref().map(|recording| &recording.target));
        let cell = target.and_then(Target::command);
        let in_show = cell.filter(|command| self.shows_command(env, command)).cloned();
        // A command that no entry listed before either (`AreaFrom::GoTo`) keeps its chord when the user moves on.
        let left_show = in_show.is_none() && cell.is_some() && self.cell_in_show.as_ref() == cell;
        let on_screen = cell.is_some_and(|command| lists(&self.area, command));
        let lost = cell.is_some_and(|command| !lists(&AreaId::All, command)) || left_show && !on_screen;
        // One that the rules took out of Show loses its chord when its row leaves the screen, so it is remembered.
        if !(left_show && on_screen) {
            self.cell_in_show = in_show;
        }
        if gone {
            self.stop_pending_recording(env);
            self.stop_recording();
        }
        if lost {
            self.pending = None;
        }
    }

    /// When a single press waiting for its second press commits, for the view to ask a repaint at.
    pub(crate) fn wake(&self) -> Option<f64> {
        self.recording.as_ref().and_then(|r| r.waiting).map(|(_, at)| at + DOUBLE_PRESS)
    }

    /// The frame's outcome: a closing or file outcome first, else Changed after an edit. An edit
    /// that comes with another outcome stays pending and is reported by the next call.
    pub(crate) fn finish(&mut self) -> Option<Outcome> {
        self.outcome.take().or_else(|| std::mem::take(&mut self.changed).then_some(Outcome::Changed))
    }

    /// Whether an edit waits for the next [`finish`](Self::finish).
    pub(crate) fn change_pending(&self) -> bool {
        self.changed
    }

    /// The table's lines for the current view.
    pub(crate) fn lines(&mut self, env: &Env) -> &Built {
        let view = View {
            query: &self.query,
            match_case: self.match_case && env.options.match_case && !self.query_by_key,
            area: &self.area,
            filter: self.filter,
            collapsed: &self.collapsed,
            opened: &self.tree_open,
        };
        self.rows.get(env.keymap, env.options, env.text, &view)
    }

    // ---- Selection and view ----

    pub(crate) fn select_row(&mut self, command: &CommandRef) {
        if self.selected.as_ref() != Some(command) {
            self.selected = Some(command.clone());
            self.context = None;
            self.field = None;
            self.set_chip(0);
            // The command's first key, as in Word; a command without keys has nothing at that row.
            self.keys_pick = Some(0);
            self.typing = None;
            self.type_error = None;
        }
    }

    pub(crate) fn set_area(&mut self, area: AreaId) {
        self.area = area;
        self.area_from = AreaFrom::Show;
    }

    pub(crate) fn set_filter(&mut self, filter: Filter) {
        self.filter = filter;
    }

    pub(crate) fn set_query(&mut self, query: String) {
        self.query = query;
        self.query_by_key = false;
    }

    pub(crate) fn set_match_case(&mut self, on: bool) {
        self.match_case = on;
    }

    /// Opens or closes a group header by its key: one that starts closed (a tree's menu while no search is typed) in
    /// `tree_open`, the others in `collapsed`.
    pub(crate) fn toggle_group(&mut self, key: &str, starts_closed: bool) {
        let set = if starts_closed { &mut self.tree_open } else { &mut self.collapsed };
        if !set.remove(key) {
            set.insert(key.to_string());
        }
        self.toggled = Some(key.to_string());
    }

    /// Selects a command and shows its row: area All (or, when Show does not list All, the first listed area that holds
    /// the row), no search, no filter.
    pub(crate) fn go_to(&mut self, env: &Env, command: &CommandRef) {
        self.select_row(command);
        self.keys_pick = None;
        self.area = env.keymap.bindable(command).map_or(AreaId::All, |b| rows::area_of(&self.areas, b, env.options));
        self.area_from = if self.shows_entry() { AreaFrom::Show } else { AreaFrom::GoTo };
        self.query.clear();
        self.query_by_key = false;
        self.filter = Filter::All;
        self.collapsed.clear();
        self.open_menus_over(env, command);
        self.reveal = true;
    }

    /// Picks the selected command's chip `n` for Enter and Delete, by its place.
    pub(crate) fn set_chip(&mut self, n: usize) {
        self.chip = n;
        self.chip_binding = None;
    }

    /// In a tree, opens the menus over `command` so its row shows, with or without a search typed; the other menus keep
    /// their state.
    pub(crate) fn open_menus_over(&mut self, env: &Env, command: &CommandRef) {
        let path = env.keymap.bindable(command).map(rows::main_path).unwrap_or_default();
        for depth in 1..path.len() {
            let key = rows::tree_key(&path[..depth]);
            self.collapsed.remove(&key);
            self.tree_open.insert(key);
        }
    }

    /// The Context entries for a command: its home scope (`None`, shown as Default), Application,
    /// every panel and every context.
    pub(crate) fn contexts(env: &Env, command: &CommandRef) -> Vec<Option<Scope>> {
        let home = env.keymap.bindable(command).map(|b| b.scope.clone());
        let scopes = env.keymap.scopes();
        let mut out = vec![None];
        let names = std::iter::once(Scope::app()).chain(scopes.panels().iter().chain(scopes.contexts()).filter_map(|s| Scope::new(s.as_str())));
        for s in names {
            if Some(&s) != home.as_ref() && !out.contains(&Some(s.clone())) {
                out.push(Some(s));
            }
        }
        out
    }

    pub(crate) fn set_context(&mut self, env: &Env, scope: Option<Scope>) {
        self.context = scope;
        if let Some(f) = self.field.take() {
            self.set_field(env, f.command, f.binding.trigger);
        }
    }

    // ---- Recording ----

    /// Starts recording; drops the conflict bar and any message. A chord waiting in another cell is committed first
    /// (when that is refused, the refusal shows and nothing records); recording again into its own cell keeps it. When
    /// that commit took the chord of the clicked chip away, the recording adds a chord instead of replacing one.
    pub(crate) fn record(&mut self, env: &mut Env, mut target: Target) {
        if !env.options.editable && target != Target::Search {
            return;
        }
        self.conflict = None;
        self.message = None;
        if self.pending.as_ref().is_some_and(|p| p.target != target) {
            self.stop_pending_recording(env);
            if self.commit_pending(env) && self.message.as_ref().is_some_and(|m| m.refused) {
                return;
            }
            if let Target::Cell { command, old } | Target::HoldCell { command, old } = &mut target
                && old.as_ref().is_some_and(|b| !env.keymap.bindings(command).contains(b))
            {
                *old = None;
            }
        }
        // The new recording moves on from a refusal the cell just left showed.
        self.left_refused = false;
        self.recorder.reset();
        if let Some(command) = target.command() {
            // A new edit begins: the toggling undo button no longer reaches the change before it.
            self.last_change = None;
            self.select_row(command);
        }
        self.recording = Some(Recording { target, waiting: None, started: false, too_many: false });
    }

    pub(crate) fn stop_recording(&mut self) {
        self.recording = None;
        self.recorder.reset();
    }

    /// Clears unavailable editing targets and questions, and settles timers outside the detail pane.
    pub(crate) fn tick(&mut self, env: &mut Env, now: f64) {
        if !env.options.editable {
            // Every question's answer changes the shortcuts or the sets.
            self.prompt = None;
            self.conflict = None;
            self.pending = None;
            if self.recording.as_ref().is_some_and(|r| r.target.command().is_some()) {
                self.stop_recording();
            }
        }
        if self.recording.as_ref().is_some_and(|r| matches!(r.target, Target::Detail { .. })) {
            if env.options.layout != Layout::Table {
                self.stop_recording();
            }
        } else {
            self.settle_recording(env, now);
        }
    }

    /// Commits a single press whose double-press window has ended. The detail pane calls this after checking focus.
    pub(crate) fn settle_recording(&mut self, env: &mut Env, now: f64) {
        let expired = self.recording.as_ref().and_then(|r| r.waiting).filter(|(_, at)| now < *at || now - *at >= DOUBLE_PRESS);
        if let Some((trigger, _)) = expired {
            self.commit_recorded(env, trigger);
        }
    }

    /// Feeds the button presses a click cell took ([`Target::ClickCell`]) to the recorder: a click commits, a press of
    /// too many inputs is refused and the cell waits on, and a plain primary press outside a gesture's row ends the
    /// recording (the press went on to the control under the pointer).
    pub(crate) fn feed_clicks(&mut self, env: &mut Env, clicks: &[RecordedClick]) {
        let layout = craft_keymap::Layout::new();
        for click in clicks {
            let Some(rec) = &mut self.recording else { return };
            let Target::ClickCell { command, .. } = &rec.target else { return };
            let plain_binds = env.keymap.bindable(command).is_some_and(|b| b.kind.is_gesture());
            match self.recorder.click(&layout, click.mods, &click.held, click.button, plain_binds) {
                ClickRecorded::Click(recorded) => self.commit_recorded(env, Trigger::Click(recorded)),
                ClickRecorded::TooMany => rec.too_many = true,
                _ => self.stop_recording(),
            }
        }
    }

    /// Feeds captured presses to the recorder.
    pub(crate) fn feed(&mut self, env: &mut Env, chords: &[Chord], now: f64) {
        for &chord in chords {
            self.tick(env, now);
            let holds_pending = self.holds_pending(env);
            let Some(rec) = &mut self.recording else { return };
            // A click cell takes keys only to stop: Escape, and Delete or Backspace, which remove the click it records
            // over when that is an alternate, not the command's first shortcut.
            if let Target::ClickCell { command, old } = &rec.target {
                let (command, old) = (command.clone(), old.clone());
                if chord.mods.is_none() && matches!(chord.key, Key::Delete | Key::Backspace) {
                    self.stop_recording();
                    if let Some(old) = old
                        && env.keymap.bindings(&command).first().is_some_and(|first| *first != old)
                    {
                        self.remove(env, &command, &old);
                    }
                } else if chord.mods.is_none() && chord.key == Key::Escape {
                    self.stop_recording();
                }
                continue;
            }
            // A cell with pending edits takes Enter and Escape, with or without modifiers, as commit and revert.
            if holds_pending && matches!(rec.target, Target::Cell { .. }) && matches!(chord.key, Key::Enter | Key::Escape) {
                if let Some((trigger, _)) = rec.waiting.take() {
                    self.commit_recorded(env, trigger);
                }
                self.end_cell_recording();
                if chord.key == Key::Enter {
                    self.commit_pending(env);
                } else {
                    self.pending = None;
                }
                continue;
            }
            if env.options.backspace_clears && chord.mods.is_none() && matches!(chord.key, Key::Backspace | Key::Delete) {
                let target = rec.target.clone();
                self.stop_recording();
                match target {
                    Target::Cell { command, old: Some(old) } | Target::HoldCell { command, old: Some(old) } | Target::Detail { command, old } => {
                        self.remove(env, &command, &old);
                    }
                    Target::Field { .. } => self.field = None,
                    _ => {}
                }
                continue;
            }
            match self.recorder.press(chord, now) {
                Recorded::Cancel => self.stop_recording(),
                Recorded::Single(t) if env.options.double_press && rec.target.takes_double() => rec.waiting = Some((t, now)),
                Recorded::Single(t) | Recorded::Double(t) => self.commit_recorded(env, t),
            }
        }
    }

    /// The recorded trigger is final: ends the recording and sends it where it belongs.
    fn commit_recorded(&mut self, env: &mut Env, trigger: Trigger) {
        let Some(rec) = self.recording.take() else { return };
        self.recorder.reset();
        match rec.target {
            Target::Search => {
                self.query = env.chord_text(&trigger);
                self.query_by_key = true;
            }
            Target::Cell { command, old } if self.holds_pending(env) => self.hold_pending(env, command, old, trigger),
            Target::Cell { command, old } => self.commit_cell(env, &command, old, trigger),
            // A double press held is the same hold: the cell takes the chord alone.
            Target::HoldCell { command, old } => {
                if let Some(chord) = trigger.chord() {
                    self.commit_cell(env, &command, old, Trigger::hold(chord));
                }
            }
            Target::ClickCell { command, old } => {
                if trigger.is_click() {
                    self.commit_cell(env, &command, old, trigger);
                }
            }
            Target::Field { command } => self.set_field(env, command, trigger),
            Target::Code { code } => match trigger.chord() {
                Some(chord) if chord.mods.is_none() => self.answer_code(env, code, Some(chord.key.name().to_owned())),
                _ => self.refuse(word!(env, press_a_key_without_modifiers)),
            },
            Target::Detail { command, old } => {
                if self.selected.as_ref() == Some(&command) && env.keymap.bindings(&command).contains(&old) {
                    let trigger = match trigger.chord() {
                        Some(chord) if old.trigger.is_hold() => Trigger::hold(chord),
                        _ => trigger,
                    };
                    self.commit_cell(env, &command, Some(old), trigger);
                }
            }
        }
    }

    /// [`CellEdit::Pending`]: puts `trigger` into the cell, in the scope of the binding it replaces, and keeps the cell
    /// recording so the next chord replaces it. A chord the command can never take is refused at once.
    fn hold_pending(&mut self, env: &mut Env, command: CommandRef, old: Option<Binding>, trigger: Trigger) {
        let binding = match old.as_ref().and_then(|o| o.scope.clone()) {
            Some(scope) => Binding::in_scope(trigger, scope),
            None => Binding::new(trigger),
        };
        let binding = stored(env, &command, binding);
        self.hold_binding(env, command, old, binding, false);
    }

    /// Puts `binding` into the cell of `old` (the add cell for `None`) as [`hold_pending`](Self::hold_pending) does;
    /// with `reset`, committing it gives the command its defaults (Use Default).
    fn hold_binding(&mut self, env: &mut Env, command: CommandRef, old: Option<Binding>, binding: Binding, reset: bool) {
        let chord = env.chord_text(&binding.trigger);
        self.message = None;
        self.pending = None;
        if env.keymap.reserves(&binding.trigger) {
            self.refuse_chord(fill!(env, chord_is_reserved_by_the_system, ("chord", &chord)), chord);
            return;
        }
        if let (Some(accept), Some(b)) = (&env.options.accept, env.keymap.bindable(&command))
            && let Err(text) = accept(b, &binding)
        {
            self.refuse(text);
            return;
        }
        let holders = editor::holders(env.keymap, &command, &binding);
        let text = if holders.is_empty() {
            env.options.pending_note.as_ref().zip(env.keymap.bindable(&command)).and_then(|(note, b)| note(b, &binding))
        } else {
            let used = if env.options.conflicts == ConflictMode::Keep {
                // Accept keeps the chord where it is too (`commit_pending`).
                fill!(env, chord_is_used_by_label_accept_keeps_both, ("chord", &chord), ("label", &env.holder_labels(&holders)))
            } else {
                fill!(env, chord_is_used_by_label_accept_takes_it, ("chord", &chord), ("label", &env.holder_labels(&holders)))
            };
            // The app's own warning for the chord goes on its own lines under the conflict.
            let note = env.options.conflict_note.as_ref().zip(env.keymap.bindable(&command)).and_then(|(note, b)| note(b, &binding));
            Some(match note {
                Some(note) => format!("{used}\n{note}"),
                None => used,
            })
        };
        // Use Default opens a cell that no pass has seen yet.
        self.cell_in_show = self.shows_command(env, &command).then(|| command.clone());
        let target = Target::Cell { command, old };
        self.recording = Some(Recording { target: target.clone(), waiting: None, started: true, too_many: false });
        self.pending = Some(PendingCell { target, binding, holders, text, chord, reset });
    }

    /// Whether a shortcut cell is being edited: it records, or a chord waits in it.
    pub(crate) fn cell_open(&self) -> bool {
        self.pending.is_some() || self.recording.as_ref().is_some_and(|r| matches!(r.target, Target::Cell { .. }))
    }

    /// The cell holding a pending chord records again, as when the user went back to it.
    pub(crate) fn reopen_pending(&mut self) {
        if self.recording.is_none()
            && let Some(p) = &self.pending
        {
            self.recording = Some(Recording { target: p.target.clone(), waiting: None, started: true, too_many: false });
        }
    }

    /// Ends a recording into a shortcut cell; a chord waiting there stays. A single press still waiting out the
    /// double-press window becomes the cell's chord first, as Enter makes it: the cell already shows it. True when
    /// that press was refused (the refusal shows, and no chord waits any more).
    pub(crate) fn stop_pending_recording(&mut self, env: &mut Env) -> bool {
        let mut refused = false;
        if self.holds_pending(env)
            && let Some(rec) = self.recording.as_mut().filter(|r| matches!(r.target, Target::Cell { .. }))
            && let Some((trigger, _)) = rec.waiting.take()
        {
            self.commit_recorded(env, trigger);
            refused = self.message.as_ref().is_some_and(|m| m.refused);
            self.left_refused |= refused;
        }
        self.end_cell_recording();
        refused
    }

    /// Ends a recording into a shortcut cell, dropping a press still waiting there.
    fn end_cell_recording(&mut self) {
        if self.recording.as_ref().is_some_and(|r| matches!(r.target, Target::Cell { .. })) {
            self.stop_recording();
        }
    }

    /// Commits the chord waiting in a shortcut cell, taking it from its holders (keeping both with
    /// [`ConflictMode::Keep`]), and says what it did. False when no chord waited.
    pub(crate) fn commit_pending(&mut self, env: &mut Env) -> bool {
        let Some(PendingCell { target: Target::Cell { command, old }, binding, reset, .. }) = self.pending.take() else { return false };
        if !env.options.editable {
            return false;
        }
        let mode = if env.options.conflicts == ConflictMode::Keep { ConflictMode::Keep } else { ConflictMode::Steal };
        if reset {
            let policy = if mode == ConflictMode::Keep { Policy::Keep } else { Policy::Steal };
            self.apply_defaults(env, &command, &binding, policy);
        } else {
            self.commit_with(env, &command, old, binding, mode);
        }
        true
    }

    /// Accept: ends the cell's recording and commits the chord waiting in it.
    pub(crate) fn accept_pending(&mut self, env: &mut Env) {
        self.stop_pending_recording(env);
        self.commit_pending(env);
    }

    /// Accept and Go to Conflict on a pending chord: commits it, then selects the first command it was taken from.
    /// The action names the waiting chord's holder, so it commits that chord: a newer press still waiting out the
    /// double-press window is not what the notice offers, and is dropped.
    pub(crate) fn accept_pending_and_go(&mut self, env: &mut Env) {
        let Some(first) = self.pending.as_ref().and_then(|p| p.holders.first()).map(|h| h.command.clone()) else { return };
        self.end_cell_recording();
        if self.commit_pending(env) && !self.message.as_ref().is_some_and(|m| m.refused) {
            self.go_to(env, &first);
        }
    }

    /// Undo Changes on a pending chord: the cell goes back to its key.
    pub(crate) fn drop_pending(&mut self) {
        self.end_cell_recording();
        self.pending = None;
    }

    /// Moving the selection to `command` commits a chord waiting in another row's cell.
    pub(crate) fn leave_for(&mut self, env: &mut Env, command: &CommandRef) {
        if self.pending.as_ref().and_then(|p| p.target.command()).is_some_and(|c| c != command) {
            self.stop_pending_recording(env);
            self.commit_pending(env);
        }
    }

    /// Commits `trigger` to a row's cell in the scope of the binding it replaces.
    fn commit_cell(&mut self, env: &mut Env, command: &CommandRef, old: Option<Binding>, trigger: Trigger) {
        let binding = match old.as_ref().and_then(|o| o.scope.clone()) {
            Some(scope) => Binding::in_scope(trigger, scope),
            None => Binding::new(trigger),
        };
        self.commit(env, command, old, binding);
    }

    /// Puts a chord into the New Shortcut field with the chosen Context, and finds who holds it.
    pub(crate) fn set_field(&mut self, env: &Env, command: CommandRef, trigger: Trigger) {
        let binding = match &self.context {
            Some(scope) => Binding::in_scope(trigger, scope.clone()),
            None => Binding::new(trigger),
        };
        let binding = stored(env, &command, binding);
        let trigger = binding.trigger;
        let holders = editor::holders(env.keymap, &command, &binding);
        let platform = env.keymap.platform();
        let want = trigger.effective(platform);
        let mut shadows = Vec::new();
        for b in env.keymap.catalog() {
            if b.command == command {
                continue;
            }
            for x in env.keymap.bindings(&b.command) {
                if x.trigger.effective(platform) == want && !holders.iter().any(|h| h.command == b.command && h.binding == x) {
                    shadows.push(Holder { command: b.command.clone(), binding: x });
                }
            }
        }
        self.field = Some(FieldChord { command, binding, holders, shadows });
    }

    /// Assign in the detail pane: adds the field's chord to the command. The pane already lists
    /// its holders under "Currently assigned to", so Assign takes it from them without the
    /// conflict bar (one undo step), or keeps both with [`ConflictMode::Keep`].
    pub(crate) fn assign_field(&mut self, env: &mut Env) {
        if let Some(f) = self.field.take() {
            let mode = if env.options.conflicts == ConflictMode::Keep { ConflictMode::Keep } else { ConflictMode::Steal };
            self.commit_with(env, &f.command, None, f.binding, mode);
        }
    }

    /// Typed entry: the text as [`Binding::parse`] reads it, committed like a recorded chord.
    /// `Err` is the parse error for under the field, translated.
    pub(crate) fn type_binding(&mut self, env: &mut Env, command: &CommandRef, text: &str) -> Result<(), String> {
        let binding = Binding::parse(text).map_err(|e| binding_error(env, &e))?;
        self.select_row(command);
        if let Some(scope) = binding.scope.clone() {
            self.context = Some(scope);
        }
        self.set_field(env, command.clone(), binding.trigger);
        Ok(())
    }

    // ---- Commit and conflicts ----

    /// Reserved chord, then the app's rule, then holders: assign at once, or by
    /// [`Options::conflicts`].
    pub(crate) fn commit(&mut self, env: &mut Env, command: &CommandRef, old: Option<Binding>, binding: Binding) {
        let mode = env.options.conflicts;
        self.commit_with(env, command, old, binding, mode);
    }

    /// Checks that a replacement can be saved before offering conflict confirmation to an automation caller.
    pub(crate) fn replace_for_automation(&mut self, env: &mut Env, command: &CommandRef, old: &Binding, binding: Binding) -> Result<(), String> {
        let binding = stored(env, command, binding);
        let mut actions = None;
        if env.options.conflicts == ConflictMode::Ask && !editor::holders(env.keymap, command, &binding).is_empty() {
            let preview = |policy| editor::check_replace(env.keymap, command, old, &binding, policy);
            let steal = preview(Policy::Steal);
            let keep = preview(Policy::Keep).is_ok();
            if let Err(error) = &steal
                && (!keep || !env.options.allow_keep)
            {
                let text = assign_error(env, error);
                self.conflict = None;
                self.refuse(text.clone());
                return Err(text);
            }
            actions = Some((steal.is_ok(), keep));
        }
        self.commit(env, command, Some(old.clone()), binding);
        if let (Some(conflict), Some((steal, keep))) = (&mut self.conflict, actions) {
            conflict.can_steal = steal;
            conflict.can_keep = keep;
            conflict.before = Some(ConflictBasis::of(env.keymap, command, &conflict.holders));
            let chord = |trigger| {
                let text = env.chord_text(trigger);
                if env.text.rtl() { ChordText::new(text).isolated() } else { text }
            };
            let label = env.label(command);
            let target = match env.keymap.bindable(command) {
                Some(entry) => {
                    fill!(env, label_scope, ("label", &label), ("scope", &env.text.scope_name(env.keymap.scopes(), old.scope_or(&entry.scope))))
                }
                None => label,
            };
            conflict.text = fill!(
                env,
                replace_old_for_command_with_chord_used_by_label,
                ("old", &chord(&old.trigger)),
                ("command", &target),
                ("chord", &chord(&conflict.binding.trigger)),
                ("label", &env.holder_labels(&conflict.holders))
            );
        }
        self.edit_result()
    }

    fn commit_with(&mut self, env: &mut Env, command: &CommandRef, old: Option<Binding>, binding: Binding, mode: ConflictMode) {
        self.conflict = None;
        self.message = None;
        let binding = stored(env, command, binding);
        let chord = env.chord_text(&binding.trigger);
        if env.keymap.reserves(&binding.trigger) {
            self.refuse_chord(fill!(env, chord_is_reserved_by_the_system, ("chord", &chord)), chord);
            return;
        }
        if let (Some(accept), Some(b)) = (&env.options.accept, env.keymap.bindable(command))
            && let Err(text) = accept(b, &binding)
        {
            self.refuse(text);
            return;
        }
        // The host owns the keymap and its conflicts: it takes the chord from its holders as it applies the edit.
        if self.reporting {
            self.report_edit(command, BindingEdit::Set { old, to: binding });
            return;
        }
        let holders = editor::holders(env.keymap, command, &binding);
        if holders.is_empty() {
            self.apply(env, command, old, binding, Policy::Steal);
            return;
        }
        match mode {
            ConflictMode::Ask => {
                let text = fill!(env, chord_is_used_by_label, ("chord", &chord), ("label", &env.holder_labels(&holders)));
                self.conflict_revision = self.conflict_revision.wrapping_add(1);
                self.conflict = Some(ConflictBar {
                    revision: self.conflict_revision,
                    command: command.clone(),
                    old,
                    binding,
                    holders,
                    can_steal: true,
                    can_keep: true,
                    before: None,
                    text,
                });
            }
            ConflictMode::Steal => {
                self.apply_and_say(env, command, old, binding, Policy::Steal);
            }
            ConflictMode::Keep => {
                self.apply_and_say(env, command, old, binding, Policy::Keep);
            }
        }
    }

    /// Reports the same refusal to an automation caller that the dialog shows to the user.
    pub(crate) fn edit_result(&self) -> Result<(), String> {
        self.message.as_ref().filter(|message| message.refused).map_or(Ok(()), |message| Err(message.text.clone()))
    }

    fn refuse(&mut self, text: String) {
        self.message = Some(Message { text, refused: true, goto: None, undo: false, chord: None });
    }

    fn refuse_chord(&mut self, text: String, chord: String) {
        self.message = Some(Message { text, refused: true, goto: None, undo: false, chord: Some(chord) });
    }

    fn apply(&mut self, env: &mut Env, command: &CommandRef, old: Option<Binding>, binding: Binding, policy: Policy) -> Option<Assigned> {
        let chord = env.chord_text(&binding.trigger);
        if old.is_none() && env.keymap.bindings(command).len() >= env.options.binding_cap() {
            self.refuse_chord(assign_error(env, &AssignError::TooMany), chord);
            return None;
        }
        let session = self.session.get_or_insert_with(|| EditSession::begin(env.keymap));
        let result = of_command(env, command, |km| match &old {
            Some(o) => session.replace(km, command, o, binding, policy),
            None => session.assign(km, command, binding, policy),
        });
        match result {
            Ok(a) => {
                self.edited(env);
                Some(a)
            }
            Err(e) => {
                let text = assign_error(env, &e);
                let chord = match &e {
                    AssignError::Unstorable { trigger, .. } => env.chord_text(trigger),
                    _ => chord,
                };
                self.refuse_chord(text, chord);
                None
            }
        }
    }

    /// Applies with Steal or Keep and says what it did, with Go to Conflict (and Undo for Steal, unless the footer's is the one Undo).
    fn apply_and_say(&mut self, env: &mut Env, command: &CommandRef, old: Option<Binding>, binding: Binding, policy: Policy) -> bool {
        let chord = env.chord_text(&binding.trigger);
        let Some(a) = self.apply(env, command, old, binding, policy) else { return false };
        self.say_assigned(env, &a, chord, policy);
        true
    }

    /// Use Default accepted from a shortcut cell: the command gets its defaults as one undo step, taking `binding` (the
    /// default chord the cell showed) from its holders with [`Policy::Steal`], and the message says where it came from.
    fn apply_defaults(&mut self, env: &mut Env, command: &CommandRef, binding: &Binding, policy: Policy) {
        let chord = env.chord_text(&binding.trigger);
        let defaults = env.keymap.default_bindings(command);
        let session = self.session.get_or_insert_with(|| EditSession::begin(env.keymap));
        let result = of_command(env, command, |km| {
            session.edit(km, |km| {
                let assigned = km.set_bindings(command, defaults, policy)?;
                // The command now holds its defaults: its own entry goes, as Use Default leaves it.
                km.reset(command);
                Ok(assigned)
            })
        });
        match result {
            Ok(a) => {
                self.edited(env);
                self.say_assigned(env, &a, chord, policy);
            }
            Err(e) => {
                let text = assign_error(env, &e);
                self.refuse_chord(text, chord);
            }
        }
    }

    /// The message after an assignment that took a chord from (or shares it with) other commands.
    fn say_assigned(&mut self, env: &Env, a: &Assigned, chord: String, policy: Policy) {
        let (holders, steal) = if policy == Policy::Steal { (&a.taken_from, true) } else { (&a.clashes, false) };
        if holders.is_empty() {
            return;
        }
        let label = env.holder_labels(holders);
        let text = if steal {
            fill!(env, chord_was_removed_from_label, ("chord", &chord), ("label", &label))
        } else {
            fill!(env, also_used_by_label, ("label", &label))
        };
        let goto = holders.first().map(|h| h.command.clone());
        self.message = Some(Message { text, refused: false, goto, undo: policy == Policy::Steal, chord: Some(chord) });
    }

    /// Take It.
    pub(crate) fn take_it(&mut self, env: &mut Env) {
        if let Some(c) = self.accept_conflict(env) {
            self.apply_and_say(env, &c.command, c.old, c.binding, Policy::Steal);
        }
    }

    /// Accept and Go to Conflict.
    pub(crate) fn take_it_and_go(&mut self, env: &mut Env) {
        if let Some(c) = self.accept_conflict(env) {
            let first = c.holders.first().map(|h| h.command.clone());
            if self.apply_and_say(env, &c.command, c.old, c.binding, Policy::Steal)
                && let Some(holder) = first
            {
                self.go_to(env, &holder);
            }
        }
    }

    /// Keep Both.
    pub(crate) fn keep_both(&mut self, env: &mut Env) {
        if !env.options.allow_keep {
            return;
        }
        if let Some(c) = self.accept_conflict(env) {
            self.apply_and_say(env, &c.command, c.old, c.binding, Policy::Keep);
        }
    }

    /// The pending conflict the user can answer while no question or import review is open.
    pub(crate) fn visible_conflict(&self, env: &Env) -> Option<&ConflictBar> {
        self.conflict.as_ref().filter(|conflict| {
            !self.modal() && (conflict.before.is_none() || (env.options.editable && !self.is_recording() && !env.has_app_tab(self.tab)))
        })
    }

    fn accept_conflict(&mut self, env: &Env) -> Option<ConflictBar> {
        self.visible_conflict(env)?;
        let conflict = self.conflict.take()?;
        if let Some(before) = &conflict.before {
            let holders = editor::holders(env.keymap, &conflict.command, &conflict.binding);
            if holders != conflict.holders || ConflictBasis::of(env.keymap, &conflict.command, &holders) != *before {
                self.refuse(word!(env, the_shortcuts_changed_try_replacing_again));
                return None;
            }
            if let (Some(accept), Some(command)) = (&env.options.accept, env.keymap.bindable(&conflict.command))
                && let Err(text) = accept(command, &conflict.binding)
            {
                self.refuse(text);
                return None;
            }
        }
        Some(conflict)
    }

    /// ✕ on the conflict bar: nothing was applied, so nothing changes.
    pub(crate) fn dismiss_conflict(&mut self) {
        self.conflict = None;
    }

    // ---- Edits ----

    /// After any edit: drop the conflict bar, refresh the field's holders, report Changed.
    fn edited(&mut self, env: &Env) {
        self.changed = true;
        // Another edit puts a cell with a pending chord back to its key.
        self.pending = None;
        self.last_change = Some(Toggle::Undo);
        // The picked row is a position among the command's keys, which the edit may have moved.
        self.keys_pick = None;
        self.conflict = None;
        if let Some(f) = self.field.take() {
            self.set_field(env, f.command, f.binding.trigger);
        }
    }

    /// Runs one session edit; true when it changed something.
    fn edit(&mut self, env: &mut Env, f: impl FnOnce(&mut EditSession, &mut Keymap) -> bool) -> bool {
        self.message = None;
        let km = &mut *env.keymap;
        let done = f(self.session.get_or_insert_with(|| EditSession::begin(km)), km);
        if done {
            self.edited(env);
        }
        done
    }

    /// Runs one session edit of `command` alone, with the app's rule for it; true when it changed something.
    fn edit_command(&mut self, env: &mut Env, command: &CommandRef, f: impl FnOnce(&mut EditSession, &mut Keymap) -> bool) -> bool {
        self.message = None;
        let session = self.session.get_or_insert_with(|| EditSession::begin(env.keymap));
        let done = of_command(env, command, |km| f(session, km));
        if done {
            self.edited(env);
        }
        done
    }

    /// × on a chip, or Remove.
    pub(crate) fn remove(&mut self, env: &mut Env, command: &CommandRef, binding: &Binding) {
        self.message = None;
        if self.reporting {
            self.report_edit(command, BindingEdit::Remove(binding.clone()));
            return;
        }
        let session = self.session.get_or_insert_with(|| EditSession::begin(env.keymap));
        let result = of_command(env, command, |km| session.edit(km, |km| km.try_remove(command, binding)));
        match result {
            Ok(true) => self.edited(env),
            Ok(false) => {}
            Err(error) => self.refuse(assign_error(env, &error)),
        }
    }

    /// Remove in [`Layout::CommandLists`]: takes away the key picked among the selected command's keys.
    pub(crate) fn remove_picked(&mut self, env: &mut Env) {
        let (Some(command), Some(at)) = (self.selected.clone(), self.keys_pick) else { return };
        if let Some(binding) = env.keymap.bindings(&command).get(at).cloned() {
            self.remove(env, &command, &binding);
        }
    }

    /// Clear: no shortcut.
    pub(crate) fn clear(&mut self, env: &mut Env, command: &CommandRef) {
        if self.reporting {
            self.message = None;
            self.report_edit(command, BindingEdit::Clear);
            return;
        }
        self.edit_command(env, command, |s, km| s.clear(km, command));
    }

    /// Use Default, ↺. With [`CellEdit::Pending`] and one default chord, the chord waits in the command's first cell
    /// (its add cell when it has no key) as a pressed one would, with the warning when another command holds it; Accept
    /// gives the command its defaults and takes the chord from that command. Otherwise the defaults come back at once.
    pub(crate) fn use_default(&mut self, env: &mut Env, command: &CommandRef) {
        if self.reporting {
            self.message = None;
            self.report_edit(command, BindingEdit::Default);
            return;
        }
        let defaults = env.keymap.default_bindings(command);
        if self.holds_pending(env)
            && env.options.editable
            && let [default] = defaults.as_slice()
            && !default.trigger.is_click()
        {
            self.message = None;
            let old = env.keymap.bindings(command).into_iter().find(|binding| !binding.trigger.is_click());
            self.hold_binding(env, command.clone(), old, default.clone(), true);
            return;
        }
        // A gesture's default clicks are its own: restoring them takes them from the commands that hold them now, in
        // the same step.
        let gesture = env.keymap.bindable(command).is_some_and(|b| b.kind.is_gesture());
        self.edit_command(env, command, |s, km| {
            s.edit(km, |km| {
                let mut changed = km.reset(command);
                if gesture {
                    for binding in km.bindings(command).into_iter().filter(|binding| binding.trigger.is_click()) {
                        for holder in editor::holders(km, command, &binding) {
                            changed |= km.remove(&holder.command, &holder.binding);
                        }
                    }
                }
                changed
            })
        });
    }

    /// Whether Use Default does anything.
    pub(crate) fn can_use_default(env: &Env, command: &CommandRef) -> bool {
        env.keymap.overrides().get(&command.key()).is_some()
    }

    /// Reset All…: asks first, on the shortcuts page when an app tab is shown.
    pub(crate) fn ask_reset_all(&mut self) {
        self.set_tab(None);
        self.prompt = Some(Prompt::ResetAll);
    }

    /// Restores every default: the dialog's answer to Reset All…, and the page's Reset All, which reports at once.
    pub(crate) fn reset_all(&mut self, env: &mut Env) {
        if self.reporting {
            self.message = None;
            self.reset_reported = true;
            return;
        }
        self.edit(env, |s, km| {
            let before = km.overrides().clone();
            s.reset_all(km);
            *km.overrides() != before
        });
    }

    pub(crate) fn undo(&mut self, env: &mut Env) {
        if self.edit(env, |s, km| s.undo(km)) {
            self.last_change = Some(Toggle::Redo);
        }
    }

    pub(crate) fn redo(&mut self, env: &mut Env) {
        if self.edit(env, |s, km| s.redo(km)) {
            self.last_change = Some(Toggle::Undo);
        }
    }

    /// [`UndoButtons::Toggle`](super::UndoButtons::Toggle)'s button: undoes the last change, or redoes it after that.
    pub(crate) fn toggle(&mut self, env: &mut Env) {
        match self.last_change {
            Some(Toggle::Undo) => self.undo(env),
            Some(Toggle::Redo) => self.redo(env),
            None => {}
        }
    }

    /// Whether the toggling button has a change to step.
    pub(crate) fn can_toggle(&self) -> bool {
        match self.last_change {
            Some(Toggle::Undo) => self.can_undo(),
            Some(Toggle::Redo) => self.can_redo(),
            None => false,
        }
    }

    /// Whether the toggling button reads Redo: its last step undid the change.
    pub(crate) fn toggle_redoes(&self) -> bool {
        self.last_change == Some(Toggle::Redo)
    }

    pub(crate) fn can_undo(&self) -> bool {
        self.session.as_ref().is_some_and(EditSession::can_undo)
    }

    pub(crate) fn can_redo(&self) -> bool {
        self.session.as_ref().is_some_and(EditSession::can_redo)
    }

    // ---- Hold Shortcuts ----

    /// The Hold Shortcuts switch: the setting and the keymap's holds in one step. The setting is not an override, so
    /// Cancel restores it and Undo does not; a hold being recorded or waiting in the conflict bar is dropped when
    /// holds go off.
    pub(crate) fn set_holds_on(&mut self, env: &mut Env, on: bool) {
        let Some(setting) = env.holds.as_deref_mut() else { return };
        if setting.on == on {
            return;
        }
        setting.on = on;
        env.keymap.set_holds(on);
        if !on {
            if matches!(self.recording.as_ref().map(|r| &r.target), Some(Target::HoldCell { .. })) {
                self.stop_recording();
            }
            if self.conflict.as_ref().is_some_and(|c| c.binding.trigger.is_hold()) {
                self.conflict = None;
            }
        }
        self.changed = true;
    }

    /// The hold delay, kept in the setting's range; Cancel restores it and Undo does not.
    pub(crate) fn set_hold_delay(&mut self, env: &mut Env, delay: f64) {
        let Some(setting) = env.holds.as_deref_mut() else { return };
        if !delay.is_finite() {
            return;
        }
        // `max` then `min` rather than `clamp`, which panics on a range given backwards.
        let delay = delay.max(*setting.range.start()).min(*setting.range.end());
        if delay != setting.delay {
            setting.delay = delay;
            self.changed = true;
        }
    }

    // ---- OK, Cancel, Escape, Enter ----

    /// OK: with sets, stores the overrides (a built-in's edits become a copy), then closes.
    pub(crate) fn ok(&mut self, env: &mut Env) {
        // A chord waiting in a shortcut cell is committed first; when it is refused, the dialog stays open to say why.
        let refused = self.stop_pending_recording(env);
        if std::mem::take(&mut self.left_refused) || refused {
            return;
        }
        if self.commit_pending(env) && self.message.as_ref().is_some_and(|m| m.refused) {
            return;
        }
        if let Err(e) = self.store(env) {
            let text = profile_error(env, &e);
            self.refuse(text);
            return;
        }
        self.close(Outcome::Ok);
    }

    /// Cancel, window ×, or Escape when idle: everything back as it was when the dialog opened.
    /// When that undoes edits, Changed follows, so the app rebuilds its menus (and saves, if it
    /// saved the edits live). What Save stored stays: the shortcuts and the sets go back to the last
    /// Save, and the dialog reports Ok, so the app saves them.
    pub(crate) fn cancel(&mut self, env: &mut Env) {
        // Each edit of the command lists is applied at once and has no Cancel, so closing keeps them.
        if env.options.layout == Layout::CommandLists {
            self.ok(env);
            return;
        }
        let (mut undone, mut saved) = (false, false);
        if let Some(opened) = self.opened.take() {
            saved = opened.saved;
            // The dialog host asks for the saved answer again when it drops this one, as it does when the parent closes
            // in the same pass.
            self.opened = saved.then(|| opened.clone());
            undone = *env.keymap.overrides() != opened.overrides;
            env.keymap.set_overrides(opened.overrides);
            if let (Some((p, _)), Some(profiles)) = (env.sets.as_mut(), opened.profiles) {
                undone |= **p != profiles;
                **p = profiles;
            }
            if let (Some(setting), Some(was)) = (env.holds.as_deref_mut(), opened.holds) {
                undone |= *setting != was;
                env.keymap.set_holds(was.on);
                *setting = was;
            }
        }
        self.close(if saved { Outcome::Ok } else { Outcome::Cancel });
        self.changed = undone;
    }

    /// What Cancel goes back to, once Save stored something; also after Cancel went back to it.
    pub(super) fn saved(&self) -> Option<&Opened> {
        self.opened.as_ref().filter(|opened| opened.saved)
    }

    /// After Save stored the edits: Cancel goes back to the shortcuts and the sets as they are now. The hold setting is
    /// no part of a set, so Cancel still puts it back as it was when the dialog opened.
    fn keep_saved(&mut self, env: &Env) {
        let Some((profiles, _)) = env.sets.as_ref() else { return };
        if let Some(opened) = self.opened.as_mut() {
            opened.profiles = Some((**profiles).clone());
            opened.overrides = env.keymap.overrides().clone();
            opened.saved = true;
        }
    }

    fn close(&mut self, outcome: Outcome) {
        self.phase = Phase::Closed;
        self.recording = None;
        self.pending = None;
        self.conflict = None;
        self.prompt = None;
        // Ok and Cancel cover every edit.
        self.changed = false;
        self.outcome = Some(outcome);
    }

    /// Escape closes the innermost open editor, bar, or prompt, or cancels the dialog. The view handles text fields
    /// and dropdowns. On an app tab, Escape skips the hidden conflict bar, set form, and New Shortcut field.
    pub(crate) fn escape(&mut self, env: &mut Env) {
        let on_app_tab = env.has_app_tab(self.tab);
        if self.recording.is_some() {
            self.stop_recording();
        } else if self.prompt.is_some() {
            self.prompt = None;
        } else if self.review.is_some() {
            // A set form under the review waits for it.
            self.review = None;
        } else if self.pending.is_some() {
            self.pending = None;
        } else if !on_app_tab && self.visible_conflict(env).is_some() {
            self.conflict = None;
        } else if self.set_form.is_some() && !on_app_tab {
            self.set_form = None;
        } else if self.field.is_some() && !on_app_tab {
            self.field = None;
        } else {
            self.cancel(env);
        }
    }
}

impl DialogState {
    // ---- Sets ----

    /// Whether the keymap's overrides differ from the stored active set.
    pub(crate) fn is_modified(env: &Env) -> bool {
        env.sets.as_ref().is_some_and(|(p, b)| p.active_overrides(b) != env.keymap.overrides())
    }

    fn custom_name(env: &Env) -> String {
        env.custom_set_name()
    }

    /// Gives a set that shares its name with a new built-in another name, as every change to the sets does, and reports
    /// it: called before the change, so that it is reported also when the change is refused.
    fn reconcile_sets(&mut self, env: &mut Env) {
        self.check_set_targets(env);
        if let Some((p, b)) = env.sets.as_mut() {
            self.changed |= p.reconcile(b);
        }
        self.check_set_targets(env);
    }

    /// Marks missing targets so a later set with the same name is safe.
    pub(crate) fn check_set_targets(&mut self, env: &Env) {
        if let Some(SetForm { kind: SetFormKind::Rename { from, gone }, .. }) = &mut self.set_form
            && let Some((p, _)) = env.sets.as_ref()
        {
            *gone |= !p.sets().contains_key(from);
        }
        if let Some(SetForm { kind: SetFormKind::New { based_on: Some(target), gone, .. }, .. }) = &mut self.set_form {
            *gone |= !target.exists(env);
        }
        if let Some(Prompt::DeleteSet { set, gone }) = &mut self.prompt {
            *gone |= env.sets.as_ref().is_none_or(|(p, _)| !p.sets().contains_key(set));
        }
        if let Some(Prompt::SaveChanges { then, .. }) = &mut self.prompt {
            then.check_target(env);
        }
    }

    /// Stores the overrides in the active set; a built-in's edits become a new set.
    fn store(&mut self, env: &mut Env) -> Result<(), ProfileError> {
        if !Self::is_modified(env) {
            return Ok(());
        }
        let custom = Self::custom_name(env);
        self.reconcile_sets(env);
        if let Some((p, b)) = env.sets.as_mut() {
            p.store(env.keymap.overrides().clone(), b, &custom)?;
            self.changed = true;
        }
        Ok(())
    }

    /// Makes `name` active and loads it, with a fresh undo history.
    fn load_set(&mut self, env: &mut Env, name: &str) -> Result<(), ProfileError> {
        self.reconcile_sets(env);
        let Some((p, b)) = env.sets.as_mut() else { return Err(ProfileError::NotFound) };
        p.select(name, b)?;
        self.load_active(env);
        Ok(())
    }

    /// Loads the active set (no overrides when none is left), with a fresh undo history.
    fn load_active(&mut self, env: &mut Env) {
        if let Some((p, b)) = env.sets.as_ref() {
            env.keymap.set_overrides(p.active_overrides(b).clone());
        }
        self.session = Some(EditSession::begin(env.keymap));
        self.last_change = None;
        self.recording = None;
        self.pending = None;
        self.conflict = None;
        self.field = None;
        self.prompt = None;
        self.changed = true;
    }

    /// A prompt or the import review is open: the set row, the table and the edit actions wait.
    pub(crate) fn modal(&self) -> bool {
        self.prompt.is_some() || self.review.is_some()
    }

    /// Whether the user could edit a shortcut now: the dialog is editable and shown, no prompt, review or
    /// recording is open, and the shortcuts page is on screen rather than an app tab.
    pub(crate) fn can_edit(&self, env: &Env) -> bool {
        env.options.editable && self.is_showing() && !self.modal() && !self.is_recording() && !env.has_app_tab(self.tab)
    }

    fn report(&mut self, env: &Env, result: Result<(), ProfileError>) {
        match result {
            Ok(()) => self.message = None,
            Err(e) => self.refuse(profile_error(env, &e)),
        }
    }

    /// The set picker. With unsaved edits it asks to save them first.
    pub(crate) fn switch_set(&mut self, env: &mut Env, name: &str) {
        self.prompt = None;
        let target = SetTarget::new(env, name.to_owned());
        self.after_save_prompt(env, Then::Switch(target));
    }

    /// New Set…: copies the current shortcuts or a named set. A missing base or a taken name is refused
    /// before any prompt to save. With `saves`, Cancel keeps the new set.
    pub(crate) fn new_set(&mut self, env: &mut Env, name: &str, based_on: Option<&SetTarget>, gone: bool, saves: bool) {
        if gone || based_on.is_some_and(|target| !target.exists(env)) {
            self.refuse(profile_error(env, &ProfileError::NotFound));
            return;
        }
        if Self::name_taken(env, name) {
            self.refuse(profile_error(env, &ProfileError::NameTaken));
            return;
        }
        let then = Then::NewSet { name: name.to_string(), based_on: based_on.cloned(), saves };
        if based_on.is_none() {
            self.run(env, then);
        } else {
            self.after_save_prompt(env, then);
        }
    }

    /// Import…: asks to save unsaved edits first, then asks the app for a file.
    pub(crate) fn request_import(&mut self, env: &mut Env) {
        self.after_save_prompt(env, Then::Import);
    }

    fn after_save_prompt(&mut self, env: &mut Env, then: Then) {
        if Self::is_modified(env)
            && let Some((p, b)) = env.sets.as_ref()
        {
            self.prompt = Some(Prompt::SaveChanges { set: p.active_name(b).to_string(), then });
            return;
        }
        self.run(env, then);
    }

    fn run(&mut self, env: &mut Env, mut then: Then) {
        if matches!(then, Then::Switch(_) | Then::NewSet { .. }) {
            self.reconcile_sets(env);
            then.check_target(env);
        }
        let result = match then {
            Then::Switch(target) => self.load_set(env, &target.name),
            Then::NewSet { name, based_on, saves } => {
                // Saving edits to a built-in first can have made a set of this name.
                let taken = Self::name_taken(env, &name);
                let made = match (env.sets.as_mut(), based_on) {
                    _ if taken => Err(ProfileError::NameTaken),
                    (None, _) => Err(ProfileError::NotFound),
                    (Some((p, b)), None) => p.save_as(&name, env.keymap.overrides().clone(), b),
                    (Some((p, b)), Some(from)) => p.duplicate(&from.name, &name, b),
                };
                let loaded = made.and_then(|n| self.load_set(env, &n));
                if saves && loaded.is_ok() {
                    self.keep_saved(env);
                }
                loaded
            }
            Then::Import => {
                let formats = std::iter::once(JSON_FORMAT).chain(env.options.import_formats.iter().map(|f| f.id)).collect();
                self.outcome = Some(Outcome::Import { formats });
                Ok(())
            }
            Then::Gone => Err(ProfileError::NotFound),
        };
        self.report(env, result);
    }

    fn name_taken(env: &Env, name: &str) -> bool {
        let (Some((p, b)), Some(name)) = (env.sets.as_ref(), set_name(name)) else { return false };
        p.taken(&name, b)
    }

    /// Renames the set the open Rename form is for to `to`. Refuses a set that is gone or whose name a built-in took.
    /// If the name is unchanged, the target keeps its name. Another set that shares its name with a new built-in
    /// can still get a new name, which is reported as a change.
    pub(crate) fn rename_set(&mut self, env: &mut Env, to: &str) {
        self.reconcile_sets(env);
        let Some(SetForm { kind: SetFormKind::Rename { from, gone }, .. }) = &self.set_form else { return };
        let result = match env.sets.as_mut() {
            Some((p, b)) if !gone || Profiles::is_builtin(from, b) => p.rename(from, to, b),
            _ => Err(ProfileError::NotFound),
        };
        if result.as_ref().is_ok_and(|name| name != from) {
            self.changed = true;
        }
        self.report(env, result.map(|_| ()));
    }

    /// Delete: asks first.
    pub(crate) fn ask_delete_set(&mut self, env: &Env) {
        if let Some((p, b)) = env.sets.as_ref() {
            let name = p.active_name(b);
            if !Profiles::is_builtin(name, b) {
                self.prompt = Some(Prompt::DeleteSet { set: name.to_string(), gone: false });
            }
        }
    }

    /// Deletes a user set, unless it is `gone`. Deleting the active set loads the one that becomes active, or no
    /// overrides when no set is left.
    fn delete_set(&mut self, env: &mut Env, name: &str, gone: bool) {
        self.reconcile_sets(env);
        let result = match env.sets.as_mut() {
            Some((p, b)) if !gone => {
                let was_active = p.active_name(b) == name;
                p.delete(name, b).map(|()| was_active)
            }
            _ => Err(ProfileError::NotFound),
        };
        match result {
            Ok(true) => self.load_active(env),
            Ok(false) => self.changed = true,
            Err(_) => {}
        }
        self.report(env, result.map(|_| ()));
    }

    /// Save: stores the edits; a built-in's become a copy. The undo history stays, and Cancel keeps what was stored.
    pub(crate) fn save_set(&mut self, env: &mut Env) {
        let result = self.store(env);
        if result.is_ok() {
            self.keep_saved(env);
        }
        self.report(env, result);
    }

    /// Revert Set: back to the stored set, as one undo step.
    pub(crate) fn revert_set(&mut self, env: &mut Env) {
        let Some(stored) = env.sets.as_ref().map(|(p, b)| p.active_overrides(b).clone()) else { return };
        self.edit(env, |s, km| {
            let before = km.overrides().clone();
            s.edit(km, |k| k.set_overrides(stored));
            *km.overrides() != before
        });
    }

    /// Export ▾ → Keyboard Shortcuts (JSON): the set as shown, edits included.
    pub(crate) fn export_set(&mut self, env: &mut Env) {
        let custom = Self::custom_name(env);
        let result = match env.sets.as_ref() {
            Some((p, b)) => {
                let mut tmp = (**p).clone();
                tmp.store(env.keymap.overrides().clone(), b, &custom).and_then(|_| {
                    let name = tmp.active_name(b).to_string();
                    tmp.export(&name, b).map(|json| (name, json))
                })
            }
            None => {
                let mut tmp = Profiles::default();
                tmp.save_as(&custom, env.keymap.overrides().clone(), &[]).and_then(|name| tmp.export(&name, &[]).map(|json| (name, json)))
            }
        };
        match result {
            Ok((name, json)) => self.outcome = Some(Outcome::Export { name, json }),
            Err(e) => self.refuse(profile_error(env, &e)),
        }
    }

    /// Export ▾ → an app format.
    pub(crate) fn export_as(&mut self, env: &Env, format: &'static str) {
        let name = match env.sets.as_ref() {
            Some((p, b)) => p.active_name(b).to_string(),
            None => Self::custom_name(env),
        };
        self.outcome = Some(Outcome::ExportAs { format, name, keymap: Box::new(env.keymap.clone()) });
    }

    /// A craft-keymap JSON set the app read: a new set, loaded; without sets its overrides replace
    /// the keymap's as one undo step.
    pub(crate) fn import_json(&mut self, env: &mut Env, text: &str) -> Result<String, ProfileError> {
        self.check_set_targets(env);
        let result = match env.sets.as_mut() {
            Some((p, b)) => {
                let before: Vec<String> = p.sets().keys().cloned().collect();
                let imported = p.import(text, b);
                // An import refused for want of room can still have given a set another name.
                self.changed |= !p.sets().keys().eq(&before);
                self.check_set_targets(env);
                imported.and_then(|name| self.load_set(env, &name).map(|()| name))
            }
            None => {
                let mut tmp = Profiles::default();
                let name = tmp.import(text, &[]);
                if name.is_ok() {
                    let overrides = tmp.active_overrides(&[]).clone();
                    self.edit(env, |s, km| {
                        s.edit(km, |k| k.set_overrides(overrides));
                        true
                    });
                }
                name
            }
        };
        if let Err(e) = &result {
            self.refuse(profile_error(env, e));
        }
        result
    }

    /// Summarize…: every command with a shortcut, as HTML and plain text.
    pub(crate) fn summarize(&mut self, env: &Env) {
        let title = env.title();
        let (name, heading) = match env.sets.as_ref() {
            Some((p, b)) => {
                let name = p.active_name(b).to_string();
                let heading = fill!(env, title_set, ("title", &title), ("set", &env.shown_set_label(&name)));
                (name, heading)
            }
            None => (title.clone(), title),
        };
        let html = summary::html_in(env.keymap, env.text, &heading);
        let text = summary::text_in(env.keymap, env.text, &heading);
        self.outcome = Some(Outcome::Summary { name, html, text });
    }

    /// Answers the open prompt.
    pub(crate) fn answer(&mut self, env: &mut Env, answer: Answer) {
        self.check_set_targets(env);
        let Some(prompt) = self.prompt.take() else { return };
        match (prompt, answer) {
            (_, Answer::Cancel) => {}
            (Prompt::ResetAll, Answer::Yes) => self.reset_all(env),
            (Prompt::DeleteSet { set, gone }, Answer::Yes) => self.delete_set(env, &set, gone),
            (Prompt::SaveChanges { .. }, Answer::Yes | Answer::No) if env.sets.is_none() => {
                self.refuse(profile_error(env, &ProfileError::NotFound));
            }
            // The app made another set active meanwhile: the edits are over that one now, so the question names it.
            (Prompt::SaveChanges { set, then }, Answer::Yes | Answer::No) if env.sets.as_ref().is_some_and(|(p, b)| p.active_name(b) != set) => {
                self.after_save_prompt(env, then);
            }
            (Prompt::SaveChanges { then, .. }, Answer::Yes) => match self.store(env) {
                Ok(()) => {
                    self.keep_saved(env);
                    self.run(env, then);
                }
                Err(e) => self.refuse(profile_error(env, &e)),
            },
            // Don't Save reloads the stored set first, so an import does not start from the edits. It reloads the active
            // set, not the one named `set`: a new built-in can have taken that name.
            (Prompt::SaveChanges { then, .. }, Answer::No) => {
                self.reconcile_sets(env);
                self.load_active(env);
                self.run(env, then);
            }
            (Prompt::ResetAll | Prompt::DeleteSet { .. }, Answer::No) => {}
        }
    }

    // ---- Import review ----

    /// Opens the review of `set` on the shortcuts page, also when an app tab is shown.
    pub(crate) fn review_import(&mut self, env: &mut Env, set: ForeignSet, options: ImportOptions) {
        self.set_tab(None);
        let plan = import::plan(&set, env.keymap, &options);
        let name = plan.report.set.clone().unwrap_or_else(|| word!(env, imported));
        self.stop_recording();
        self.conflict = None;
        let included = vec![true; set.entries.len()];
        self.review = Some(Review { set, options, plan, name, done: None, included, search: String::new() });
    }

    /// Starts the review from `start` and re-plans.
    pub(crate) fn set_start(&mut self, env: &Env, start: Start) {
        let Some(r) = &mut self.review else { return };
        r.options.start = start;
        r.replan(env.keymap);
    }

    /// Imports entry `entry` or leaves it out, and re-plans.
    pub(crate) fn include(&mut self, env: &Env, entry: usize, on: bool) {
        let Some(r) = &mut self.review else { return };
        let Some(flag) = r.included.get_mut(entry) else { return };
        *flag = on;
        r.replan(env.keymap);
    }

    /// Picks `command` for entry `entry` (`None` is No equivalent), re-plans and reports the answer.
    pub(crate) fn pick_target(&mut self, env: &Env, entry: usize, command: Option<CommandRef>) {
        let Some(r) = &mut self.review else { return };
        let Some(key) = r.set.entries.get(entry).map(ForeignEntry::remember_key) else { return };
        r.options.remembered.insert(key, command);
        r.replan(env.keymap);
        self.report_answers();
    }

    /// Answers the undecided `code` (`None` is No equivalent), re-plans and reports the answer.
    pub(crate) fn answer_code(&mut self, env: &Env, code: String, answer: Option<String>) {
        let Some(r) = &mut self.review else { return };
        r.options.codes.insert(code, answer);
        r.replan(env.keymap);
        self.report_answers();
    }

    /// Every answer the review holds, for the app to keep for later imports.
    fn report_answers(&mut self) {
        if let Some(r) = &self.review {
            self.outcome = Some(Outcome::Remembered { targets: r.options.remembered.clone(), codes: r.options.codes.clone() });
        }
    }

    /// Import as New Set (with sets), else applies the plan to the keymap as one undo step.
    pub(crate) fn import_reviewed(&mut self, env: &mut Env) {
        if !env.options.editable {
            return;
        }
        let Some(mut r) = self.review.take() else { return };
        self.reconcile_sets(env);
        let result = match env.sets.as_mut() {
            Some((p, b)) => p.import_plan(&r.plan, env.keymap, Some(&r.name), b),
            None => {
                let plan = &r.plan;
                let mut report = None;
                self.edit(env, |s, km| {
                    report = Some(s.edit(km, |k| plan.apply(k)));
                    true
                });
                Ok((r.name.clone(), report.unwrap_or_default()))
            }
        };
        match result {
            Ok((name, report)) => {
                if env.sets.is_some()
                    && let Err(e) = self.load_set(env, &name)
                {
                    self.refuse(profile_error(env, &e));
                }
                r.done = Some((name, report));
            }
            Err(e) => self.refuse(profile_error(env, &e)),
        }
        self.review = Some(r);
    }

    pub(crate) fn close_review(&mut self) {
        self.review = None;
    }
}

/// `binding` as [`Options::stored_key`] stores it for `command`.
fn stored(env: &Env, command: &CommandRef, binding: Binding) -> Binding {
    match (&env.options.stored_key, env.keymap.bindable(command)) {
        (Some(rule), Some(def)) => rule(def, binding),
        _ => binding,
    }
}

/// Runs `f`, an edit of `command` alone, then the app's rule for such an edit ([`Options::after_edit`]) when the edit
/// changed the keymap. The rule's change joins the edit's undo step: an undo step holds the overrides from before
/// the edit, and the redo step the overrides undo leaves.
fn of_command<R>(env: &mut Env, command: &CommandRef, f: impl FnOnce(&mut Keymap) -> R) -> R {
    let Some(rule) = &env.options.after_edit else { return f(env.keymap) };
    let before = env.keymap.clone();
    let out = f(env.keymap);
    if env.keymap.overrides() != before.overrides() {
        rule(env.keymap, command, &before);
    }
    out
}

fn assign_error(env: &Env, e: &AssignError) -> String {
    match e {
        AssignError::Reserved(t) => fill!(env, chord_is_reserved_by_the_system, ("chord", &env.chord_text(t))),
        AssignError::TooMany => fill!(env, a_command_can_have_at_most, ("n", &env.options.binding_cap().to_string())),
        AssignError::UnknownScope(s) => fill!(env, the_scope_scope_is_unknown, ("scope", s.as_str())),
        AssignError::Full => word!(env, too_many_shortcuts_are_assigned),
        AssignError::Unstorable { command, trigger } => {
            fill!(env, shortcut_cannot_be_saved_in_its_scope, ("chord", &env.chord_text(trigger)), ("command", &env.label(command)))
        }
        AssignError::UnknownCommand => word!(env, this_command_is_unknown),
        AssignError::Taken(holders) => fill!(env, also_used_by_label, ("label", &env.holder_labels(holders))),
        AssignError::NotHoldable(t) => fill!(env, not_holdable, ("chord", &env.chord_text(t))),
        _ => e.to_string(),
    }
}

/// Why a binding text does not parse, translated.
pub(crate) fn binding_error(env: &Env, e: &BindingError) -> String {
    match e {
        BindingError::TooLong => word!(env, the_shortcut_is_too_long),
        BindingError::Scope => word!(env, the_scope_name_is_not_valid),
        BindingError::Trigger(e) => match e {
            ParseError::Empty => word!(env, empty_shortcut),
            ParseError::TooLong => word!(env, the_shortcut_is_too_long),
            ParseError::MissingKey => word!(env, the_shortcut_has_no_key),
            ParseError::UnknownKey(k) => fill!(env, unknown_key_key, ("key", k)),
            ParseError::UnknownModifier(m) => fill!(env, unknown_modifier_key, ("key", m)),
            ParseError::DuplicateModifier(m) => fill!(env, modifier_key_given_twice, ("key", m)),
            ParseError::Sequence => word!(env, key_sequences_are_not_supported),
            _ => e.to_string(),
        },
        _ => e.to_string(),
    }
}

fn profile_error(env: &Env, e: &ProfileError) -> String {
    match e {
        ProfileError::BadName => word!(env, the_name_is_empty_too_long),
        ProfileError::NameTaken => word!(env, a_set_with_this_name_exists),
        ProfileError::NotFound => word!(env, the_set_was_not_found),
        ProfileError::BuiltIn => word!(env, built_in_sets_cannot_be_changed),
        ProfileError::TooMany => word!(env, there_are_too_many_sets),
        ProfileError::BadFile => word!(env, this_is_not_a_shortcut_set),
        ProfileError::WrongFormat => word!(env, this_is_not_a_craft_keymap),
        ProfileError::NewerVersion(v) => fill!(env, this_file_is_from_a_newer, ("n", &v.to_string())),
        ProfileError::TooLarge => word!(env, the_file_is_too_large),
        _ => e.to_string(),
    }
}
