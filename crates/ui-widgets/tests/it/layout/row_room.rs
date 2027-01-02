//! The row-room rule: a container offers its children the room it was offered, and a child that fills an axis
//! takes that room only where the container is given the axis; on an axis the container sizes from its content,
//! the child takes its measured size. A child of a wrapping row measures in a whole line.

use craft_behavior::Mixed;
use craft_ui::buttons::Button;
use craft_ui::choice::Segmented;
use craft_ui::contract::{Bind, Entry, FieldLayout, Props as _, Show as _, ShowContainer as _, Sizing};
use craft_ui::form::Field;
use craft_ui::layout_components::{Row, Stack};
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::TextField;
use craft_ui::value_drag::{PointPicker, PointPickerLeast};
use egui::{Rect, Vec2};
use std::cell::Cell;
use std::rc::Rc;

const ROOM: Vec2 = Vec2::new(800.0, 600.0);
const SLACK: f32 = 0.5;
/// The rects of a wrapping row's leading button and of the row nested after it, in a room `width` wide.
fn wrapped(width: f32) -> (Rect, Rect) {
    let seen = Rc::new(Cell::new((Rect::NOTHING, Rect::NOTHING)));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        Row::new().wrap(true).show(ui, |ui, _| {
            let lead = Button::new("Pages from").show(ui).rect;
            let nested = Row::new().show(ui, |ui, _| {
                Button::new("to").show(ui);
                Button::new("Last page").show(ui);
            });
            out.set((lead, nested.output.rect));
        });
    });
    fixture.room(Vec2::new(width, ROOM.y)).settle();
    seen.get()
}

#[trial]
fn a_row_too_wide_for_the_rest_of_a_wrapping_row_moves_to_the_next_line_whole() {
    let (lead, nested) = wrapped(ROOM.x);
    assert!((nested.top() - lead.top()).abs() <= SLACK, "the nested row fits beside the lead: lead {lead:?}, nested {nested:?}");
    let width = nested.right() - lead.left() - 1.0;
    let (lead, nested) = wrapped(width);
    assert!(nested.top() >= lead.bottom() - SLACK, "the nested row wraps below the lead: lead {lead:?}, nested {nested:?}");
    assert!(nested.right() <= width + SLACK, "the wrapped row stays in the room {width}: {nested:?}");
}

/// The rects of a wrapping row's buttons in a room `width` wide, in `direction`.
fn wrapped_buttons(width: f32, direction: craft_i18n::Direction) -> Vec<Rect> {
    const LABELS: [&str; 5] = ["Promote", "Delete", "Slice Options…", "Divide…", "Hide Auto Slices"];
    let mut fixture = Fixture::new(|ui| {
        Row::new().fill_width().wrap(true).show(ui, |ui, _| {
            for label in LABELS {
                Button::new(label).show(ui);
            }
        });
    });
    fixture.direction(direction).room(Vec2::new(width, ROOM.y)).settle();
    LABELS.iter().map(|label| fixture.by_label(label).map_or(Rect::NOTHING, |target| target.rect)).collect()
}

/// A child too wide for the rest of a wrapping row's line goes on the next line at its own width, not cut to the
/// rest, and under right-to-left every child lies at the reflection of its left-to-right place.
#[trial]
fn a_button_too_wide_for_the_rest_of_a_wrapping_row_wraps_whole_in_either_direction() {
    use craft_i18n::Direction;
    let wide = wrapped_buttons(ROOM.x, Direction::Ltr);
    let width = wide[4].right() - 1.0;
    let ltr = wrapped_buttons(width, Direction::Ltr);
    assert!(ltr[4].top() >= ltr[3].bottom() - SLACK, "the last button wraps: {ltr:?}");
    assert!((ltr[4].width() - wide[4].width()).abs() <= SLACK, "the wrapped button keeps its width: {:?}, not {:?}", wide[4], ltr[4]);
    let rtl = wrapped_buttons(width, Direction::Rtl);
    for (a, b) in ltr.iter().zip(&rtl) {
        let reflected = Rect::from_min_max(egui::pos2(width - a.max.x, a.min.y), egui::pos2(width - a.min.x, a.max.y));
        assert!((reflected.min - b.min).length() <= SLACK && (reflected.max - b.max).length() <= SLACK, "{a:?} is at {b:?} under RTL");
    }
}

