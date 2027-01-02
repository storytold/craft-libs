//! The column bar: a divider drag or an arrow key moves the two columns it divides. The Page Setup dialog's Document
//! grid: the counts follow the kind, and a refused OK shows its reason.

use craft_pages::ui::reading::MAX_COLUMNS;
use craft_pages::ui::{ColumnBar, PageSetupDialog};
use craft_pages::{DocumentGrid, GridKind, MAX_GRID_COUNT, Margins, Orientation, PageSetup};
use craft_ui::contract::{Bind, Show as _};
use craft_ui::dialog::HeldAnswer;
use craft_ui::runtime::env::Label;
use craft_ui::testing::focus::{AccessActionKind, access_request_on};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Key, Modifiers, Vec2};
use std::cell::RefCell;
use std::rc::Rc;

/// A column's width at the start of the column tests, and the number of columns.
const EQUAL: f64 = 1.0;
const COLUMNS: usize = 4;

/// A drag far past the end of the bar, points.
const FAR: f32 = 10_000.0;

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-6
}

#[trial]
fn a_divider_moves_only_the_two_columns_it_divides() {
    let (mut fixture, widths) = bar(vec![EQUAL; COLUMNS]);
    let divider = fixture.by_label("Column 2 width").expect("the second divider");
    fixture.drag(&divider, Vec2::new(FAR, 0.0));
    let widths = widths.borrow();
    assert!(close(widths.iter().sum::<f64>(), EQUAL * COLUMNS as f64), "the total stays: {widths:?}");
    assert!(close(widths[0], EQUAL), "the column before the divider's pair is untouched: {widths:?}");
    assert!(widths[1] > EQUAL && widths[2] < EQUAL, "the divided pair shares the change: {widths:?}");
    assert!(close(widths[3], EQUAL), "the column past the pair is untouched: {widths:?}");
}

/// A bar over `widths`, which every pass writes back.
fn bar(widths: Vec<f64>) -> (Fixture, Rc<RefCell<Vec<f64>>>) {
    let widths = Rc::new(RefCell::new(widths));
    let seen = Rc::clone(&widths);
    let mut fixture = Fixture::new(move |ui| {
        let mut current = seen.borrow().clone();
        ColumnBar::new("Columns", Bind::bound(&mut current)).show(ui);
        *seen.borrow_mut() = current;
    });
    fixture.settle();
    (fixture, widths)
}

/// The last move of a quick drag can come in the frame of its release: the divider goes to where the button went up.
#[trial]
fn a_divider_takes_the_move_that_comes_with_the_release() {
    let by = Vec2::new(40.0, 0.0);
    let (mut slow, want) = bar(vec![EQUAL; COLUMNS]);
    let from = slow.by_label("Column 2 width").expect("the second divider").center();
    slow.drag_at(from, by);
    let (mut quick, widths) = bar(vec![EQUAL; COLUMNS]);
    quick.drag_hold_at(from, by / 2.0);
    let (want, half) = (want.borrow(), widths.borrow()[1]);
    assert!(half > EQUAL && want[1] > half + 1e-3, "the drag is half way: {half} of {want:?}");
    quick.frame(vec![pointer::moved(from + by), pointer::release(from + by), pointer::moved(from)]).settle();
    let widths = widths.borrow();
    assert!(widths.iter().zip(&*want).all(|(width, want)| (width - want).abs() < 1e-3), "{widths:?} for {want:?}");
}

/// Assistive technology sets a divider's value only while no divider is dragged.
#[trial]
fn a_value_request_during_a_divider_drag_is_dropped() {
    let (mut fixture, widths) = bar(vec![EQUAL; COLUMNS]);
    let [first, second] = ["Column 1 width", "Column 2 width"].map(|name| fixture.by_label(name).expect("a divider"));
    fixture.drag_hold_at(first.center(), Vec2::new(20.0, 0.0));
    let held = widths.borrow().clone();
    assert!(held[0] > EQUAL, "the first divider is dragged: {held:?}");
    let asked = fixture.tree().numeric_of(second.node).and_then(|number| number.value).expect("the divider has a value") + 5.0;
    fixture.access(AccessActionKind::SetValue(asked), &second);
    assert_eq!(*widths.borrow(), held, "no other divider moves during the drag");
    fixture.release_at(first.center() + Vec2::new(20.0, 0.0)).settle();
    fixture.access(AccessActionKind::SetValue(asked), &second).settle();
    assert!(widths.borrow()[1] > held[1], "it moves after the drag: {:?} from {held:?}", widths.borrow());
}

