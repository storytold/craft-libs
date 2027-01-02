//! Flyouts that open under the pointer (photocraft#28430): what opens, replaces, keeps and closes one.

use super::{CUT, HELD, REDO, UNDO, tools};
use craft_ui::contract::{Props as _, Role, Show as _, Tracked};
use craft_ui::rails::{FlyoutButton, LastUsed, ToolRail, ToolSlot};
use craft_ui::testing::pointer::{gone, moved, press, release, secondary};
use craft_ui::testing::{Fixture, Frames, trial};
use craft_ui_test_kit::windows::Windows as NestedWindows;
use egui::{Event, Key, Modifiers, Pos2, Rect, Vec2, ViewportBuilder, ViewportId};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Longer than a flyout the pointer has left stays open.
const LEFT: f64 = 0.2;
/// A point in the room beside the rail, clear of every flyout.
const ASIDE: Pos2 = Pos2::new(480.0, 580.0);

struct Rig {
    fixture: Fixture,
    selected: Rc<RefCell<Vec<u8>>>,
    /// Whether the rail opens its flyouts under the pointer.
    on: Rc<Cell<bool>>,
}

/// A rail of a two-tool slot (Undo, Redo) and a one-tool slot (Cut) over the Edit Toolbar button.
fn rig(on: bool) -> Rig {
    let selected = Rc::<RefCell<Vec<u8>>>::default();
    let on = Rc::new(Cell::new(on));
    let (seen, hover) = (Rc::clone(&selected), Rc::clone(&on));
    let slots = Tracked::new(vec![ToolSlot::new(0, tools(&[UNDO, REDO])), ToolSlot::new(1, tools(&[CUT]))]);
    let last = Tracked::new(LastUsed::default());
    let mut fixture = Fixture::new(move |ui| {
        let rail = ToolRail::new("Tools", &slots, &UNDO, &last).edit_toolbar("Edit Toolbar…");
        let rail = if hover.get() { rail.hover_flyouts() } else { rail };
        seen.borrow_mut().extend(rail.show_column(ui, |_, _| {}).select);
    });
    fixture.room(Vec2::new(500.0, 600.0)).settle();
    Rig { fixture, selected, on }
}

impl Rig {
    fn button(&self, at: usize) -> Rect {
        self.fixture.by_role(Role::BUTTON)[at].rect
    }

    /// Moves the pointer and shows the two frames a flyout may take to open or be replaced.
    fn to(&mut self, at: Pos2) -> &mut Self {
        self.fixture.frame(vec![moved(at)]).idle(2);
        self
    }

    fn wait(&mut self, seconds: f64) -> &mut Self {
        self.fixture.advance(seconds).idle(3);
        self
    }

    fn click(&mut self, at: Pos2) {
        self.fixture.frame(vec![press(at)]).frame(vec![release(at)]).idle(3);
    }

    /// The names of the open flyouts' rows.
    fn rows(&self) -> Vec<String> {
        let menus = self.fixture.by_role(Role::MENU).len();
        assert!(menus <= 1, "one flyout at a time");
        let rows = self.fixture.by_role(Role::MENU_ITEM_CHECK_BOX);
        rows.iter().filter_map(|row| self.fixture.tree().name_of(row.node)).map(str::to_owned).collect()
    }

    fn row(&self, name: &str) -> Pos2 {
        let rows = self.fixture.by_role(Role::MENU_ITEM_CHECK_BOX);
        rows.iter().find(|row| self.fixture.tree().name_of(row.node) == Some(name)).expect("the flyout lists the tool").center()
    }
}

#[trial]
fn the_pointer_opens_replaces_and_leaves_flyouts() {
    let mut rig = rig(true);
    let [group, single, more] = [0, 1, 2].map(|at| rig.button(at).center());
    assert_eq!(rig.to(group).rows(), ["Undo", "Redo"], "no wait and no press");
    assert_eq!(rig.to(single).rows(), ["Cut"], "a one-tool slot opens one row in place of the last flyout");
    assert_eq!(rig.to(more).rows(), ["Edit Toolbar…"], "so does the Edit Toolbar button");
    rig.to(group);
    let redo = rig.row("Redo");
    assert_eq!(rig.to(redo).wait(1.0).rows().len(), 2, "the flyout keeps itself open");
    rig.fixture.frame(vec![moved(ASIDE)]).advance(0.05).idle(1);
    assert_eq!(rig.rows().len(), 2, "a short slip off it keeps it");
    assert_eq!(rig.to(redo).wait(LEFT).rows().len(), 2, "back in time");
    assert!(rig.to(ASIDE).wait(LEFT).rows().is_empty(), "leaving both closes it");
    rig.to(group);
    rig.fixture.frame(vec![gone()]);
    assert!(rig.wait(LEFT).rows().is_empty(), "so does leaving the window");
    assert!(rig.selected.borrow().is_empty(), "hovering selects nothing");
    rig.to(group);
    rig.to(redo).click(redo);
    assert_eq!(*rig.selected.borrow(), [REDO], "a row still picks its tool");
}