/// The rects of a side-labelled field whose row holds a text field and two buttons, in a room of `width`: the
/// field's, then its children's.
fn labelled_row(width: f32) -> [Rect; 4] {
    let seen = Rc::new(Cell::new([Rect::NOTHING; 4]));
    let out = Rc::clone(&seen);
    let mut path = String::from("/home/studio/Documents/brochure-final.pdf");
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill().show(ui, |ui, _| {
            let children = Cell::new([Rect::NOTHING; 3]);
            let field = Field::new("Save to").show(ui, |ui, _| {
                Row::new().show(ui, |ui, _| {
                    let text = TextField::new("Path", Bind::bound(&mut path)).show(ui).response.rect;
                    let choose = Button::new("Choose File...").show(ui).rect;
                    let another = Button::new("Another").show(ui).rect;
                    children.set([text, choose, another]);
                })
            });
            let [text, choose, another] = children.get();
            out.set([field.output.rect, text, choose, another]);
        });
    });
    fixture.rounded_theme().room(Vec2::new(width, 400.0)).settle();
    seen.get()
}

#[trial]
fn a_row_too_wide_for_its_room_shrinks_its_children_to_fit_in_order() {
    let [_, wide_text, wide_choose, _] = labelled_row(800.0);
    let narrow = 300.0;
    let [field, text, choose, another] = labelled_row(narrow);
    let room_end = field.min.x + narrow;
    assert!(another.max.x <= room_end + SLACK, "the last child ends at {} past the room's end {room_end}", another.max.x);
    assert!(text.min.x < choose.min.x && choose.max.x <= another.min.x + SLACK, "children overlap: {text:?} {choose:?} {another:?}");
    assert!(text.width() > 0.0 && choose.width() > 0.0 && another.width() > 0.0, "a child has no width: {text:?} {choose:?} {another:?}");
    // The shortfall comes off the later children first: the field narrows only once they are at their least.
    assert!(choose.width() < wide_choose.width() - SLACK, "the button kept its width {} in the narrow room", choose.width());
    assert!(text.width() <= wide_text.width() + SLACK, "the field grew: {} from {}", text.width(), wide_text.width());
}

/// The rects of a text field between two buttons in a row of a `width` wide room, the row as wide as its room or as its
/// content, with a filling leaf (a point picker's well) after them when `filler` is set.
fn field_between_buttons(width: f32, fill: bool, filler: bool) -> [Rect; 3] {
    let seen = Rc::new(Cell::new([Rect::NOTHING; 3]));
    let out = Rc::clone(&seen);
    let mut path = String::from("/home/studio/Documents/brochure-final.pdf");
    let mut fixture = Fixture::new(move |ui| {
        Stack::new().fill().show(ui, |ui, _| {
            let row = if fill { Row::new().fill_width() } else { Row::new() };
            row.show(ui, |ui, _| {
                let lead = Button::new("Choose File...").show(ui).rect;
                let text = TextField::new("Path", Bind::bound(&mut path)).show(ui).response.rect;
                let last = Button::new("Another").show(ui).rect;
                if filler {
                    PointPicker::new(Bind::given([Mixed::Same(0.5), Mixed::Same(0.5)]), 0.0..=1.0, 0.0..=1.0).show(ui);
                }
                out.set([lead, text, last]);
            });
        });
    });
    fixture.root_value(PointPickerLeast::Grab).room(Vec2::new(width, 400.0)).settle();
    seen.get()
}

/// A leaf that fills the width narrows in a row sized from its content, and nothing else in such a row moves: leaves
/// that do not fill narrow there as they do in a row as wide as its room, and keep their places beside a filling leaf
/// while the row has room for all of them.
#[trial]
fn leaves_that_do_not_fill_keep_their_places_in_a_row_sized_from_its_content() {
    let same = |a: [Rect; 3], b: [Rect; 3]| a.iter().zip(&b).all(|(a, b)| (a.min - b.min).length() <= SLACK && (a.max - b.max).length() <= SLACK);
    let whole = field_between_buttons(ROOM.x, false, false);
    let mut narrowed = false;
    for width in (160..=480).step_by(40) {
        let width = width as f32;
        let (content, filled) = (field_between_buttons(width, false, false), field_between_buttons(width, true, false));
        assert!(same(content, filled), "in {width} the row sized from its content gives {content:?}, the filling row {filled:?}");
        narrowed |= !same(content, whole);
    }
    assert!(narrowed, "the widths include rooms the leaves narrow in");
    let beside = field_between_buttons(ROOM.x, false, true);
    let widths = |rects: [Rect; 3]| rects.map(|rect| (rect.left(), rect.width()));
    for ((left, width), (whole_left, whole_width)) in widths(beside).into_iter().zip(widths(whole)) {
        let kept = (left - whole_left).abs() <= SLACK && (width - whole_width).abs() <= SLACK;
        assert!(kept, "a filling leaf that fits moved its neighbours: {beside:?} from {whole:?}");
    }
}

