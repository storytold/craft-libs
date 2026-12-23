//! `PageList`: with a document, a rename left open and the scroll position do not carry over to another document;
//! Select All keeps the clicked row and can be left to the app.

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

/// By default an unlocked row that is neither hovered nor selected draws no lock, and a locked one does. With
/// `show_open_locks` the unlocked row draws its open lock too, and a click on it reports the lock either way.
#[trial]
fn show_open_locks_draws_the_open_lock_on_every_row() {
    for shown in [false, true] {
        let seen: Seen = Rc::default();
        let sink = Rc::clone(&seen);
        let mut fixture = Fixture::new(move |ui| {
            let rows = [PageListRow::new("Cover"), PageListRow::new("Spread"), PageListRow::new("Back").locked(true)];
            let mut picked = Selection::single(0);
            let list = PageList::new("Artboards", &rows, &mut picked, 0);
            // The default case leaves the option unset, so it checks `PageList::new`'s own default.
            let list = if shown { list.show_open_locks(true) } else { list };
            sink.borrow_mut().extend(list.show(ui).events);
        });
        fixture.room(PANEL);
        fixture.settle();
        let shapes = fixture.frame_shapes();
        let draws = |fixture: &Fixture, name: &str| {
            let lock = fixture.by_label(name).expect("every row exposes its lock").rect;
            shapes.iter().any(|shape| matches!(shape, egui::Shape::Mesh(mesh) if lock.contains(mesh.calc_bounds().center())))
        };
        assert!(draws(&fixture, "Unlock Back"), "a locked row draws its lock");
        assert_eq!(draws(&fixture, "Lock Spread"), shown, "an unlocked row at rest draws its open lock only with show_open_locks");
        let lock = fixture.by_label("Lock Spread").expect("the open lock").rect.center();
        seen.borrow_mut().clear();
        fixture.click_at(lock).settle();
        assert!(seen.borrow().contains(&PageListEvent::lock(1, true)), "a click on the open lock reports the lock: {:?}", seen.borrow());
    }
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