#[trial]
fn escape_and_a_short_click_keep_the_flyout_closed_until_the_pointer_leaves_the_slot() {
    for escape in [true, false] {
        let mut rig = rig(true);
        let (slot, other) = (rig.button(0), rig.button(1).center());
        rig.to(slot.center());
        if escape {
            rig.fixture.key(Key::Escape, Modifiers::NONE).idle(3);
        } else {
            rig.click(slot.center());
        }
        assert!(rig.rows().is_empty(), "escape={escape}: it closes");
        assert!(rig.to(slot.center() + Vec2::splat(2.0)).wait(1.0).rows().is_empty(), "escape={escape}: it stays closed over the slot");
        assert_eq!(rig.selected.borrow().len(), usize::from(!escape), "only the click selects the slot's tool");
        rig.to(other);
        assert_eq!(rig.to(slot.center()).rows().len(), 2, "escape={escape}: coming back opens it");
    }
}

#[trial]
fn a_hold_and_a_right_click_open_a_flyout_that_ignores_the_pointer_leaving() {
    for hold in [true, false] {
        let mut rig = rig(true);
        let slot = rig.button(0).center();
        rig.to(slot);
        if hold {
            rig.fixture.frame(vec![press(slot)]).idle(1);
            assert!(rig.rows().is_empty(), "the press closes the hover's flyout");
            rig.wait(HELD);
            rig.fixture.frame(vec![release(slot)]).idle(2);
        } else {
            rig.fixture.frame(vec![secondary(slot, true)]).frame(vec![secondary(slot, false)]).idle(2);
        }
        assert_eq!(rig.rows().len(), 2, "hold={hold}: it opens");
        assert_eq!(rig.to(ASIDE).wait(1.0).rows().len(), 2, "hold={hold}: it stays");
        let other = rig.button(1).center();
        assert_eq!(rig.to(other).rows(), ["Cut"], "hold={hold}: another slot replaces it");
    }
}

#[trial]
fn down_moves_into_a_flyout_the_pointer_opened() {
    let mut rig = rig(true);
    let slot = rig.button(0).center();
    rig.to(slot);
    let in_rows = |rig: &Rig| rig.fixture.by_role(Role::MENU_ITEM_CHECK_BOX).iter().any(|row| rig.fixture.tree().focused_key() == row.node);
    assert!(!in_rows(&rig), "opening takes no focus");
    rig.fixture.key(Key::ArrowDown, Modifiers::NONE).idle(2);
    assert!(in_rows(&rig), "Down moves into the rows");
    assert_eq!(rig.to(ASIDE).wait(1.0).rows().len(), 2, "and the keyboard keeps it open");
    rig.fixture.key(Key::Enter, Modifiers::NONE).idle(2);
    assert_eq!(rig.selected.borrow().len(), 1, "Enter picks the focused row");
}

#[trial]
fn down_and_escape_stay_with_a_text_field_the_app_drew() {
    let typed = Rc::new(RefCell::new(String::from("text")));
    let (slots, last) = (Tracked::new(vec![ToolSlot::new(0, tools(&[UNDO, REDO]))]), Tracked::new(LastUsed::default()));
    let text = Rc::clone(&typed);
    let mut fixture = Fixture::new(move |ui| {
        let _ = ToolRail::new("Tools", &slots, &UNDO, &last).hover_flyouts().show_column(ui, |_, _| {});
        ui.put(Rect::from_center_size(ASIDE - Vec2::new(60.0, 0.0), Vec2::new(100.0, 20.0)), egui::TextEdit::singleline(&mut *text.borrow_mut()));
    });
    fixture.room(Vec2::new(500.0, 600.0)).settle();
    let field = ASIDE - Vec2::new(60.0, 0.0);
    fixture.frame(vec![moved(field)]).frame(vec![press(field)]).frame(vec![release(field)]).idle(2);
    let focused = fixture.focused();
    assert!(focused.is_some(), "the field has the focus");
    let slot = fixture.by_role(Role::BUTTON)[0].center();
    fixture.frame(vec![moved(slot)]).idle(2);
    assert_eq!(fixture.by_role(Role::MENU).len(), 1);
    fixture.key(Key::ArrowDown, Modifiers::NONE).idle(2);
    assert_eq!(fixture.focused(), focused, "Down is the field's");
    fixture.key(Key::Escape, Modifiers::NONE).idle(2);
    assert_eq!(fixture.by_role(Role::MENU).len(), 1, "Escape is the field's too");
}

