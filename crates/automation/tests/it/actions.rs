//! `ActionsPanel`: where a dragged row lands.

use std::cell::RefCell;
use std::rc::Rc;

use craft_automation::actions::{ActionColor, ActionList};
use craft_automation::ui::actions::mock::{FakeActionsHost, action, list_of, step};
use craft_automation::ui::actions::{
    ActionMove, ActionPlace, ActionSelection, ActionsEvent, ActionsPanel, ActionsPanelState, DIALOG_COLUMN, INCLUDE_COLUMN, ShortcutChoice, StepCells,
};
use craft_behavior::Mixed;
use craft_ui::runtime::env::Direction;
use craft_ui::testing::focus::AccessActionKind;
use craft_ui::testing::{Fixture, Target, pointer, trial};
use egui::{Key, Modifiers, Pos2, Ui, Vec2};

/// The app around the panel: what it holds and what the panel reported.
struct App {
    state: ActionsPanelState,
    list: ActionList,
    host: FakeActionsHost,
    events: Vec<ActionsEvent>,
}

type Shared = Rc<RefCell<App>>;

/// The room of the panel: wide enough for a row's parts and inside the 800 by 600 screen of a fixture.
const PANEL: Vec2 = Vec2::new(520.0, 520.0);

/// A pointer move that starts a drag.
const DRAG_STEP: Vec2 = Vec2::new(0.0, 8.0);

fn app(list: ActionList) -> App {
    App { state: ActionsPanelState::default(), list, host: FakeActionsHost::prefixed("Run "), events: Vec::new() }
}

fn show(ui: &mut Ui, app: &mut App, cells: StepCells) {
    let App { state, list, host, events } = app;
    let out = ActionsPanel::new(state, list).host(&*host).step_cells(cells).show(ui);
    events.extend(out.events);
}

fn rig(app: App) -> (Fixture, Shared) {
    rig_cells(app, StepCells::default())
}

fn rig_cells(app: App, cells: StepCells) -> (Fixture, Shared) {
    let shared = Rc::new(RefCell::new(app));
    let shown = Rc::clone(&shared);
    let mut fixture = Fixture::new(move |ui| show(ui, &mut shown.borrow_mut(), cells));
    fixture.room(PANEL);
    fixture.settle();
    (fixture, shared)
}

fn take(shared: &Shared) -> Vec<ActionsEvent> {
    std::mem::take(&mut shared.borrow_mut().events)
}

/// The node named `label`.
fn node(fixture: &Fixture, label: &str) -> Target {
    fixture.by_label(label).unwrap_or_else(|| {
        let names: Vec<_> = fixture.tree().keys().into_iter().filter_map(|key| fixture.tree().name_of(key)).collect();
        panic!("no node named {label:?}; the tree has {names:?}")
    })
}

/// The point `share` of the way down `target`, in the middle of its width.
fn at(target: &Target, share: f32) -> Pos2 {
    Pos2::new(target.rect.center().x, target.rect.top() + target.rect.height() * share)
}

/// Press at `from`, move past the drag threshold and on to `to`, release there.
fn drag_to(fixture: &mut Fixture, from: Pos2, to: Pos2) {
    fixture.idle(6);
    fixture.frame(vec![pointer::moved(from)]);
    fixture.frame(vec![pointer::press(from)]);
    fixture.frame(vec![pointer::moved(from + DRAG_STEP)]);
    fixture.frame(vec![pointer::moved(to)]);
    fixture.frame(vec![pointer::moved(to)]);
    fixture.frame(vec![pointer::release(to)]);
    fixture.idle(2);
}

/// The moves the panel reported: the dragged row and where it goes.
fn moves(events: &[ActionsEvent]) -> Vec<(ActionSelection, ActionPlace)> {
    events
        .iter()
        .filter_map(|event| match event {
            ActionsEvent::Reorder(ActionMove { row, place, .. }) => Some((row.clone(), place.clone())),
            _ => None,
        })
        .collect()
}

/// Loose "Loose", then the sets "Alpha" (one action) and "Beta" (one action).
fn two_sets() -> ActionList {
    list_of(vec![action("Loose", None, &["a"]), action("First", Some("Alpha"), &["b"]), action("Second", Some("Beta"), &["c"])])
}

/// A drop before a later set goes to the end of the set before it; before the first set it is loose.
#[trial]
fn actions_panel_drop_before_a_later_set_lands_at_the_end_of_the_previous_set() {
    let (mut fixture, shared) = rig(app(two_sets()));
    let (from, to) = (node(&fixture, "Loose").center(), at(&node(&fixture, "Beta"), 0.1));
    drag_to(&mut fixture, from, to);
    assert_eq!(
        moves(&take(&shared)),
        [(ActionSelection::Action(0), ActionPlace::action(1, Some("Alpha".into())))],
        "the drop line sits under Alpha's last action"
    );

    let (from, to) = (node(&fixture, "Second").center(), at(&node(&fixture, "Alpha"), 0.1));
    drag_to(&mut fixture, from, to);
    assert_eq!(
        moves(&take(&shared)),
        [(ActionSelection::Action(2), ActionPlace::action(1, None))],
        "before the first set the action is loose, after the last loose one"
    );
}

