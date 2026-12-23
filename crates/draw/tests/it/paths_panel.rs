//! The Paths panel's rules a click or a key reaches: a ⌘-click on the thumbnail only loads the path, a work path's
//! rename saves it under the proposed name even when the text is unchanged, and the row menu ends with the host's
//! entries.

use craft_behavior::geometry::selection_op::SelectionOperation;
use craft_draw::ui::paths::{PathKind, PathRow, PathsCommands, PathsEvent, PathsPanel};
use craft_ui::contract::Entry;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Pos2, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

fn outline() -> kurbo::BezPath {
    let mut path = kurbo::BezPath::new();
    path.move_to((10.0, 10.0));
    path.line_to((90.0, 20.0));
    path.line_to((50.0, 80.0));
    path.close_path();
    path
}

/// A panel over a saved row (1, "Outline") and a work row (2, "Work Path"); a `Select` moves the selected row, as the
/// app's does. Returns the fixture and the events reported since the last take.
fn panel() -> (Fixture, Rc<RefCell<Vec<PathsEvent<u32>>>>) {
    let events = Rc::new(RefCell::new(Vec::new()));
    let selected = Rc::new(Cell::new(None::<u32>));
    let (sink, picked) = (Rc::clone(&events), Rc::clone(&selected));
    let mut fixture = Fixture::new(move |ui| {
        let rows = vec![
            PathRow { selected: picked.get() == Some(1), ..PathRow::new(1, PathKind::Saved, "Outline", outline()) },
            PathRow { selected: picked.get() == Some(2), ..PathRow::new(2, PathKind::Work, "Work Path", outline()) },
        ];
        let out = PathsPanel::new(&rows, kurbo::Size::new(100.0, 100.0)).work_name("Path 1").show(ui);
        for event in &out.events {
            if let PathsEvent::Select(key) = event {
                picked.set(*key);
            }
        }
        sink.borrow_mut().extend(out.events);
    });
    fixture.settle();
    (fixture, events)
}

#[trial]
fn a_thumbnail_command_click_loads_and_a_work_rename_saves_under_the_proposed_name() {
    let (mut fixture, events) = panel();
    let row = fixture.by_label("Outline").expect("the saved row shows").rect;

    // The thumbnail leads the row: a ⌘-click there loads and does not select.
    events.borrow_mut().clear();
    fixture.hold(Modifiers::COMMAND);
    fixture.click_at(egui::pos2(row.left() + 20.0, row.center().y));
    fixture.hold(Modifiers::NONE);
    assert_eq!(*events.borrow(), vec![PathsEvent::load_selection(1, SelectionOperation::New)], "a thumbnail ⌘-click only loads");

    // On the name the same click is a plain select.
    events.borrow_mut().clear();
    fixture.hold(Modifiers::COMMAND);
    fixture.click(&fixture.by_label("Outline").expect("the saved row shows"));
    fixture.hold(Modifiers::NONE);
    assert_eq!(*events.borrow(), vec![PathsEvent::Select(Some(1))], "a name ⌘-click only selects");

    // A click on the empty area below the rows clears the selection.
    events.borrow_mut().clear();
    let work = fixture.by_label("Work Path").expect("the work row shows").rect;
    fixture.click_at(egui::pos2(work.center().x, work.bottom() + 30.0));
    assert_eq!(*events.borrow(), vec![PathsEvent::Select(None)], "a click below the rows selects nothing");

    // A saved row renamed to its own name reports nothing.
    events.borrow_mut().clear();
    fixture.key(Key::F2, Modifiers::NONE);
    fixture.key(Key::Enter, Modifiers::NONE);
    assert!(!events.borrow().iter().any(|event| matches!(event, PathsEvent::Rename { .. })), "an unchanged saved name reports nothing");

    // The work row's field starts with the proposed name, and committing it unchanged saves under that name.
    fixture.click(&fixture.by_label("Work Path").expect("the work row shows"));
    events.borrow_mut().clear();
    fixture.key(Key::F2, Modifiers::NONE);
    fixture.key(Key::Enter, Modifiers::NONE);
    assert!(events.borrow().contains(&PathsEvent::rename(2, "Path 1")), "the work path is saved under the proposed name: {:?}", events.borrow());
}

