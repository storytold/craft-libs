//! The panel menu's commands and the row context menus.

use std::sync::Arc;

use craft_keymap::Platform;
use craft_ui::contract::{CommandSet, ContextMenuRequest, Props as _, Show as _, ShowContainer as _};
use craft_ui::display::Divider;
use craft_ui::list::label_color_label;
use craft_ui::menu::{Menu, MenuItem, PanelRow};
use craft_ui::runtime::commands::{CommandRef, CommandState};
use craft_ui::runtime::env::Label;
use egui::{Response, Ui};

use super::body::{Body, delete_event};
use super::footer::{play_target, selected_action};
use super::panel::{ActionSelection, ActionsEvent, ActionsHost, ActionsPanelState, Session, ShortcutChoice};
use crate::actions::{Action, ActionColor, ActionList};

/// What the app knows that the menu's states depend on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct ActionsMenuFacts {
    /// An action is recording.
    pub recording: bool,
    /// A path is selected in the document.
    pub path_selected: bool,
    /// Playback is waiting (Step by Step, Pause For).
    pub waiting: bool,
    /// Allow Tool Recording is on.
    pub tool_recording: bool,
    /// Delete is off while recording, steps included, as the host's
    /// [`locks_delete_while_recording`](super::ActionsHost::locks_delete_while_recording) has it.
    pub locks_delete_while_recording: bool,
}

impl ActionsMenuFacts {
    /// No fact set.
    pub fn new() -> Self {
        Self::default()
    }

    /// An action is recording.
    pub fn recording(mut self, recording: bool) -> Self {
        self.recording = recording;
        self
    }

    /// A path is selected in the document.
    pub fn path_selected(mut self, path_selected: bool) -> Self {
        self.path_selected = path_selected;
        self
    }

    /// Playback is waiting.
    pub fn waiting(mut self, waiting: bool) -> Self {
        self.waiting = waiting;
        self
    }

    /// Allow Tool Recording is on.
    pub fn tool_recording(mut self, tool_recording: bool) -> Self {
        self.tool_recording = tool_recording;
        self
    }

    /// Delete is off while recording, steps included.
    pub fn locks_delete_while_recording(mut self, locked: bool) -> Self {
        self.locks_delete_while_recording = locked;
        self
    }
}

/// The commands of the Actions panel: its panel-menu rows. They are the app's commands: the app
/// gives each its state with [`state`](ActionsPanelCommands::state) and runs the chosen one with
/// [`run`](ActionsPanelCommands::run).
#[derive(Clone, Copy, Debug, PartialEq, Eq, CommandSet)]
#[command(prefix = "actionsPanel")]
#[non_exhaustive]
pub enum ActionsPanelCommands {
    /// Ask for a name, then record a new action.
    #[command(label = "New Action…")]
    NewAction,
    /// Ask for a name, then create a set.
    #[command(label = "New Set…")]
    NewSet,
    /// The options of the selected action's set.
    #[command(label = "Set Options…")]
    SetOptions,
    /// Play the selection.
    #[command(label = "Play")]
    Play,
    /// Record into the selected action.
    #[command(label = "Start Recording")]
    StartRecording,
    /// Stop recording.
    #[command(label = "Stop Recording")]
    StopRecording,
    /// Delete the selection.
    #[command(label = "Delete")]
    Delete,
    /// Insert a stop after the selection.
    #[command(label = "Insert Stop…")]
    InsertStop,
    /// Run an action over many files.
    #[command(label = "Batch…")]
    Batch,
    /// Remove every action and set.
    #[command(label = "Clear All Actions")]
    ClearAll,
    /// Put back the app's starting sets, in place of the list or added to it.
    #[command(label = "Reset Actions…")]
    Reset,
    /// Load actions from a file.
    #[command(label = "Load Actions…")]
    Load,
    /// Replace every action with the actions of a file.
    #[command(label = "Replace Actions…")]
    Replace,
    /// Save every action to a file.
    #[command(label = "Save Actions…")]
    Save,
    /// Show each action as a button.
    #[command(label = "Button Mode")]
    ButtonMode,
    /// Duplicate the selected action, step or set.
    #[command(label = "Duplicate")]
    Duplicate,
    /// Replace the selected step with a new recording.
    #[command(label = "Record Again")]
    RecordAgain,
    /// Insert a menu item as a step after the selection.
    #[command(label = "Insert Menu Item…")]
    InsertMenuItem,
    /// Insert a path as a step after the selection.
    #[command(label = "Insert Path")]
    InsertPath,
    /// The playback options.
    #[command(label = "Playback Options…")]
    PlaybackOptions,
    /// Whether tools are recorded as steps.
    #[command(label = "Allow Tool Recording", kind = "toggle")]
    ToolRecording,
}

