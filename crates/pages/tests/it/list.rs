//! `PageList`: with a document, a rename left open and the scroll position do not carry over to another document;
//! Select All keeps the clicked row and can be left to the app; a double-click on a name renames the picked rows.

use craft_behavior::{Selection, SelectionChange};
use craft_pages::ui::{PageList, PageListEvent, PageListRow};
use craft_ui::runtime::commands::{CommandState, EditCommands};
use craft_ui::runtime::frame::take_output;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The room of the list: wide enough for the names, tall enough for a few rows and the footer.
const PANEL: Vec2 = Vec2::new(320.0, 300.0);

type Seen = Rc<RefCell<Vec<PageListEvent>>>;

/// The list over the rows of the document the trial sets, with the events it reports.
struct Rig {
    fixture: Fixture,
    seen: Seen,
    document: Rc<Cell<u32>>,
}

/// The list over `rows(document)`, starting in document 0.
fn rig(rows: fn(u32) -> Vec<PageListRow>) -> Rig {
    rig_selecting(rows, true)
}

/// The list over `rows(document)`, starting in document 0, with Cmd/Ctrl+A picking every row when `select_all` is on.
fn rig_selecting(rows: fn(u32) -> Vec<PageListRow>, select_all: bool) -> Rig {
    let seen: Seen = Rc::default();
    let document = Rc::new(Cell::new(0_u32));
    let picked = Rc::new(RefCell::new(Selection::single(0_usize)));
    let (sink, shown, choice) = (Rc::clone(&seen), Rc::clone(&document), Rc::clone(&picked));
    let mut fixture = Fixture::new(move |ui| {
        let rows = rows(shown.get());
        let mut picked = choice.borrow_mut();
        let out = PageList::new("Artboards", &rows, &mut picked, 0).document(shown.get()).select_all(select_all).show(ui);
        sink.borrow_mut().extend(out.events);
    });
    fixture.room(PANEL);
    fixture.settle();
    Rig { fixture, seen, document }
}

/// Two rows, named apart in each document.
fn two_rows(document: u32) -> Vec<PageListRow> {
    let names = if document == 0 { ["Cover", "Back"] } else { ["Front", "Inside"] };
    names.into_iter().map(PageListRow::new).collect()
}

/// Forty rows, more than the panel shows, named by document and number.
fn many_rows(document: u32) -> Vec<PageListRow> {
    let prefix = if document == 0 { "Sheet" } else { "Page" };
    (1..=40).map(|n| PageListRow::new(format!("{prefix} {n}"))).collect()
}

/// The renames reported since the last call, as row and name.
fn renames(seen: &Seen) -> Vec<(usize, String)> {
    seen.borrow_mut()
        .drain(..)
        .filter_map(|event| if let PageListEvent::Rename { row, text, .. } = event { Some((row, text)) } else { None })
        .collect()
}

/// Row numbers restart in every document, so the rename field of row 2 in one document is not the field of row 2 in
/// another: a switch with the field open renames nothing in the document switched to.
#[trial]
fn a_rename_left_open_does_not_carry_over_to_another_document() {
    let mut rig = rig(two_rows);
    let back = rig.fixture.by_label("Back").expect("the second row shows");
    rig.fixture.click(&back);
    rig.fixture.idle(2);
    rig.fixture.key(Key::F2, Modifiers::NONE);
    rig.fixture.idle(2);
    rig.fixture.type_text("X");
    rig.fixture.idle(2);
    assert!(renames(&rig.seen).is_empty(), "typing in the field renames nothing yet");

    rig.document.set(1);
    rig.fixture.idle(3);
    assert!(rig.fixture.by_label("Inside").is_some(), "the other document's rows show");
    rig.fixture.type_text("Y");
    rig.fixture.key(Key::Enter, Modifiers::NONE);
    rig.fixture.idle(2);
    let other = renames(&rig.seen);
    assert!(other.is_empty(), "the field of the first document does not open on the second's row 2: {other:?}");

    rig.document.set(0);
    rig.fixture.idle(3);
    rig.fixture.key(Key::Enter, Modifiers::NONE);
    rig.fixture.idle(2);
    let back = renames(&rig.seen);
    assert!(back.iter().all(|(_, name)| !name.contains('Y')), "a rename back in the first document has nothing typed in the second: {back:?}");
}