/// Space on the focused row flips its Include check.
#[trial]
fn actions_panel_space_flips_the_include_check_of_the_focused_row() {
    let (mut fixture, shared) = rig(app(two_sets()));
    let row = node(&fixture, "Loose").center();
    fixture.frame(vec![pointer::moved(row)]);
    fixture.frame(vec![pointer::press(row)]);
    fixture.frame(vec![pointer::release(row)]);
    fixture.idle(2);
    take(&shared);
    fixture.key(Key::Space, Modifiers::NONE).idle(2);
    let flipped = take(&shared).into_iter().any(|event| {
        matches!(event, ActionsEvent::Toggle(craft_ui::contract::SweepStep::Flip(edit))
            if edit.key == ActionSelection::Action(0) && edit.column == INCLUDE_COLUMN)
    });
    assert!(flipped, "Space flips the row's include cell");
}

/// A step row is a small control high, shorter than its action's row; a set row is a plain row as high as an action's.
#[trial]
fn actions_panel_step_rows_are_shorter_than_action_rows() {
    let mut shown = app(two_sets());
    shown.state.expanded.insert("Loose".into());
    let (fixture, _) = rig(shown);
    let (action, step, set) = (node(&fixture, "Loose").rect, node(&fixture, "Run a").rect, node(&fixture, "Alpha").rect);
    assert!(step.height() < action.height(), "the step row ({step:?}) is shorter than the action row ({action:?})");
    assert_eq!(set.height(), action.height(), "a set row is as high as an action row");
}

/// A click at `pos`, with the pointer moved there first.
fn click(fixture: &mut Fixture, pos: Pos2) {
    fixture.frame(vec![pointer::moved(pos)]);
    fixture.frame(vec![pointer::press(pos)]);
    fixture.frame(vec![pointer::release(pos)]);
    fixture.idle(2);
}

/// In Button Mode every action is a button as wide as the others and the body; a click plays its action once.
#[trial]
fn actions_panel_button_mode_buttons_span_the_body_and_a_click_plays_once() {
    let mut shown = app(two_sets());
    shown.state.settings.button_mode = true;
    let (mut fixture, shared) = rig(shown);
    let buttons: Vec<Target> = ["Loose", "First", "Second"].iter().map(|name| node(&fixture, name)).collect();
    let width = buttons[0].rect.width();
    assert!(buttons.iter().all(|button| button.rect.width() == width), "the buttons share one width: {buttons:?}");
    assert!(width > PANEL.x / 2.0, "a button spans the body, not its name ({width})");
    click(&mut fixture, buttons[1].center());
    let plays: Vec<_> = take(&shared).into_iter().filter(|event| matches!(event, ActionsEvent::Play { .. })).collect();
    assert!(matches!(plays.as_slice(), [ActionsEvent::Play { action: 1, from: 0 }]), "one Play of First: {plays:?}");
}

/// The sets a panel reported duplicating.
fn duplicates(events: &[ActionsEvent]) -> Vec<ActionSelection> {
    events
        .iter()
        .filter_map(|event| match event {
            ActionsEvent::Duplicate(row) => Some(row.clone()),
            _ => None,
        })
        .collect()
}

/// Drags the row labelled `label` onto the footer's Create new action.
fn drag_onto_new_action(fixture: &mut Fixture, label: &str) {
    let (from, to) = (node(fixture, label).center(), node(fixture, "Create new action").center());
    drag_to(fixture, from, to);
}

/// An action row and a step row of the panel's own list dropped on Create new action each report one
/// Duplicate of that row; nothing is taken while recording or playing.
#[trial]
fn a_row_dropped_on_new_action_reports_duplicate() {
    let mut shown = app(two_sets());
    shown.state.expanded.insert("Loose".into());
    let (mut fixture, shared) = rig(shown);
    drag_onto_new_action(&mut fixture, "Loose");
    assert_eq!(duplicates(&take(&shared)), [ActionSelection::Action(0)]);
    drag_onto_new_action(&mut fixture, "Run a");
    assert_eq!(duplicates(&take(&shared)), [ActionSelection::Step(0, 0)]);

    let mut playing = app(two_sets());
    playing.host.playing = true;
    let (mut fixture, shared) = rig(playing);
    drag_onto_new_action(&mut fixture, "Loose");
    assert_eq!(duplicates(&take(&shared)), [], "no drop is taken while playing");

    let mut recording = app(two_sets());
    recording.host.recording = Some(1);
    let (mut fixture, shared) = rig(recording);
    drag_onto_new_action(&mut fixture, "Loose");
    assert_eq!(duplicates(&take(&shared)), [], "no drop is taken while recording");
}

/// A disabled panel reports nothing for a click on a row or a footer button.
#[trial]
fn actions_panel_disabled_reports_nothing() {
    let shared = Rc::new(RefCell::new(app(two_sets())));
    let shown = Rc::clone(&shared);
    let mut fixture = Fixture::new(move |ui| {
        let App { state, list, host, events } = &mut *shown.borrow_mut();
        events.extend(ActionsPanel::new(state, list).host(&*host).enabled(false).show(ui).events);
    });
    fixture.room(PANEL);
    fixture.settle();
    for name in ["Loose", "Create new set"] {
        let at = node(&fixture, name).center();
        click(&mut fixture, at);
    }
    assert_eq!(take(&shared), [], "a disabled panel reports no event");
    assert_eq!(shared.borrow().state.selected, None, "a click selects no row");
}

