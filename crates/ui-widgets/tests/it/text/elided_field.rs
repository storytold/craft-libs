//! A start-elided `TextField`: at rest its line is cut at the start so the end of its value stays, and the field
//! reports the cut with the whole value; in edit it shows the whole text.

use craft_behavior::PartKey;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::display::Elide;
use craft_ui::testing::text::{caret, widget_id};
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use craft_ui::text::TextField;
use egui::{Id, Key, Modifiers, Rect, Shape, Vec2, pos2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// A value far longer than the field.
const PATH: &str = "/Users/shared/Projects/Brick Wall/Exports/brick_wall_basecolor.png";
/// The last characters of [`PATH`], which a start cut keeps.
const TAIL: &str = "basecolor.png";

/// The field's value as painted in one frame, with where it lies: every text shape that ends with [`TAIL`].
fn value_lines(fixture: &mut Fixture) -> Vec<(String, Rect)> {
    fixture
        .frame_shapes()
        .into_iter()
        .filter_map(|shape| match shape {
            Shape::Text(text) if text.galley.job.text.ends_with(TAIL) => Some((text.galley.job.text.clone(), text.visual_bounding_rect())),
            _ => None,
        })
        .collect()
}

/// A start-elided field over `value`, far narrower than the value but wide enough for the ellipsis and [`TAIL`], at
/// rest, and its id.
fn elided(value: &Rc<RefCell<String>>) -> (Fixture, Id) {
    let shown = value.clone();
    let id = Rc::new(Cell::new(None::<Id>));
    let field = id.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut text = shown.borrow_mut();
        let edited = TextField::new("Output path", Bind::bound(&mut *text)).elide(Elide::Start).width_chars(16).show(ui);
        field.set(Some(edited.response.id));
    });
    fixture.room(Vec2::new(200.0, 80.0)).settle();
    let id = id.get().expect("the field is shown");
    (fixture, id)
}

#[trial]
fn a_start_elided_field_keeps_the_end_of_its_text_until_it_is_edited() {
    let value = Rc::new(RefCell::new(PATH.to_owned()));
    let (mut fixture, id) = elided(&value);

    let rest = value_lines(&mut fixture);
    assert!(!rest.is_empty(), "the field at rest paints the end of its value");
    assert!(rest.iter().all(|(line, _)| line != PATH && line.len() < PATH.len()), "the line at rest is cut: {rest:?}");
    assert!(fixture.texts().iter().any(|run| run.elided && run.text == PATH), "the cut line reports the whole value as its full text");
    let node = fixture.node_of(id).expect("the field has a node");
    assert_eq!(fixture.tree().value_of(node.node), Some(PATH), "the field's accessible value is the whole value");
    // Hovering the cut field shows the whole value as its tooltip (L-127). The cut line already reports the whole value
    // as its text, so a run is new by its text and whether it is cut together: the tooltip's whole line is not cut.
    let before: Vec<(String, bool)> = fixture.texts().iter().map(|run| (run.text.clone(), run.elided)).collect();
    fixture.frame(vec![moved(node.rect.center())]);
    fixture.advance(DELAY);
    fixture.settle();
    let shown: Vec<String> = fixture
        .texts()
        .iter()
        .map(|run| (run.text.clone(), run.elided))
        .filter(|run| !before.contains(run))
        .map(|(text, _)| text)
        .collect();
    assert!(shown.iter().any(|text| text == PATH), "the hovered cut field's tooltip holds the whole value: {shown:?}");
    fixture.frame(vec![moved(pos2(-50.0, -50.0))]);
    fixture.settle();

    fixture.key(Key::Tab, Modifiers::NONE).settle();
    let editing = value_lines(&mut fixture);
    assert!(editing.iter().any(|(line, _)| line == PATH), "the field in edit shows the whole value: {editing:?}");
    assert!(fixture.texts().iter().all(|run| !run.elided || run.text != PATH), "the line in edit is not cut");
    assert_eq!(*value.borrow(), PATH, "focusing the field changes nothing");

    // A click on the end of the cut line puts the caret there in the whole value.
    let (mut fixture, id) = elided(&value);
    let line = value_lines(&mut fixture).first().map(|(_, rect)| *rect).expect("the cut line is painted");
    fixture.click_at(pos2(line.right() - 1.0, line.center().y)).settle();
    let at = caret(fixture.ctx(), widget_id(id, PartKey::new("text"))).expect("the click places a caret");
    assert!(at > PATH.chars().count() - TAIL.chars().count(), "the caret lies in the end of the value, at {at}");
    assert_eq!(*value.borrow(), PATH, "a click changes nothing");
}