/// What a panel-menu command asks of the app, from [`ActionsPanelCommands::run`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ActionsMenuAction {
    /// The command is one of the panel's events.
    Event(ActionsEvent),
    /// Button Mode toggled in the state: persist the [`ActionsSettings`](super::ActionsSettings).
    SettingsChanged,
}

/// The set the selection is in: the selected set, or the selected action's (or step's) set.
fn current_set(state: &ActionsPanelState, list: &ActionList) -> Option<String> {
    match state.selected.as_ref()? {
        ActionSelection::Set(name) => Some(name.clone()),
        ActionSelection::Action(index) | ActionSelection::Step(index, _) => list.set_of(*index).map(str::to_owned),
    }
}

impl ActionsPanelCommands {
    /// The state of the command for the app's command input: New Action… and New Set… not while
    /// recording, Set Options… needs a current set, Play needs an action or a selected set, Batch…
    /// a selected or first action, Delete a selection (while recording only a step, and none when
    /// `facts` [lock it](ActionsMenuFacts::locks_delete_while_recording)), Duplicate a deletable
    /// selection or a set (not while recording), Record Again a selected step (not while
    /// recording), Insert Menu Item… and Insert Stop… a selected action or step, Insert Path the
    /// same with a path selected, Save an action or a selected set, Clear All an action or a set and
    /// Reset and Replace always, all three not while recording or waiting, Playback Options… not while
    /// waiting, Allow Tool Recording is checked with the fact, Start Recording is off while
    /// recording and Stop Recording only on while it runs, and Button Mode is checked with the
    /// state's setting and off while recording.
    pub fn state(self, panel: &ActionsPanelState, list: &ActionList, facts: ActionsMenuFacts) -> CommandState {
        let recording = facts.recording;
        let any = !list.actions().is_empty();
        let on_row = matches!(panel.selected, Some(ActionSelection::Action(_) | ActionSelection::Step(..)));
        let set_selected = matches!(&panel.selected, Some(ActionSelection::Set(name)) if list.sets().contains(&name.as_str()));
        let state = CommandState::new();
        // The whole-list commands wait while a recording or a paused playback holds an action.
        let library_idle = !recording && !facts.waiting;
        match self {
            ActionsPanelCommands::NewAction | ActionsPanelCommands::NewSet | ActionsPanelCommands::StartRecording => state.enabled(!recording),
            ActionsPanelCommands::SetOptions => state.enabled(current_set(panel, list).is_some()),
            ActionsPanelCommands::Play => state.enabled((any || set_selected) && !recording),
            ActionsPanelCommands::StopRecording => state.enabled(recording),
            ActionsPanelCommands::Delete => {
                let locked = facts.locks_delete_while_recording;
                state.enabled(panel.selected.as_ref().is_some_and(|selected| delete_event(selected, recording, locked).is_some()))
            }
            ActionsPanelCommands::InsertStop => state.enabled(on_row),
            ActionsPanelCommands::Batch => state.enabled(play_target(panel.selected.as_ref(), list).is_some()),
            ActionsPanelCommands::Save => state.enabled(any || set_selected),
            ActionsPanelCommands::Load => state,
            ActionsPanelCommands::ClearAll => state.enabled(library_idle && (any || !list.sets().is_empty())),
            ActionsPanelCommands::Reset | ActionsPanelCommands::Replace => state.enabled(library_idle),
            ActionsPanelCommands::ButtonMode => state.enabled(!recording).checked(panel.settings.button_mode),
            ActionsPanelCommands::Duplicate => {
                let deletable = panel.selected.as_ref().is_some_and(|selected| delete_event(selected, false, false).is_some());
                state.enabled(!recording && (deletable || set_selected))
            }
            ActionsPanelCommands::RecordAgain => state.enabled(!recording && matches!(panel.selected, Some(ActionSelection::Step(..)))),
            ActionsPanelCommands::InsertMenuItem => state.enabled(on_row),
            ActionsPanelCommands::InsertPath => state.enabled(on_row && facts.path_selected),
            ActionsPanelCommands::PlaybackOptions => state.enabled(!facts.waiting),
            ActionsPanelCommands::ToolRecording => state.checked(facts.tool_recording),
        }
    }