/// The panel menu's last group is Clear All Actions, Reset Actions…, Load Actions…, Replace Actions…, Save Actions…;
/// the three whole-list commands are off while recording, Clear All also with nothing to clear, and each reports
/// its event.
#[trial]
fn actions_panel_menu_offers_the_library_commands() {
    use craft_automation::ui::actions::{ActionsMenuAction, ActionsMenuFacts, ActionsPanelCommands as C, panel_rows};
    use craft_ui::menu::PanelRow;
    use craft_ui::runtime::commands::CommandRef;
    let rows = panel_rows(ActionsMenuFacts::new(), &|_| true);
    let last: Vec<String> = rows.iter().rev().take_while(|row| !matches!(row, PanelRow::Separator)).map(|row| format!("{row:?}")).collect();
    let expected: Vec<String> =
        [C::Save, C::Replace, C::Load, C::Reset, C::ClearAll].into_iter().map(|c| format!("{:?}", PanelRow::Command(CommandRef::from(c)))).collect();
    assert_eq!(last, expected);

    let mut panel = ActionsPanelState::default();
    let list = list_of(vec![action("A", None, &["image.invert"])]);
    let idle = ActionsMenuFacts::new();
    let recording = ActionsMenuFacts::new().recording(true);
    for command in [C::ClearAll, C::Reset, C::Replace] {
        assert!(command.state(&panel, &list, idle).is_enabled() && !command.state(&panel, &list, recording).is_enabled());
    }
    assert!(!C::ClearAll.state(&panel, &ActionList::new(), idle).is_enabled());
    let events: Vec<_> = [C::ClearAll, C::Reset, C::Replace].into_iter().map(|c| c.run(&mut panel, &list, idle)).collect();
    assert_eq!(events, [ActionsEvent::ClearAll, ActionsEvent::Reset, ActionsEvent::Replace].map(|event| Some(ActionsMenuAction::Event(event))));
}

/// A step row has an include and a dialog cell, or with `StepCells::Include` the include cell only; a set row with steps
/// has an include cell whose press reports a toggle of the set, and a set without steps has none.
#[trial]
fn a_set_row_has_an_include_cell_and_the_include_variant_has_no_dialog_column() {
    let mut shown = app(two_sets());
    shown.state.expanded.insert("First".into());
    let (fixture, _) = rig(shown);
    assert!(fixture.by_label("Include in playback: Run b").is_some(), "a step row has its include cell");
    assert!(fixture.by_label("Show dialog during playback: Run b").is_some(), "and its dialog cell");

    let mut list = two_sets();
    list.new_set("Hollow").unwrap();
    let mut shown = app(list);
    shown.state.expanded.insert("First".into());
    let (mut fixture, shared) = rig_cells(shown, StepCells::Include);
    assert!(fixture.by_label("Include in playback: Run b").is_some(), "the include cell stays");
    assert!(fixture.by_label("Show dialog during playback: Run b").is_none(), "the dialog cell is left out");
    assert!(fixture.by_label("Include in playback: Hollow").is_none(), "a set with no steps has no include cell");

    let cell = node(&fixture, "Include in playback: Alpha");
    click(&mut fixture, cell.center());
    let toggled = take(&shared).into_iter().any(|event| {
        matches!(event, ActionsEvent::Toggle(craft_ui::contract::SweepStep::Flip(edit))
            if edit.key == ActionSelection::Set("Alpha".into()) && edit.column == INCLUDE_COLUMN)
    });
    assert!(toggled, "a press on a set's include cell reports a toggle of the set");
}

/// With `StepCells::IncludeAndGroupDialog`, a step without a dialog has no dialog cell, and an action or set row has one
/// only when a step below has a dialog. The cell is on when all of those steps show it, so a press then turns them off;
/// from mixed or off it turns them on. The default variant has no dialog cell on an action or set row.
#[trial]
fn group_rows_have_a_dialog_cell_over_the_steps_that_have_a_dialog() {
    let rig = |marked: &[usize], cells: StepCells| {
        let mut first = action("First", Some("Alpha"), &["a", "plain", "b"]);
        first.dialogs.extend(marked);
        let mut shown = app(list_of(vec![first, action("Second", Some("Beta"), &["plain"])]));
        shown.state.expanded.extend(["First".to_owned(), "Second".to_owned()]);
        shown.host.without_dialog.extend([(0, 1), (1, 0)]);
        rig_cells(shown, cells)
    };
    let name = |row: &str| format!("Show dialog during playback: {row}");

    let (fixture, _) = rig(&[], StepCells::default());
    for row in ["First", "Alpha", "Run plain"] {
        assert!(fixture.by_label(&name(row)).is_none(), "{row} has no dialog cell");
    }
    assert!(fixture.by_label(&name("Run a")).is_some(), "a step has one in the default variant");

    for (marked, state, on) in [(&[][..], Mixed::Same(false), true), (&[0], Mixed::Mixed, true), (&[0, 2], Mixed::Same(true), false)] {
        for (row, key) in [("First", ActionSelection::Action(0)), ("Alpha", ActionSelection::Set("Alpha".into()))] {
            let (mut fixture, shared) = rig(marked, StepCells::IncludeAndGroupDialog);
            for without in ["Second", "Beta", "Run plain"] {
                assert!(fixture.by_label(&name(without)).is_none(), "{without} has no dialog cell");
            }
            let cell = node(&fixture, &name(row));
            assert_eq!(fixture.tree().toggled_of(cell.node), Some(state), "{row} with steps {marked:?} marked");
            click(&mut fixture, cell.center());
            let flips: Vec<_> = take(&shared)
                .into_iter()
                .filter_map(|event| match event {
                    ActionsEvent::Toggle(craft_ui::contract::SweepStep::Flip(edit)) => Some((edit.key, edit.column, edit.on)),
                    _ => None,
                })
                .collect();
            assert_eq!(flips, [(key, DIALOG_COLUMN, on)], "{row} with steps {marked:?} marked");
        }
    }
}

