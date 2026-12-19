//! Where a tooltip stands by its `TooltipAt`, and how it leaves by the app's `TipExit`.

use craft_behavior::MotionMode;
use craft_i18n::Direction;
use craft_ui::buttons::Button;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Props as _, Role, Show as _, TipExit, TooltipAt, TooltipSpec};
use craft_ui::testing::pointer::moved;
use craft_ui::testing::{Fixture, trial};
use egui::{Pos2, Rect, Vec2};

const WINDOW: Vec2 = Vec2::new(600.0, 400.0);
const BUTTON: Vec2 = Vec2::new(24.0, 24.0);
const TIP: &str = "Restore defaults";
const MIDDLE: Pos2 = Pos2::new(300.0, 200.0);

/// A button at `at` whose tooltip stands by `place`, with the pointer resting on it until the tooltip shows.
fn rested(at: Pos2, place: TooltipAt, direction: Direction, exit: TipExit) -> (Fixture, Rect) {
    let rect = Rect::from_center_size(at, BUTTON);
    let mut fixture = Fixture::new(move |ui| {
        let _ = Button::new("R").tooltip(TooltipSpec::new(TIP).at(place)).show_at(ui, rect);
    });
    fixture.window(WINDOW).direction(direction).root_value(exit).settle();
    fixture.frame(vec![moved(at)]).advance(DELAY).settle();
    (fixture, rect)
}

/// The shown tooltip's rect and its button's.
fn placed(at: Pos2, place: TooltipAt, direction: Direction) -> (Rect, Rect) {
    let (fixture, button) = rested(at, place, direction, TipExit::Fade);
    let tips = fixture.by_role(Role::TOOLTIP);
    let [tip] = &tips[..] else { panic!("one tooltip shows, not {}", tips.len()) };
    (tip.rect, button)
}

fn assert_before(tip: Rect, button: Rect) {
    assert!(tip.right() <= button.left(), "before the button: {tip:?} {button:?}");
    assert!((tip.center().y - button.center().y).abs() < 1.0, "on its line: {tip:?} {button:?}");
}

#[trial]
fn a_tooltip_stands_where_its_place_says() {
    let (tip, button) = placed(MIDDLE, TooltipAt::Control, Direction::Ltr);
    assert!(tip.top() >= button.bottom(), "by default below: {tip:?} {button:?}");

    let (tip, button) = placed(MIDDLE, TooltipAt::AboveEnd, Direction::Ltr);
    assert!(tip.bottom() <= button.top(), "above: {tip:?} {button:?}");
    assert!((0.0..3.0).contains(&(button.right() - tip.right())) && tip.left() < button.left(), "growing back from its end: {tip:?} {button:?}");

    let (tip, button) = placed(MIDDLE, TooltipAt::Before, Direction::Ltr);
    assert_before(tip, button);
}

#[trial]
fn a_tooltip_without_the_room_above_stands_before_its_control() {
    let (tip, button) = placed(Pos2::new(MIDDLE.x, BUTTON.y), TooltipAt::AboveEnd, Direction::Ltr);
    assert_before(tip, button);
}

#[trial]
fn a_tooltip_above_a_control_on_half_a_pixel_keeps_its_whole_gap() {
    const PIXELS_PER_POINT: f32 = 2.0;
    let gap = |pixels_down: f32| {
        let at = MIDDLE + Vec2::new(0.0, pixels_down / PIXELS_PER_POINT);
        let button = Rect::from_center_size(at, BUTTON);
        let mut fixture = Fixture::new(move |ui| {
            let _ = Button::new("R").tooltip(TooltipSpec::new(TIP).at(TooltipAt::AboveEnd)).show_at(ui, button);
        });
        fixture.window(WINDOW).pixels_per_point(PIXELS_PER_POINT).settle();
        fixture.frame(vec![moved(at)]).advance(DELAY).settle();
        let tips = fixture.by_role(Role::TOOLTIP);
        let [tip] = &tips[..] else { panic!("one tooltip shows, not {}", tips.len()) };
        let bottom = (tip.rect.bottom() * PIXELS_PER_POINT).round();
        button.top() * PIXELS_PER_POINT - bottom
    };
    assert!(gap(0.5) >= gap(0.0), "no closer on half a pixel: {} {}", gap(0.5), gap(0.0));
}

#[trial]
fn the_places_mirror_right_to_left() {
    let (tip, button) = placed(MIDDLE, TooltipAt::AboveEnd, Direction::Rtl);
    assert!((0.0..3.0).contains(&(tip.left() - button.left())) && tip.right() > button.right(), "growing back from its end: {tip:?} {button:?}");

    let (tip, button) = placed(MIDDLE, TooltipAt::Before, Direction::Rtl);
    assert!(tip.left() >= button.right(), "before the button: {tip:?} {button:?}");
}

/// Whether the tooltip's text still paints in the frame in which the pointer left its button, and whether it shows
/// again on the next rest.
fn paints_after_leaving(exit: TipExit) -> [bool; 2] {
    let paints = |shapes: Vec<egui::Shape>| shapes.iter().any(|shape| matches!(shape, egui::Shape::Text(text) if text.galley.text() == TIP));
    let (mut fixture, button) = rested(MIDDLE, TooltipAt::Control, Direction::Ltr, exit);
    fixture.motion(MotionMode::Full).settle();
    assert!(paints(fixture.frame_shapes()), "the tooltip shows under a resting pointer");

    let leaving = paints(fixture.frame_shapes_with(vec![moved(Pos2::new(5.0, 5.0))]));
    fixture.settle();
    fixture.frame(vec![moved(button.center())]).advance(DELAY).settle();
    [leaving, paints(fixture.frame_shapes())]
}

#[trial]
fn a_tooltip_that_leaves_at_once_paints_nothing_once_the_pointer_left() {
    assert_eq!(paints_after_leaving(TipExit::Fade), [true, true], "by default it fades out");
    assert_eq!(paints_after_leaving(TipExit::AtOnce), [false, true], "at once, it is gone in the frame of the leave");
}
