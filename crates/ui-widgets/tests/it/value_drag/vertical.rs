//! A vertical slider: its track starts at the bottom, and the reading direction does not mirror it.

use craft_behavior::{Axis, MotionMode};
use craft_i18n::Direction;
use craft_ui::contract::{Bind, Props as _, Show as _};
use craft_ui::testing::{Fixture, pointer, trial};
use craft_ui::value_drag::Slider;
use egui::{Pos2, Rect, Vec2};
use std::cell::Cell;
use std::rc::Rc;

const TALL: Rect = Rect { min: Pos2::new(20.0, 20.0), max: Pos2::new(50.0, 220.0) };

/// The values a press near the top of a vertical slider and a drag down give, frame by frame, and the value a click
/// near its bottom sets, in `direction`.
fn dragged_down(direction: Direction) -> (Vec<f64>, f64) {
    let value = Rc::new(Cell::new(50.0));
    let shown = value.clone();
    let mut fixture = Fixture::new(move |ui| {
        let mut current = shown.get();
        Slider::new(Bind::bound(&mut current), 0.0..=100.0).axis(Axis::Y).label("Size weight").show_at(ui, TALL);
        shown.set(current);
    });
    fixture.motion(MotionMode::Off).direction(direction).settle();
    let top = Pos2::new(TALL.center().x, TALL.top() + 12.0);
    fixture.frame(vec![pointer::moved(top)]);
    fixture.frame(vec![pointer::press(top)]);
    let mut seen = Vec::new();
    for step in 1..=4 {
        fixture.frame(vec![pointer::moved(top + Vec2::new(0.0, 30.0 * step as f32))]);
        seen.push(value.get());
    }
    fixture.frame(vec![pointer::release(top + Vec2::new(0.0, 120.0))]).settle();
    fixture.click_at(Pos2::new(TALL.center().x, TALL.bottom() - 12.0)).settle();
    (seen, value.get())
}

#[trial]
fn a_vertical_slider_rises_as_the_pointer_moves_up() {
    let (seen, bottom) = dragged_down(Direction::Ltr);
    assert!(seen[0] > 50.0, "a press near the top takes the value high: {seen:?}");
    assert!(seen.windows(2).all(|pair| pair[1] < pair[0]), "a drag down lowers the value at every move: {seen:?}");
    assert!(bottom < 20.0, "a click near the bottom sets a low value: {bottom}");
    assert_eq!(dragged_down(Direction::Rtl), (seen, bottom), "right to left does not mirror a vertical track");
}

#[trial]
fn a_vertical_slider_can_keep_fine_arrow_edits_between_pointer_stops() {
    use craft_host::target::Os;
    use egui::{Key, Modifiers};
    for os in [Os::Mac, Os::Linux, Os::Windows] {
        let value = Rc::new(Cell::new(0.5));
        let shown = value.clone();
        let mut fixture = Fixture::new(move |ui| {
            let mut current = shown.get();
            Slider::new(Bind::bound(&mut current), 0.0..=1.0)
                .axis(Axis::Y)
                .label("Gain")
                .pointer_model_step(0.01)
                .shift_fine_arrows(true)
                .show_at(ui, TALL);
            shown.set(current);
        });
        fixture.os(os).motion(MotionMode::Off).settle();
        let mut press = |key, modifier| {
            fixture.key(key, modifier).idle(2);
            value.get()
        };
        let start = press(Key::Tab, Modifiers::NONE);
        let fine = press(Key::ArrowUp, Modifiers::SHIFT);
        let normal = press(Key::ArrowUp, Modifiers::NONE);
        let large = press(Key::ArrowUp, Modifiers::COMMAND);
        assert!(fine > start && fine - start < normal - fine && normal - fine < large - normal, "{os:?}");
        assert!((press(Key::PageDown, Modifiers::NONE) - normal).abs() < 1e-9);
        assert!((press(Key::ArrowDown, Modifiers::NONE) - fine).abs() < 1e-9);
        assert!((press(Key::ArrowDown, Modifiers::ALT) - start).abs() < 1e-9);
        assert!(press(Key::Home, Modifiers::NONE) < start);
        assert!(press(Key::End, Modifiers::NONE) > large);
    }
}
