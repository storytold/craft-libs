//! The work a rail does in a pass: its grid replays while the pointer is away, tips included, a grid that runs reads
//! each tool's command once, and a press held on one slot runs only that slot's button.

use super::{CUT, HELD, REDO, UNDO, tools};
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Role, Show as _, Tracked};
use craft_ui::display::Text;
use craft_ui::rails::{LastUsed, ToolRail, ToolSlot, ToolTips};
use craft_ui::testing::pointer::{moved, press};
use craft_ui::testing::{Fixture, MemoRun, audit_replays, last_pass_command_reads, last_pass_memo_runs, last_pass_runs, trial};
use egui::Ui;
use std::cell::Cell;
use std::rc::Rc;

/// Undo's tip, while `on`.
struct Tips {
    on: bool,
}

impl ToolTips<u8> for Tips {
    fn has(&self, tool: &u8) -> bool {
        self.on && *tool == UNDO
    }

    fn show(&self, _: &u8, ui: &mut Ui) {
        Text::new("Steps back one edit").show(ui);
    }
}

/// A rail of two slots, Undo and Redo then Cut, with Undo's tip while `on` holds.
fn rig(on: Rc<Cell<bool>>) -> Fixture {
    let slots = Tracked::new(vec![ToolSlot::new(0, tools(&[UNDO, REDO])), ToolSlot::new(1, tools(&[CUT]))]);
    let last = Tracked::new(LastUsed::default());
    let mut fixture = Fixture::new(move |ui| {
        let tips = Tips { on: on.get() };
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
    let mut fixture = rig(Rc::clone(&on));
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
fn a_grid_that_runs_reads_each_tool_command_once() {
    let mut fixture = rig(Rc::new(Cell::new(false)));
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

/// The command reads of a pass in which the grid runs: each of the 3 tools once, and those of the two buttons' faces.
/// A grid whose buttons resolve each tool again reads 18.
const READS: u32 = 9;
