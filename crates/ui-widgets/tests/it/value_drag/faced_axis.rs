//! A slider, range slider or thumb row with a track face keeps its axis left to right under a right-to-left
//! interface, as the face's colours do; one without a face mirrors.

use craft_behavior::Mixed;
use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::display::Progress;
use craft_ui::runtime::env::Direction;
use craft_ui::testing::{Fixture, trial};
use craft_ui::value_drag::{RangeSlider, Slider, Thumb, ThumbRow, TrackFace};
use egui::{Id, Pos2, Rect};
use std::cell::Cell;
use std::rc::Rc;

/// The slider's rect, wide enough that the thumb's two ends of travel lie apart.
const TRACK: Rect = Rect { min: Pos2::new(20.0, 20.0), max: Pos2::new(220.0, 44.0) };

/// A face for the groove.
fn face() -> TrackFace<'static> {
    TrackFace::new(Progress::new(1.0).label("Face"))
}

/// A slider at its least value, a range slider and a thumb row, with a face on each when `faced`, under a
/// right-to-left interface, and the slider's id.
fn shown(faced: bool) -> (Fixture, Id) {
    let id = Rc::new(Cell::new(Id::NULL));
    let seen = Rc::clone(&id);
    let mut fixture = Fixture::new(move |ui| {
        let slider = Slider::new(Bind::given(0.0), 0.0..=100.0).label("Slider");
        let slider = if faced { slider.track_face(face()) } else { slider };
        seen.set(slider.show_at(ui, TRACK).response.id);
        let range = RangeSlider::new(Bind::given((Mixed::Same(10.0), Mixed::Same(90.0))), 0.0..=100.0).label("Range");
        let range = if faced { range.track_face(face()) } else { range };
        range.show(ui);
        let row = ThumbRow::new(Bind::given(Mixed::each([10.0, 90.0])), 0.0..=100.0).thumbs([Thumb::new("Low"), Thumb::new("High")]).label("Row");
        let row = if faced { row.track_face(face()) } else { row };
        row.show(ui);
    });
    fixture.direction(Direction::Rtl).settle();
    (fixture, id.get())
}

/// Under right-to-left a faced slider's least value sits at the left, where its face starts, and the platform reads
/// each faced control's axis as left to right. Without a face the least value sits at the right and nothing is read
/// as left to right.
#[trial]
fn a_faced_slider_keeps_its_axis_under_right_to_left_and_a_plain_one_mirrors() {
    for faced in [true, false] {
        let (fixture, id) = shown(faced);
        let thumb = fixture.part_rect(id, Slider::THUMB).expect("the slider's thumb");
        let at_left = thumb.center().x < TRACK.center().x;
        assert_eq!(at_left, faced, "faced: {faced}: the least value's thumb {thumb:?} in {TRACK:?}");
        for label in ["Slider", "Range", "Row"] {
            let node = fixture.by_label(label).unwrap_or_else(|| panic!("the {label} node")).node;
            assert_eq!(fixture.tree().in_ltr_axis(node), faced, "faced: {faced}: {label} reads left to right");
        }
    }
}
