//! A press held longer than the longest click: a control that clicks still clicks, also where it senses a drag, and a
//! value whose click changes nothing starts its drag.

use std::cell::RefCell;
use std::rc::Rc;

use craft_behavior::press::MAX_CLICK_TIME;
use craft_behavior::{ColumnKey, ColumnWidth, Mixed, keyed};
use craft_ui::choice::Checkbox;
use craft_ui::contract::{
    Bind, CollectionEvent, ColumnEvent, ColumnSpec, Entry, FieldLayout, GlyphLabel, LabelKind, Props as _, Show as _, ShowCollection as _,
    ShowContainer as _, SideLabel,
};
use craft_ui::form::Field;
use craft_ui::list::ListRow;
use craft_ui::pickers::Select;
use craft_ui::table::Table;
use craft_ui::testing::{Fixture, Target, pointer, trial};
use craft_ui::text::NumberField;
use craft_ui::value_drag::{AngleDial, DialDrag, PointDrag, PointPicker, Slider, TrackPress};
use egui::{Pos2, Vec2};

/// Presses on `target` and keeps the button down longer than the longest click.
fn press_long(fixture: &mut Fixture, target: &Target) {
    fixture.press(target).advance(MAX_CLICK_TIME * 2.0).idle(2);
}

fn click_slowly(fixture: &mut Fixture, target: &Target) {
    press_long(fixture, target);
    fixture.release(target).settle();
}

#[trial]
fn a_slow_click_ticks_a_checkbox() {
    let value = Rc::new(RefCell::new(false));
    let shown = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        Checkbox::new(Bind::bound(&mut *shown.borrow_mut())).label("Preview").show(ui);
    });
    let target = fixture.settle().by_label("Preview").expect("the box");
    click_slowly(&mut fixture, &target);
    assert!(*value.borrow());
    click_slowly(&mut fixture, &target);
    assert!(!*value.borrow());
}

#[trial]
fn a_slow_click_picks_a_row_of_a_select() {
    let value = Rc::new(RefCell::new(0_u8));
    let shown = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let entries = [Entry::new(0, "None"), Entry::new(1, "Dissolve"), Entry::new(2, "Wipe")];
        Select::new("Transition", Bind::bound(&mut *shown.borrow_mut()), &entries).show(ui);
    });
    let select = fixture.settle().by_label("Transition").expect("the select");
    click_slowly(&mut fixture, &select);
    let row = fixture.by_label("Wipe").expect("the open list's row");
    click_slowly(&mut fixture, &row);
    assert_eq!(*value.borrow(), 2);
}

#[trial]
fn a_drag_over_checkboxes_sets_them_with_and_without_a_long_hold_first() {
    for long in [false, true] {
        let values = Rc::new(RefCell::new([false; 3]));
        let shown = values.clone();
        let mut fixture = Fixture::new(move |ui| {
            for (value, label) in shown.borrow_mut().iter_mut().zip(["First", "Middle", "Last"]) {
                Checkbox::new(Bind::bound(value)).label(label).show(ui);
            }
        });
        fixture.settle();
        let first = fixture.by_label("First").expect("first");
        let last = fixture.by_label("Last").expect("last");
        if long {
            press_long(&mut fixture, &first);
        } else {
            fixture.press(&first);
        }
        fixture.frame(vec![pointer::moved(last.center())]);
        fixture.release(&last).settle();
        assert_eq!(*values.borrow(), [true; 3], "after a long hold: {long}");
    }
}

/// A control of a mixer whose click leaves the value alone.
#[derive(Clone, Copy, Debug)]
enum Control {
    Rail,
    Knob,
    Pad,
}

