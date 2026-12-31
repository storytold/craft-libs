//! The rows of the tree: the display order over the list, and one row's `ListRow`.

use std::borrow::Cow;

use craft_behavior::{ColumnKey, DisplayOrder, IconId, ItemSource};
use craft_theme::ControlSize;
use craft_theme::variant::Tone;
use craft_ui::contract::Props as _;
use craft_ui::list::{ListRow, RowInk, ToggleCell, ToggleFace, ToggleState};
use craft_ui::primitives::IconSpec;
use craft_ui::runtime::env::Label;

use super::body::Body;
use super::panel::{ActionSelection, ActionsHost, ActionsPanelState, StepCells};
use super::words::ActionsWords;
use crate::actions::{ActionInclude, ActionList};

/// The include column: a toggle on action rows (every step) and step rows.
pub const INCLUDE_COLUMN: ColumnKey = ColumnKey::new("include");
/// The dialog column: a toggle on step rows, and with [`StepCells::IncludeAndGroupDialog`] on action and set rows.
pub const DIALOG_COLUMN: ColumnKey = ColumnKey::new("dialog");
/// The column that holds the disclosure, the icon, the name and the trailing items.
pub(super) const NAME_COLUMN: ColumnKey = ColumnKey::new("name");

/// One displayed row.
struct Shown {
    key: ActionSelection,
    depth: usize,
    group: bool,
    open: bool,
}

/// The rows the tree shows this pass, in order, with their depths: loose actions, then each set
/// header and (unless collapsed) its actions; an open action's steps and its pending steps after
/// it. Built once per pass from the list, the state and the host. Every action and every set is a
/// group, so it has a disclosure even with nothing inside, as PhotoCraft's does. The recording
/// action and its set are open whatever the state says.
pub(super) struct ActionRows<'a> {
    rows: Vec<Shown>,
    list: &'a ActionList,
    host: Option<&'a dyn ActionsHost>,
    step_cells: StepCells,
}

/// Whether the set `name` shows its actions: not collapsed, or holding the action being recorded.
fn set_open(list: &ActionList, state: &ActionsPanelState, host: Option<&dyn ActionsHost>, name: &str) -> bool {
    let recording = host.and_then(|host| host.recording());
    !state.settings.collapsed_sets.iter().any(|set| set == name) || recording.is_some_and(|action| list.set_of(action) == Some(name))
}

/// Whether the action `index` shows its steps: expanded, or being recorded.
fn action_open(list: &ActionList, state: &ActionsPanelState, host: Option<&dyn ActionsHost>, index: usize) -> bool {
    host.and_then(|host| host.recording()) == Some(index) || state.is_expanded(list, index)
}

impl<'a> ActionRows<'a> {
    pub(super) fn build(body: &Body<'a>, state: &ActionsPanelState) -> Self {
        let Body { list, host, step_cells, .. } = *body;
        let mut out = Self { rows: Vec::new(), list, host, step_cells };
        let order = list.display_order();
        for &index in order.iter().filter(|&&index| list.set_of(index).is_none()) {
            out.push_action(state, index, 0);
        }
        for set in list.sets() {
            let open = set_open(list, state, host, set);
            out.rows.push(Shown { key: ActionSelection::Set(set.to_owned()), depth: 0, group: true, open });
            if open {
                for &index in order.iter().filter(|&&index| list.set_of(index) == Some(set)) {
                    out.push_action(state, index, 1);
                }
            }
        }
        out
    }

    fn push_action(&mut self, state: &ActionsPanelState, index: usize, depth: usize) {
        let open = action_open(self.list, state, self.host, index);
        self.rows.push(Shown { key: ActionSelection::Action(index), depth, group: true, open });
        if open {
            let shown = self.list.step_count(index) + self.host.map_or(0, |host| host.pending_steps(index).len());
            for step in 0..shown {
                self.rows.push(Shown { key: ActionSelection::Step(index, step), depth: depth + 1, group: false, open: false });
            }
        }
    }

