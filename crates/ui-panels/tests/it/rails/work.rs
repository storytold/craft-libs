//! The work a rail does in a pass: its grid replays while the pointer is away, tips included, a grid that runs reads
//! each tool's command once, a press beside the rail runs no slot, a press held on one slot runs only that slot's
//! button, and a tool switch or a changed remembered tool runs only the slots it changes.

use super::{CUT, HELD, REDO, UNDO, tools};
use craft_behavior::Mixed;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Props as _, Role, Show as _, Tracked};
use craft_ui::display::Text;
use craft_ui::rails::{LastUsed, ToolRail, ToolSlot, ToolTips};
use craft_ui::runtime::commands::{EditCommands, resolve};
use craft_ui::runtime::env::RootEnv;
use craft_ui::testing::access::focused_key;
use craft_ui::testing::pointer::{moved, press, release, secondary};
use craft_ui::testing::{Fixture, MemoRun, audit_replays, last_frame_memo_runs, last_pass_command_reads, last_pass_memo_runs, last_pass_runs, trial};
use egui::{Key, Modifiers, Ui};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::rc::Rc;

/// Undo's tip, while `on`.
struct Tips {
    on: bool,
    independent: bool,
    delay: Option<f64>,
}

impl ToolTips<u8> for Tips {
    fn has(&self, tool: &u8) -> bool {
        self.on && *tool == UNDO
    }

    fn show(&self, _: &u8, ui: &mut Ui) {
        Text::new("Steps back one edit").show(ui);
    }

    fn independent_of_plain_tooltips(&self) -> bool {
        self.independent
    }

    fn delay(&self) -> Option<f64> {
        self.delay
    }
}

/// A rail of two slots, Undo and Redo then Cut, with Undo's tip while `on` holds.
fn rig(on: Rc<Cell<bool>>, independent: bool) -> Fixture {
    rig_after(on, independent, None)
}

/// [`rig`] with Undo's tip after `delay`.
fn rig_after(on: Rc<Cell<bool>>, independent: bool, delay: Option<f64>) -> Fixture {
    let slots = Tracked::new(vec![ToolSlot::new(0, tools(&[UNDO, REDO])), ToolSlot::new(1, tools(&[CUT]))]);
    let last = Tracked::new(LastUsed::default());
    let mut fixture = Fixture::new(move |ui| {
        let tips = Tips { on: on.get(), independent, delay };
        ToolRail::new("Tools", &slots, &UNDO, &last).tips(&tips).show_rail(ui, |_, _| {});
    });
    fixture.settle();
    fixture
}

/// How the slot grid took part in the last pass: `(ran, replayed)`.
fn grid_runs(fixture: &Fixture) -> (u32, u32) {
    let runs = last_pass_memo_runs(fixture.ctx()).into_iter().filter(|(name, _, _)| name.contains("GridProps"));
    runs.fold((0, 0), |(ran, replayed), (_, _, run)| match run {
        MemoRun::Ran => (ran + 1, replayed),
        MemoRun::Replayed => (ran, replayed + 1),
        _ => (ran, replayed),
    })
}