    /// Runs the command: Button Mode toggles it in `panel` and returns
    /// [`ActionsMenuAction::SettingsChanged`]; every other command returns its event (New Action…
    /// is [`ActionsEvent::NewAction`]; Play plays the selection as the footer's Play does; Delete
    /// takes only a step during a recording, and nothing when `facts` lock it). `None` when the command has nothing to
    /// do in this state. `facts` is what [`state`](Self::state) was given.
    pub fn run(self, panel: &mut ActionsPanelState, list: &ActionList, facts: ActionsMenuFacts) -> Option<ActionsMenuAction> {
        let recording = facts.recording;
        let selected = panel.selected.as_ref();
        let event = match self {
            ActionsPanelCommands::NewAction => ActionsEvent::NewAction,
            ActionsPanelCommands::NewSet => ActionsEvent::NewSet,
            ActionsPanelCommands::SetOptions => ActionsEvent::SetOptions(current_set(panel, list)?),
            ActionsPanelCommands::Play => {
                if let Some(ActionSelection::Set(name)) = selected {
                    ActionsEvent::PlaySet(name.clone())
                } else {
                    let (action, from) = play_target(selected, list)?;
                    ActionsEvent::Play { action, from }
                }
            }
            ActionsPanelCommands::StartRecording => ActionsEvent::BeginRecording { into: selected_action(selected, list) },
            ActionsPanelCommands::StopRecording => ActionsEvent::StopRecording,
            ActionsPanelCommands::Delete => delete_event(selected?, recording, facts.locks_delete_while_recording)?,
            ActionsPanelCommands::InsertStop => selected_action(selected, list).map(|_| ActionsEvent::InsertStop)?,
            ActionsPanelCommands::Batch => ActionsEvent::Batch(play_target(selected, list)?.0),
            ActionsPanelCommands::Load => ActionsEvent::Load,
            ActionsPanelCommands::ClearAll => ActionsEvent::ClearAll,
            ActionsPanelCommands::Reset => ActionsEvent::Reset,
            ActionsPanelCommands::Replace => ActionsEvent::Replace,
            ActionsPanelCommands::Save => ActionsEvent::Save { set: None },
            ActionsPanelCommands::ButtonMode => {
                panel.settings.button_mode = !panel.settings.button_mode;
                return Some(ActionsMenuAction::SettingsChanged);
            }
            ActionsPanelCommands::Duplicate if recording => return None,
            ActionsPanelCommands::Duplicate => ActionsEvent::Duplicate(selected?.clone()),
            ActionsPanelCommands::RecordAgain => {
                let &ActionSelection::Step(action, step) = selected? else { return None };
                ActionsEvent::RecordAgain { action, step }
            }
            ActionsPanelCommands::InsertMenuItem => selected_action(selected, list).map(|_| ActionsEvent::InsertMenuItem)?,
            ActionsPanelCommands::InsertPath => selected_action(selected, list).map(|_| ActionsEvent::InsertPath)?,
            ActionsPanelCommands::PlaybackOptions => ActionsEvent::PlaybackOptions,
            ActionsPanelCommands::ToolRecording => ActionsEvent::ToolRecording(!facts.tool_recording),
        };
        Some(ActionsMenuAction::Event(event))
    }
}

