//! `ActionsPanel`: the whole panel, its state, output and events.

use std::cell::RefCell;
use std::collections::BTreeSet;

use craft_behavior::GestureId;
use craft_keymap::{Chord, Key, Mods, Platform};
use craft_ui::contract::{NoValue, Outcome, Props as _, ShowContainer as _, SweepApply};
use craft_ui::layout_components::Stack;
use craft_ui::list::ListWords;
use craft_ui::runtime::env::Env;
use craft_ui::runtime::memory::Remember as _;
use egui::{Response, Ui};

use super::body::{Body, show_body};
use super::footer::show_footer;
use super::menu::{OpenMenu, show_menu};
use super::words::ActionsWords;
use crate::actions::{Action, ActionColor, ActionList, ActionStep};

use super::body::ActionMove;

/// What the panel asks of the app while it draws: words and state the list does not hold.
pub trait ActionsHost {
    /// A step's label in the tree ("Levels", "Play Action “Sharpen”"), from the app's command
    /// catalogue.
    fn step_label(&self, step: &ActionStep) -> String;

    /// Whether playback can show a dialog for step `step` of `action` (indices in the list): a step without one has no
    /// dialog cell and does not count in the dialog cell of its action or set. Asked for every step of a shown row in
    /// each pass, so an app with a costly answer keeps it until the list's revision moves. True by default.
    fn has_dialog(&self, action: usize, step: usize) -> bool {
        let _ = (action, step);
        true
    }

    /// The action's keyboard shortcut, if it has one (the app's `actions.play:<name>`
    /// override). None by default.
    fn shortcut(&self, action: &Action) -> Option<ShortcutChoice> {
        let _ = action;
        None
    }

    /// The action being recorded into, if a recording runs. None by default.
    fn recording(&self) -> Option<usize> {
        None
    }

    /// The steps recorded into `action` but not yet appended to it (the journal since the
    /// recording started), shown after its steps. None by default.
    fn pending_steps(&self, action: usize) -> &[ActionStep] {
        let _ = action;
        &[]
    }

    /// An action is playing: the panel takes no edits (renames, moves, toggles) while it plays. The cancel of a toggle
    /// sweep that began before it still reaches the app. False by default.
    fn playing(&self) -> bool {
        false
    }

    /// Delete takes no row while a recording runs: the footer's Delete, the Delete key, a row dropped on Delete and the
    /// panel menu's Delete (with [`ActionsMenuFacts::locks_delete_while_recording`](super::ActionsMenuFacts::locks_delete_while_recording))
    /// are off, steps included. False by default, when a step can still be deleted while recording.
    fn locks_delete_while_recording(&self) -> bool {
        false
    }
}

impl ActionsSettings {
    /// Settings with Button Mode `button_mode` and `collapsed_sets` shown collapsed.
    pub fn new(button_mode: bool, collapsed_sets: Vec<String>) -> Self {
        Self { button_mode, collapsed_sets }
    }
}

/// The Actions panel's persisted section: Button Mode and the collapsed sets.
/// Selection and expansion are not persisted.
#[derive(
    Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize, craft_ui::contract::MemoProps, craft_ui::contract::PlainData,
)]
#[serde(default, rename_all = "camelCase")]
#[non_exhaustive]
pub struct ActionsSettings {
    /// Button Mode: each action is a coloured button that plays it.
    pub button_mode: bool,
    /// The sets shown collapsed.
    pub collapsed_sets: Vec<String>,
}

/// A row of the tree: a set header, an action or one of its steps. Also the selection (one row at
/// a time) and the list's key.
#[derive(Clone, Debug, PartialEq, Eq, Hash, craft_ui::contract::MemoProps, craft_ui::contract::PlainData)]
#[non_exhaustive]
pub enum ActionSelection {
    /// The set header of this name.
    Set(String),
    /// The action at this index.
    Action(usize),
    /// Step `.1` of action `.0` (pending steps of a recording follow the action's own).
    Step(usize, usize),
}