#[trial]
fn clicking_a_reserved_empty_dialog_cell_emits_no_toggle() {
    let mut shown = app(list_of(vec![action("First", Some("Alpha"), &["a", "plain"])]));
    shown.state.expanded.insert("First".into());
    shown.host.without_dialog.insert((0, 1));
    let (mut fixture, shared) = rig_cells(shown, StepCells::IncludeAndGroupDialog);
    let dialog = node(&fixture, "Show dialog during playback: Run a").center();
    let row = node(&fixture, "Run plain").rect;
    let empty = Pos2::new(dialog.x, row.center().y);
    assert!(row.contains(empty), "the empty cell is inside the step row");
    assert!(fixture.by_label("Show dialog during playback: Run plain").is_none());

    take(&shared);
    click(&mut fixture, empty);
    let events = take(&shared);
    assert!(!events.iter().any(|event| matches!(event, ActionsEvent::Toggle(_))), "the empty cell emitted a toggle: {events:?}");
}

/// Names at each level align even when some rows lack cells, and actions start further in than their set.
/// In both directions, sets start at the same place with Include and IncludeAndDialog.
/// They start further in with IncludeAndGroupDialog.
#[trial]
fn the_names_of_one_level_start_at_the_same_place() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let [include, dialog, group_dialog] = [StepCells::Include, StepCells::IncludeAndDialog, StepCells::IncludeAndGroupDialog].map(|cells| {
            let mut list = list_of(vec![
                action("First", Some("Alpha"), &["a", "plain"]),
                action("Second", Some("Alpha"), &["other"]),
                action("Hollow", Some("Alpha"), &[]),
            ]);
            list.new_set("Beta").unwrap();
            let mut shown = app(list);
            shown.state.expanded.insert("First".to_owned());
            shown.host.without_dialog.extend([(0, 1), (1, 0)]);
            shown.host.recording = Some(0);
            shown.host.pending = vec![step("next")];
            let (mut fixture, _) = rig_cells(shown, cells);
            fixture.direction(direction);
            fixture.settle();
            let texts = fixture.texts();
            // The name's reading start, larger further in.
            let start = |name: &str| {
                let room = texts.iter().find(|text| text.text == name).unwrap_or_else(|| panic!("{name} shows")).rect;
                if direction == Direction::Rtl { -room.right() } else { room.left() }
            };
            let level = |names: &[&str]| {
                let starts: Vec<_> = names.iter().map(|name| start(name)).collect();
                for (name, at) in names.iter().zip(&starts) {
                    assert!((at - starts[0]).abs() < 0.5, "{name} starts where {} does with {cells:?}, {direction:?}: {starts:?}", names[0]);
                }
                starts[0]
            };
            let sets = level(&["Alpha", "Beta"]);
            let actions = level(&["First", "Second", "Hollow"]);
            level(&["Run a", "Run plain", "Run next"]);
            assert!(sets < actions, "an action starts further in than its set with {cells:?}, {direction:?}: {sets} {actions}");
            sets
        });
        assert!((include - dialog).abs() < 0.5, "set names start at the same place with Include and IncludeAndDialog in {direction:?}");
        assert!(group_dialog > include.max(dialog), "set names start further in with IncludeAndGroupDialog in {direction:?}");
    }
}

/// The recording mark of an action takes no room from its indent, so its name starts where the other actions' names do
/// in a narrow panel too.
#[trial]
fn a_recording_actions_name_lines_up_with_the_others_in_a_narrow_panel() {
    let mut shown = app(list_of(vec![action("First", Some("Alpha"), &["a"]), action("Second", Some("Alpha"), &["other"])]));
    shown.host.recording = Some(0);
    let (mut fixture, _) = rig_cells(shown, StepCells::Include);
    for width in (100..=300).step_by(8) {
        fixture.room(Vec2::new(width as f32, 520.0)).settle();
        let texts = fixture.texts();
        let start = |name: &str| texts.iter().find(|text| text.text == name).unwrap_or_else(|| panic!("{name} shows")).rect.left();
        let (recording, other) = (start("First"), start("Second"));
        assert!((recording - other).abs() < 0.5, "in a panel {width} wide the recording action starts at {recording}, the other at {other}");
    }
}

