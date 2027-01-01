//! `Menu::field_row`: a value row is one stop of the menu that the arrows pass over its field; Enter edits the field,
//! the edit keeps the menu open, and Escape leaves the field for its row before a second one closes the menu.

use craft_ui::buttons::Button;
use craft_ui::contract::{Bind, Role, Show as _, ShowContainer as _, Trigger};
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::runtime::focus::{self, FocusTarget};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::TextField;
use egui::{Id, Key, Modifiers};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// The text the trial types into the field.
const TYPED: &str = "_albedo";

#[trial]
fn an_edit_in_a_value_row_keeps_the_menu_open_and_arrows_pass_it() {
    let suffix = Rc::new(RefCell::new("_base".to_owned()));
    let opener = Rc::new(Cell::new(None::<Id>));
    let field = Rc::new(Cell::new(None::<Id>));
    let after = Rc::new(Cell::new(None::<Id>));
    let ran = Rc::new(Cell::new(0_u32));
    let twice = Rc::new(Cell::new(false));
    let (shown_suffix, shown_opener, shown_field, shown_after, shown_ran, discard) =
        (suffix.clone(), opener.clone(), field.clone(), after.clone(), ran.clone(), twice.clone());
    let mut fixture = Fixture::new(move |ui| {
        let export = Button::new("Export").show(ui);
        shown_opener.set(Some(export.id));
        Menu::new("Export").opened_by(&export, Trigger::Press).show(ui, |ui, _| {
            if MenuItem::new("Export PNG").show(ui).ran {
                shown_ran.set(shown_ran.get() + 1);
            }
            let mut text = shown_suffix.borrow_mut();
            if let Some(edited) = Menu::field_row(ui, "Suffix", TextField::new("File suffix", Bind::bound(&mut *text))) {
                shown_field.set(Some(edited.response.id));
            }
            let exr = MenuItem::new("Export EXR").show(ui);
            shown_after.set(Some(exr.response.id));
            if exr.ran {
                shown_ran.set(shown_ran.get() + 1);
            }
        });
        // The frames that carry the edit's keys run a second pass, which gets none of their input.
        if discard.get() && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the value row applies its input in the pass that receives it");
        }
    });
    fixture.settle();
    focus::request(fixture.ctx(), FocusTarget::Id(opener.get().expect("the opener ran")));
    fixture.settle();
    fixture.key(Key::Enter, Modifiers::NONE).settle();
    let open = |fixture: &Fixture| !fixture.by_role(Role::MENU).is_empty();
    let focused = |fixture: &Fixture| fixture.focused_stop().map(|(id, _)| id);
    assert!(open(&fixture), "Enter on the opener opens the menu");
    let (field, after) = (field.get().expect("the field is shown"), after.get().expect("the row after it is shown"));

    // The arrows reach the row, never its field, and go on past it.
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    let row = focused(&fixture);
    assert!(row.is_some() && row != Some(field), "Down from the first row lands on the value row, not its field");
    fixture.key(Key::ArrowDown, Modifiers::NONE).settle();
    assert_eq!(focused(&fixture), Some(after), "Down from the value row passes its field");
    fixture.key(Key::ArrowUp, Modifiers::NONE).settle();
    assert_eq!(focused(&fixture), row, "Up returns to the value row");

    // Enter edits; the edit runs no row and keeps the menu open.
    let before = suffix.borrow().clone();
    twice.set(true);
    fixture.key(Key::Enter, Modifiers::NONE);
    fixture.type_text(TYPED);
    fixture.key(Key::Enter, Modifiers::NONE);
    twice.set(false);
    fixture.settle();
    assert!(open(&fixture), "the edit keeps the menu open");
    assert_eq!(ran.get(), 0, "no row ran");
    let value = suffix.borrow().clone();
    assert_ne!(value, before, "the typed text reached the field's value");
    assert_eq!(value.matches(TYPED).count(), 1, "the second pass of each frame applied none of its input again: {value:?}");

    // Escape leaves the field for its row, then closes the menu.
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(open(&fixture), "the first Escape leaves the menu open");
    assert_eq!(focused(&fixture), row, "the first Escape returns the focus to the value row");
    fixture.key(Key::Escape, Modifiers::NONE).settle();
    assert!(!open(&fixture), "the second Escape closes the menu");
    assert_eq!(*suffix.borrow(), value, "leaving and closing keep the edited value");
}