/// What the panel keeps between passes. The app holds it beside the [`ActionList`]; only
/// `settings` is persisted.
///
/// The panel remaps `selected` and `expanded` itself when it reports a [`Reorder`](ActionsEvent::Reorder)
/// that moves a row, since it owns them. After a [`Delete`](ActionsEvent::Delete) the
/// app clears `selected` (the panel cannot tell which rows the delete removed).
#[derive(Clone, Debug, Default, PartialEq, Eq, craft_ui::contract::MemoProps, craft_ui::contract::PlainData)]
#[non_exhaustive]
pub struct ActionsPanelState {
    /// The persisted section.
    pub settings: ActionsSettings,
    /// The selected row (one at most).
    pub selected: Option<ActionSelection>,
    /// The expanded actions, by [`expand_key`](Self::expand_key): the name for the first action of
    /// a name, so expansion survives moves. The panel moves the keys along when it reports a
    /// [`Reorder`](ActionsEvent::Reorder); before deleting an action the app calls
    /// [`remove_expanded`](Self::remove_expanded), around renaming one
    /// [`rename_expanded`](Self::rename_expanded).
    pub expanded: BTreeSet<String>,
    /// The sets a shift-click selected, from the current set to the clicked one, in the set order; empty when there is
    /// no range.
    pub selected_sets: Vec<String>,
}

impl ActionsPanelState {
    /// The key of the action at `index` in [`expanded`](Self::expanded): its name for the first
    /// action of that name in the list, so two actions that share a name open and close on their
    /// own. Each later one, and a name holding U+001F, is U+001F, its count, U+001F and the name
    /// (`Foo`, then U+001F `2` U+001F `Foo` …): no name is such a key. `None` past the list.
    pub fn expand_key(list: &ActionList, index: usize) -> Option<String> {
        let names: Vec<&str> = list.actions().iter().map(|action| action.name.as_str()).collect();
        key_in(&names, index)
    }

    /// Moves the expansion along with the action at `from` going to `to` (an index after the
    /// removal, as [`ActionList::move_action`]); `list` is the list before the move.
    pub fn move_expanded(&mut self, list: &ActionList, from: usize, to: usize) {
        self.follow(list, |rows| {
            if from < rows.len() && to < rows.len() {
                let row = rows.remove(from);
                rows.insert(to, row);
            }
        });
    }

    /// Forgets the expansion of the action at `index` and keeps the others' when it is deleted;
    /// `list` is the list before the delete.
    pub fn remove_expanded(&mut self, list: &ActionList, index: usize) {
        self.follow(list, |rows| {
            if index < rows.len() {
                rows.remove(index);
            }
        });
    }

    /// Keeps every action's expansion, the renamed one's and its old and new namesakes', when the
    /// action at `index` is renamed to `name`; `list` is the list before the rename.
    pub fn rename_expanded<'a>(&mut self, list: &'a ActionList, index: usize, name: &'a str) {
        self.follow(list, |rows| {
            if let Some(row) = rows.get_mut(index) {
                row.0 = name.trim();
            }
        });
    }

    /// Rekeys [`expanded`](Self::expanded) after `edit` reorders, renames or removes the rows of
    /// `list` (each a name and whether it is expanded), so a namesake's count follows its action.
    pub(super) fn follow<'a>(&mut self, list: &'a ActionList, edit: impl FnOnce(&mut Vec<(&'a str, bool)>)) {
        let names: Vec<&str> = list.actions().iter().map(|action| action.name.as_str()).collect();
        let mut rows = Vec::with_capacity(names.len());
        for (index, name) in names.iter().enumerate() {
            let key = key_in(&names, index);
            rows.push((*name, key.is_some_and(|key| self.expanded.remove(&key))));
        }
        edit(&mut rows);
        let after: Vec<&str> = rows.iter().map(|(name, _)| *name).collect();
        for (index, (_, open)) in rows.iter().enumerate() {
            if let Some(key) = key_in(&after, index).filter(|_| *open) {
                self.expanded.insert(key);
            }
        }
    }

    /// Whether the action at `index` is expanded.
    pub fn is_expanded(&self, list: &ActionList, index: usize) -> bool {
        Self::expand_key(list, index).is_some_and(|key| self.expanded.contains(&key))
    }

    /// Expands (`open`) or collapses the action at `index`.
    pub fn set_expanded(&mut self, list: &ActionList, index: usize, open: bool) {
        if let Some(key) = Self::expand_key(list, index) {
            if open {
                self.expanded.insert(key);
            } else {
                self.expanded.remove(&key);
            }
        }
    }
}