    /// The keys in display order.
    pub(super) fn keys(&self) -> Vec<ActionSelection> {
        self.rows.iter().map(|row| row.key.clone()).collect()
    }

    /// Whether the row at `at` has a disclosure that is open.
    pub(super) fn is_open(&self, at: usize) -> bool {
        self.rows.get(at).is_some_and(|row| row.open)
    }

    pub(super) fn depth_at(&self, at: usize) -> usize {
        self.rows.get(at).map_or(0, |row| row.depth)
    }

    pub(super) fn is_group(&self, at: usize) -> bool {
        self.rows.get(at).is_some_and(|row| row.group)
    }

    /// Whether the row at `at` is a step the action holds (not a pending one).
    fn recorded_step(&self, at: usize) -> Option<(usize, usize)> {
        match self.rows.get(at)?.key {
            ActionSelection::Step(action, step) if step < self.list.action(action)?.steps.len() => Some((action, step)),
            _ => None,
        }
    }
}

impl DisplayOrder<ActionSelection> for ActionRows<'_> {
    fn len(&self) -> usize {
        self.rows.len()
    }

    fn key(&self, at: usize) -> ActionSelection {
        self.rows[at].key.clone()
    }

    fn depth(&self, at: usize) -> usize {
        self.depth_at(at)
    }

    fn has_children(&self, at: usize) -> bool {
        self.is_group(at)
    }

    fn open(&self, at: usize) -> bool {
        self.is_open(at)
    }

    fn text(&self, at: usize) -> Option<Cow<'_, str>> {
        match &self.rows.get(at)?.key {
            ActionSelection::Set(name) => Some(Cow::Borrowed(name.as_str())),
            ActionSelection::Action(index) => self.list.action(*index).map(|action| Cow::Borrowed(action.name.as_str())),
            ActionSelection::Step(..) => None,
        }
    }
}

impl ItemSource<ActionSelection> for ActionRows<'_> {
    fn toggled(&self, at: usize, column: &ColumnKey) -> bool {
        let Some(row) = self.rows.get(at) else { return false };
        match (&row.key, column) {
            (ActionSelection::Action(index), column) if *column == INCLUDE_COLUMN => {
                self.list.action(*index).is_some_and(|action| action.include() == ActionInclude::All)
            }
            (ActionSelection::Set(name), column) if *column == INCLUDE_COLUMN => matches!(set_include(self.list, name), Some(ToggleState::On)),
            (ActionSelection::Action(_) | ActionSelection::Set(_), column) if *column == DIALOG_COLUMN => {
                matches!(group_dialog(self.list, self.host, self.step_cells, &row.key), Some(ToggleState::On))
            }
            _ => match self.recorded_step(at) {
                Some((action, step)) if *column == INCLUDE_COLUMN => self.list.action(action).is_some_and(|held| held.step_enabled(step)),
                Some((action, step)) if *column == DIALOG_COLUMN => self.list.action(action).is_some_and(|held| held.dialogs.contains(&step)),
                _ => false,
            },
        }
    }

    fn toggle_enabled(&self, at: usize, column: &ColumnKey) -> bool {
        let Some(row) = self.rows.get(at) else { return false };
        match &row.key {
            ActionSelection::Step(..) => {
                self.recorded_step(at).is_some_and(|(action, step)| *column != DIALOG_COLUMN || has_dialog(self.host, action, step))
            }
            key if *column == DIALOG_COLUMN => group_dialog(self.list, self.host, self.step_cells, key).is_some(),
            ActionSelection::Action(index) => *column == INCLUDE_COLUMN && self.list.action(*index).is_some_and(|action| !action.steps.is_empty()),
            ActionSelection::Set(name) => *column == INCLUDE_COLUMN && set_include(self.list, name).is_some(),
        }
    }
}