/// Cmd/Ctrl+A with the rows focused picks every row by default. With `select_all` off it is the app's Select All:
/// the list picks no rows and reports no selection, the app's command runs, so the app decides what it selects, and the
/// arrow keys still move the active row.
#[trial]
fn select_all_off_leaves_cmd_a_with_the_app() {
    // The selections the list reports and the runs of the app's command, for one Cmd/Ctrl+A.
    let select_all = |on: bool| {
        let mut rig = rig_selecting(two_rows, on);
        rig.fixture.command_state(EditCommands::SelectAll, CommandState::new());
        let back = rig.fixture.by_label("Back").expect("the second row shows");
        rig.fixture.click(&back);
        rig.fixture.idle(2);
        rig.seen.borrow_mut().clear();
        take_output(rig.fixture.ctx());
        rig.fixture.key(Key::A, Modifiers::COMMAND);
        rig.fixture.idle(2);
        let fired = take_output(rig.fixture.ctx()).fired;
        let runs = fired.iter().filter(|fired| fired.command == EditCommands::SelectAll.into() && fired.target.is_none()).count();
        let events = std::mem::take(&mut *rig.seen.borrow_mut());
        rig.fixture.key(Key::ArrowUp, Modifiers::NONE);
        rig.fixture.idle(2);
        let after = std::mem::take(&mut *rig.seen.borrow_mut());
        assert!(after.iter().any(|event| matches!(event, PageListEvent::Go(0))), "CONTROL: the rows have the keys: {after:?}");
        (events.into_iter().filter(|event| matches!(event, PageListEvent::Selection(_))).count(), runs)
    };
    assert_eq!(select_all(true), (1, 0), "CONTROL: by default Cmd/Ctrl+A picks every row and the app's Select All does not run");
    assert_eq!(select_all(false), (0, 1), "with select_all off Cmd/Ctrl+A picks no rows and runs the app's Select All");
}

/// A list scrolled down in one document shows another document's list from its own position, the top.
#[trial]
fn the_scroll_position_does_not_carry_over_to_another_document() {
    let mut rig = rig(many_rows);
    let first = rig.fixture.by_label("Sheet 1").expect("the first row shows");
    rig.fixture.click(&first);
    rig.fixture.idle(2);
    rig.fixture.key(Key::End, Modifiers::NONE);
    rig.fixture.idle(3);
    // A row is in view when its rect is inside the room the list is shown in.
    let shown = |rig: &Rig, name: &str| rig.fixture.by_label(name).is_some_and(|row| rig.fixture.shown().contains_rect(row.rect));
    assert!(shown(&rig, "Sheet 40") && !shown(&rig, "Sheet 1"), "End scrolls the first document's list to its last row");

    rig.document.set(1);
    rig.fixture.idle(3);
    assert!(shown(&rig, "Page 1"), "the second document's list shows its first row");
}

/// Select All with the list focused picks every row and keeps the clicked row as the lead (the last key of `Set`), so
/// the app keeps it active; with `select_all` off the list leaves Select All to the app and reports no change.
#[trial]
fn select_all_keeps_the_clicked_row_and_can_be_left_to_the_app() {
    for takes in [true, false] {
        let seen: Seen = Rc::default();
        let sink = Rc::clone(&seen);
        let rows: Vec<PageListRow> = ["Cover", "Spread", "Back"].into_iter().map(PageListRow::new).collect();
        let picked = RefCell::new(Selection::single(0_usize));
        let mut fixture = Fixture::new(move |ui| {
            let mut picked = picked.borrow_mut();
            let out = PageList::new("Artboards", &rows, &mut picked, 0).select_all(takes).show(ui);
            sink.borrow_mut().extend(out.events);
        });
        fixture.room(PANEL);
        fixture.settle();
        let spread = fixture.by_label("Spread").expect("the second row shows");
        fixture.click(&spread);
        fixture.idle(2);
        seen.borrow_mut().clear();
        fixture.key(Key::A, Modifiers::COMMAND);
        fixture.idle(2);
        let changes: Vec<_> =
            seen.borrow().iter().filter_map(|event| if let PageListEvent::Selection(change) = event { Some(change.clone()) } else { None }).collect();
        if takes {
            assert_eq!(changes, [SelectionChange::Set(vec![0, 2, 1])], "every row, the clicked one last as the lead");
        } else {
            assert!(changes.is_empty(), "the list leaves Select All to the app: {changes:?}");
        }
    }
}