/// [`ActionsPanelState::expand_key`] of the row at `index` of a list with these action names.
fn key_in(names: &[&str], index: usize) -> Option<String> {
    let name = *names.get(index)?;
    let earlier = names[..index].iter().filter(|other| **other == name).count();
    Some(if earlier == 0 && !name.contains('\u{1f}') { name.to_owned() } else { format!("\u{1f}{}\u{1f}{name}", earlier + 1) })
}

/// Which step cells the rows show. A row without a cell that others of its kind have keeps the cell's room.
/// The names of sets, of the actions in a set and of the steps in an action each start at the same place, unless the
/// panel is so narrow that a row's indent gives way.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum StepCells {
    /// The include cell and the dialog cell.
    #[default]
    IncludeAndDialog,
    /// The include cell only: the dialog column is left out of the cells and the list's columns.
    Include,
    /// The include cell and the dialog cell, with a dialog cell on action and set rows as well: on when every step below
    /// that has a dialog shows it, mixed when some do. A row with no such step has no dialog cell.
    IncludeAndGroupDialog,
}

/// A function-key shortcut chosen in the context menu (Photoshop's Action Options).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct ShortcutChoice {
    /// F1 to F15: 1..=15.
    pub key: u8,
    /// Shift is part of the shortcut.
    pub shift: bool,
    /// Command (macOS) or Ctrl (elsewhere) is part of it.
    pub command: bool,
}

impl ShortcutChoice {
    /// Function key `key` (1 to 15) with the given modifiers.
    pub const fn new(key: u8, shift: bool, command: bool) -> Self {
        Self { key, shift, command }
    }

    /// The shortcut as a row shows it, in the platform's chord text: "F2" and "⇧⌘F3" on macOS,
    /// "Ctrl+Shift+F3" elsewhere.
    pub fn text(&self) -> String {
        self.chord().display(Platform::current())
    }

    /// The shortcut as a keymap chord; a key outside 1..=15 is taken as F12.
    fn chord(&self) -> Chord {
        let key = match self.key {
            1 => Key::F1,
            2 => Key::F2,
            3 => Key::F3,
            4 => Key::F4,
            5 => Key::F5,
            6 => Key::F6,
            7 => Key::F7,
            8 => Key::F8,
            9 => Key::F9,
            10 => Key::F10,
            11 => Key::F11,
            13 => Key::F13,
            14 => Key::F14,
            15 => Key::F15,
            _ => Key::F12,
        };
        Chord::new(Mods { cmd: self.command, shift: self.shift, ..Mods::NONE }, key)
    }
}