/// Whether playback can show a dialog for step `step` of `action`; without a host, every step has one.
fn has_dialog(host: Option<&dyn ActionsHost>, action: usize, step: usize) -> bool {
    host.is_none_or(|host| host.has_dialog(action, step))
}

/// The dialog mark of the action or set `key` over its steps that have a dialog: on when every one shows it, off when
/// none does, mixed otherwise. `None` when no step has a dialog, and when `cells` gives groups no dialog cell.
fn group_dialog(list: &ActionList, host: Option<&dyn ActionsHost>, cells: StepCells, key: &ActionSelection) -> Option<ToggleState> {
    if cells != StepCells::IncludeAndGroupDialog {
        return None;
    }
    let below = |index: usize| match key {
        ActionSelection::Action(action) => *action == index,
        ActionSelection::Set(name) => list.set_of(index) == Some(name.as_str()),
        ActionSelection::Step(..) => false,
    };
    let actions = list.actions().iter().enumerate().filter(|(index, _)| below(*index));
    let mut marks = actions.flat_map(|(index, action)| {
        (0..action.steps.len()).filter(move |&step| has_dialog(host, index, step)).map(|step| action.dialogs.contains(&step))
    });
    let first = marks.next()?;
    Some(if marks.all(|mark| mark == first) { ToggleState::of(first) } else { ToggleState::Mixed })
}

/// The include mark of the set `name` over its actions that have steps: on when every one is fully included, off when
/// none is, mixed otherwise; `None` when no action of the set has a step.
fn set_include(list: &ActionList, name: &str) -> Option<ToggleState> {
    let mut marks =
        list.actions().iter().filter(|action| action.set.as_deref() == Some(name) && !action.steps.is_empty()).map(|action| action.include());
    let first = marks.next()?;
    Some(if marks.all(|mark| mark == first) { include_state(first) } else { ToggleState::Mixed })
}

fn include_state(include: ActionInclude) -> ToggleState {
    match include {
        ActionInclude::All => ToggleState::On,
        ActionInclude::Partial => ToggleState::Mixed,
        ActionInclude::None => ToggleState::Off,
    }
}