/// `control` moves by a drag smaller than slop once the press was held long, as a fader's thumb does; the same small
/// drag made at once leaves the value.
fn a_long_hold_drags(control: Control) {
    let moved = |control: Control, long: bool| {
        let value = Rc::new(RefCell::new(50.0));
        let shown = value.clone();
        let mut fixture = Fixture::new(move |ui| {
            let value = &mut *shown.borrow_mut();
            match control {
                Control::Rail => {
                    Slider::new(Bind::bound(value), 0.0..=100.0).label("Level").step(0.01).track_press(TrackPress::DragOnly).show(ui);
                }
                Control::Knob => {
                    AngleDial::new(Bind::bound(value)).label("Level").range(0.0..=100.0).step(0.01).drag(DialDrag::Relative).show(ui);
                }
                Control::Pad => {
                    let mut point = Mixed::each([*value, *value]);
                    PointPicker::new(Bind::bound(&mut point), 0.0..=100.0, 0.0..=100.0).y_up().label("Level").drag(PointDrag::Relative).show(ui);
                    *value = *point[0].same().unwrap_or(&f64::NAN);
                }
            }
        });
        let rect = fixture.settle().by_label("Level").expect("the control").rect;
        // Away from the thumb, which stands in the middle.
        let at = Pos2::new(rect.lerp_inside(Vec2::new(0.25, 0.5)).x, rect.center().y);
        let to = at + Vec2::new(2.0, -2.0);
        fixture.frame(vec![pointer::moved(at), pointer::press(at)]).idle(1);
        if long {
            fixture.advance(MAX_CLICK_TIME * 2.0).idle(1);
        }
        fixture.frame(vec![pointer::moved(to)]).release_at(to).settle();
        *value.borrow()
    };
    assert_eq!(moved(control, false), 50.0, "a short press leaves the value");
    assert_ne!(moved(control, true), 50.0, "a long hold drags it");
}

#[trial]
fn a_long_hold_drags_the_rail_of_a_drag_only_slider() {
    a_long_hold_drags(Control::Rail);
}

#[trial]
fn a_long_hold_drags_a_relative_dial() {
    a_long_hold_drags(Control::Knob);
}

#[trial]
fn a_long_hold_drags_a_relative_point_picker() {
    a_long_hold_drags(Control::Pad);
}

/// The grip of a table's column resizes it by a slow drag smaller than slop, not by a click.
#[trial]
fn a_long_hold_drags_a_column_grip() {
    let by = Vec2::new(2.5, 0.0);
    let widths = Rc::new(RefCell::new(Vec::new()));
    let seen = widths.clone();
    let name = ColumnKey::new("name");
    let mut fixture = Fixture::new(move |ui| {
        let columns = vec![ColumnSpec::new(name.clone(), "Name", ColumnWidth::Controls(6.0)).resizable()];
        let out =
            Table::new("Files", columns).show_items(ui, &keyed(&[0_usize], |key: &usize| *key), &mut |_, icx| ListRow::new("A").cells(icx.cells()));
        seen.borrow_mut().extend(out.events.into_iter().filter_map(|event| match event {
            CollectionEvent::Column(ColumnEvent::Resized { width, .. }) => Some(width),
            _ => None,
        }));
    });
    let column = fixture.room(Vec2::new(500.0, 200.0)).settle().by_label("Name").expect("the column").rect;
    let grip = Pos2::new(column.right() - 1.0, column.center().y);
    fixture.drag_at(grip, by).settle();
    assert!(widths.borrow().is_empty(), "a click resizes nothing");
    fixture.advance(1.0).drag_slowly_at(grip, by).settle();
    assert!(widths.borrow().last().is_some_and(|width| *width > column.width()), "{:?}", widths.borrow());
}

/// The label inside a number field scrubs the value by a slow drag smaller than slop, not by a click.
#[trial]
fn a_long_hold_drags_an_inside_label() {
    let by = Vec2::new(2.5, 0.0);
    let value = Rc::new(RefCell::new(Some(10.0)));
    let shown = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let side = SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::text("Width scale"))).layout(FieldLayout::Inside).scrub(true);
        Field::new("Angle").side(side).show(ui, |ui, _| {
            NumberField::new("Angle", Bind::bound(&mut *shown.borrow_mut())).scrub_by_label().show(ui);
        });
    });
    let field = fixture.settle().by_label("Angle").expect("the field").rect;
    let label = Pos2::new(field.left() + 14.0, field.center().y);
    fixture.drag_at(label, by).settle();
    assert_eq!(*value.borrow(), Some(10.0), "a click scrubs nothing");
    fixture.advance(1.0).drag_slowly_at(label, by).settle();
    assert!(*value.borrow() > Some(10.0), "{:?}", value.borrow());
}