/// With many narrow columns the first and last dividers still move as far as the clamps allow, the total stays and
/// no column reaches zero.
#[trial]
fn a_divider_between_many_narrow_columns_still_moves_and_keeps_the_total() {
    for count in [30, MAX_COLUMNS] {
        let (mut fixture, widths) = bar(vec![EQUAL; count]);
        let total = EQUAL * count as f64;
        for (label, by) in [("Column 1 width".to_owned(), FAR), (format!("Column {} width", count - 1), -FAR)] {
            let divider = fixture.by_label(&label).unwrap_or_else(|| panic!("{count} columns: the divider {label}"));
            let before = widths.borrow().clone();
            fixture.drag(&divider, Vec2::new(by, 0.0));
            let now = widths.borrow();
            assert_ne!(*now, before, "{count} columns: {label} moved");
            assert!(close(now.iter().sum::<f64>(), total), "{count} columns: the total stays after {label}: {now:?}");
            assert!(now.iter().all(|width| *width > 0.0), "{count} columns: every column keeps a width after {label}: {now:?}");
        }
    }
}

/// An arrow moves the focused divider one step toward its side, Shift ten steps; the total stays.
#[trial]
fn an_arrow_moves_the_focused_divider_one_step_and_shift_ten() {
    let (mut fixture, widths) = bar(vec![EQUAL; COLUMNS]);
    let divider = fixture.by_label("Column 2 width").expect("the second divider");
    fixture.click(&divider).settle();
    let before = widths.borrow()[1];
    fixture.key(Key::ArrowRight, Modifiers::NONE).settle();
    let step = widths.borrow()[1] - before;
    assert!(step > 0.0, "Right moves the divider right and widens the column before it: {:?}", widths.borrow());
    fixture.key(Key::ArrowRight, Modifiers::SHIFT).settle();
    let jump = widths.borrow()[1] - before - step;
    assert!(close(jump, 10.0 * step), "Shift moves ten steps: {jump} after a step of {step}");
    let widths = widths.borrow();
    assert!(close(widths.iter().sum::<f64>(), EQUAL * COLUMNS as f64), "the total stays: {widths:?}");
}

#[trial]
fn the_grid_counts_follow_the_grid_kind_and_a_refused_ok_shows_its_reason() {
    let start = PageSetup { grid: Some(DocumentGrid::new(GridKind::None, 40, 30)), ..PageSetup::default() };
    let state = Rc::new(RefCell::new((start, HeldAnswer::<PageSetup>::new())));
    let seen = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let mut state = seen.borrow_mut();
        let (setup, held) = &mut *state;
        PageSetupDialog::new(Bind::bound(setup)).opened(Bind::given(true)).held(held).show(ui);
    });
    // The dialog is taller than the default room: there the grid section lies below the window and cannot be pressed.
    // The dialog's body scrolls; a room tall enough for every section keeps the grid rows in view, so clicks reach them.
    fixture.room(Vec2::new(1120.0, 1100.0)).settle();
    let disabled = |fixture: &Fixture, label: &str| {
        let field = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} field"));
        fixture.tree().is_disabled_key(field.node)
    };
    let pick = |fixture: &mut Fixture, label: &str| {
        let radio = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} radio"));
        fixture.click(&radio).settle();
    };
    assert!(disabled(&fixture, "Characters per line") && disabled(&fixture, "Lines per page"), "no grid: both counts disabled");
    pick(&mut fixture, "Lines only");
    assert!(disabled(&fixture, "Characters per line") && !disabled(&fixture, "Lines per page"), "lines only: just the lines count");
    pick(&mut fixture, "Lines and characters");
    assert!(!disabled(&fixture, "Characters per line") && !disabled(&fixture, "Lines per page"), "lines and characters: both counts");

    let field = fixture.by_label("Characters per line").expect("the characters field");
    fixture.click(&field).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("5000");
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let ok = fixture.by_label("OK").expect("the OK button");
    fixture.click(&ok).settle();
    let filed = state.borrow_mut().1.take().expect("OK files the setup in the held answer");
    assert_eq!(filed.grid.map(|grid| grid.chars_per_line), Some(MAX_GRID_COUNT), "a count past the range is held to it");

    let reason = "This document cannot take a grid.";
    assert!(state.borrow_mut().1.answer(Err(Label::from(reason.to_owned()))), "the host's refusal reaches the filed answer");
    fixture.settle();
    assert!(fixture.by_label(reason).is_some(), "the refusal shows in the dialog");
    pick(&mut fixture, "No grid");
    assert!(fixture.by_label(reason).is_none(), "changing a value clears the refusal");
}