/// The list of four rows in an app that keeps the pick and the active row. With `go_picks` a row that becomes active is
/// also the only picked one, unless the pick changed in the same pass.
struct Host {
    fixture: Fixture,
    seen: Seen,
    picked: Rc<RefCell<Selection<usize>>>,
    names: Rc<RefCell<Vec<&'static str>>>,
}

impl Host {
    fn new(go_picks: bool) -> Self {
        let seen: Seen = Rc::default();
        let picked = Rc::new(RefCell::new(Selection::single(0_usize)));
        let (sink, choice, active) = (Rc::clone(&seen), Rc::clone(&picked), Cell::new(0));
        let names = Rc::new(RefCell::new(vec!["Cover", "Spread", "Back", "Flap"]));
        let listed = Rc::clone(&names);
        let mut fixture = Fixture::new(move |ui| {
            let rows: Vec<PageListRow> = listed.borrow().iter().copied().map(PageListRow::new).collect();
            let mut picked = choice.borrow_mut();
            let out = PageList::new("Artboards", &rows, &mut picked, active.get()).show(ui);
            let changed = out.events.iter().any(|event| matches!(event, PageListEvent::Selection(_)));
            for event in &out.events {
                if let PageListEvent::Go(row) = event {
                    active.set(*row);
                    if go_picks && !changed {
                        *picked = Selection::single(*row);
                    }
                }
            }
            sink.borrow_mut().extend(out.events);
        });
        fixture.room(PANEL);
        fixture.settle();
        Host { fixture, seen, picked, names }
    }

    /// Clicks the name painted in the row of `name`.
    fn click(&mut self, name: &str) {
        let at = self.fixture.texts().iter().find(|run| run.text == name).map(|run| run.rect.center()).expect("the name is painted");
        self.fixture.click_at(at);
    }

    /// Picks the first three rows: a click on the first, then a Shift-click on the third.
    fn pick_three(&mut self) {
        self.click("Cover");
        self.fixture.hold(Modifiers::SHIFT);
        self.click("Back");
        self.fixture.hold(Modifiers::NONE);
        self.fixture.idle(2);
        assert_eq!(self.rows(), [0, 1, 2], "CONTROL: three rows are picked");
    }

    /// The picked rows, in list order.
    fn rows(&self) -> Vec<usize> {
        let mut rows = self.picked.borrow().items.clone();
        rows.sort_unstable();
        rows
    }

    fn type_name(&mut self, name: &str) {
        self.fixture.idle(2);
        self.fixture.type_text(name);
        self.fixture.idle(1);
    }

    /// The renames reported so far, as the field's row, the rows the name goes to, and the name.
    fn renames(&self) -> Vec<(usize, Vec<usize>, String)> {
        let seen = self.seen.borrow();
        seen.iter()
            .filter_map(|event| match event {
                PageListEvent::Rename { row, rows, text, .. } => Some((*row, rows.clone(), text.clone())),
                _ => None,
            })
            .collect()
    }
}

/// A double-click on the name of one of several picked rows opens an empty field and picks those rows again, whether
/// or not the app picks the row a press makes active; the name typed goes to all of them.
#[trial]
fn a_double_click_on_a_name_renames_the_rows_picked_before_it() {
    for go_picks in [false, true] {
        let mut host = Host::new(go_picks);
        host.pick_three();
        host.click("Spread");
        assert_eq!(host.rows(), [1], "go_picks {go_picks}: the first click picks its row alone");
        host.click("Spread");
        assert_eq!(host.rows(), [0, 1, 2], "go_picks {go_picks}: the second click picks the three again");
        assert_eq!(host.picked.borrow().anchor, Some(1), "go_picks {go_picks}: a Shift-click ranges from the clicked row");
        host.type_name("abc");
        host.fixture.key(Key::Enter, Modifiers::NONE);
        host.fixture.idle(2);
        assert_eq!(host.renames(), [(1, vec![0, 1, 2], "abc".to_owned())], "go_picks {go_picks}");
    }
}

