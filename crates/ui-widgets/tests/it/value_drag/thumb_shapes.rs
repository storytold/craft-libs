//! A slider's thumb shapes on a vertical track: a tab is a small flat cap lying across the track, a fader's cap stands
//! taller along it, whatever the theme's knob shape.

use craft_behavior::{Axis, MotionMode};
use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::testing::{Fixture, trial};
use craft_ui::value_drag::{Slider, SliderThumb};
use egui::{Id, Pos2, Rect};
use std::cell::Cell;
use std::rc::Rc;

const TRACK: Rect = Rect { min: Pos2::new(20.0, 20.0), max: Pos2::new(60.0, 220.0) };

/// The sensed bounds of the thumb of a vertical slider with `thumb`.
fn thumb(thumb: SliderThumb) -> Rect {
    let id = Rc::new(Cell::new(Id::NULL));
    let seen = Rc::clone(&id);
    let mut fixture = Fixture::new(move |ui| {
        let mut value = 0.0;
        let slider = Slider::new(Bind::bound(&mut value), -24.0..=24.0).axis(Axis::Y).thumb(thumb).label("Band");
        seen.set(slider.show_at(ui, TRACK).response.id);
    });
    fixture.motion(MotionMode::Off).settle();
    fixture.settle().idle(1);
    fixture.part_rect(id.get(), Slider::THUMB).expect("the thumb's sensed bounds")
}

#[trial]
fn a_tab_thumb_lies_flat_across_a_vertical_track_and_a_cap_stands_taller() {
    let (tab, cap) = (thumb(SliderThumb::Tab), thumb(SliderThumb::Cap));
    assert!(tab.width() > tab.height(), "a tab lies across the track: {tab:?}");
    assert!(cap.height() > tab.height(), "a fader's cap is longer along the track than a tab: cap {cap:?}, tab {tab:?}");
}