/// A setup that the app sets while a width is typed stays, also when Escape follows. Without such a change, Escape puts
/// back the width and the orientation that the typed width turned.
#[trial]
fn a_setup_that_the_app_sets_during_a_typed_edit_stays() {
    for app_changes in [false, true] {
        let start = PageSetup::default();
        let state = Rc::new(RefCell::new(start.clone()));
        let seen = Rc::clone(&state);
        let mut fixture = Fixture::new(move |ui| {
            PageSetupDialog::new(Bind::bound(&mut *seen.borrow_mut())).opened(Bind::given(true)).show(ui);
        });
        fixture.room(Vec2::new(1120.0, 1100.0)).settle();
        let width = fixture.by_label("Width").expect("the Width field");
        fixture.click(&width).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("20").settle();
        assert_ne!(*state.borrow(), start, "the typed width applies");
        let mut expected = start;
        if app_changes {
            expected.set_size(400.0, 650.0);
            *state.borrow_mut() = expected.clone();
            fixture.settle();
            assert_eq!(*state.borrow(), expected, "the setup of the app stays");
        }
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        assert_eq!(*state.borrow(), expected, "after Escape, the app changed the setup: {app_changes}");
    }
}

/// Escape in the open Paper size list puts back a custom size, which no entry of the list sets. What the app set meanwhile
/// stays: mirrored margins, a turn of the page, with which the custom size turns, and a width with which the size matches no
/// paper of the list.
#[trial]
fn escape_in_the_paper_list_puts_a_custom_size_back() {
    escape_in_the_paper_list(|setup| setup.set_size(400.0, setup.height));
    escape_in_the_paper_list(|setup| setup.mirrored = true);
    escape_in_the_paper_list(|setup| setup.set_orientation(Orientation::Landscape));
}

/// Opens the Paper size list on a custom size, applies a named paper, lets the `app` change the setup and presses Escape.
fn escape_in_the_paper_list(app: fn(&mut PageSetup)) {
    let mut start = PageSetup::default();
    start.set_size(500.0, 701.0);
    let state = Rc::new(RefCell::new(start.clone()));
    let seen = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        PageSetupDialog::new(Bind::bound(&mut *seen.borrow_mut())).opened(Bind::given(true)).show(ui);
    });
    fixture.room(Vec2::new(1120.0, 1100.0)).settle();
    let list = fixture.by_label("Paper size").expect("the Paper size list");
    fixture.click(&list).settle();
    // Custom size is the last entry.
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_ne!(*state.borrow(), start, "the arrow key applies a named paper");
    app(&mut state.borrow_mut());
    fixture.settle();
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    app(&mut start);
    assert_eq!(*state.borrow(), start, "Escape puts the custom size back and keeps what the app set");
}