/// What the user did, in order. Each is one app command (PhotoCraft's `actions.*`); edits that
/// need no app logic are applied by the app with the matching [`ActionList`] call.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ActionsEvent {
    /// Play `action` from step `from` (0 for the whole action).
    #[non_exhaustive]
    Play {
        /// The action.
        action: usize,
        /// The first step.
        from: usize,
    },
    /// Start recording into `into`, or into a new action when `None` (New Action…, Create new
    /// action).
    #[non_exhaustive]
    BeginRecording {
        /// The action to record into.
        into: Option<usize>,
    },
    /// Stop recording or playing.
    StopRecording,
    /// New Action… from the panel menu: the app asks for a name, then records.
    NewAction,
    /// New Set… or Create new set: the app asks for a name ([`ActionList::new_set`]).
    NewSet,
    /// Set Options… for this set.
    SetOptions(String),
    /// Delete this row ([`ActionList::delete_action`], [`ActionList::delete_step`]; a set deletes
    /// its actions, the app confirms).
    Delete(ActionSelection),
    /// An in-place rename ended with `text` ([`ActionList::rename`]).
    #[non_exhaustive]
    Rename {
        /// The action.
        action: usize,
        /// The new name, as typed.
        text: String,
    },
    /// A row was dragged or moved by key to a place: apply it with [`ActionList::move_action`] and
    /// [`ActionList::assign_set`] for an action, [`ActionList::move_step`] for a step.
    Reorder(ActionMove),
    /// A press or sweep on the include or dialog column, as the step to apply to a cell
    /// ([`SweepStep`](craft_ui::contract::SweepStep)). `Flip` and `Restore` set the cell to the step's value as the
    /// pointer crosses it or Escape cancels the sweep; `ShowOnly` (Alt on the first press of the include column) turns
    /// every other include cell off, or on again when it is the only one on; `UndoShowOnly` puts the include cells back
    /// as they were before it. The host groups one sweep as one undo step. The cell's column
    /// [`INCLUDE_COLUMN`](super::INCLUDE_COLUMN) of a step row is
    /// [`ActionList::set_step`], of an action row [`ActionList::set_all`];
    /// [`DIALOG_COLUMN`](super::DIALOG_COLUMN) of a step row is [`ActionList::set_dialog`], of an action or set row
    /// ([`StepCells::IncludeAndGroupDialog`]) the same for each step below that has a dialog ([`ActionsHost::has_dialog`]).
    /// A mixed action or set cell counts as off, so its `Restore` carries `false`: the host keeps the flags of the steps
    /// below and puts those back. One sweep can flip a step and then the action or set that holds it, so the host keeps
    /// the flags of an action from before the first `Flip` of the sweep that changes one of them. A sweep that is
    /// canceled after the app began to play still reports a `Restore` for each cell it reported a `Flip` for. The panel
    /// does not report that a sweep ended: the host drops the kept flags at the next press, once the button is up, and
    /// when anything else changes the list, whose rows may then have other indices.
    Toggle(craft_ui::contract::SweepStep<ActionSelection>),
    /// The context menu's Color ([`ActionList::set_color`]).
    #[non_exhaustive]
    SetColor {
        /// The action.
        action: usize,
        /// The colour.
        color: ActionColor,
    },
    /// The context menu's Keyboard Shortcuts: a key with its modifiers, or `None` to remove it.
    #[non_exhaustive]
    AssignShortcut {
        /// The action.
        action: usize,
        /// The shortcut.
        choice: Option<ShortcutChoice>,
    },
    /// Insert Stop… after the selection (the app's dialog).
    InsertStop,
    /// Batch… with this action (the app's dialog).
    Batch(usize),
    /// Action Options… from an action's menu: the app's dialog for this action's name, set, function key and colour.
    ActionOptions(usize),
    /// Load Actions… (the app's file dialog).
    Load,
    /// Clear All Actions: the app asks with [`LibraryPrompt::ClearAll`](super::LibraryPrompt) and
    /// answers OK with [`ActionList::clear_all`].
    ClearAll,
    /// Reset Actions…: the app asks with [`LibraryPrompt::Reset`](super::LibraryPrompt), whose
    /// Append keeps the list ([`ActionList::reset`]).
    Reset,
    /// Replace Actions…: the app picks a file, then asks with
    /// [`LibraryPrompt::Replace`](super::LibraryPrompt) ([`ActionList::replace_all`]).
    Replace,
    /// Save Actions…, or Save Set… for one set.
    #[non_exhaustive]
    Save {
        /// The set; `None` for every action.
        set: Option<String>,
    },
    /// Duplicate this row ([`ActionList::duplicate_action`], [`ActionList::duplicate_step`],
    /// [`ActionList::duplicate_set`]): from the menu row or a row dropped on New Action.
    Duplicate(ActionSelection),
    /// Delete with a range of sets selected: the range, in one event, so the app asks one question.
    DeleteSets(Vec<String>),
    /// Record Again: replace step `step` of `action` with a new recording
    /// ([`ActionList::replace_step`]).
    #[non_exhaustive]
    RecordAgain {
        /// The action.
        action: usize,
        /// The step.
        step: usize,
    },
    /// Insert Menu Item… after the selection (the app's dialog).
    InsertMenuItem,
    /// Insert Path after the selection.
    InsertPath,
    /// Playback Options… (the app's dialog).
    PlaybackOptions,
    /// Allow Tool Recording was switched to this value.
    ToolRecording(bool),
    /// Play every action of the set in order (a selected set; an empty set plays nothing).
    PlaySet(String),
}

impl ActionsEvent {
    /// Play `action` from step `from`.
    pub fn play(action: usize, from: usize) -> Self {
        Self::Play { action, from }
    }

