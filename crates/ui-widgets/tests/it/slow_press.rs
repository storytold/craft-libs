//! A press held longer than the longest click: a control that clicks still clicks, also where it senses a drag, and a
//! value whose click changes nothing and whose drag is relative starts its drag at the first move.

use std::cell::{Cell, RefCell};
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
    Rail(TrackPress),
    Knob,
    Pad,
}

/// `control` at 50 of 0 to 100, and its edits.
fn mixer(control: Control) -> (Fixture, Rc<RefCell<f64>>, Rc<Cell<usize>>) {
    let (value, edits) = (Rc::new(RefCell::new(50.0)), Rc::new(Cell::new(0)));
    let (shown, count) = (value.clone(), edits.clone());
    let mut fixture = Fixture::new(move |ui| {
        let value = &mut *shown.borrow_mut();
        let events = match control {
            Control::Rail(press) => Slider::new(Bind::bound(value), 0.0..=100.0).label("Level").step(0.01).track_press(press).show(ui).events.len(),
            Control::Knob => {
                AngleDial::new(Bind::bound(value)).label("Level").range(0.0..=100.0).step(0.01).drag(DialDrag::Relative).show(ui).events.len()
            }
            Control::Pad => {
                let mut point = Mixed::each([*value, *value]);
                let picker = PointPicker::new(Bind::bound(&mut point), 0.0..=100.0, 0.0..=100.0).y_up().label("Level").drag(PointDrag::Relative);
                let events = picker.show(ui).events.len();
                *value = *point[0].same().unwrap_or(&f64::NAN);
                events
            }
        };
        count.set(count.get() + events);
    });
    fixture.settle();
    (fixture, value, edits)
}

/// `control` moves by a slow drag smaller than slop, as a fader's thumb does, by the same wherever the press is; the same
/// drag made at once and a slow click leave the value.
fn a_long_hold_drags(control: Control) {
    let moved = |share: Vec2| {
        let (mut fixture, value, edits) = mixer(control);
        let at = fixture.by_label("Level").expect("the control").rect.lerp_inside(share);
        let by = Vec2::new(2.0, -2.0);
        fixture.drag_at(at, by).settle();
        fixture.advance(1.0).drag_slowly_at(at, Vec2::ZERO).settle();
        assert_eq!(edits.get(), 0, "a click edits nothing, a slow one included");
        fixture.advance(1.0).drag_slowly_at(at, by).settle();
        let moved = *value.borrow() - 50.0;
        moved
    };
    let (one, other) = (moved(Vec2::new(0.25, 0.5)), moved(Vec2::new(0.6, 0.7)));
    assert!(one != 0.0 && (one - other).abs() < 0.02, "it moves by the drag alone: {one} and {other}");
}

#[trial]
fn a_long_hold_drags_a_relative_dial() {
    a_long_hold_drags(Control::Knob);
}

#[trial]
fn a_long_hold_drags_a_relative_point_picker() {
    a_long_hold_drags(Control::Pad);
}

/// A slow click on the rail of a drag-only slider away from its thumb leaves the value alone, still or with a drift
/// smaller than slop: a drag there puts the thumb under the pointer. A drag past slop does that.
#[trial]
fn a_slow_click_moves_no_drag_only_slider() {
    for press in [TrackPress::DragOnly, TrackPress::DesktopDragOnly] {
        let (mut fixture, value, edits) = mixer(Control::Rail(press));
        let at = fixture.by_label("Level").expect("the slider").rect.lerp_inside(Vec2::new(0.25, 0.5));
        for drift in [Vec2::ZERO, Vec2::new(2.0, 0.0)] {
            fixture.advance(1.0).drag_slowly_at(at, drift).settle();
            assert_eq!((edits.get(), *value.borrow()), (0, 50.0), "{press:?}: a slow click that drifts by {drift:?}");
        }
        fixture.advance(1.0).drag_at(at, Vec2::new(-12.0, 0.0)).settle();
        assert!(*value.borrow() < 50.0, "{press:?}: a drag past slop follows the pointer: {}", *value.borrow());
    }
}

/// The grip of a table's column resizes it by a slow drag smaller than slop, by the same wherever on the grip it begins,
/// and not by a click, a slow one included.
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
    fixture.room(Vec2::new(500.0, 200.0)).settle();
    let mut added = |inside: f32| {
        let column = fixture.by_label("Name").expect("the column").rect;
        let grip = Pos2::new(column.right() - inside, column.center().y);
        widths.borrow_mut().clear();
        fixture.advance(1.0).drag_at(grip, by).settle();
        fixture.advance(1.0).drag_slowly_at(grip, Vec2::ZERO).settle();
        assert!(widths.borrow().is_empty(), "a click resizes nothing, a slow one included: {:?}", widths.borrow());
        fixture.advance(1.0).drag_slowly_at(grip, by).settle();
        let last = widths.borrow().last().copied().expect("a slow small drag resizes");
        last - column.width()
    };
    let (one, other) = (added(1.0), added(4.0));
    assert!(one > 0.0 && (one - other).abs() < 0.01, "the column grows by the drag alone: {one} and {other}");
}

/// The label inside a number field scrubs the value by a slow drag smaller than slop, by the same wherever on the label it
/// begins, and not by a click, a slow one included.
#[trial]
fn a_long_hold_drags_an_inside_label() {
    let by = Vec2::new(2.5, 0.0);
    let value = Rc::new(RefCell::new(Some(10.0)));
    let edits = Rc::new(Cell::new(0));
    let (shown, count) = (value.clone(), edits.clone());
    let mut fixture = Fixture::new(move |ui| {
        let side = SideLabel::new().kind(LabelKind::Glyph(GlyphLabel::text("Width scale"))).layout(FieldLayout::Inside).scrub(true);
        Field::new("Angle").side(side).show(ui, |ui, _| {
            let out = NumberField::new("Angle", Bind::bound(&mut *shown.borrow_mut())).scrub_by_label().show(ui);
            count.set(count.get() + out.events.len());
        });
    });
    let field = fixture.settle().by_label("Angle").expect("the field").rect;
    let mut added = |x: f32| {
        let label = Pos2::new(field.left() + x, field.center().y);
        let before = value.borrow().expect("a value");
        edits.set(0);
        fixture.advance(1.0).drag_at(label, by).settle();
        fixture.advance(1.0).drag_slowly_at(label, Vec2::ZERO).settle();
        assert_eq!(edits.get(), 0, "a click edits nothing, a slow one included");
        fixture.advance(1.0).drag_slowly_at(label, by).settle();
        value.borrow().expect("a value") - before
    };
    let (one, other) = (added(14.0), added(10.0));
    assert!(one > 0.0 && one == other, "it scrubs by the drag alone: {one} and {other}");
}