/// Mirror margins checked while a deleted width is open stays when the edit ends, and the width is the exact one from
/// before the typing.
#[trial]
fn mirror_margins_checked_during_a_width_edit_stays_when_the_field_is_left_empty() {
    let start = PageSetup { width: 600.123_456, height: 800.0, ..PageSetup::default() };
    let state = Rc::new(RefCell::new(start.clone()));
    let seen = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let mut setup = seen.borrow_mut();
        PageSetupDialog::new(Bind::bound(&mut *setup)).opened(Bind::given(true)).show(ui);
    });
    fixture.room(Vec2::new(1120.0, 1100.0)).settle();
    let width = fixture.by_label("Width").expect("the Width field");
    fixture.click(&width).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("7").settle();
    assert_ne!(*state.borrow(), start, "the typed width applies");
    fixture.key(Key::A, Modifiers::COMMAND).key(Key::Backspace, Modifiers::NONE).settle();
    assert_eq!(*state.borrow(), start, "the deleted width is back exactly");

    let mirror = fixture.by_label("Mirror margins").expect("the Mirror margins check box");
    fixture.access(AccessActionKind::Click, &mirror).settle();
    fixture.key(Key::Tab, Modifiers::NONE).settle();
    assert_eq!(*state.borrow(), PageSetup { mirrored: true, ..start }, "the width stays and the margins are mirrored");
}

/// A change by another control during an edit stays when the edited field is left empty: a bottom margin set while Top is
/// typed, and a page turned while Width or Top is typed. The number of the edited field is the one from before the typing,
/// and the whole page is turned. A turn that gives the edited field another number ends the edit at once.
#[trial]
fn a_margin_or_a_turn_during_an_edit_stays_when_the_field_is_left_empty() {
    let margins = Margins { top: 50.0, bottom: 60.0, left: 70.0, right: 80.0 };
    let start = PageSetup { width: 600.123_456, height: 800.0, margins, ..PageSetup::default() };
    // The typed 3 inches make the top margin equal to the others.
    let even = PageSetup { margins: Margins { top: 50.0, bottom: 216.0, left: 216.0, right: 216.0 }, ..start.clone() };
    let turned = |setup: &PageSetup| {
        let mut turned = setup.clone();
        turned.set_orientation(Orientation::Landscape);
        turned
    };
    // The bottom margin is set to 2 inches.
    let set = PageSetup { margins: Margins { bottom: 144.0, ..margins }, ..start.clone() };
    let click = AccessActionKind::Click;
    for (label, other, action, start, want, ends) in [
        ("Top", "Bottom", AccessActionKind::SetValue(2.0), start.clone(), set, false),
        ("Width", "Landscape", click, start.clone(), turned(&start), true),
        ("Top", "Landscape", click, start.clone(), turned(&start), true),
        ("Top", "Landscape", click, even.clone(), turned(&even), false),
    ] {
        let state = Rc::new(RefCell::new(start.clone()));
        let seen = Rc::clone(&state);
        let mut fixture = Fixture::new(move |ui| {
            let mut setup = seen.borrow_mut();
            PageSetupDialog::new(Bind::bound(&mut *setup)).opened(Bind::given(true)).show(ui);
        });
        fixture.room(Vec2::new(1120.0, 1100.0)).settle();
        let [field, other] = [label, other].map(|name| fixture.by_label(name).expect("the control"));
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("3").settle();
        assert_ne!(*state.borrow(), start, "{label}: the typed number applies");
        // The other control takes the focus. It returns in the same frame, so the typing stays open.
        fixture.frame(vec![access_request_on(action, &other), access_request_on(AccessActionKind::Focus, &field)]).settle();
        assert_eq!(*state.borrow() == want, ends, "{label}: the turn gives the field another number: {:?}", state.borrow());
        fixture.key(Key::A, Modifiers::COMMAND);
        fixture.frame([Key::Backspace, Key::Tab].map(|key| key_press(key, Modifiers::NONE)).to_vec()).settle();
        assert_eq!(*state.borrow(), want, "{label}");
    }
}