/// Escape during a sweep puts back only the cells the app was told to change before it began to play: the cells crossed
/// while it plays, and a press that began while it plays, report nothing.
#[trial]
fn a_sweep_canceled_after_playback_began_is_restored() {
    use craft_ui::contract::SweepStep;
    let press = |playing_first: bool| {
        let mut shown = app(list_of(vec![action("First", Some("Alpha"), &["a"]), action("Second", Some("Alpha"), &["b"])]));
        shown.host.playing = playing_first;
        let (mut fixture, shared) = rig_cells(shown, StepCells::IncludeAndGroupDialog);
        let cell = |fixture: &Fixture, row: &str| node(fixture, &format!("Show dialog during playback: {row}")).center();
        let (first, second) = (cell(&fixture, "First"), cell(&fixture, "Second"));
        fixture.drag_hold_at(first, Vec2::ZERO);
        let pressed = take(&shared);
        shared.borrow_mut().host.playing = true;
        fixture.frame(vec![pointer::moved(second)]).idle(2);
        assert_eq!(take(&shared), [], "a cell crossed while the app plays reports nothing");
        fixture.key(Key::Escape, Modifiers::NONE).idle(2);
        (pressed, take(&shared))
    };
    let (pressed, canceled) = press(false);
    assert!(matches!(&pressed[..], [ActionsEvent::Toggle(SweepStep::Flip(edit))] if edit.on), "{pressed:?}");
    assert!(
        matches!(&canceled[..], [ActionsEvent::Toggle(SweepStep::Restore(edit))] if !edit.on && edit.key == ActionSelection::Action(0)),
        "{canceled:?}"
    );
    assert_eq!(press(true), (Vec::new(), Vec::new()));
}

/// Shift on a later set row selects the sets between, across an expanded set's action rows; Delete reports the range in
/// one event; a click on an action clears the range.
#[trial]
fn shift_clicking_a_set_selects_the_range_and_delete_reports_it_once() {
    let list = list_of(vec![
        action("Loose", None, &["a"]),
        action("First", Some("Alpha"), &["b"]),
        action("Second", Some("Beta"), &["c"]),
        action("Third", Some("Gamma"), &["d"]),
    ]);
    let (mut fixture, shared) = rig(app(list));
    let (first, last) = (node(&fixture, "Alpha").center(), node(&fixture, "Gamma").center());
    click(&mut fixture, first);
    fixture.hold(Modifiers::SHIFT);
    click(&mut fixture, last);
    fixture.hold(Modifiers::NONE);
    let names = ["Alpha", "Beta", "Gamma"].map(str::to_owned).to_vec();
    assert_eq!(shared.borrow().state.selected_sets, names, "the sets between, in list order, not the actions among them");

    take(&shared);
    fixture.key(Key::Delete, Modifiers::NONE).idle(2);
    let events = take(&shared);
    let deletes: Vec<_> = events.iter().filter(|event| matches!(event, ActionsEvent::Delete(_) | ActionsEvent::DeleteSets(_))).collect();
    assert_eq!(deletes, [&ActionsEvent::DeleteSets(names)], "one event for the range");

    let row = node(&fixture, "First").center();
    click(&mut fixture, row);
    assert!(shared.borrow().state.selected_sets.is_empty(), "a click on an action ends the range");
    assert_eq!(shared.borrow().state.selected, Some(ActionSelection::Action(1)));
}

/// A right-click at `pos`, with the pointer moved there first.
fn right_click(fixture: &mut Fixture, pos: Pos2) {
    fixture.frame(vec![pointer::moved(pos)]);
    fixture.frame(vec![pointer::secondary(pos, true)]);
    fixture.frame(vec![pointer::secondary(pos, false)]);
    fixture.idle(2);
}

/// What the row `item` of the menu a right-click on `row` opens reports.
fn menu_ran(fixture: &mut Fixture, shared: &Shared, row: &str, item: &str) -> Vec<ActionsEvent> {
    let at = node(fixture, row).center();
    right_click(fixture, at);
    let at = node(fixture, item).center();
    click(fixture, at);
    take(shared)
}

/// A right-click on an action or a set selects it and opens its menu, whose rows report their event for that row;
/// Play reports nothing while an action plays.
#[trial]
fn a_rows_menu_selects_the_row_and_reports_its_rows_for_it() {
    let (mut fixture, shared) = rig(app(two_sets()));
    assert_eq!(menu_ran(&mut fixture, &shared, "First", "Action Options…"), [ActionsEvent::ActionOptions(1)]);
    assert_eq!(shared.borrow().state.selected, Some(ActionSelection::Action(1)), "the right-click selects the action");
    assert_eq!(menu_ran(&mut fixture, &shared, "Second", "Duplicate"), [ActionsEvent::Duplicate(ActionSelection::Action(2))]);
    assert_eq!(menu_ran(&mut fixture, &shared, "Alpha", "Delete Set"), [ActionsEvent::Delete(ActionSelection::Set("Alpha".into()))]);
    assert_eq!(shared.borrow().state.selected, Some(ActionSelection::Set("Alpha".into())), "the right-click selects the set");

    let mut playing = app(two_sets());
    playing.host.playing = true;
    let (mut fixture, shared) = rig(playing);
    assert_eq!(menu_ran(&mut fixture, &shared, "First", "Play"), [], "Play is off while an action plays");
}