    /// Start recording into `into`, or into a new action when `None`.
    pub fn begin_recording(into: Option<usize>) -> Self {
        Self::BeginRecording { into }
    }

    /// An in-place rename of `action` ended with `text`.
    pub fn rename(action: usize, text: impl Into<String>) -> Self {
        Self::Rename { action, text: text.into() }
    }

    /// The context menu's Color for `action`.
    pub fn set_color(action: usize, color: ActionColor) -> Self {
        Self::SetColor { action, color }
    }

    /// The context menu's Keyboard Shortcuts for `action`: `choice`, or `None` to remove it.
    pub fn assign_shortcut(action: usize, choice: Option<ShortcutChoice>) -> Self {
        Self::AssignShortcut { action, choice }
    }

    /// Save Actions… (`None`) or Save Set… for `set`.
    pub fn save(set: Option<String>) -> Self {
        Self::Save { set }
    }
}

/// What [`ActionsPanel::show`] returns.
#[derive(Debug)]
#[must_use = "handle the events and save the settings when `settings_changed`"]
#[non_exhaustive]
pub struct ActionsPanelOutput {
    /// The panel's area.
    pub response: Response,
    /// What the user did this pass, in order.
    pub events: Vec<ActionsEvent>,
    /// The persisted [`ActionsSettings`] changed this pass (Button Mode, a set opened or
    /// closed): the app saves them.
    pub settings_changed: bool,
}

impl Outcome for ActionsPanelOutput {
    type Value = NoValue;

    fn response(&self) -> &Response {
        &self.response
    }
}

/// What the panel keeps between passes, in its root slot.
#[derive(Clone)]
pub(super) struct Session {
    /// The menu the last context request chose.
    pub(super) menu: Option<OpenMenu>,
    /// The recording action and its row count when the list was last scrolled to the latest step.
    pub(super) revealed: Option<(usize, usize)>,
    /// The readers of the include and dialog sweeps: Alt on the first press of an include sweep shows only that
    /// cell (Photoshop); the dialog column ignores Alt.
    pub(super) include: SweepApply,
    pub(super) dialog: SweepApply,
    /// The gestures of the running sweep's cells that the app was told to change.
    pub(super) pressed: BTreeSet<GestureId>,
}

impl Default for Session {
    fn default() -> Self {
        Session { menu: None, revealed: None, include: SweepApply::show_only(), dialog: SweepApply::new(), pressed: BTreeSet::new() }
    }
}

/// The Actions panel (Photoshop's Window › Actions): sets, actions and steps as a tree, the
/// include and dialog cells, in-place rename, drag to move, Button Mode, the footer and the
/// context menus. It runs nothing and changes nothing: it reads the [`ActionList`] and reports
/// [`ActionsEvent`]s.
///
/// ```ignore
/// let out = ActionsPanel::new(&mut ui_state.actions, &app.actions).host(&app_host).show(ui);
/// for event in out.events {
///     match event {
///         ActionsEvent::Play { action, from, .. } => app.play(action, from),
///         ActionsEvent::BeginRecording { into, .. } => app.record(into),
///         ActionsEvent::Rename { action, text, .. } => {
///             let before = app.actions.clone();
///             app.actions.rename(action, &text, |_, _, _| {})?;
///             ui_state.actions.rename_expanded(&before, action, &text);
///         }
///         _ => app.run_action_event(event),
///     }
/// }
/// ```
///
/// - **Rows**: a [`List`](craft_ui::list::List) in tree mode over the room above the footer:
///   loose actions first, then each set (a header with a folder icon and its action count; empty
///   sets show their header), each action (a play glyph, its name, at the end its shortcut and
///   step count, "2/3 steps" when some are off; the recording action a dot, open, its latest step
///   scrolled into view) and an open action's steps (the host's labels, dimmed when off), the
///   pending steps of a recording after them. The include and dialog cells are the list's toggle
///   columns before the label; an action with no steps has no include cell.
/// - **Pointer**: a click selects a row; a click on the disclosure toggles it (Alt opens or closes
///   all); a double click on an action's name renames it, elsewhere on an action it plays it. The
///   cells sweep down their column as one gesture. A drag moves an action (into or out of a set)
///   or a step (within or between actions), or drops it on the footer's Delete. Right-click on an
///   action or a set selects it and opens its menu: on an action Play, Record, Duplicate, Delete,
///   Action Options…, Batch…, Keyboard Shortcuts and Color; on a set New Action…, New Set…,
///   Duplicate Set, Delete Set, Set Options… and Save Set….
/// - **Keys**: the rows are one Tab stop: arrows move, Left and Right close and open, Enter plays
///   an action or toggles a set, Space toggles the include cell, F2 renames, Delete deletes the
///   selection (while recording only a step, and nothing when the host
///   [locks Delete while recording](ActionsHost::locks_delete_while_recording)), Cmd/Ctrl+] and [ move the row, Shift to the ends. The footer
///   buttons are Tab stops after the list. Edits are refused while [`ActionsHost::playing`].
/// - **Button Mode**: each action is a full-width button in its colour with its name at the reading start, set names
///   between; a click plays it once. Button Mode is off while recording.
/// - **Enabled**: `enabled(false)` disables the rows, the cells, the buttons and the footer.
/// - **Empty**: a centred notice with the Record glyph.
#[must_use = "show the panel with `show`"]
#[derive(craft_ui::contract::Pattern)]
pub struct ActionsPanel<'a> {
    state: &'a mut ActionsPanelState,
    list: &'a ActionList,
    host: Option<&'a dyn ActionsHost>,
    rename: Option<usize>,
    enabled: bool,
    step_cells: StepCells,
}