/// A text field in a menu, in a value row or on its own, applies what was typed in it when Down leaves it. Down goes to the
/// value row that holds the field, or from a field on its own to the row after it, and a repeat of the Down goes one row
/// further. One slow frame with all three ends as a frame each does.
#[trial]
fn down_leaves_a_menus_field_with_the_text_typed_in_its_frame() {
    use craft_ui::testing::input::{key_press, key_repeat, text};
    let steps = [vec![text(TYPED)], vec![key_press(Key::ArrowDown, Modifiers::NONE)], vec![key_repeat(Key::ArrowDown, Modifiers::NONE)]];
    let play = |in_row, frames: Vec<Vec<egui::Event>>, case| {
        let suffix = Rc::new(RefCell::new("_base".to_owned()));
        let (opener, field) = (Rc::new(Cell::new(None::<Id>)), Rc::new(Cell::new(None::<Id>)));
        let rows = Rc::new(Cell::new([None; 3]));
        let (shown_suffix, shown_opener, shown_field) = (suffix.clone(), opener.clone(), field.clone());
        let shown_rows = rows.clone();
        let mut fixture = Fixture::new(move |ui| {
            let export = Button::new("Export").show(ui);
            shown_opener.set(Some(export.id));
            Menu::new("Export").opened_by(&export, Trigger::Press).show(ui, |ui, _| {
                let mut suffix = shown_suffix.borrow_mut();
                let edit = TextField::new("File suffix", Bind::bound(&mut *suffix));
                let edited = if in_row { Menu::field_row(ui, "Suffix", edit) } else { Some(edit.show(ui)) };
                if let Some(edited) = edited {
                    shown_field.set(Some(edited.response.id));
                }
                shown_rows.set(["Export PNG", "Export EXR", "Export JPEG"].map(|name| Some(MenuItem::new(name).show(ui).response.id)));
            });
        });
        fixture.settle();
        let opener = opener.get().unwrap_or_else(|| panic!("value row {in_row}, {case}: the opener is shown"));
        focus::request(fixture.ctx(), FocusTarget::Id(opener));
        fixture.settle();
        fixture.key(Key::Enter, Modifiers::NONE).settle();
        let field = field.get().unwrap_or_else(|| panic!("value row {in_row}, {case}: the menu shows the field"));
        let focused = |fixture: &Fixture| fixture.focused_stop().map(|(id, _)| id);
        // Enter opens the menu on its first row, which is the value row when the field sits in one.
        let value_row = focused(&fixture).filter(|_| in_row);
        if in_row {
            assert!(value_row.is_some_and(|row| row != opener && row != field), "{case}: the menu opens on its value row: {value_row:?}");
        }
        focus::request(fixture.ctx(), FocusTarget::Id(field));
        fixture.settle();
        assert_eq!(focused(&fixture), Some(field), "value row {in_row}, {case}: the field has the focus");
        fixture.key(Key::A, Modifiers::COMMAND);
        for events in frames {
            fixture.frame(events);
        }
        fixture.settle();
        assert_eq!(*suffix.borrow(), TYPED, "value row {in_row}, {case}: the value of the field");
        let [png, exr, jpeg] = rows.get();
        let stops = [("the value row", value_row), ("Export PNG", png), ("Export EXR", exr), ("Export JPEG", jpeg), ("the field", Some(field))];
        let stop = focused(&fixture).unwrap_or_else(|| panic!("value row {in_row}, {case}: nothing has the focus"));
        let at = stops.iter().find(|(_, id)| *id == Some(stop));
        at.unwrap_or_else(|| panic!("value row {in_row}, {case}: the focus is outside the menu: {stop:?}")).0
    };
    for (in_row, down, repeated) in [(true, "the value row", "Export PNG"), (false, "Export PNG", "Export EXR")] {
        assert_eq!(play(in_row, steps[..2].to_vec(), "no repeat"), down, "value row {in_row}: where Down goes");
        assert_eq!(play(in_row, steps.to_vec(), "a frame each"), repeated, "value row {in_row}: where its repeat goes");
        assert_eq!(play(in_row, vec![steps.concat()], "one frame"), repeated, "value row {in_row}: where both go in one frame");
    }
}