#[trial]
fn a_press_beside_a_hover_flyout_reaches_what_it_lands_on() {
    let hits = Rc::new(std::cell::Cell::new(0));
    let (slots, last) = (Tracked::new(vec![ToolSlot::new(0, tools(&[UNDO, REDO]))]), Tracked::new(LastUsed::default()));
    let count = Rc::clone(&hits);
    let mut fixture = Fixture::new(move |ui| {
        let _ = ToolRail::new("Tools", &slots, &UNDO, &last).hover_flyouts().show_column(ui, |_, _| {});
        let beside = Rect::from_center_size(ASIDE, Vec2::splat(20.0));
        if ui.interact(beside, ui.scope_id().with("beside"), egui::Sense::click()).clicked() {
            count.set(count.get() + 1);
        }
    });
    fixture.room(Vec2::new(500.0, 600.0)).settle();
    let slot = fixture.by_role(Role::BUTTON)[0].center();
    fixture.frame(vec![moved(slot)]).idle(2);
    assert_eq!(fixture.by_role(Role::MENU).len(), 1);
    fixture.frame(vec![moved(ASIDE)]).frame(vec![press(ASIDE)]).frame(vec![release(ASIDE)]).idle(2);
    assert!(fixture.by_role(Role::MENU).is_empty(), "the press closes it");
    assert_eq!(hits.get(), 1, "and is a press beside it all the same");
}

#[trial]
fn a_slot_whose_tools_are_all_disabled_opens_no_flyout_under_the_pointer() {
    use craft_ui::runtime::commands::{CommandState, EditCommands};
    let mut rig = rig(true);
    let [group, single] = [0, 1].map(|at| rig.button(at).center());
    for command in [EditCommands::Undo, EditCommands::Redo] {
        rig.fixture.command_state(command, CommandState::new().enabled(false));
    }
    rig.fixture.settle();
    assert!(rig.to(group).wait(1.0).rows().is_empty(), "no tool of the slot can run: no flyout");
    assert_eq!(rig.to(single).rows(), ["Cut"], "a slot with an enabled tool still opens");
}

#[trial]
fn without_the_option_the_pointer_opens_nothing() {
    let mut rig = rig(false);
    for at in 0..3 {
        let slot = rig.button(at).center();
        assert!(rig.to(slot).wait(1.0).rows().is_empty());
    }
}

/// Two windows, each with a two-tool button over a one-tool one: where the buttons are and which flyouts are open.
struct Windows {
    frames: Frames,
    seen: [[(Pos2, bool); 2]; 2],
}

impl Windows {
    fn frame(&mut self, window: usize, events: Vec<Event>) {
        let viewport = [ViewportId::ROOT, ViewportId::from_hash_of("second tool window")][window];
        let seen = &mut self.seen[window];
        self.frames.frame_in_viewport(viewport, events, |ui| {
            for (at, ids) in [&[UNDO, REDO][..], &[CUT]].into_iter().enumerate() {
                let out = FlyoutButton::new(&tools(ids), &ids[0]).hover_opens(true).id_salt((window, at)).show(ui);
                seen[at] = (out.response.rect.center(), out.opened);
            }
        });
    }

    /// Sends `events` to `window` and shows both windows until what they start has ended.
    fn send(&mut self, window: usize, events: Vec<Event>) {
        self.frame(window, events);
        for _ in 0..3 {
            self.frame(0, Vec::new());
            self.frame(1, Vec::new());
        }
    }

    fn open(&self) -> [[bool; 2]; 2] {
        self.seen.map(|window| window.map(|(_, open)| open))
    }
}