/// A right-click that moves before its release asks for no row's menu; it must not bring back the menu of the row
/// right-clicked before, whose items would act on that action or set (photocraft#23505).
#[trial]
fn a_moved_right_click_never_opens_the_previous_rows_menu() {
    for (before, item) in [("First", "Duplicate"), ("Alpha", "Duplicate Set")] {
        let (mut fixture, shared) = rig(app(two_sets()));
        let first = node(&fixture, before).center();
        right_click(&mut fixture, first);
        assert!(fixture.by_label(item).is_some(), "the menu of {before} opened");
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert!(fixture.by_label(item).is_none(), "Escape closed it");
        take(&shared);

        let second = node(&fixture, "Second").center();
        let moved = second + Vec2::new(12.0, 0.0);
        fixture.frame(vec![pointer::moved(second)]);
        fixture.frame(vec![pointer::secondary(second, true)]);
        fixture.frame(vec![pointer::moved(moved)]);
        fixture.frame(vec![pointer::secondary(moved, false)]);
        fixture.idle(3);
        // Whatever menu the release opened, its Duplicate must not reach the row right-clicked before.
        if let Some(duplicate) = fixture.by_label(item) {
            fixture.click(&duplicate).idle(2);
        }
        let copied = duplicates(&take(&shared));
        assert!(copied.iter().all(|row| *row == ActionSelection::Action(2)), "{before} is not duplicated: {copied:?}");
    }
}

/// A right-click on another row while a row's menu is open opens that row's menu: the close of the menu it replaces
/// doesn't drop the new row's target.
#[trial]
fn a_right_click_on_another_row_with_a_menu_open_opens_that_rows_menu() {
    let (mut fixture, shared) = rig(app(two_sets()));
    // A lower row's menu first, and a set's: it is short, so it hangs down from the pointer and leaves the upper row free.
    let beta = node(&fixture, "Beta").center();
    right_click(&mut fixture, beta);
    assert!(fixture.by_label("Delete Set").is_some(), "the menu of Beta opened");
    assert_eq!(menu_ran(&mut fixture, &shared, "First", "Duplicate"), [ActionsEvent::Duplicate(ActionSelection::Action(1))]);
}

/// A row's menu closes when the list changes so that another row stands at its place, or its set is gone: a click where
/// its item was reports nothing for the row that took the place.
#[trial]
fn a_rows_menu_closes_when_the_list_no_longer_has_the_row_at_its_place() {
    type Change = fn(&mut ActionList);
    let twins = || list_of(vec![action("Twin", None, &["a"]), action("Twin", None, &["b"]), action("Last", None, &["c"])]);
    let same_steps = || list_of(vec![action("Twin", None, &["a"]), action("Twin", None, &["a"]), action("Last", None, &["c"])]);
    let mut one_step_off = same_steps();
    one_step_off.set_step(1, 0, false).unwrap();
    let cases: [(&str, ActionList, &str, &str, Change); 8] = [
        ("an earlier action is deleted", two_sets(), "First", "Duplicate", |list| {
            list.delete_action(0).unwrap();
        }),
        ("an earlier action is duplicated", two_sets(), "First", "Duplicate", |list| {
            list.duplicate_action(0, |_, _, _| {}).unwrap();
        }),
        ("the last action is deleted", two_sets(), "Second", "Duplicate", |list| {
            list.delete_action(2).unwrap();
        }),
        ("an action of the same name moves up", twins(), "Twin", "Duplicate", |list| {
            list.delete_action(0).unwrap();
            list.new_action("New", None).unwrap();
        }),
        ("actions of the same name with other steps change places", twins(), "Twin", "Duplicate", |list| {
            list.move_action(0, 1).unwrap();
        }),
        ("actions of the same name and steps, one switched off, change places", one_step_off, "Twin", "Duplicate", |list| {
            list.move_action(0, 1).unwrap();
        }),
        ("the first of two equal actions is deleted", same_steps(), "Twin", "Duplicate", |list| {
            list.delete_action(0).unwrap();
        }),
        ("the set is deleted", two_sets(), "Alpha", "Duplicate Set", |list| {
            list.delete_set("Alpha").unwrap();
        }),
    ];
    for (case, list, row, item, change) in cases {
        let (mut fixture, shared) = rig(app(list));
        let at = node(&fixture, row).center();
        right_click(&mut fixture, at);
        let at = node(&fixture, item).center();
        take(&shared);
        change(&mut shared.borrow_mut().list);
        click(&mut fixture, at);
        assert_eq!(duplicates(&take(&shared)), [], "{case}: {item} reports nothing");
        assert!(fixture.by_label(item).is_none(), "{case}: the menu closed");
    }
}