#[trial]
fn a_rail_with_tips_replays_its_grid_while_the_pointer_is_away_and_still_shows_the_tip() {
    let on = Rc::new(Cell::new(true));
    let mut fixture = rig(Rc::clone(&on), false);
    fixture.frame(vec![]);
    assert_eq!(grid_runs(&fixture), (0, 1), "with the pointer away and nothing changed, the grid replays");

    let undo = fixture.by_role(Role::BUTTON).into_iter().next().expect("the Undo slot's button shows");
    fixture.frame(vec![moved(undo.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    assert!(fixture.texts().iter().any(|run| run.text == "Steps back one edit"), "resting on Undo's button shows its tip");

    // The grid runs on while the hover it ended winds down, about a second.
    fixture.frame(vec![egui::Event::PointerGone]);
    fixture.advance(2.0);
    fixture.settle();
    fixture.frame(vec![]);
    assert_eq!(grid_runs(&fixture), (0, 1), "once the pointer has left, the grid replays again");

    // The audit runs the grid where it would replay and fails on any difference between the two.
    audit_replays(fixture.ctx(), true);
    fixture.idle(3);
    audit_replays(fixture.ctx(), false);

    on.set(false);
    fixture.frame(vec![]);
    assert_eq!(grid_runs(&fixture), (1, 0), "a change in which tools have a tip runs the grid");
}

#[trial]
fn only_opted_in_rich_rail_tips_show_while_plain_tooltips_are_off() {
    for independent in [false, true] {
        let mut fixture = rig(Rc::new(Cell::new(true)), independent);
        fixture.root(RootEnv::default().tooltips(false)).settle();
        let undo = fixture.by_label("Undo").expect("the Undo slot");
        fixture.frame(vec![moved(undo.center())]);
        fixture.advance(DELAY).settle();
        assert_eq!(fixture.texts().iter().any(|run| run.text == "Steps back one edit"), independent);
    }

    for plain_tooltips in [false, true] {
        let mut fixture = rig(Rc::new(Cell::new(true)), true);
        fixture.root(RootEnv::default().tooltips(plain_tooltips)).settle();
        let cut = fixture.by_label("Cut").expect("the Cut slot");
        let command = resolve(fixture.ctx(), EditCommands::Cut);
        let chord = command.chord_text.as_deref().expect("Cut has a shortcut");
        let plain = format!("Cut ({chord})");
        fixture.frame(vec![moved(cut.center())]);
        fixture.advance(DELAY).settle();
        assert_eq!(fixture.texts().iter().any(|run| run.text == plain), plain_tooltips, "an ordinary tool still follows the window preference");
    }
}

/// storytold/photocraft#28434: a host's tips may wait longer than the plain tooltips beside them.
#[trial]
fn a_rich_rail_tip_waits_for_the_hosts_delay() {
    for independent in [false, true] {
        let mut fixture = rig_after(Rc::new(Cell::new(true)), independent, Some(DELAY * 2.0));
        let undo = fixture.by_label("Undo").expect("the Undo slot");
        fixture.frame(vec![moved(undo.center())]);
        fixture.advance(DELAY * 1.5).settle();
        assert!(!fixture.texts().iter().any(|run| run.text == "Steps back one edit"), "the common delay is over, the host's is not");
        fixture.advance(DELAY).settle();
        assert!(fixture.texts().iter().any(|run| run.text == "Steps back one edit"), "the tip shows after the host's delay");
    }
}

/// A tip that only waits longer leaves the hovered hint the text it has without a delay.
#[trial]
fn a_rail_tips_delay_keeps_the_hovered_hint() {
    let hint_with = |delay: Option<f64>| {
        let slots = Tracked::new(vec![ToolSlot::new(0, tools(&[UNDO, REDO]))]);
        let last = Tracked::new(LastUsed::default());
        let hint = Rc::new(RefCell::new(None));
        let read = Rc::clone(&hint);
        let mut fixture = Fixture::new(move |ui| {
            let tips = Tips { on: true, independent: false, delay };
            ToolRail::new("Tools", &slots, &UNDO, &last).tips(&tips).show_rail(ui, |_, _| {});
            *read.borrow_mut() = craft_ui::contract::tooltip::hovered_hint(ui.ctx());
        });
        fixture.settle();
        let undo = fixture.by_label("Undo").expect("the Undo slot");
        fixture.frame(vec![moved(undo.center())]);
        let text = hint.borrow().as_deref().map(str::to_owned);
        text
    };
    let plain = hint_with(None).expect("the hovered tool has a hint");
    assert!(plain.contains("Undo"), "the hint names the tool: {plain:?}");
    assert_eq!(hint_with(Some(DELAY * 2.0)), Some(plain));
}

#[trial]
fn an_independent_rich_rail_tip_is_available_on_keyboard_focus() {
    let show_tip = Rc::new(Cell::new(true));
    let mut fixture = rig(Rc::clone(&show_tip), true);
    fixture.root(RootEnv::default().tooltips(false)).settle();
    let undo = fixture.by_label("Undo").expect("the Undo slot");
    fixture.key(Key::Tab, Modifiers::NONE).advance(DELAY).settle();
    assert_eq!(focused_key(fixture.tree()), undo.node);
    assert!(fixture.texts().iter().any(|run| run.text == "Steps back one edit"));

    show_tip.set(false);
    fixture.advance(2.0).settle();
    assert_eq!(focused_key(fixture.tree()), undo.node, "removing the tip leaves focus on the tool");
    assert!(!fixture.texts().iter().any(|run| run.text == "Steps back one edit"));
}

/// A rich tip that goes while plain tooltips are off fades out with nothing in it: the tool's plain tooltip, which the
/// button takes back once the host has no tip for it, does not show in the fading layer.
#[trial]
fn a_rich_rail_tip_that_goes_while_plain_tooltips_are_off_shows_no_plain_text_as_it_fades() {
    let show_tip = Rc::new(Cell::new(true));
    let mut fixture = rig(Rc::clone(&show_tip), true);
    fixture.root(RootEnv::default().tooltips(false)).settle();
    let undo = fixture.by_label("Undo").expect("the Undo slot");
    let command = resolve(fixture.ctx(), EditCommands::Undo);
    let plain = format!("Undo ({})", command.chord_text.as_deref().expect("Undo has a shortcut"));
    fixture.frame(vec![moved(undo.center())]);
    fixture.advance(DELAY).settle();
    assert!(fixture.texts().iter().any(|run| run.text == "Steps back one edit"), "the rich tip shows");

    show_tip.set(false);
    for _ in 0..12 {
        fixture.frame(vec![moved(undo.center())]);
        assert!(!fixture.texts().iter().any(|run| run.text == plain), "no plain tooltip while plain tooltips are off");
        fixture.advance(0.02);
    }
}

#[trial]
fn a_grid_that_runs_reads_each_tool_command_once() {
    let mut fixture = rig(Rc::new(Cell::new(false)), false);
    let undo = fixture.by_role(Role::BUTTON).into_iter().next().expect("the Undo slot's button shows");
    fixture.frame(vec![moved(undo.center())]);
    fixture.frame(vec![moved(undo.center() + egui::vec2(1.0, 0.0))]);
    assert_eq!(grid_runs(&fixture).0, 1, "with the pointer over it, the grid runs");
    let reads = last_pass_command_reads(fixture.ctx());
    assert!(reads <= READS, "a pass of the grid reads {reads} command states, at most {READS}");
}

/// The flyout buttons that ran in each of 3 passes while a press holds the flyout of the first slot open, in a rail of
/// that slot (Undo and Redo, with the tear-off bar) and `others` more slots of Cut and Redo. The audit checks each
/// replay of the passes against a run.
fn held_flyout_button_runs(others: u32) -> Vec<u32> {
    let mut all = vec![ToolSlot::new(0, tools(&[UNDO, REDO]))];
    all.extend((1..=others).map(|id| ToolSlot::new(id, tools(&[CUT, REDO]))));
    let (slots, last) = (Tracked::new(all), Tracked::new(LastUsed::default()));
    let mut fixture = Fixture::new(move |ui| {
        ToolRail::new("Tools", &slots, &UNDO, &last).tear_off().show_rail(ui, |_, _| {});
    });
    fixture.room(egui::Vec2::new(300.0, 600.0)).settle();
    let undo = fixture.by_role(Role::BUTTON).into_iter().next().expect("the Undo slot's button shows").center();
    fixture.frame(vec![moved(undo), press(undo)]);
    fixture.advance(HELD);
    fixture.frame(vec![]);
    assert!(fixture.by_label("Redo").is_some(), "the held press opened the Undo slot's flyout");
    audit_replays(fixture.ctx(), true);
    let runs = (0..3)
        .map(|_| {
            fixture.frame(vec![]);
            let runs = last_pass_runs(fixture.ctx());
            runs.iter().filter(|(name, _)| name.contains("FlyoutButton")).map(|(_, runs)| *runs).sum()
        })
        .collect();
    audit_replays(fixture.ctx(), false);
    assert!(fixture.by_label("Redo").is_some(), "the flyout stays open while the press is held");
    runs
}

/// While a press holds one slot's flyout open the rail runs that slot's button in every pass; the other slots' buttons
/// replay, so the work of a pass does not grow with the slots.
#[trial]
fn a_held_flyout_runs_only_its_own_slots_button() {
    let alone = held_flyout_button_runs(0);
    assert!(alone.iter().all(|runs| *runs > 0), "the held button runs in every pass: {alone:?}");
    assert_eq!(held_flyout_button_runs(6), alone, "the 6 other slots' buttons replay while the press is held");
}

/// The slots of the press trials.
const SLOTS: u32 = 23;
/// A point of the press trials' window beside their one-column rail, over nothing.
const BESIDE: egui::Pos2 = egui::pos2(700.0, 500.0);

/// A rail of `SLOTS` slots of two tools in one column, with the double-click flyouts on. The first slot holds Undo and
/// Redo, the others Cut and Redo. The second value lists the tools the rail selected.
fn press_rig() -> (Fixture, Rc<RefCell<Vec<u8>>>) {
    let mut all = vec![ToolSlot::new(0, tools(&[UNDO, REDO]))];
    all.extend((1..SLOTS).map(|id| ToolSlot::new(id, tools(&[CUT, REDO]))));
    let (slots, last) = (Tracked::new(all), Tracked::new(LastUsed::default()));
    let selected = Rc::<RefCell<Vec<u8>>>::default();
    let seen = Rc::clone(&selected);
    let mut fixture = Fixture::new(move |ui| {
        let out = ToolRail::new("Tools", &slots, &UNDO, &last).double_click_flyouts().show_column(ui, |_, _| {});
        seen.borrow_mut().extend(out.select);
    });
    fixture.window(egui::Vec2::new(900.0, 1600.0)).settle();
    (fixture, selected)
}

/// The distinct slot views and grid views that ran in a frame with `events`.
fn rail_runs(fixture: &mut Fixture, events: Vec<egui::Event>) -> (usize, usize) {
    fixture.frame(events);
    let runs = last_frame_memo_runs(fixture.ctx());
    let ran = |view: &str| {
        let ran = runs.iter().filter(|(name, _, run)| name.contains(view) && matches!(run, MemoRun::Ran));
        ran.map(|(_, id, _)| *id).collect::<HashSet<_>>().len()
    };
    (ran("SlotProps"), ran("GridProps"))
}

/// A press and a release beside the rail run none of its slots, nor its grid; a press on one slot's button runs that
/// slot alone. The audit checks each replay of the passes against a run.
#[trial]
fn a_press_beside_the_rail_runs_no_slot_and_a_press_on_a_button_runs_its_slot() {
    let (mut fixture, _) = press_rig();
    let undo = fixture.by_label("Undo").expect("the Undo slot's button shows").center();
    assert!(fixture.by_role(Role::BUTTON).iter().all(|button| button.rect.right() < BESIDE.x), "the point lies beside the buttons");
    fixture.frame(vec![moved(BESIDE)]).settle();
    audit_replays(fixture.ctx(), true);
    let pressed = rail_runs(&mut fixture, vec![press(BESIDE)]);
    let released = rail_runs(&mut fixture, vec![release(BESIDE)]);
    audit_replays(fixture.ctx(), false);
    assert_eq!((pressed, released), ((0, 0), (0, 0)), "(slots, grids) that ran for the press and for the release beside the rail");

    fixture.frame(vec![moved(undo)]).settle();
    assert_eq!(rail_runs(&mut fixture, vec![press(undo)]).0, 1, "the press on Undo's button runs its slot alone");
}

/// A slot that replayed a press beside the rail still takes every gesture on its button.
#[trial]
fn a_slot_that_replayed_a_press_elsewhere_still_takes_each_gesture() {
    /// A rail whose slots replayed a click beside it, with the pointer over Undo's button at the returned point.
    fn rested() -> (Fixture, Rc<RefCell<Vec<u8>>>, egui::Pos2) {
        let (mut fixture, selected) = press_rig();
        fixture.click_at(BESIDE).settle();
        let at = fixture.by_label("Undo").expect("the Undo slot's button shows").center();
        fixture.frame(vec![moved(at)]);
        (fixture, selected, at)
    }
    let open = |fixture: &Fixture| !fixture.by_role(Role::MENU).is_empty();

    let (mut click, selected, at) = rested();
    click.click_at(at).idle(2);
    assert_eq!((selected.take(), open(&click)), (vec![UNDO], false), "a click selects the shown tool and opens nothing");
    click.frame(vec![press(at)]).idle(2);
    assert!(open(&click), "the second press of a double-click opens the flyout");
    click.release_at(at).idle(2);
    assert_eq!((selected.take(), open(&click)), (vec![UNDO], true), "its release is a click, and the flyout stays open");

    let (mut hold, selected, at) = rested();
    hold.frame(vec![press(at)]).advance(HELD).idle(3);
    assert!(open(&hold), "a held press opens the flyout");
    let row = hold.by_label("Redo").expect("the flyout lists Redo").center();
    hold.frame(vec![moved(row)]).release_at(row).idle(2);
    assert_eq!((selected.take(), open(&hold)), (vec![REDO], false), "its release over a row picks the row's tool");

    let (mut away, selected, at) = rested();
    away.drag_hold_at(at, egui::vec2(80.0, 0.0)).idle(2);
    assert!(open(&away), "a press dragged off the button opens the flyout");
    away.frame(vec![moved(BESIDE)]).release_at(BESIDE).idle(2);
    assert_eq!((selected.take(), open(&away)), (vec![], false), "its release elsewhere closes the flyout and picks nothing");

    let (mut context, selected, at) = rested();
    context.frame(vec![secondary(at, true)]).frame(vec![secondary(at, false)]).idle(3);
    assert_eq!((selected.take(), open(&context)), (vec![], true), "a right click opens the flyout and selects nothing");
    context.click_at(BESIDE).idle(2);
    assert!(!open(&context), "a press elsewhere closes the open flyout");
}

/// The command reads of a pass in which the grid runs: each of the 3 tools once, and those of the two buttons' faces.
/// A grid whose buttons resolve each tool again reads 18.
const READS: u32 = 9;

/// A rail of 8 slots whose host keeps the current tool and the remembered tools, as an app does: Undo and Redo, then
/// Cut, then six slots of one tool each (ids 10 to 15). Each tool is keyed `tools.t<id>`.
struct Host {
    fixture: Fixture,
    current: Rc<Cell<u8>>,
    last: Rc<RefCell<Tracked<LastUsed<u8>>>>,
}

fn host(current: u8) -> Host {
    let keyed = |ids: &[u8]| -> Vec<_> {
        tools(ids)
            .into_iter()
            .map(|tool| {
                let key = format!("t{}", tool.id);
                tool.key(key)
            })
            .collect()
    };
    let mut all = vec![ToolSlot::new(0, keyed(&[UNDO, REDO])), ToolSlot::new(1, keyed(&[CUT]))];
    all.extend((10..16).zip(2..).map(|(tool, slot)| ToolSlot::new(slot, keyed(&[tool]))));
    let slots = Tracked::new(all);
    let (current, last) = (Rc::new(Cell::new(current)), Rc::new(RefCell::new(Tracked::new(LastUsed::default()))));
    let (tool, remembered) = (Rc::clone(&current), Rc::clone(&last));
    let mut fixture = Fixture::new(move |ui| {
        let at = tool.get();
        let out = ToolRail::new("Tools", &slots, &at, &remembered.borrow()).automation_key("tools").show_rail(ui, |_, _| {});
        if let Some(next) = out.last_used {
            remembered.borrow_mut().edit(|last| *last = next);
        }
        if let Some(pick) = out.select {
            tool.set(pick);
        }
    });
    fixture.room(egui::Vec2::new(300.0, 900.0)).settle();
    Host { fixture, current, last }
}

impl Host {
    /// The distinct slot views that ran in the next 4 frames, measuring runs included.
    fn slot_runs(&mut self) -> usize {
        let mut ran = HashSet::new();
        for _ in 0..4 {
            self.fixture.frame(vec![]);
            let runs = last_frame_memo_runs(self.fixture.ctx()).into_iter();
            ran.extend(runs.filter(|(name, _, run)| name.contains("SlotProps") && matches!(run, MemoRun::Ran)).map(|(_, id, _)| id));
        }
        ran.len()
    }

    /// Whether the button of the slot showing tool `id` reports pressed; `None` while no slot shows it.
    fn pressed(&self, id: u8) -> Option<bool> {
        let node = *self.fixture.tree().find_key(&format!("tools.t{id}")).first()?;
        Some(self.fixture.tree().toggled_of(node) == Some(Mixed::Same(true)))
    }
}

/// A tool switch from one slot to another runs those two slots' views, which move the selected state; the other six
/// replay.
#[trial]
fn a_tool_switch_between_slots_runs_only_the_two_slots() {
    let mut host = host(CUT);
    assert_eq!(host.pressed(CUT), Some(true), "the current tool's button is pressed");
    host.current.set(12);
    let runs = host.slot_runs();
    assert_eq!(host.pressed(12), Some(true), "the new tool's button is pressed");
    assert_eq!(host.pressed(CUT), Some(false), "the old tool's button is no longer pressed");
    assert!((1..=2).contains(&runs), "{runs} of 8 slot views ran for a switch that moves two slots");
}

/// A switch within a group runs only the group's slot, which then shows the new tool; a pick in its flyout does the
/// same.
#[trial]
fn a_tool_switch_within_a_group_shows_the_new_tool_on_its_slot() {
    let mut host = host(UNDO);
    assert_eq!(host.pressed(UNDO), Some(true), "the slot shows Undo, pressed");
    host.current.set(REDO);
    let runs = host.slot_runs();
    assert_eq!(host.pressed(REDO), Some(true), "the slot shows Redo, pressed");
    assert_eq!(host.pressed(UNDO), None, "no slot shows Undo");

    let button = host.fixture.by_label("Redo").expect("the slot's button shows Redo");
    host.fixture.press(&button);
    host.fixture.advance(HELD);
    host.fixture.idle(3);
    let row = host.fixture.by_label("Undo").expect("the held press opens the flyout, which lists Undo");
    host.fixture.frame(vec![moved(row.center())]);
    host.fixture.release_at(row.center()).idle(3);
    assert_eq!(host.current.get(), UNDO, "releasing over Undo picks it");
    assert_eq!(host.pressed(UNDO), Some(true), "the slot shows Undo again, pressed");
    assert_eq!(runs, 1, "only the group's slot view ran for the switch to Redo");
}

/// A changed remembered tool reaches its slot, which shows it, and runs no other slot.
#[trial]
fn a_changed_remembered_tool_reaches_its_slot_alone() {
    let mut host = host(CUT);
    assert!(host.pressed(UNDO).is_some(), "the group's slot shows Undo, its first tool");
    host.last.borrow_mut().edit(|last| last.set(0, REDO));
    let runs = host.slot_runs();
    assert_eq!(host.pressed(REDO), Some(false), "the slot shows the remembered Redo, not pressed");
    assert_eq!(host.pressed(UNDO), None, "no slot shows Undo");
    assert_eq!(runs, 1, "only the slot whose remembered tool changed runs");
}