/// A double-click beside a row's name activates the row and opens no name field, and the pick stays as the first click
/// left it.
#[trial]
fn a_double_click_beside_the_name_activates_the_row() {
    let mut host = Host::new(false);
    host.pick_three();
    let row = host.fixture.by_label("Spread").expect("the row shows").rect;
    let name = host.fixture.texts().iter().find(|run| run.text == "Spread").map(|run| run.rect).expect("the name is painted");
    let blank = egui::pos2((name.right() + row.right()) / 2.0, name.center().y);
    assert!(blank.x > name.right() + 20.0 && row.contains(blank), "room after the name: {name:?} in {row:?}");
    host.fixture.click_at(blank).click_at(blank).idle(2);
    assert!(host.seen.borrow().contains(&PageListEvent::Activate(1)), "{:?}", host.seen.borrow());
    assert_eq!(host.rows(), [1]);
    host.type_name("X");
    host.fixture.key(Key::Enter, Modifiers::NONE);
    host.fixture.idle(2);
    assert_eq!(host.renames(), [], "no name field is open");
    host.fixture.key(Key::F2, Modifiers::NONE);
    host.type_name("X");
    host.fixture.key(Key::Enter, Modifiers::NONE);
    host.fixture.idle(2);
    let renames = host.renames();
    assert!(matches!(&renames[..], [(1, rows, _)] if *rows == [1]), "F2 after it names that row alone: {renames:?}");
}

/// A double-click with Cmd/Ctrl held takes the row out of the pick and puts it back, and the name goes to the rows
/// picked then.
#[trial]
fn a_double_click_with_cmd_renames_the_rows_it_leaves_picked() {
    let mut host = Host::new(false);
    host.pick_three();
    host.fixture.hold(Modifiers::COMMAND);
    host.click("Spread");
    assert_eq!(host.rows(), [0, 2], "CONTROL: the first click takes the row out");
    host.click("Spread");
    host.fixture.hold(Modifiers::NONE);
    assert_eq!(host.rows(), [0, 1, 2]);
    host.type_name("abc");
    host.fixture.key(Key::Enter, Modifiers::NONE);
    host.fixture.idle(2);
    assert_eq!(host.renames(), [(1, vec![0, 1, 2], "abc".to_owned())]);
}

/// Alt does not change what a click picks, so a double-click with Alt held renames the picked rows too. Of those, a row
/// the app removed between the two clicks is not picked again.
#[trial]
fn a_double_click_with_alt_picks_again_the_rows_that_are_left() {
    let mut host = Host::new(false);
    host.pick_three();
    host.fixture.hold(Modifiers::ALT);
    host.click("Cover");
    assert_eq!(host.rows(), [0], "CONTROL: the first click picks its row alone");
    host.names.borrow_mut().truncate(2);
    host.click("Cover");
    host.fixture.hold(Modifiers::NONE);
    assert_eq!(host.rows(), [0, 1]);
    host.type_name("abc");
    host.fixture.key(Key::Enter, Modifiers::NONE);
    host.fixture.idle(2);
    assert_eq!(host.renames(), [(0, vec![0, 1], "abc".to_owned())]);
}

/// A row that the app removed before the first click, and left in its pick, is not picked again by the second one. Alone
/// with such a row, a picked row is renamed as the only one: its field shows its name.
#[trial]
fn a_picked_row_that_is_gone_is_not_picked_or_renamed() {
    let mut host = Host::new(false);
    *host.picked.borrow_mut() = Selection::new(vec![0, 1, 3], Some(1), Some(1));
    host.fixture.settle();
    host.names.borrow_mut().truncate(3);
    host.click("Spread");
    assert_eq!(host.rows(), [1], "CONTROL: the first click picks its row alone");
    host.click("Spread");
    assert_eq!(host.rows(), [0, 1]);

    let mut host = Host::new(false);
    host.click("Spread");
    *host.picked.borrow_mut() = Selection::new(vec![1, 3], Some(1), Some(1));
    host.names.borrow_mut().truncate(3);
    host.fixture.settle();
    host.fixture.key(Key::F2, Modifiers::NONE);
    host.fixture.idle(2);
    let field = host.fixture.by_role(craft_ui::contract::Role::TEXT_INPUT).into_iter().next().expect("the name field is open");
    assert_eq!(host.fixture.tree().value_of(field.node), Some("Spread"));
}