/// A row's menu stays open, and acts on its row, while edits leave the row at its place: a change the app notes for a
/// shortcut tick, a colour, or an action added after it.
#[trial]
fn a_rows_menu_stays_open_while_its_row_keeps_its_place() {
    let (mut fixture, shared) = rig(app(two_sets()));
    let at = node(&fixture, "First").center();
    right_click(&mut fixture, at);
    take(&shared);
    {
        let list = &mut shared.borrow_mut().list;
        list.touch();
        list.set_color(1, ActionColor::Red).unwrap();
        list.new_action("New", None).unwrap();
        assert_eq!(list.action(1).map(|held| held.name.as_str()), Some("First"), "the edits leave First at its place");
    }
    fixture.idle(2);
    let at = node(&fixture, "Duplicate").center();
    click(&mut fixture, at);
    assert_eq!(duplicates(&take(&shared)), [ActionSelection::Action(1)]);
}

/// The options of an action whose app keeps its shortcut there.
fn kept_shortcut(shortcut: &str) -> serde_json::Map<String, serde_json::Value> {
    serde_json::Map::from_iter([("shortcut".to_owned(), serde_json::Value::from(shortcut))])
}

/// Of two actions with one name and set that differ in their options only, the first one's menu stays open when the app
/// keeps the shortcut the menu reports in the action's options, also with an action added after both or the second one
/// changed. It closes when the second one takes the first one's place, in one edit with the shortcut or later, and when
/// the first one's options change once more without a tick.
#[trial]
fn the_menu_of_an_action_with_a_namesake_follows_its_shortcut_and_closes_when_the_namesake_takes_its_place() {
    type Change = fn(&mut ActionList);
    let swap: Change = |list| list.move_action(0, 1).unwrap();
    let save: Change = |list| {
        list.set_options(0, kept_shortcut("Shift+F2")).unwrap();
        list.new_action("New", None).unwrap();
    };
    let save_and_swap: Change = |list| {
        list.set_options(0, kept_shortcut("Shift+F2")).unwrap();
        list.move_action(0, 1).unwrap();
    };
    let change_first: Change = |list| list.set_options(0, kept_shortcut("F4")).unwrap();
    let change_second: Change = |list| list.set_options(1, kept_shortcut("F4")).unwrap();
    // The second action's shortcut, the edits that keep the menu open and the one that closes it.
    let cases: [(&str, &[Change], Change); 5] = [
        ("F3", &[save], swap),
        ("F3", &[], swap),
        ("F3", &[], save_and_swap),
        ("F3", &[save], change_first),
        ("Shift+F2", &[save, change_second], swap),
    ];
    for (at, (second, keep, close)) in cases.into_iter().enumerate() {
        let mut shown = app(list_of(vec![action("Twin", None, &["a"]), action("Twin", None, &["a"])]));
        shown.list.set_options(0, kept_shortcut("F2")).unwrap();
        shown.list.set_options(1, kept_shortcut(second)).unwrap();
        shown.host.shortcuts.insert("Twin".into(), ShortcutChoice::new(2, false, false));
        let (mut fixture, shared) = rig(shown);
        let row = node(&fixture, "Twin").center();
        right_click(&mut fixture, row);
        assert_eq!(shared.borrow().state.selected, Some(ActionSelection::Action(0)), "case {at}: the first action's menu opens");
        take(&shared);
        let shift = node(&fixture, "Shift");
        fixture.access(AccessActionKind::Click, &shift).idle(2);
        let ticks = take(&shared);
        assert!(
            matches!(ticks.as_slice(), [ActionsEvent::AssignShortcut { action: 0, choice: Some(choice), .. }] if choice.shift),
            "case {at}: the tick is reported: {ticks:?}"
        );
        for change in keep {
            change(&mut shared.borrow_mut().list);
            fixture.idle(2);
            assert!(fixture.by_label("Duplicate").is_some(), "case {at}: the menu stays open");
        }
        close(&mut shared.borrow_mut().list);
        fixture.idle(2);
        assert!(fixture.by_label("Duplicate").is_none(), "case {at}: the menu closes");
    }
}

/// The Delete events among `events`.
fn deletes(events: &[ActionsEvent]) -> Vec<ActionsEvent> {
    events.iter().filter(|event| matches!(event, ActionsEvent::Delete(_) | ActionsEvent::DeleteSets(_))).cloned().collect()
}

/// While an action records, a selected step is deleted by the footer's Delete, the Delete key and a drop on Delete; when
/// the host locks Delete while recording, the footer's Delete is off and none of them reports anything.
#[trial]
fn a_host_that_locks_delete_while_recording_turns_the_footer_and_the_key_off() {
    for locked in [false, true] {
        let mut shown = app(two_sets());
        shown.state.expanded.insert("Loose".into());
        shown.host.recording = Some(0);
        shown.host.locks_delete_while_recording = locked;
        let (mut fixture, shared) = rig(shown);
        let step = node(&fixture, "Run a").center();
        click(&mut fixture, step);
        assert_eq!(shared.borrow().state.selected, Some(ActionSelection::Step(0, 0)), "the click selects the step");
        take(&shared);
        let expected = if locked { Vec::new() } else { vec![ActionsEvent::Delete(ActionSelection::Step(0, 0))] };

        let delete = node(&fixture, "Delete");
        assert_eq!(fixture.tree().is_disabled_key(delete.node), locked, "the footer's Delete is off only when locked");
        click(&mut fixture, delete.center());
        assert_eq!(deletes(&take(&shared)), expected, "the footer's Delete, locked: {locked}");

        click(&mut fixture, step);
        take(&shared);
        fixture.key(Key::Delete, Modifiers::NONE).idle(2);
        assert_eq!(deletes(&take(&shared)), expected, "the Delete key, locked: {locked}");

        let to = node(&fixture, "Delete").center();
        drag_to(&mut fixture, step, to);
        assert_eq!(deletes(&take(&shared)), expected, "the step dropped on Delete, locked: {locked}");
    }
}