impl<'a> ActionsPanel<'a> {
    /// A panel over `list` with `state`.
    pub fn new(state: &'a mut ActionsPanelState, list: &'a ActionList) -> Self {
        Self { state, list, host: None, rename: None, enabled: true, step_cells: StepCells::default() }
    }

    /// The app's side; without one, steps show their command ids and nothing records or plays.
    pub fn host(mut self, host: &'a dyn ActionsHost) -> Self {
        self.host = Some(host);
        self
    }

    /// Opens the in-place rename of `action` this pass (the app's Rename command). Call it in the
    /// pass that handles the command.
    pub fn start_rename(mut self, action: usize) -> Self {
        self.rename = Some(action);
        self
    }

    /// Which step cells the rows show.
    pub fn step_cells(mut self, cells: StepCells) -> Self {
        self.step_cells = cells;
        self
    }

    /// Whether the panel takes input (default true).
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// Draws the tree (or the buttons) and the footer, and reports this pass's events in order:
    /// the list's, the cells', the context menu's, the footer's.
    pub fn show(self, ui: &mut Ui) -> ActionsPanelOutput {
        let ActionsPanel { state, list, host, rename, enabled, step_cells } = self;
        let env = Env::of(ui);
        let words = env.words::<ActionsWords>();
        let list_words = env.words::<ListWords>();
        let list_id = ui.scope_id().with("actions-rows");
        let settings_before = state.settings.clone();
        let events = RefCell::new(Vec::new());
        let state = RefCell::new(state);
        let body = Body { list, host, words: &words, list_words: &list_words, env: &env, list_id, step_cells };

        let shown = Stack::new()
            .fill()
            .enabled(enabled)
            .footer(|ui, _| {
                let mut state = state.borrow_mut();
                events.borrow_mut().extend(show_footer(ui, &body, &mut state));
            })
            .show(ui, |ui, stack| {
                let mut state = state.borrow_mut();
                let session = stack.memory::<Session>();
                let out = show_body(ui, &body, &mut state, session, rename);
                let menu = show_menu(ui, &body, &out.response, session);
                let mut reported = out.events;
                reported.extend(menu);
                (reported, out.selected)
            });
        // Only the real run's result comes back, so the body's events are reported once; the footer's follow them.
        let mut reported = Vec::new();
        if let Some((body_events, selected)) = shown.inner {
            reported = body_events;
            if let Some((row, sets)) = selected {
                let mut state = state.borrow_mut();
                state.selected = row;
                state.selected_sets = sets;
            }
        }
        reported.extend(events.into_inner());
        let settings_changed = state.borrow().settings != settings_before;
        ActionsPanelOutput { response: shown.output, events: reported, settings_changed }
    }
}