/// Rows the app picked between the two clicks of a double-click stay picked, and the name goes to them. An app that
/// picks the row a press makes active leaves that row alone picked, and the rows from before the first click stay out.
#[trial]
fn a_double_click_keeps_a_pick_the_app_made_after_the_first_click() {
    for (go_picks, left) in [(false, vec![1, 3]), (true, vec![1])] {
        let mut host = Host::new(go_picks);
        host.pick_three();
        host.click("Spread");
        *host.picked.borrow_mut() = Selection::new(vec![1, 3], Some(1), Some(1));
        host.click("Spread");
        host.type_name("abc");
        host.fixture.key(Key::Enter, Modifiers::NONE);
        host.fixture.idle(2);
        assert_eq!(host.rows(), left, "go_picks {go_picks}");
        assert_eq!(host.renames(), [(1, left, "abc".to_owned())], "go_picks {go_picks}");
    }
}

/// A single click on one of several picked rows picks it alone: F2 then renames that row only. A double-click on a row
/// that was not picked renames that row only as well.
#[trial]
fn a_name_goes_to_one_row_after_a_single_click_or_outside_the_pick() {
    let mut host = Host::new(false);
    host.pick_three();
    host.click("Spread");
    host.fixture.key(Key::F2, Modifiers::NONE);
    host.type_name("X");
    host.fixture.key(Key::Enter, Modifiers::NONE);
    host.fixture.idle(2);
    let renames = host.renames();
    assert!(matches!(&renames[..], [(1, rows, _)] if *rows == [1]), "{renames:?}");

    let mut host = Host::new(false);
    host.pick_three();
    host.click("Flap");
    host.click("Flap");
    host.type_name("X");
    host.fixture.key(Key::Enter, Modifiers::NONE);
    host.fixture.idle(2);
    let renames = host.renames();
    assert!(matches!(&renames[..], [(3, rows, _)] if *rows == [3]), "{renames:?}");
    assert_eq!(host.rows(), [3]);
}

/// The name goes to the rows picked when the field opened, after the app changed the pick while it was typed and when a
/// click on another row ends the rename.
#[trial]
fn a_name_goes_to_the_rows_the_field_opened_for() {
    for app_picks in [false, true] {
        let mut host = Host::new(true);
        host.pick_three();
        host.fixture.key(Key::F2, Modifiers::NONE);
        host.type_name("abc");
        if app_picks {
            *host.picked.borrow_mut() = Selection::single(3);
            host.fixture.key(Key::Enter, Modifiers::NONE);
        } else {
            host.click("Flap");
        }
        host.fixture.idle(2);
        assert_eq!(host.rows(), [3], "CONTROL: app_picks {app_picks}: another row is picked");
        assert_eq!(host.renames(), [(2, vec![0, 1, 2], "abc".to_owned())], "app_picks {app_picks}");
    }
}

/// Shift+Enter applies the name and leaves the field open: the next name typed goes to the same rows, whose names the
/// app has changed by then.
#[trial]
fn a_second_name_typed_in_the_same_field_goes_to_the_same_rows() {
    let mut host = Host::new(false);
    host.pick_three();
    host.fixture.key(Key::F2, Modifiers::NONE);
    host.type_name("abc");
    host.fixture.key(Key::Enter, Modifiers::SHIFT);
    *host.names.borrow_mut() = vec!["abc-1", "abc-2", "abc-3", "Flap"];
    host.type_name("xyz");
    host.fixture.key(Key::Enter, Modifiers::NONE);
    host.fixture.idle(2);
    let renames: Vec<_> = host.renames().into_iter().map(|(_, rows, _)| rows).collect();
    assert_eq!(renames, [[0, 1, 2], [0, 1, 2]]);
}