/// The rows of the Actions panel's menu, for the dock's `PanelMenu`, in Photoshop's groups: New
/// Action…, New Set…, Set Options…, Duplicate, Delete | Play, Start Recording (Stop Recording
/// while `facts.recording`), Record Again | Insert Menu Item…, Insert Stop…, Insert Path, Batch… |
/// Playback Options…, Allow Tool Recording, Button Mode | Clear All Actions, Reset Actions…, Load
/// Actions…, Replace Actions…, Save Actions…. A row `offered`
/// refuses is left out, and a group left empty loses its separator.
pub fn panel_rows(facts: ActionsMenuFacts, offered: &dyn Fn(ActionsPanelCommands) -> bool) -> Vec<PanelRow> {
    use ActionsPanelCommands as C;
    let record = if facts.recording { C::StopRecording } else { C::StartRecording };
    let groups: [&[C]; 5] = [
        &[C::NewAction, C::NewSet, C::SetOptions, C::Duplicate, C::Delete],
        &[C::Play, record, C::RecordAgain],
        &[C::InsertMenuItem, C::InsertStop, C::InsertPath, C::Batch],
        &[C::PlaybackOptions, C::ToolRecording, C::ButtonMode],
        &[C::ClearAll, C::Reset, C::Load, C::Replace, C::Save],
    ];
    let mut rows = Vec::new();
    for group in groups {
        let shown: Vec<C> = group.iter().copied().filter(|&command| offered(command)).collect();
        if shown.is_empty() {
            continue;
        }
        if !rows.is_empty() {
            rows.push(PanelRow::Separator);
        }
        rows.extend(shown.into_iter().map(|command| PanelRow::Command(CommandRef::from(command))));
    }
    rows
}

/// The shortcut as the context menu has made it so far.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PendingShortcut {
    /// 0 for none, else 1..=15.
    key: u8,
    shift: bool,
    command: bool,
}

impl PendingShortcut {
    fn choice(self) -> Option<ShortcutChoice> {
        (self.key > 0).then_some(ShortcutChoice { key: self.key, shift: self.shift, command: self.command })
    }
}

/// What tells an action from the others of the list, which has no ids: its name and set. Actions may share both; then
/// everything the action holds counts too, and its place among them.
#[derive(Clone, Debug)]
pub(super) struct ActionMark {
    name: String,
    set: Option<String>,
    /// Every action of that name and set, where there are several.
    namesakes: Option<Arc<Namesakes>>,
    /// The menu reported a shortcut, which the app may keep in the action's options.
    ticked: bool,
}

/// The actions of one name and set in list order, and the place of the marked one among them.
#[derive(Debug)]
struct Namesakes {
    actions: Vec<Action>,
    place: usize,
}

impl ActionMark {
    /// The mark of the action at `index`; `None` past the end of `list`.
    fn of(list: &ActionList, index: usize) -> Option<Self> {
        let action = list.action(index)?;
        let (now, place) = namesakes(list, index, action);
        let namesakes = (now.len() > 1).then(|| Namesakes::new(&now, place));
        Some(ActionMark { name: action.name.clone(), set: action.set.clone(), namesakes, ticked: false })
    }

    /// Whether the action at `index` is still the marked one. Among namesakes it is while it is unchanged at its place,
    /// or when only its options changed, once after a tick, and the others are as they were.
    fn holds(&mut self, list: &ActionList, index: usize) -> bool {
        let Some(action) = list.action(index) else { return false };
        if action.name != self.name || action.set != self.set {
            return false;
        }
        let (now, place) = namesakes(list, index, action);
        let Some(held) = &self.namesakes else { return now.len() == 1 };
        if now.len() != held.actions.len() || place != held.place {
            return false;
        }
        let marked = &held.actions[place];
        let same = action == marked;
        let others = now.iter().zip(&held.actions).enumerate().all(|(at, (now, held))| at == place || *now == held);
        if same && others {
            return true;
        }
        let holds = same || (self.ticked && others && Action { options: marked.options.clone(), ..action.clone() } == *marked);
        if holds {
            // A tick accounts for one change of the options.
            self.ticked &= same;
            self.namesakes = Some(Namesakes::new(&now, place));
        }
        holds
    }
}

impl Namesakes {
    fn new(actions: &[&Action], place: usize) -> Arc<Self> {
        Arc::new(Namesakes { actions: actions.iter().copied().cloned().collect(), place })
    }
}