/// The rects of a segmented strip that fills the width and of the button after it, when `button` is set, in a row of a
/// `ROOM` wide room, the row as wide as its room or as its content.
fn filling_strip(fill: bool, button: bool) -> [Rect; 2] {
    let seen = Rc::new(Cell::new([Rect::NOTHING; 2]));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        let row = if fill { Row::new().fill_width() } else { Row::new() };
        row.show(ui, |ui, _| {
            let entries = [Entry::new(0_u8, "Foreground"), Entry::new(1, "Background"), Entry::new(2, "Stroke")];
            let strip = Segmented::new("Paint", Bind::given(0), &entries).sizing(Sizing::FillWidth).show(ui).response.rect;
            let after = if button { Button::new("Apply").show(ui).rect } else { Rect::NOTHING };
            out.set([strip, after]);
        });
    });
    fixture.room(ROOM).settle();
    seen.get()
}

/// A strip that fills takes the room it is offered and asks for squares in none. In a row sized from its content it
/// takes the room as in a row that fills, less what the control after it needs: it never closes up to its squares.
#[trial]
fn a_filling_strip_takes_the_room_of_a_row_sized_from_its_content() {
    let [alone, _] = filling_strip(false, false);
    let [filled, _] = filling_strip(true, false);
    assert!((alone.width() - filled.width()).abs() <= SLACK, "alone the strip is {} wide, in a filling row {}", alone.width(), filled.width());
    let (beside, filled) = (filling_strip(false, true), filling_strip(true, true));
    for (at, (rect, filled)) in beside.into_iter().zip(filled).enumerate() {
        assert!((rect.width() - filled.width()).abs() <= SLACK, "child {at} is {} wide, in a filling row {}", rect.width(), filled.width());
    }
}

/// The rects `children` returns for the buttons it shows in a row sized from its content, in a room `width` wide.
fn buttons_in_row<const N: usize>(width: f32, children: fn(&mut egui::Ui) -> [Rect; N]) -> [Rect; N] {
    let seen = Rc::new(Cell::new([Rect::NOTHING; N]));
    let out = Rc::clone(&seen);
    let mut fixture = Fixture::new(move |ui| {
        Row::new().show(ui, |ui, _| out.set(children(ui)));
    });
    fixture.room(Vec2::new(width, ROOM.y)).settle();
    seen.get()
}

/// A field in a row sized from its content narrows, and wraps what it holds, to leave the control after it its room.
#[trial]
fn a_field_in_a_content_sized_row_leaves_the_control_after_it_its_room() {
    let children = |ui: &mut egui::Ui| {
        let choices = Cell::new([Rect::NOTHING; 2]);
        Field::new("Size").layout(FieldLayout::Above).show(ui, |ui, _| {
            Row::new().wrap(true).show(ui, |ui, _| {
                choices.set(["First choice", "Second choice"].map(|label| Button::new(label).show(ui).rect));
            });
        });
        let [first, second] = choices.get();
        [first, second, Button::new("Apply").show(ui).rect]
    };
    let [first, second, _] = buttons_in_row(ROOM.x, children);
    assert!(second.left() >= first.right(), "the field's buttons share a line in a wide room: {first:?} {second:?}");
    // A room that the field fills with its buttons on one line.
    let width = second.right() + 1.0;
    let [first, second, apply] = buttons_in_row(width, children);
    assert!(apply.is_positive() && apply.right() <= width + SLACK, "the control after the field ends at {} past the room {width}", apply.right());
    for button in [first, second] {
        assert!(button.is_positive() && button.right() <= apply.left() + SLACK, "{button:?} runs into {apply:?}");
    }
}

/// A field in a row sized from its content asks for all its content needs, also where the controls before it leave it
/// less: they narrow, and the content ends inside the room.
#[trial]
fn a_field_at_the_end_of_a_content_sized_row_narrows_the_controls_before_it() {
    let children = |ui: &mut egui::Ui| {
        let long = Button::new("A button with a long label").show(ui).rect;
        let ok = Cell::new(Rect::NOTHING);
        Field::new("Go").layout(FieldLayout::Above).show(ui, |ui, _| ok.set(Button::new("OK").show(ui).rect));
        [long, ok.get()]
    };
    let [wide, natural] = buttons_in_row(ROOM.x, children);
    let width = natural.left() + natural.width() / 4.0;
    let [long, ok] = buttons_in_row(width, children);
    assert!(ok.is_positive() && ok.right() <= width + SLACK, "the field's button ends at {} past the room {width}", ok.right());
    assert!(long.width() < wide.width() - SLACK, "the button before the field kept its width {}", long.width());
}