/// Landscape and Mirror margins change in one frame while the top margin is typed, and the typed margins are all equal.
/// Escape puts back the margins from before the typing, turned with the page, and keeps the mirroring.
#[trial]
fn a_turn_with_mirrored_margins_in_one_frame_turns_the_margins_that_escape_puts_back() {
    let margins = Margins { top: 50.0, bottom: 216.0, left: 216.0, right: 216.0 };
    let start = PageSetup { width: 600.0, height: 800.0, margins, ..PageSetup::default() };
    let state = Rc::new(RefCell::new(start.clone()));
    let seen = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        PageSetupDialog::new(Bind::bound(&mut *seen.borrow_mut())).opened(Bind::given(true)).show(ui);
    });
    fixture.room(Vec2::new(1120.0, 1100.0)).settle();
    let [top, landscape, mirror] = ["Top", "Landscape", "Mirror margins"].map(|name| fixture.by_label(name).expect("the control"));
    fixture.click(&top).settle();
    fixture.key(Key::A, Modifiers::COMMAND).type_text("3").settle();
    let typed = PageSetup { margins: Margins { top: 216.0, ..margins }, ..start.clone() };
    assert_eq!(*state.borrow(), typed, "the typed margin applies");
    // The focus returns to Top in the same frame, so the typing stays open.
    let requests = [(AccessActionKind::Click, &landscape), (AccessActionKind::Click, &mirror), (AccessActionKind::Focus, &top)];
    fixture.frame(requests.map(|(action, control)| access_request_on(action, control)).to_vec()).settle();
    let landscape = PageSetup { width: 800.0, height: 600.0, orientation: Orientation::Landscape, mirrored: true, ..typed };
    assert_eq!(*state.borrow(), landscape, "the page is turned and the margins are mirrored");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    let margins = Margins { top: 216.0, bottom: 216.0, left: 216.0, right: 50.0 };
    assert_eq!(*state.borrow(), PageSetup { margins, ..landscape });
}

/// The app swaps the width and the height while the top margin is typed, which does not turn the margins. Escape puts the
/// top margin back in its place, also where the typed margins are all equal, and where the Landscape button turned the
/// same page before the typing and the app turned it back.
#[trial]
fn a_size_that_the_app_swaps_during_a_margin_edit_leaves_the_margins_in_their_places() {
    for (others, turned_before) in [([60.0, 70.0, 80.0], false), ([216.0; 3], false), ([216.0; 3], true)] {
        let [bottom, left, right] = others;
        let margins = Margins { top: 50.0, bottom, left, right };
        let start = PageSetup { width: 600.0, height: 800.0, margins, ..PageSetup::default() };
        let state = Rc::new(RefCell::new(start.clone()));
        let seen = Rc::clone(&state);
        let mut fixture = Fixture::new(move |ui| {
            PageSetupDialog::new(Bind::bound(&mut *seen.borrow_mut())).opened(Bind::given(true)).show(ui);
        });
        fixture.room(Vec2::new(1120.0, 1100.0)).settle();
        if turned_before {
            state.borrow_mut().margins.top = 216.0;
            fixture.settle();
            let landscape = fixture.by_label("Landscape").expect("the Landscape button");
            fixture.access(AccessActionKind::Click, &landscape).settle();
            assert_eq!(state.borrow().orientation, Orientation::Landscape, "the button turns the page");
            *state.borrow_mut() = start.clone();
            fixture.settle();
        }
        let top = fixture.by_label("Top").expect("the Top field");
        fixture.click(&top).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text("3").settle();
        assert_eq!(state.borrow().margins, Margins { top: 216.0, ..margins }, "{others:?}: the typed margin applies");
        state.borrow_mut().set_size(800.0, 600.0);
        fixture.settle();
        fixture.key(Key::Escape, Modifiers::NONE).settle();
        let want = PageSetup { width: 800.0, height: 600.0, orientation: Orientation::Landscape, ..start };
        assert_eq!(*state.borrow(), want, "{others:?}, turned before: {turned_before}");
    }
}