/// The room of the panel: wide and tall enough for the rows, the footer and the row menu's popup.
const ROOM: Vec2 = Vec2::new(420.0, 560.0);

/// A right-click at `at`, with the frames a pointer needs to land there.
fn right_click(fixture: &mut Fixture, at: Pos2) {
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::secondary(at, true)]);
    fixture.frame(vec![pointer::secondary(at, false)]);
    fixture.idle(3);
}

/// The events the panel reported, and the row keys its host menu was asked for.
type Seen = Rc<RefCell<Vec<PathsEvent<u32>>>>;
type Asked = Rc<RefCell<Vec<u32>>>;

/// The panel over the same two rows with the host's row menu: the host is asked with the row's key and adds two
/// entries after the panel's, the second greyed when `grey_second` is true. Returns the fixture, the events reported
/// since the last take, and the keys the host's menu was asked for.
fn panel_with_host_menu(grey_second: bool) -> (Fixture, Seen, Asked) {
    let events: Rc<RefCell<Vec<PathsEvent<u32>>>> = Rc::default();
    let asked: Rc<RefCell<Vec<u32>>> = Rc::default();
    let (sink, menus) = (Rc::clone(&events), Rc::clone(&asked));
    let mut fixture = Fixture::new(move |ui| {
        let rows = vec![PathRow::new(1, PathKind::Saved, "Outline", outline()), PathRow::new(2, PathKind::Work, "Work Path", outline())];
        let asked_rows = Rc::clone(&menus);
        let out = PathsPanel::new(&rows, kurbo::Size::new(100.0, 100.0))
            .row_menu(move |key| {
                asked_rows.borrow_mut().push(*key);
                vec![
                    Entry::separator().into(),
                    Entry::new(String::from("host.symmetryFromPath"), "Make Symmetry Path").into(),
                    Entry::new(String::from("host.symmetryDisable"), "Disable Symmetry Path").enabled(!grey_second).into(),
                ]
            })
            .show(ui);
        sink.borrow_mut().extend(out.events);
    });
    fixture.room(ROOM);
    fixture.settle();
    (fixture, events, asked)
}