#[trial]
fn revealing_another_slot_replaces_a_revealed_flyout_without_a_hover() {
    use craft_ui::rails::RailTool;
    use craft_ui::runtime::commands::EditCommands;

    const COPY: u8 = 4;
    let slots = Tracked::new(vec![
        ToolSlot::new(0, tools(&[UNDO, REDO])),
        ToolSlot::new(1, vec![RailTool::new(CUT, EditCommands::Cut), RailTool::new(COPY, EditCommands::Copy)]),
    ]);
    let last = Tracked::new(LastUsed::default());
    let reveal = Rc::new(Cell::new(None));
    let request = Rc::clone(&reveal);
    let mut fixture = Fixture::new(move |ui| {
        let rail = ToolRail::new("Tools", &slots, &UNDO, &last).hover_flyouts();
        let target = request.take();
        let rail = if let Some(tool) = &target { rail.reveal(tool) } else { rail };
        rail.show_column(ui, |_, _| {});
    });
    fixture.room(Vec2::new(500.0, 600.0)).settle();
    for (tool, name) in [(REDO, "Redo"), (COPY, "Copy"), (REDO, "Redo")] {
        reveal.set(Some(tool));
        fixture.idle(3).advance(LEFT).idle(3);
        assert_eq!(fixture.by_role(Role::MENU).len(), 1, "revealing {name} leaves just its own flyout open");
        assert!(fixture.by_role(Role::MENU_ITEM_CHECK_BOX).iter().any(|row| fixture.tree().name_of(row.node) == Some(name)));
    }
}

#[trial]
fn a_flyout_opened_in_one_window_replaces_the_one_held_open_in_another() {
    let mut windows = Windows { frames: Frames::new(), seen: Default::default() };
    windows.send(0, Vec::new());
    let [group, single] = windows.seen[0].map(|(at, _)| at);
    windows.send(0, vec![moved(group)]);
    windows.send(0, vec![secondary(group, true)]);
    windows.send(0, vec![secondary(group, false)]);
    windows.send(0, vec![gone()]);
    windows.frames.advance(LEFT);
    windows.send(0, Vec::new());
    assert_eq!(windows.open(), [[true, false], [false, false]], "a right click's flyout ignores the pointer leaving the window");
    let other = windows.seen[1][1].0;
    windows.send(1, vec![moved(other)]);
    assert_eq!(windows.open(), [[false, false], [false, true]], "the pointer in the second window opens its flyout in place of that one");
    windows.send(1, vec![gone()]);
    windows.send(0, vec![moved(single)]);
    assert_eq!(windows.open()[0], [false, true], "back in the first window another opener opens its own");
}

/// The second window here is drawn from inside the first one's pass, before that pass comes to its own button.
#[trial]
fn a_window_drawn_before_its_parents_open_flyout_still_replaces_it() {
    let windows = NestedWindows::new();
    let child = ViewportId::from_hash_of("nested tool window");
    let seen = Cell::new([(Pos2::ZERO, false); 2]);
    let frame = |events: Vec<Event>| {
        windows.frame(events, Vec::new(), |ui| {
            let button = |ui: &mut egui::Ui, at: usize| {
                let out = FlyoutButton::new(&tools(&[UNDO, REDO]), &UNDO).hover_opens(true).id_salt(("nested", at)).show(ui);
                let mut now = seen.get();
                now[at] = (out.response.rect.center(), out.opened);
                seen.set(now);
            };
            ui.ctx().show_viewport_immediate(child, ViewportBuilder::default(), |ui, _| button(ui, 1));
            button(ui, 0);
        });
    };
    let quiet = || (0..3).for_each(|_| frame(Vec::new()));
    let open = || seen.get().map(|(_, open)| open);
    quiet();
    let [parent, nested] = seen.get().map(|(at, _)| at);
    frame(vec![moved(parent)]);
    frame(vec![secondary(parent, true)]);
    frame(vec![secondary(parent, false)]);
    frame(vec![gone()]);
    quiet();
    assert_eq!(open(), [true, false], "a right click holds the parent's flyout open");
    windows.send(child, vec![moved(nested)]);
    quiet();
    assert_eq!(open(), [false, true], "the pointer over the nested window's button opens its flyout in place of that one");
}

#[trial]
fn a_flyout_held_open_while_the_option_was_off_ignores_the_pointer_leaving_once_it_is_on() {
    let mut rig = rig(true);
    let slot = rig.button(0).center();
    rig.to(slot);
    rig.on.set(false);
    rig.wait(0.0);
    let redo = rig.row("Redo");
    rig.to(redo).click(redo);
    assert!(rig.rows().is_empty(), "picking a row closes the flyout the pointer had opened");
    rig.to(slot);
    rig.fixture.frame(vec![press(slot)]);
    rig.wait(HELD);
    rig.fixture.frame(vec![release(slot)]).idle(2);
    assert_eq!(rig.rows().len(), 2, "a hold opens it");
    rig.on.set(true);
    rig.wait(0.0);
    assert_eq!(rig.to(ASIDE).wait(1.0).rows().len(), 2, "the pointer did not open this one, so it stays");
}