/// The actions with the name and set of `action`, the one at `index`, in list order, and its place among them.
fn namesakes<'a>(list: &'a ActionList, index: usize, action: &Action) -> (Vec<&'a Action>, usize) {
    let same = |each: &&Action| each.name == action.name && each.set == action.set;
    let (before, rest) = list.actions().split_at(index);
    let mut found: Vec<&Action> = before.iter().filter(same).collect();
    let place = found.len();
    found.extend(rest.iter().filter(same));
    (found, place)
}

/// The menu a context request opened, kept until the next request or until the list no longer has its row
/// ([`holds`](Self::holds)).
#[derive(Clone, Debug)]
pub(super) enum OpenMenu {
    /// A set's menu.
    Set(String),
    /// An action's menu, with what the action at `index` was when it opened and the shortcut as the menu has made it
    /// from the host's.
    Action { index: usize, mark: ActionMark, shortcut: PendingShortcut },
}

impl OpenMenu {
    /// The menu for `request`, starting from the host's shortcut; `None` for a step or an action
    /// the list no longer has.
    pub(super) fn opened(request: ContextMenuRequest<ActionSelection>, list: &ActionList, host: Option<&dyn ActionsHost>) -> Option<Self> {
        match request.key {
            ActionSelection::Set(name) => Some(OpenMenu::Set(name)),
            ActionSelection::Action(index) => {
                let mark = ActionMark::of(list, index)?;
                let current = host.and_then(|host| host.shortcut(list.action(index)?));
                let shortcut = PendingShortcut {
                    key: current.map_or(0, |choice| choice.key),
                    shift: current.is_some_and(|choice| choice.shift),
                    command: current.is_some_and(|choice| choice.command),
                };
                Some(OpenMenu::Action { index, mark, shortcut })
            }
            ActionSelection::Step(..) => None,
        }
    }

    /// Whether `list` still has the menu's row: the set by its name, the action at its index.
    fn holds(&mut self, list: &ActionList) -> bool {
        match self {
            OpenMenu::Set(name) => list.sets().contains(&name.as_str()),
            OpenMenu::Action { index, mark, .. } => mark.holds(list, *index),
        }
    }
}