/// Of two rows with one name, one is picked. Once the app removed it, between the clicks or while the name was typed, the
/// other one stands in its place: it is not picked and gets no name, also when a new row keeps the count.
#[trial]
fn a_name_leaves_out_a_row_that_only_shares_its_name_with_a_picked_one() {
    for (between_clicks, adds) in [(false, false), (false, true), (true, false), (true, true)] {
        let case = format!("removed between the clicks: {between_clicks}, a row added: {adds}");
        let mut host = Host::new(false);
        *host.names.borrow_mut() = vec!["Cover", "Shared", "Shared", "Flap"];
        host.fixture.idle(2);
        host.click("Cover");
        host.fixture.hold(Modifiers::SHIFT);
        host.click("Shared");
        host.fixture.hold(Modifiers::NONE);
        host.fixture.idle(2);
        assert_eq!(host.rows(), [0, 1], "CONTROL: {case}");
        let names = Rc::clone(&host.names);
        let removes = || {
            let mut names = names.borrow_mut();
            names.remove(1);
            names.extend(adds.then_some("Added"));
        };
        host.click("Cover");
        if between_clicks {
            removes();
        }
        host.click("Cover");
        host.type_name("abc");
        if !between_clicks {
            removes();
        }
        host.fixture.idle(2);
        host.fixture.key(Key::Enter, Modifiers::NONE);
        host.fixture.idle(2);
        assert_eq!(host.renames(), [(0, vec![0], "abc".to_owned())], "{case}");
    }
}

/// F2 while the second press of a double-click beside the name is still held names the clicked row alone.
#[trial]
fn f2_during_a_double_click_renames_the_clicked_row_alone() {
    use craft_ui::testing::pointer::{moved, press};
    let mut host = Host::new(false);
    host.pick_three();
    let row = host.fixture.by_label("Spread").expect("the row shows").rect;
    let name = host.fixture.texts().iter().find(|run| run.text == "Spread").map(|run| run.rect).expect("the name is painted");
    let blank = egui::pos2((name.right() + row.right()) / 2.0, name.center().y);
    host.fixture.click_at(blank);
    host.fixture.frame(vec![moved(blank), press(blank)]);
    host.fixture.key(Key::F2, Modifiers::NONE);
    assert_eq!(host.rows(), [1], "the rows from before the click stay out");
    host.type_name("X");
    host.fixture.key(Key::Enter, Modifiers::NONE);
    host.fixture.idle(2);
    let renames = host.renames();
    assert!(matches!(&renames[..], [(1, rows, _)] if *rows == [1]), "{renames:?}");
}

/// A letter typed right after a double-click on a name, in the pass of its last release, leaves the rows from before the
/// click picked.
#[trial]
fn typing_right_after_a_double_click_renames_every_picked_row() {
    use craft_ui::testing::input::key_press;
    use craft_ui::testing::pointer::{moved, press, release};
    let mut host = Host::new(false);
    host.pick_three();
    let name = host.fixture.texts().iter().find(|run| run.text == "Spread").map(|run| run.rect.center()).expect("the name is painted");
    host.fixture.click_at(name);
    host.fixture.frame(vec![moved(name), press(name)]);
    host.fixture.frame(vec![release(name), key_press(Key::X, Modifiers::NONE)]);
    host.fixture.idle(2);
    assert_eq!(host.rows(), [0, 1, 2], "the rows from before the click are picked again");
}

/// The names the app gave after the first name are what the next one checks: a row renamed in between is left out.
#[trial]
fn a_second_name_leaves_out_a_row_that_changed_after_the_first() {
    let mut host = Host::new(false);
    host.pick_three();
    host.fixture.key(Key::F2, Modifiers::NONE);
    host.type_name("abc");
    host.fixture.key(Key::Enter, Modifiers::SHIFT);
    *host.names.borrow_mut() = vec!["abc", "abc", "abc", "Flap"];
    host.type_name("xyz");
    host.names.borrow_mut()[0] = "Own";
    host.fixture.idle(2);
    host.fixture.key(Key::Enter, Modifiers::NONE);
    host.fixture.idle(2);
    let renames: Vec<_> = host.renames().into_iter().map(|(_, rows, _)| rows).collect();
    assert_eq!(renames, [vec![0, 1, 2], vec![1, 2]]);
}

