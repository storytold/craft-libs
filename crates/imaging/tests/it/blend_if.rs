//! PhotoCraft #23998: the black and the white slider of a Blend If bar move independently.

use std::cell::Cell;
use std::rc::Rc;

use craft_imaging::layer_style::BlendIfRange;
use craft_imaging::ui::layer_style::BlendIfBar;
use craft_ui::contract::{Bind, Role};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Pos2, Vec2};

/// A bar showing `start`, with the x of level 0 and of level 255 and the y of its handles.
struct Bar {
    range: Rc<Cell<BlendIfRange>>,
    fixture: Fixture,
    ends: (f32, f32),
    y: f32,
}

impl Bar {
    fn new(start: [u8; 4]) -> Bar {
        let range = Rc::new(Cell::new(BlendIfRange::FULL));
        let held = Rc::clone(&range);
        let mut fixture = Fixture::new(move |ui| {
            let mut value = held.get();
            BlendIfBar::new("This Layer", Bind::bound(&mut value)).show(ui);
            held.set(value);
        });
        fixture.room(Vec2::new(400.0, 200.0)).idle(4);
        // At the full range each pair's halves coincide, so a handle's middle is its level's x.
        let thumbs = fixture.by_role(Role::SLIDER);
        let (first, last) = (thumbs.first().map(|t| t.center()), thumbs.last().map(|t| t.center()));
        let (first, last) = first.zip(last).unwrap_or_else(|| panic!("the bar's handles"));
        range.set(BlendIfRange(start));
        fixture.idle(4);
        Bar { range, fixture, ends: (first.x, last.x), y: first.y }
    }

    fn x(&self, level: u8) -> f32 {
        self.ends.0 + (self.ends.1 - self.ends.0) * f32::from(level) / 255.0
    }

    /// Drags from `side` points beside level `from` to the same place beside level `to`.
    fn drag(&mut self, from: u8, side: f32, to: u8) -> [u8; 4] {
        let start = Pos2::new(self.x(from) + side, self.y);
        let end = Pos2::new(self.x(to) + side, self.y);
        self.fixture.frame(vec![pointer::moved(start)]);
        self.fixture.frame(vec![pointer::press(start)]);
        for step in 1..=4 {
            self.fixture.frame(vec![pointer::moved(start.lerp(end, step as f32 / 4.0))]);
        }
        self.fixture.frame(vec![pointer::release(end)]);
        self.fixture.settle();
        self.range.get().0
    }
}

#[trial]
fn each_slider_of_a_blend_if_bar_passes_the_other() {
    let mut bar = Bar::new([0, 0, 133, 133]);
    let [low, high, white_low, white_high] = bar.drag(0, 0.0, 220);
    assert!(low > 133 && low == high, "the black slider stopped at the white one: {low}, {high}");
    assert_eq!([white_low, white_high], [133, 133], "the white slider moved with the black one");

    let [black, _, white, _] = bar.drag(133, 0.0, 250);
    assert!(white > black && black == low, "the white slider did not pass back: {black}, {white}");
}

#[trial]
fn a_press_on_stacked_sliders_takes_the_one_on_its_side_of_the_tip() {
    let mut bar = Bar::new([100, 100, 100, 100]);
    let [black, _, white, _] = bar.drag(100, -3.0, 180);
    assert!(black > 100 && white == 100, "a press left of the tip did not take the black slider: {black}, {white}");

    let mut bar = Bar::new([100, 100, 100, 100]);
    let [black, _, white, _] = bar.drag(100, 3.0, 30);
    assert!(white < 100 && black == 100, "a press right of the tip did not take the white slider: {black}, {white}");
}

#[trial]
fn a_press_where_two_split_halves_meet_takes_the_half_under_the_pointer() {
    // Black's high half is drawn right of level 120 and white's low half left of it.
    let mut bar = Bar::new([50, 120, 120, 200]);
    let [low, high, white_low, _] = bar.drag(120, 3.0, 160);
    assert!(high > 120 && low > 50 && white_low == 120, "not the black slider: {low}, {high}, {white_low}");

    let mut bar = Bar::new([50, 120, 120, 200]);
    let [_, high, white_low, white_high] = bar.drag(120, -3.0, 80);
    assert!(white_low < 120 && white_high < 200 && high == 120, "not the white slider: {high}, {white_low}, {white_high}");
}

#[trial]
fn a_press_on_the_visible_one_of_two_overlapping_halves_takes_that_half() {
    // Black's high half is drawn right of level 118 and white's low half left of level 120: they overlap, and each
    // has a part the other does not cover.
    let mut bar = Bar::new([50, 118, 120, 200]);
    let [low, high, white_low, white_high] = bar.drag(120, -5.0, 30);
    assert!(white_low < 120 && white_high < 200 && [low, high] == [50, 118], "not the white slider: {low}, {high}, {white_low}");

    let mut bar = Bar::new([50, 118, 120, 200]);
    let [low, high, white_low, white_high] = bar.drag(118, 5.0, 220);
    assert!(high > 118 && low > 50 && [white_low, white_high] == [120, 200], "not the black slider: {low}, {high}, {white_low}");
}

#[trial]
fn two_low_halves_at_one_level_are_drawn_on_their_own_sides() {
    // Black's low half stays left of level 100; white's moves to the free side.
    let mut bar = Bar::new([100, 150, 100, 200]);
    let [low, _, white_low, _] = bar.drag(100, -3.0, 30);
    assert!(low < 100 && white_low == 100, "not the black slider: {low}, {white_low}");

    let mut bar = Bar::new([100, 150, 100, 200]);
    let [low, _, white_low, _] = bar.drag(100, 3.0, 60);
    assert!(white_low < 100 && low == 100, "not the white slider: {low}, {white_low}");
}