/// Shows the menu the last request chose, hanging from `opener` (the list), and reports what its
/// rows ran. Rows that start or change something are off while an action plays or records, as the
/// footer's are; Delete follows the footer's Delete.
/// - On an action: Play and Record; Duplicate and Delete; Action Options… and Batch…. Then
///   Keyboard Shortcuts (a caption), None and F1 to F15 as radio rows, then Shift and Command (Ctrl
///   off macOS) check rows, enabled only with a key; the check rows keep the menu open so both can
///   be ticked, and each tick is reported as it is made with the shortcut as it stands. Last Color:
///   a submenu of None, Red, Orange, Yellow, Green, Blue, Violet and Gray with the current one
///   marked.
/// - On a set: New Action…, New Set…, Duplicate Set and Delete Set; Set Options…; Save Set….
///
/// A menu that closes is forgotten: a right-click that moved past the click slop asks for no menu, and must not bring
/// back the menu of the row asked for before (photocraft#23505). A menu whose row the list no longer has at its place
/// closes and reports nothing.
pub(super) fn show_menu(ui: &mut Ui, body: &Body<'_>, opener: &Response, session: &mut Session) -> Vec<ActionsEvent> {
    let Body { list, host, words, list_words, .. } = *body;
    if session.menu.as_mut().is_some_and(|menu| !menu.holds(list)) {
        session.menu = None;
    }
    let recording = host.is_some_and(|host| host.recording().is_some());
    let playing = host.is_some_and(|host| host.playing());
    let idle = !recording && !playing;
    let hosted = host.is_some();
    // The row menus open on sets and actions only, which Delete never takes while recording.
    let deletable = |row: &ActionSelection| delete_event(row, recording, false).filter(|_| !playing);
    let mut events = Vec::new();
    let closed = match session.menu.as_mut() {
        None => false,
        Some(OpenMenu::Set(name)) => {
            let set = ActionSelection::Set(name.clone());
            let shown = Menu::context(words.row_menu.clone(), opener).show(ui, |ui, _| {
                let events = &mut events;
                event_row(ui, events, &words.menu_new_action, (hosted && idle).then_some(ActionsEvent::NewAction));
                event_row(ui, events, &words.menu_new_set, idle.then_some(ActionsEvent::NewSet));
                event_row(ui, events, &words.duplicate_set, idle.then(|| ActionsEvent::Duplicate(set.clone())));
                event_row(ui, events, &words.delete_set, deletable(&set));
                Divider::horizontal().show(ui);
                event_row(ui, events, &words.set_options, Some(ActionsEvent::SetOptions(name.clone())));
                Divider::horizontal().show(ui);
                event_row(ui, events, &words.save_set, Some(ActionsEvent::save(Some(name.clone()))));
            });
            shown.output.closed.is_some()
        }
        Some(OpenMenu::Action { index, mark, shortcut }) => {
            let (action, current) = (*index, list.action(*index).map(|held| held.color).unwrap_or_default());
            let selection = ActionSelection::Action(action);
            let shown = Menu::context(words.row_menu.clone(), opener).show(ui, |ui, _| {
                event_row(ui, &mut events, &words.menu_play, (hosted && idle).then(|| ActionsEvent::play(action, 0)));
                event_row(ui, &mut events, &words.menu_record, (hosted && idle).then(|| ActionsEvent::begin_recording(Some(action))));
                Divider::horizontal().show(ui);
                event_row(ui, &mut events, &words.duplicate, idle.then(|| ActionsEvent::Duplicate(selection.clone())));
                event_row(ui, &mut events, &words.delete, deletable(&selection));
                Divider::horizontal().show(ui);
                event_row(ui, &mut events, &words.action_options, Some(ActionsEvent::ActionOptions(action)));
                event_row(ui, &mut events, &words.batch, Some(ActionsEvent::Batch(action)));
                Divider::horizontal().show(ui);
                MenuItem::new(words.keyboard_shortcuts.clone()).enabled(false).show(ui);
                if MenuItem::new(words.none.clone()).radio_mark(shortcut.key == 0).show(ui).ran {
                    shortcut.key = 0;
                    events.push(ActionsEvent::AssignShortcut { action, choice: shortcut.choice() });
                }
                for key in 1..=15u8 {
                    if MenuItem::new(format!("F{key}")).radio_mark(shortcut.key == key).show(ui).ran {
                        shortcut.key = key;
                        events.push(ActionsEvent::AssignShortcut { action, choice: shortcut.choice() });
                    }
                }
                let has_key = shortcut.key > 0;
                if MenuItem::new(words.shift.clone()).check(shortcut.shift).keep_open(true).enabled(has_key).show(ui).ran {
                    shortcut.shift = !shortcut.shift;
                    mark.ticked = true;
                    events.push(ActionsEvent::AssignShortcut { action, choice: shortcut.choice() });
                }
                let modifier = if Platform::current().is_mac() { &words.command } else { &words.ctrl };
                if MenuItem::new(modifier.clone()).check(shortcut.command).keep_open(true).enabled(has_key).show(ui).ran {
                    shortcut.command = !shortcut.command;
                    mark.ticked = true;
                    events.push(ActionsEvent::AssignShortcut { action, choice: shortcut.choice() });
                }
                Divider::horizontal().show(ui);
                Menu::submenu_row(ui, words.color.clone(), |ui, _| {
                    for each in ActionColor::ALL {
                        let name = label_color_label(each.label_color(), list_words);
                        if MenuItem::new(name).radio_mark(each == current).show(ui).ran {
                            events.push(ActionsEvent::SetColor { action, color: each });
                        }
                    }
                });
            });
            shown.output.closed.is_some()
        }
    };
    if closed {
        session.menu = None;
    }
    events
}

/// A row of a row menu, enabled while it has an event, which it reports when it runs.
fn event_row(ui: &mut Ui, events: &mut Vec<ActionsEvent>, label: &Label, event: Option<ActionsEvent>) {
    if MenuItem::new(label.clone()).enabled(event.is_some()).show(ui).ran {
        events.extend(event);
    }
}