/// The next name goes to every picked row also when the app added a row to the list with the names it gave.
#[trial]
fn a_second_name_goes_to_every_row_when_the_first_came_with_a_row_at_the_end() {
    let mut host = Host::new(false);
    host.pick_three();
    host.fixture.key(Key::F2, Modifiers::NONE);
    host.type_name("abc");
    host.fixture.key(Key::Enter, Modifiers::SHIFT);
    *host.names.borrow_mut() = vec!["abc", "abc", "abc", "Flap", "New"];
    host.type_name("xyz");
    host.fixture.key(Key::Enter, Modifiers::NONE);
    host.fixture.idle(2);
    let renames: Vec<_> = host.renames().into_iter().map(|(_, rows, _)| rows).collect();
    assert_eq!(renames, [[0, 1, 2]; 2]);
}

/// An app that applies the reported changes to a selection of its own holds what the list holds, the row that a
/// Shift-click ranges from included.
#[trial]
fn the_changes_of_a_double_click_keep_the_clicked_row_as_the_anchor() {
    use craft_behavior::SelectionModel as _;
    let mut host = Host::new(false);
    host.pick_three();
    let mut applied = host.picked.borrow().clone();
    host.seen.borrow_mut().clear();
    host.click("Spread");
    host.click("Spread");
    host.fixture.idle(2);
    for event in host.seen.borrow().iter() {
        if let PageListEvent::Selection(change) = event {
            applied.apply(change.clone());
        }
    }
    let held = host.picked.borrow();
    assert_eq!((&applied.items, applied.anchor, applied.lead), (&vec![0, 2, 1], Some(1), Some(1)));
    assert_eq!((&held.items, held.anchor, held.lead), (&applied.items, applied.anchor, applied.lead));
}

/// A row the app removed while the name field was open moves the rows after it up: the name does not go to a row that
/// was not picked and took the number of one that was.
#[trial]
fn a_name_leaves_out_rows_that_changed_while_it_was_typed() {
    let mut host = Host::new(false);
    host.pick_three();
    host.click("Cover");
    host.click("Cover");
    host.type_name("abc");
    host.names.borrow_mut().remove(1);
    host.fixture.idle(2);
    host.fixture.key(Key::Enter, Modifiers::NONE);
    host.fixture.idle(2);
    assert_eq!(host.renames(), [(0, vec![0], "abc".to_owned())]);
}

/// Both labels remain available to accessibility. Only the active row paints a filled color square,
/// and changing the active row changes which square is filled.
#[trial]
fn page_label_color_marks_the_active_page_with_a_filled_square() {
    let red = [203, 17, 159];
    let green = [17, 174, 83];
    let active = Rc::new(Cell::new(0));
    let shown = Rc::clone(&active);
    let mut fixture = Fixture::new(move |ui| {
        let rows = [PageListRow::new("Front").color_label(red, "Berry label"), PageListRow::new("Back").color_label(green, "Leaf label")];
        let mut picked = Selection::single(0);
        let _ = PageList::new("Artboards", &rows, &mut picked, shown.get()).show(ui);
    });
    fixture.window(PANEL).settle();
    for (row, description) in [("Front", "Berry label"), ("Back", "Leaf label")] {
        let node = fixture.by_label(row).expect("the labeled page row").node;
        assert!(fixture.tree().description_of(node).is_some_and(|text| text.contains(description)));
    }
    let filled = |fixture: &mut Fixture, rgb: [u8; 3]| {
        let color = egui::Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
        fixture.frame_shapes().iter().any(|shape| matches!(shape, egui::Shape::Rect(rect) if rect.fill == color))
    };
    assert!(filled(&mut fixture, red) && !filled(&mut fixture, green), "only Front is filled while active");
    active.set(1);
    fixture.settle();
    assert!(filled(&mut fixture, green) && !filled(&mut fixture, red), "only Back is filled after activation");
}