/// The host's entries end the row menu, and a pick reports the row the menu was opened on, not the selected row.
#[trial]
fn the_row_menu_ends_with_the_hosts_entries_and_a_pick_names_that_row() {
    let (mut fixture, events, asked) = panel_with_host_menu(false);
    let work = fixture.by_label("Work Path").expect("the work row shows");
    fixture.click(&work).idle(2);
    events.borrow_mut().clear();

    let row = fixture.by_label("Outline").expect("the saved row shows").rect;
    right_click(&mut fixture, row.center());
    let own = fixture.by_label("Delete Path").expect("the panel's own last entry shows");
    let host = fixture.by_label("Make Symmetry Path").expect("the host's entry shows");
    assert!(host.rect.top() > own.rect.top(), "the host's entries follow the panel's own");
    assert_eq!(asked.borrow().last(), Some(&1), "the host is asked with the row the menu opened on");
    fixture.click(&host).idle(2);
    let picked: Vec<(u32, String)> = events
        .borrow()
        .iter()
        .filter_map(|event| match event {
            PathsEvent::Menu { key, command } => Some((*key, command.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(picked, [(1, "host.symmetryFromPath".into())], "the pick names the row the menu was opened on: {:?}", events.borrow());
}

/// A greyed entry of the host's menu is shown but takes no pick.
#[trial]
fn a_greyed_host_entry_takes_no_pick() {
    let (mut fixture, events, _) = panel_with_host_menu(true);
    events.borrow_mut().clear();
    let row = fixture.by_label("Outline").expect("the saved row shows").rect;
    right_click(&mut fixture, row.center());
    let greyed = fixture.by_label("Disable Symmetry Path").expect("the host's greyed entry shows");
    fixture.click(&greyed).idle(2);
    assert!(!events.borrow().iter().any(|event| matches!(event, PathsEvent::Menu { .. })), "a greyed host entry runs nothing");
}

/// A panel given no host menu shows only its own entries, which still run as before.
#[trial]
fn a_panel_without_a_host_menu_shows_only_the_panels_own_entries() {
    let (mut fixture, events) = panel();
    events.borrow_mut().clear();
    let row = fixture.by_label("Outline").expect("the saved row shows").rect;
    right_click(&mut fixture, row.center());
    assert!(fixture.by_label("Make Symmetry Path").is_none(), "no host entries when the app supplies no menu");
    let own = fixture.by_label("Delete Path").expect("the panel's own last entry shows");
    fixture.click(&own).idle(2);
    assert!(
        events.borrow().contains(&PathsEvent::command(PathsCommands::DeletePath, Some(1))),
        "the panel's own entries still run: {:?}",
        events.borrow()
    );
}

/// A right-click that moves before its release asks for no row's menu; it must not bring back the menu of the row
/// right-clicked before, whose Delete Path would delete that path (photocraft#23505).
#[trial]
fn a_moved_right_click_never_opens_the_previous_rows_menu() {
    let (mut fixture, events) = panel();
    fixture.room(ROOM).settle();
    let outline = fixture.by_label("Outline").expect("the saved row shows").center();
    right_click(&mut fixture, outline);
    assert!(fixture.by_label("Delete Path").is_some(), "the saved row's menu opened");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(fixture.by_label("Delete Path").is_none(), "Escape closed it");
    events.borrow_mut().clear();

    let work = fixture.by_label("Work Path").expect("the work row shows").center();
    let moved = work + Vec2::new(12.0, 0.0);
    fixture.frame(vec![pointer::moved(work)]);
    fixture.frame(vec![pointer::secondary(work, true)]);
    fixture.frame(vec![pointer::moved(moved)]);
    fixture.frame(vec![pointer::secondary(moved, false)]);
    fixture.idle(3);
    // Whatever menu the release opened, its Delete Path must not reach the saved row.
    if let Some(delete) = fixture.by_label("Delete Path") {
        fixture.click(&delete).idle(2);
    }
    assert!(!events.borrow().contains(&PathsEvent::command(PathsCommands::DeletePath, Some(1))), "the row right-clicked before is not deleted");
}

/// A right-click on another row while a row's menu is open opens that row's menu: the close of the menu it replaces
/// doesn't drop the new row's target.
#[trial]
fn a_right_click_on_another_row_with_a_menu_open_opens_that_rows_menu() {
    let (mut fixture, events) = panel();
    fixture.room(ROOM).settle();
    // The lower row first: the menu hangs down from the pointer and leaves the upper row free.
    let work = fixture.by_label("Work Path").expect("the work row shows").center();
    right_click(&mut fixture, work);
    let outline = fixture.by_label("Outline").expect("the saved row shows").center();
    right_click(&mut fixture, outline);
    let delete = fixture.by_label("Delete Path").expect("the second row's menu opened");
    fixture.click(&delete).idle(2);
    assert!(
        events.borrow().contains(&PathsEvent::command(PathsCommands::DeletePath, Some(1))),
        "the pick acts on the row right-clicked last: {:?}",
        events.borrow()
    );
}

/// The active symmetry path's row says so to a screen reader, as its badge shows it; a plain saved row says nothing.
#[trial]
fn the_active_symmetry_row_is_described_and_a_plain_row_is_not() {
    let mut fixture = Fixture::new(|ui| {
        let rows = vec![
            PathRow::new(1, PathKind::Saved, "Outline", outline()),
            PathRow { symmetry: true, ..PathRow::new(2, PathKind::Saved, "Vertical Symmetry 1", outline()) },
        ];
        let _ = PathsPanel::new(&rows, kurbo::Size::new(100.0, 100.0)).show(ui);
    });
    fixture.settle();
    let described = |fixture: &Fixture, label: &str| {
        let row = fixture.by_label(label).unwrap_or_else(|| panic!("the row {label} shows"));
        fixture.tree().description_of(row.node).unwrap_or_default().to_owned()
    };
    assert!(described(&fixture, "Vertical Symmetry 1").contains("Active symmetry path"), "the symmetry row is described as the active symmetry");
    assert!(!described(&fixture, "Outline").contains("Active symmetry path"), "a plain row is not");
}
