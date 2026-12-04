//! `Swatch`: the focus ring of a shaped well follows its outline, a swatch with a drag payload drags it, and a ring
//! well's edges stay as they are on a hairline swatch.

use std::cell::Cell;
use std::rc::Rc;

use craft_theme::Srgba;
use craft_ui::choice::{RadioGroup, Swatch, SwatchShape};
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::layout_components::Row;
use craft_ui::runtime::drag;
use craft_ui::testing::{Fixture, trial};
use egui::epaint::ColorMode;
use egui::{Color32, Key, Modifiers, Rect, Shape, vec2};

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

/// The width and colour of each line painted inside `rect`, in paint order.
fn lines_in(shapes: Vec<Shape>, rect: Rect) -> Vec<(f32, Color32)> {
    let inside = rect.expand(0.5);
    flat(shapes)
        .into_iter()
        .filter_map(|shape| match shape {
            Shape::Rect(r) if r.stroke.width > 0.0 && inside.contains_rect(r.rect) => Some((r.stroke.width, r.stroke.color)),
            Shape::Path(path) if path.stroke.width > 0.0 && path.points.iter().all(|p| inside.contains(*p)) => match path.stroke.color {
                ColorMode::Solid(color) => Some((path.stroke.width, color)),
                ColorMode::UV(_) => None,
            },
            _ => None,
        })
        .collect()
}

/// A ring well (`stroke`) that is also a hairline swatch paints the same lines as a plain ring well: the hairline is the
/// outline of a filled well, and the ring's edges keep the control edge.
#[trial]
fn a_hairline_ring_well_keeps_the_ring_edges() {
    let color = Srgba::rgb(0.2, 0.4, 0.8);
    let mut fixture = Fixture::new(move |ui| {
        Row::new().show(ui, |ui, _| {
            Swatch::new("Well", color).show(ui);
            Swatch::new("Hairline well", color).hairline().show(ui);
            Swatch::new("Ring", color).stroke().show(ui);
            Swatch::new("Hairline ring", color).stroke().hairline().show(ui);
        });
    });
    fixture.room(vec2(300.0, 100.0));
    fixture.pixels_per_point(2.0).settle();
    let shapes = fixture.frame_shapes();
    let lines = |label: &str| lines_in(shapes.clone(), fixture.by_label(label).expect("every swatch is shown").rect);
    assert_ne!(lines("Hairline well"), lines("Well"), "the theme tells a filled well's hairline outline from its thin one");
    assert!(!lines("Ring").is_empty(), "a ring well paints its lines");
    assert_eq!(lines("Hairline ring"), lines("Ring"), "a hairline ring well paints the lines of a plain ring well");
}