/// The panel menu's Delete takes a selected step while recording, and is off and runs nothing when the facts lock it;
/// the lock does nothing while no action records.
#[trial]
fn the_panel_menus_delete_follows_the_lock_while_recording() {
    use craft_automation::ui::actions::{ActionsMenuAction, ActionsMenuFacts, ActionsPanelCommands as C};
    let list = two_sets();
    let mut panel = ActionsPanelState { selected: Some(ActionSelection::Step(0, 0)), ..ActionsPanelState::default() };
    let recording = ActionsMenuFacts::new().recording(true);
    let locked = recording.locks_delete_while_recording(true);
    let event = Some(ActionsMenuAction::Event(ActionsEvent::Delete(ActionSelection::Step(0, 0))));
    assert!(C::Delete.state(&panel, &list, recording).is_enabled());
    assert_eq!(C::Delete.run(&mut panel, &list, recording), event);
    assert!(!C::Delete.state(&panel, &list, locked).is_enabled(), "off while recording when locked");
    assert_eq!(C::Delete.run(&mut panel, &list, locked), None);
    let idle = ActionsMenuFacts::new().locks_delete_while_recording(true);
    assert!(C::Delete.state(&panel, &list, idle).is_enabled(), "the lock applies only while recording");
    assert_eq!(C::Delete.run(&mut panel, &list, idle), event);
}

/// Two actions that share a name (in two sets) open on their own: opening the second shows its steps only (#26172).
#[trial]
fn same_named_actions_expand_on_their_own() {
    let mut shown = app(list_of(vec![action("Twin", Some("C"), &["a"]), action("Twin", Some("D"), &["b"])]));
    let list = shown.list.clone();
    shown.state.set_expanded(&list, 1, true);
    assert!(shown.state.is_expanded(&list, 1) && !shown.state.is_expanded(&list, 0));
    let (fixture, _) = rig(shown);
    assert!(fixture.by_label("Run b").is_some(), "the second Twin shows its step");
    assert!(fixture.by_label("Run a").is_none(), "the first Twin stays closed");
}

/// No action name is the key of another action's expansion, not even one spelled like a namesake's key (#26172).
#[trial]
fn an_action_name_never_shares_a_namesakes_expansion() {
    let names = ["Twin\u{1f}2", "\u{1f}2\u{1f}Twin"];
    let mut actions = vec![action("Twin", None, &["a"]), action("Twin", None, &["b"])];
    actions.extend(names.iter().map(|name| action(name, None, &["c"])));
    let list = list_of(actions);
    let mut state = ActionsPanelState::default();
    state.set_expanded(&list, 1, true);
    assert!(!state.is_expanded(&list, 2) && !state.is_expanded(&list, 3), "only the second Twin opens");
}

/// Expansion stays with the action when a drag moves it past a namesake, and when an earlier namesake is deleted
/// (#26172).
#[trial]
fn a_namesakes_expansion_follows_it_through_moves_and_deletes() {
    let mut shown = app(list_of(vec![action("Twin", None, &["a"]), action("Twin", None, &["b"]), action("End", None, &["c"])]));
    let list = shown.list.clone();
    shown.state.set_expanded(&list, 0, true);
    let (mut fixture, shared) = rig(shown);
    let (from, to) = (node(&fixture, "Twin").center(), at(&node(&fixture, "End"), 0.9));
    drag_to(&mut fixture, from, to);
    assert_eq!(moves(&take(&shared)), [(ActionSelection::Action(0), ActionPlace::action(2, None))]);
    let mut shown = shared.borrow_mut();
    shown.list.move_action(0, 2).unwrap();
    let list = shown.list.clone();
    assert!(shown.state.is_expanded(&list, 2) && !shown.state.is_expanded(&list, 0), "the moved Twin stays open, the other closed");

    shown.state.remove_expanded(&list, 0);
    shown.list.delete_action(0).unwrap();
    let list = shown.list.clone();
    assert!(shown.state.is_expanded(&list, 1), "the open Twin stays open when the closed one goes");
}

/// Renaming an action keeps every action's expansion: its namesake's count moves with the rename (#26172).
#[trial]
fn a_rename_keeps_the_namesakes_expansion() {
    let mut list = list_of(vec![action("Twin", None, &["a"]), action("Twin", None, &["b"])]);
    let mut state = ActionsPanelState::default();
    state.set_expanded(&list, 1, true);
    for (index, name) in [(0, "Other"), (1, " Other ")] {
        state.rename_expanded(&list.clone(), index, name);
        list.rename(index, name, |_, _, _| {}).unwrap();
        assert!(state.is_expanded(&list, 1) && !state.is_expanded(&list, 0), "the second action stays open after renaming {index}");
    }
}
