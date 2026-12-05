//! `Swatch`: the focus ring of a shaped well follows its outline, a swatch with a drag payload drags it, and a mixed
//! well shows the mark it is given.

use std::cell::Cell;
use std::rc::Rc;

use craft_behavior::Mixed;
use craft_theme::Srgba;
use craft_ui::choice::{RadioGroup, Swatch, SwatchShape};
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::layout_components::Row;
use craft_ui::primitives::MixedMark;
use craft_ui::runtime::drag;
use craft_ui::testing::{Fixture, trial};
use egui::{Key, Modifiers, Shape, vec2};

/// A swatch given a payload with `drag` starts a drag session carrying it once the pointer passes the slop, and a
/// click on it still reports `clicked`; a swatch given `None` starts no drag.
#[trial]
fn a_swatch_with_a_payload_drags_it_and_keeps_its_click() {
    let clicked = Rc::new(Cell::new(false));
    let seen = clicked.clone();
    let mut fixture = Fixture::new(move |ui| {
        Row::new().show(ui, |ui, _| {
            if Swatch::new("Dragged", Srgba::rgb(0.2, 0.4, 0.8)).drag(Some(7u8)).show(ui).clicked {
                seen.set(true);
            }
            Swatch::new("Still", Srgba::rgb(0.8, 0.4, 0.2)).drag(None::<u8>).show(ui);
        });
    });
    fixture.room(vec2(300.0, 100.0));
    fixture.settle();
    let dragged = fixture.by_label("Dragged").expect("the swatch with a payload").rect;
    let still = fixture.by_label("Still").expect("the swatch without one").rect;

    let held = Cell::new(None);
    fixture.drag_at_pausing(dragged.center(), vec2(0.0, 40.0), |fixture| held.set(drag::active::<u8>(fixture.ctx()).map(|payload| *payload)));
    assert_eq!(held.get(), Some(7), "the drag carries the swatch's payload");
    fixture.settle();

    let held = Cell::new(true);
    fixture.drag_at_pausing(still.center(), vec2(0.0, 40.0), |fixture| held.set(drag::active::<u8>(fixture.ctx()).is_some()));
    assert!(!held.get(), "a swatch given no payload starts no drag");
    fixture.settle();

    fixture.click_at(dragged.center());
    fixture.settle();
    assert!(clicked.get(), "a click on the swatch with a payload still reports clicked");
}

/// Every shape of the frame, groups opened.
fn flat(shapes: Vec<Shape>) -> Vec<Shape> {
    shapes.into_iter().flat_map(|shape| if let Shape::Vec(inner) = shape { flat(inner) } else { vec![shape] }).collect()
}

/// The question marks the frame draws with their centers inside `well`.
fn question_marks(shapes: &[Shape], well: egui::Rect) -> usize {
    shapes
        .iter()
        .filter(|shape| {
            matches!(shape, Shape::Text(text) if text.galley.text() == "?"
                && well.contains(egui::Rect::from_min_size(text.pos, text.galley.size()).center()))
        })
        .count()
}

/// A mixed swatch shows the dash unless `mixed_mark` asks for the question mark, which it draws inside its well; a
/// swatch with a color of its own shows no mark whichever mark it is given.
#[trial]
fn a_mixed_swatch_shows_the_mark_it_is_given() {
    let mut fixture = Fixture::new(|ui| {
        Row::new().show(ui, |ui, _| {
            Swatch::new("Dash", Mixed::<Srgba>::Mixed).show(ui);
            Swatch::new("Question", Mixed::<Srgba>::Mixed).mixed_mark(MixedMark::Question).show(ui);
            Swatch::new("Solid", Srgba::rgb(0.2, 0.4, 0.8)).mixed_mark(MixedMark::Question).show(ui);
        });
    });
    fixture.room(vec2(300.0, 100.0));
    fixture.settle();
    let shapes = flat(fixture.frame_shapes());
    let well = |label: &str| fixture.by_label(label).expect(label).rect;
    assert_eq!(question_marks(&shapes, well("Question")), 1, "the question mark is inside the mixed well that asks for it");
    assert_eq!(question_marks(&shapes, well("Dash")), 0, "a mixed well keeps the dash by default");
    assert_eq!(question_marks(&shapes, well("Solid")), 0, "a well with a colour shows no mark");
}

/// A focused round member swatch draws its ring as a circle round its well, a square one round its rect: the component's
/// declared focus shape (`Cx::focus_shape`) reaches the ring.
#[trial]
fn a_focused_round_swatch_has_a_round_ring() {
    for (shape, round) in [(SwatchShape::Round, true), (SwatchShape::Square, false)] {
        let mut fixture = Fixture::new(move |ui| {
            let _ = RadioGroup::new("Ranges", Bind::given(0u8)).show(ui, |ui, _| {
                Row::new().show(ui, |ui, _| {
                    for n in 0..3u8 {
                        Swatch::new(format!("Range {n}"), Srgba::rgb(0.2, 0.4, 0.8)).shape(shape).member(n).show(ui);
                    }
                });
            });
        });
        fixture.room(vec2(300.0, 100.0));
        fixture.settle();
        fixture.key(Key::Tab, Modifiers::NONE).settle();
        let well = fixture.by_label("Range 0").expect("the first swatch").rect;
        let rings = flat(fixture.frame_shapes())
            .into_iter()
            .filter(|shape| {
                matches!(shape, Shape::Circle(circle) if circle.stroke.width > 0.0 && circle.center.distance(well.center()) < 0.5 && circle.radius >= well.width() / 2.0)
            })
            .count();
        assert_eq!(rings > 0, round, "{shape:?}: a circle ring round the focused well");
    }
}

/// A dot is a small round well in a cell narrower than a round well's, and the ring of the picked dot stands round the
/// cell, clear of its dot, where a well's ring lies on the well's outline.
#[trial]
fn a_picked_dot_wears_its_ring_clear_of_the_dot() {
    let mut fixture = Fixture::new(|ui| {
        let _ = RadioGroup::new("Channel", Bind::given(0u8)).show(ui, |ui, _| {
            Row::new().show(ui, |ui, _| {
                Swatch::new("Dot", Srgba::rgb(0.9, 0.3, 0.3)).dot().member(0u8).show(ui);
                Swatch::new("Well", Srgba::rgb(0.2, 0.4, 0.8)).shape(SwatchShape::Round).member(1u8).show(ui);
            });
        });
    });
    fixture.room(vec2(300.0, 100.0));
    fixture.settle();
    let dot = fixture.by_label("Dot").expect("the dot").rect;
    let well = fixture.by_label("Well").expect("the well").rect;
    assert!(dot.width() < well.width(), "a dot's cell is smaller than a round well: {dot:?} against {well:?}");
    let centred = |rect: egui::Rect| rect.center().distance(dot.center()) < 0.5;
    let shapes = flat(fixture.frame_shapes());
    let filled = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(r) if centred(r.rect) && r.fill.a() > 0 => Some(r.rect.width()),
            _ => None,
        })
        .fold(f32::INFINITY, f32::min);
    let ring = shapes
        .iter()
        .filter_map(|shape| match shape {
            Shape::Rect(r) if centred(r.rect) && r.stroke.width > 0.0 => Some(r.rect.width() - r.stroke.width),
            _ => None,
        })
        .fold(0.0, f32::max);
    assert!(filled.is_finite(), "the dot is filled");
    assert!(ring > filled + 1.0, "the ring's inner edge ({ring}) stands clear of the dot ({filled})");
}
