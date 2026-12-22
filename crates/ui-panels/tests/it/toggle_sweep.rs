//! What stays out of the check boxes one drag sets under a container with `toggle_sweep`: a titled section, a list's
//! rows, a table's header, a layer opened from inside and a nested container with a sweep of its own.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::{ColumnKey, ColumnWidth, keyed};
use craft_ui::buttons::Button;
use craft_ui::choice::Checkbox;
use craft_ui::contract::overlay::{Dismiss, Outside};
use craft_ui::contract::{Bind, ColumnSpec, Props as _, Role, SetPosition, Show as _, ShowCollection as _, ShowContainer as _, show_item_in_flow};
use craft_ui::layout_components::Stack;
use craft_ui::list::{List, ListRow};
use craft_ui::popover::Popover;
use craft_ui::sections::Section;
use craft_ui::table::Table;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Ui, Vec2};

/// Shows `inside`, holding the second value's check box, under a check box "Outside" in one `toggle_sweep` stack, and
/// drags from one box to the other in each direction. Neither drag may change either value.
#[track_caller]
fn assert_kept_apart(inside: impl Fn(&mut Ui, &mut bool) + 'static) {
    let values = Rc::new(RefCell::new([false; 2]));
    let shown = Rc::clone(&values);
    let mut fixture = Fixture::new(move |ui| {
        let [outside, held] = &mut *shown.borrow_mut();
        Stack::new().toggle_sweep().show(ui, |ui, _| {
            Checkbox::new(Bind::bound(outside)).label("Outside").show(ui);
            inside(ui, held);
        });
    });
    fixture.room(Vec2::new(400.0, 400.0)).settle();
    let boxes = fixture.by_role(Role::CHECK_BOX);
    assert_eq!(boxes.len(), 2, "both check boxes show: {boxes:?}");
    for (from, to) in [(&boxes[0], &boxes[1]), (&boxes[1], &boxes[0])] {
        fixture.press(from);
        fixture.frame(vec![pointer::moved(to.center())]);
        fixture.release(to);
        fixture.idle(2);
        assert_eq!(*values.borrow(), [false, false], "a drag from {:?} to {:?} reaches no box of its group", from.rect, to.rect);
    }
    // The inner box takes a press of its own, so the drags above did not miss it.
    fixture.click(&boxes[1]);
    fixture.idle(2);
    assert_eq!(*values.borrow(), [false, true], "a click sets the inner box alone");
}

#[trial]
fn a_section_inside_a_swept_stack_keeps_its_check_boxes_apart() {
    assert_kept_apart(|ui, held| {
        Section::fixed("Section").show(ui, |ui, _| {
            Checkbox::new(Bind::bound(held)).label("Inside").show(ui);
        });
    });
}

/// The controls in a section's header are the section's own, as its body is.
#[trial]
fn a_section_header_inside_a_swept_stack_keeps_its_check_box_apart() {
    assert_kept_apart(|ui, held| {
        let section = Section::fixed("Section").controls(|ui, _| {
            Checkbox::new(Bind::bound(held)).label("Inside").show(ui);
        });
        section.show(ui, |_, _| {});
    });
}

#[trial]
fn a_list_row_inside_a_swept_stack_keeps_its_check_box_apart() {
    assert_kept_apart(|ui, held| {
        let now = *held;
        let next = RefCell::new(None);
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key).with_text(|_| std::borrow::Cow::Borrowed("Row"));
        List::new("Rows").show_items(ui, &source, &mut |_, _| {
            ListRow::new("Row").trailing_field(Checkbox::new(Bind::given(now)), |shown| {
                if let Some(on) = shown.events.landed() {
                    *next.borrow_mut() = Some(*on);
                }
            })
        });
        if let Some(on) = next.into_inner() {
            *held = on;
        }
    });
}

#[trial]
fn a_shown_item_inside_a_swept_stack_keeps_its_check_box_apart() {
    assert_kept_apart(|ui, held| {
        let row = ListRow::new("Row").trailing_field(Checkbox::new(Bind::bound(held)).label("Inside"), |_| {});
        show_item_in_flow(ui, row, SetPosition::new(0).of(1));
    });
}

#[trial]
fn a_popover_opened_inside_a_swept_stack_keeps_its_check_boxes_apart() {
    assert_kept_apart(|ui, held| {
        let opener = Button::new("Open").show(ui);
        let mut open = true;
        Popover::new("Popover", Bind::bound(&mut open)).opened_by(&opener).dismiss(Dismiss::new().outside(Outside::Keep)).show(ui, |ui, _| {
            Checkbox::new(Bind::bound(held)).label("Inside").show(ui);
        });
    });
}

#[trial]
fn a_table_header_inside_a_swept_stack_keeps_its_check_box_apart() {
    assert_kept_apart(|ui, held| {
        const NAME: ColumnKey = ColumnKey::new("name");
        let columns = vec![ColumnSpec::new(NAME, "Name", ColumnWidth::fill(1.0))];
        let keys = [0_usize];
        let source = keyed(&keys, |key: &usize| *key);
        Table::new("Rows", columns).header_field(NAME, Checkbox::new(Bind::bound(held)).label("Inside"), |_| {}).show_items(
            ui,
            &source,
            &mut |_, icx| ListRow::new("Row").cells(icx.cells()),
        );
    });
}

#[trial]
fn a_nested_swept_stack_keeps_its_check_boxes_apart() {
    assert_kept_apart(|ui, held| {
        Stack::new().toggle_sweep().show(ui, |ui, _| {
            Checkbox::new(Bind::bound(held)).label("Inside").show(ui);
        });
    });
}

#[trial]
fn a_nested_swept_stack_sweeps_its_own_nested_stacks() {
    let values = Rc::new(RefCell::new([false; 3]));
    let shown = Rc::clone(&values);
    let mut fixture = Fixture::new(move |ui| {
        let [outside, first, second] = &mut *shown.borrow_mut();
        Stack::new().toggle_sweep().show(ui, |ui, _| {
            Checkbox::new(Bind::bound(outside)).label("Outside").show(ui);
            Stack::new().toggle_sweep().show(ui, |ui, _| {
                for (value, label) in [(&mut *first, "First"), (&mut *second, "Second")] {
                    Stack::new().id_salt(label).show(ui, |ui, _| {
                        Checkbox::new(Bind::bound(value)).label(label).show(ui);
                    });
                }
            });
        });
    });
    fixture.settle();
    let first = fixture.by_label("First").expect("first");
    let second = fixture.by_label("Second").expect("second");
    fixture.press(&first);
    fixture.frame(vec![pointer::moved(second.center())]);
    fixture.release(&second);
    fixture.idle(2);
    assert_eq!(*values.borrow(), [false, true, true], "the inner sweep sets both inner check boxes alone");
}
