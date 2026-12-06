//! A slider's fill from an origin: it spans the origin to the thumb on either side of it.

use super::FIELD;
use craft_behavior::MotionMode;
use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::testing::{Fixture, trial};
use craft_ui::value_drag::{Slider, SliderFill};
use egui::Rect;
use std::cell::Cell;
use std::rc::Rc;

const ORIGIN: f64 = 50.0;

/// The filled rects a slider at `value` with `fill` paints inside `FIELD`, and its thumb's centre x.
fn painted(fill: SliderFill, value: f64) -> (Vec<Rect>, f32) {
    let id = Rc::new(Cell::new(None));
    let seen = id.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut shown = value;
        let out = Slider::new(Bind::bound(&mut shown), 0.0..=100.0).fill(fill).label("Exposure").show_at(ui, FIELD);
        seen.set(Some(out.response.id));
    });
    fixture.motion(MotionMode::Off).settle();
    let rects = fixture
        .frame_shapes()
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::Rect(rect) if rect.fill.a() > 0 && FIELD.expand(8.0).contains_rect(rect.rect) => Some(rect.rect),
            _ => None,
        })
        .collect();
    let thumb = fixture.part_rect(id.get().expect("the slider showed"), Slider::THUMB).expect("the thumb");
    (rects, thumb.center().x)
}

/// The fill a slider at `value` paints with `fill`: the rect on the groove's centre line that an unfilled slider at
/// the same value does not paint, with any width; and the thumb's centre x.
fn fill_of(fill: SliderFill, value: f64) -> (Option<Rect>, f32) {
    let (with, thumb) = painted(fill, value);
    let (without, _) = painted(SliderFill::None, value);
    let filled = with
        .into_iter()
        .filter(|rect| !without.contains(rect))
        .filter(|rect| (rect.center().y - FIELD.center().y).abs() < 0.5)
        .find(|rect| rect.width() > 0.5);
    (filled, thumb)
}

#[trial]
fn a_fill_from_an_origin_spans_origin_to_thumb_on_either_side() {
    let origin_x = painted(SliderFill::None, ORIGIN).1;
    for value in [20.0, 80.0] {
        let (filled, thumb_x) = fill_of(SliderFill::From(ORIGIN), value);
        let filled = filled.unwrap_or_else(|| panic!("a value of {value} off the origin is filled"));
        let (low, high) = (origin_x.min(thumb_x), origin_x.max(thumb_x));
        assert!(filled.left() >= low - 1.0 && filled.right() <= high + 1.0, "the fill at {value} lies between origin and thumb: {filled:?}");
        assert!(filled.width() >= high - low - 1.0, "the fill at {value} spans origin to thumb: {filled:?}, {low}..{high}");
    }
    assert!(fill_of(SliderFill::From(ORIGIN), ORIGIN).0.is_none(), "a value at the origin fills nothing");

    let start_x = painted(SliderFill::None, 0.0).1;
    let (filled, thumb_x) = fill_of(SliderFill::Start, 80.0);
    let filled = filled.expect("a start fill");
    assert!(filled.left() <= start_x + 1.0, "a start fill begins at the track's start: {filled:?} from {start_x}");
    assert!((filled.right() - thumb_x).abs() <= 1.0, "a start fill ends at the thumb: {filled:?} at {thumb_x}");
}