/// Assistive technology sets a field in the frame in which its typed number is deleted. The number is compared with the
/// one from before the typing: a new page count applies, also when it is the one that was typed, and the width that the
/// field showed before leaves the exact width.
#[trial]
fn a_number_set_in_the_frame_of_a_deletion_is_compared_with_the_number_from_before() {
    let start = PageSetup { width: 600.123_456, height: 800.0, pages: Some(3), ..PageSetup::default() };
    let five_pages = PageSetup { pages: Some(5), ..start.clone() };
    // The Width field shows inches.
    for (label, typed, set, want) in [("Number of Pages", "5", 5.0, five_pages), ("Width", "7", 600.123_456 / 72.0, start.clone())] {
        let state = Rc::new(RefCell::new(start.clone()));
        let seen = Rc::clone(&state);
        let mut fixture = Fixture::new(move |ui| {
            let mut setup = seen.borrow_mut();
            PageSetupDialog::new(Bind::bound(&mut *setup)).document_setup().opened(Bind::given(true)).show(ui);
        });
        fixture.room(Vec2::new(1120.0, 1100.0)).settle();
        let field = fixture.by_label(label).expect("the number field");
        fixture.click(&field).settle();
        fixture.key(Key::A, Modifiers::COMMAND).type_text(typed).settle();
        assert_ne!(*state.borrow(), start, "{label}: the typed number applies");
        fixture.key(Key::A, Modifiers::COMMAND);
        let set = access_request_on(AccessActionKind::SetValue(set), &field);
        fixture.frame(vec![key_press(Key::Backspace, Modifiers::NONE), set]).settle();
        assert_eq!(*state.borrow(), want, "{label}");
    }
}

/// Page Setup lays its rows out two to a line, as WordCraft's dialog did: Top beside Bottom, Left beside Right, Width
/// beside Height, Portrait beside Landscape, the grid kinds side by side (Text snaps to characters on a second line, at
/// the dialog's wrap width) and the two grid counts on one line, and the section direction on the counts' section.
/// Mirror margins stands at its section's start, as the Headers and footers check boxes do, not in the field column.
/// It then fits the default room without scrolling, Different First Page included.
#[trial]
fn page_setup_rows_stand_two_to_a_line() {
    let start = PageSetup { grid: Some(DocumentGrid::new(GridKind::None, 40, 30)), ..PageSetup::default() };
    let state = Rc::new(RefCell::new(start));
    let seen = Rc::clone(&state);
    let mut fixture = Fixture::new(move |ui| {
        let mut setup = seen.borrow_mut();
        PageSetupDialog::new(Bind::bound(&mut *setup)).layout().direction().opened(Bind::given(true)).show(ui);
    });
    fixture.room(Vec2::new(1440.0, 900.0)).settle();
    let rect = |label: &str| fixture.by_label(label).unwrap_or_else(|| panic!("{label} is shown")).rect;
    let same_line = |a: &str, b: &str| {
        let (a_rect, b_rect) = (rect(a), rect(b));
        assert!((a_rect.center().y - b_rect.center().y).abs() < 1.0 && a_rect.max.x <= b_rect.min.x, "{a} stands before {b} on its line");
    };
    same_line("Top", "Bottom");
    same_line("Left", "Right");
    same_line("Width", "Height");
    same_line("Portrait", "Landscape");
    same_line("No grid", "Lines only");
    same_line("Characters per line", "Lines per page");
    same_line("Left-to-right", "Right-to-left");
    assert!(rect("Top").max.y < rect("Left").min.y, "Left and Right are on the line under Top and Bottom");
    assert!(rect("No grid").max.y <= rect("Text snaps to characters").min.y, "the last grid kind wraps onto a second line");
    let first = rect("Different First Page");
    assert!((rect("Mirror margins").min.x - first.min.x).abs() < 1.0, "Mirror margins stands at its section's start");
    assert!(first.max.y <= 900.0, "the last row is in view without scrolling: {first:?}");
}