/// The `ListRow` of `key`:
/// - a set: its folder icon, open or closed, its name and "{n} actions" at the end;
/// - an action: the play glyph, its name, the include cell unless it has no steps, the trailing
///   text (the shortcut and the step count, or "2/3 steps" when some are off), and while it is
///   recorded into a dot that names the recording;
/// - a step: the host's label, dimmed when switched off, the include and dialog cells, a small control high.
pub(super) fn build_row(body: &Body<'_>, state: &ActionsPanelState, key: &ActionSelection) -> ListRow<'static> {
    let Body { list, host, words, env, .. } = *body;
    let digits = |n: usize| env.format().integer(n as u64);
    match key {
        ActionSelection::Set(name) => {
            let count = list.actions().iter().filter(|action| action.set.as_deref() == Some(name.as_str())).count();
            let open = set_open(list, state, host, name);
            let icon = IconId::new(if open { "folder_open" } else { "folder" });
            ListRow::new(name.clone()).icon(IconSpec::svg(icon)).optional(words.action_count.text(count as u64, &digits(count)))
        }
        ActionSelection::Action(index) => {
            let Some(action) = list.action(*index) else { return ListRow::new(Label::Empty) };
            let mut row = ListRow::new(action.name.clone()).icon(IconSpec::svg(IconId::new("play")));
            let steps = list.step_count(*index);
            let mut text = words.steps.text(steps as u64, &digits(steps));
            if action.include() == ActionInclude::Partial {
                let enabled = action.enabled_steps().count();
                text = words.partial_steps.fill(&[("enabled", &digits(enabled)), ("steps", &text)]);
            }
            if let Some(shortcut) = host.and_then(|host| host.shortcut(action)).map(|choice| choice.text()) {
                text = words.shortcut_steps.fill(&[("shortcut", &shortcut), ("steps", &text)]);
            }
            if host.and_then(|host| host.recording()) == Some(*index) {
                let name = words.recording_suffix.fill(&[("name", &action.name)]);
                row = row.accessible_name(name).trailing_icon(IconSpec::svg(IconId::new("circle")), words.recording.clone()).trailing_tone(Tone::Bad);
            }
            row.optional(text)
        }
        ActionSelection::Step(index, step) => {
            let Some(action) = list.action(*index) else { return ListRow::new(Label::Empty) };
            match action.steps.get(*step) {
                Some(recorded) => {
                    let label = host.map_or_else(|| recorded.command.clone(), |host| host.step_label(recorded));
                    let ink = if action.step_enabled(*step) { RowInk::Normal } else { RowInk::Dimmed };
                    ListRow::new(label).ink(ink).size(ControlSize::Sm)
                }
                None => {
                    let pending = host.and_then(|host| host.pending_steps(*index).get(*step - action.steps.len()));
                    let label =
                        pending.map_or_else(String::new, |pending| host.map_or_else(|| pending.command.clone(), |host| host.step_label(pending)));
                    ListRow::new(label).size(ControlSize::Sm)
                }
            }
        }
    }
}

/// The toggle cells of a row: the include cell of an action or set with steps and of a recorded step, the
/// dialog cell of a recorded step that has a dialog unless the panel leaves the dialog column out, and with
/// [`StepCells::IncludeAndGroupDialog`] the dialog cell of an action or set with such a step.
pub(super) fn cells(body: &Body<'_>, key: &ActionSelection) -> Vec<ToggleCell> {
    let Body { list, host, words, step_cells, .. } = *body;
    let (include, dialog) = match key {
        ActionSelection::Action(index) => (
            list.action(*index).filter(|action| !action.steps.is_empty()).map(|action| include_state(action.include())),
            group_dialog(list, host, step_cells, key),
        ),
        ActionSelection::Step(index, step) => match list.action(*index).filter(|action| *step < action.steps.len()) {
            Some(action) => (
                Some(ToggleState::of(action.step_enabled(*step))),
                (step_cells != StepCells::Include && has_dialog(host, *index, *step)).then(|| ToggleState::of(action.dialogs.contains(step))),
            ),
            None => (None, None),
        },
        ActionSelection::Set(name) => (set_include(list, name), group_dialog(list, host, step_cells, key)),
    };
    let include = include.map(|state| ToggleCell::check(INCLUDE_COLUMN, state, words.include.clone()).tooltip(words.include_tooltip.clone()));
    include.into_iter().chain(dialog.map(|state| dialog_cell(words, state))).collect()
}

/// A row keeps room for the include column even when it has no include cell.
/// It keeps room for the dialog column in step rows with [`StepCells::IncludeAndDialog`] and in every row with
/// [`StepCells::IncludeAndGroupDialog`]. [`StepCells::Include`] has no dialog column.
pub(super) fn kept_columns(body: &Body<'_>, key: &ActionSelection) -> impl Iterator<Item = ColumnKey> + use<> {
    let dialog = match body.step_cells {
        StepCells::IncludeAndGroupDialog => true,
        StepCells::IncludeAndDialog => matches!(key, ActionSelection::Step(..)),
        StepCells::Include => false,
    };
    std::iter::once(INCLUDE_COLUMN).chain(dialog.then_some(DIALOG_COLUMN))
}

/// The dialog cell showing `state`: a note while on, a dash while mixed.
fn dialog_cell(words: &ActionsWords, state: ToggleState) -> ToggleCell {
    let on = IconId::new(if state == ToggleState::Mixed { "minus" } else { "note" });
    let mut cell =
        ToggleCell::new(DIALOG_COLUMN, ToggleFace::icons(on, IconId::new("note")), state, words.dialog.clone()).tooltip(words.dialog_tooltip.clone());
    cell.check_box = true;
    cell
}
