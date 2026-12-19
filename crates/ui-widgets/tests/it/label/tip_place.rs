//! Where a tooltip stands by its `TooltipAt`, how it leaves by the app's `TipExit`, and how its card looks by `TipLook`.

use craft_behavior::MotionMode;
use craft_i18n::Direction;
use craft_theme::TextSize;
use craft_ui::buttons::Button;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{Props as _, Role, Show as _, TipExit, TipLook, TooltipAt, TooltipSpec};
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
fn a_card_that_barely_fits_above_its_control_never_opens_below_it() {
    for pixels_per_point in [1.0, 1.25, 1.5, 2.0] {
        for quarters in 0..80_u8 {
            let at = Pos2::new(MIDDLE.x, 30.0 + f32::from(quarters) / 4.0);
            let button = Rect::from_center_size(at, BUTTON);
            let mut fixture = Fixture::new(move |ui| {
                let _ = Button::new("R").tooltip(TooltipSpec::new(TIP).at(TooltipAt::AboveEnd)).show_at(ui, button);
            });
            fixture.window(WINDOW).pixels_per_point(pixels_per_point).root_value(TipLook::Card).settle();
            fixture.frame(vec![moved(at)]).advance(DELAY).settle();
            let tips = fixture.by_role(Role::TOOLTIP);
            let [tip] = &tips[..] else { panic!("one tooltip shows, not {}", tips.len()) };
            let (rect, scale) = (tip.rect, pixels_per_point);
            assert!(rect.bottom() <= button.top() || rect.right() <= button.left(), "above or before the button at {scale}: {rect:?} {button:?}");
        }
    }
}

#[trial]
fn a_card_above_a_control_keeps_its_gap_at_every_display_scale() {
    const GAP: f32 = 4.0;
    // As large as an icon: the gap is measured from there, not from the air a larger button has around it
    const ICON: Vec2 = Vec2::new(20.0, 20.0);
    for pixels_per_point in [1.0, 1.25, 1.5, 2.0] {
        for pixels_down in [0.0, 0.5] {
            let at = MIDDLE + Vec2::new(0.0, pixels_down / pixels_per_point);
            let button = Rect::from_center_size(at, ICON);
            let mut fixture = Fixture::new(move |ui| {
                let _ = Button::new("R").tooltip(TooltipSpec::new(TIP).at(TooltipAt::AboveEnd)).show_at(ui, button);
            });
            fixture.window(WINDOW).pixels_per_point(pixels_per_point).root_value(TipLook::Card).settle();
            fixture.frame(vec![moved(at)]).advance(DELAY).settle();
            let tips = fixture.by_role(Role::TOOLTIP);
            let [tip] = &tips[..] else { panic!("one tooltip shows, not {}", tips.len()) };
            // A layer is drawn from the pixel its top rounds to, and its card to the pixel its bottom rounds to
            let top = (tip.rect.top() * pixels_per_point).round();
            let bottom = (top + tip.rect.height() * pixels_per_point).round();
            let gap = button.top() * pixels_per_point - bottom;
            assert!(gap >= GAP * pixels_per_point - 0.51, "{gap} pixels at {pixels_per_point}, {pixels_down} down");
        }
    }
}

#[trial]
fn a_tooltip_without_the_room_before_stands_clear_after_its_control() {
    for direction in [Direction::Ltr, Direction::Rtl] {
        let x = if direction == Direction::Ltr { BUTTON.x } else { WINDOW.x - BUTTON.x };
        let (tip, button) = placed(Pos2::new(x, MIDDLE.y), TooltipAt::Before, direction);
        assert!(!tip.intersects(button), "clear of the button: {tip:?} {button:?}");
    }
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

/// The shown tooltip's card, the size of its painted text, and how far the widest shadow reaches past the card.
fn card(look: TipLook, size: TextSize) -> (Rect, Vec2, f32) {
    let (mut fixture, _) = rested(MIDDLE, TooltipAt::Control, Direction::Ltr, TipExit::Fade);
    fixture.root_value(look).text_size(size).settle();
    let tips = fixture.by_role(Role::TOOLTIP);
    let [tip] = &tips[..] else { panic!("one tooltip shows, not {}", tips.len()) };
    let tip = tip.rect;

    let (mut text, mut shadow) = (Vec2::ZERO, 0.0_f32);
    for shape in fixture.frame_shapes() {
        match shape {
            egui::Shape::Text(shape) if shape.galley.text() == TIP => text = shape.galley.size(),
            egui::Shape::Rect(shape) if shape.blur_width > 0.0 && shape.rect.intersects(tip) => {
                shadow = shadow.max(shape.visual_bounding_rect().bottom() - tip.bottom());
            }
            _ => {}
        }
    }
    (tip, text, shadow)
}

#[trial]
fn the_card_look_has_larger_text_more_air_and_a_shadow() {
    let (plain, plain_text, _) = card(TipLook::Control, TextSize::Small);
    let (card, text, shadow) = card(TipLook::Card, TextSize::Small);

    assert!(text.y > plain_text.y && text.x > plain_text.x, "larger text: {text:?} {plain_text:?}");
    assert!(card.height() > plain.height() && card.height() > text.y, "a taller card: {card:?} {plain:?}");
    assert!(card.width() > text.x, "the text stays inside: {card:?} {text:?}");
    assert!(shadow > 0.0, "a shadow past the card");
}

#[trial]
fn the_card_looks_text_follows_the_text_size_setting() {
    let [small, large] = [TextSize::Small, TextSize::Large].map(|size| card(TipLook::Card, size).1);
    assert!(large.y > small.y && large.x > small.x, "larger with the setting: {large:?} {small:?}");
}

/// The tooltip `text` in the card look, shown by a button at `at` in `window`, and the button's rect.
fn card_at(window: Vec2, at: Pos2, text: &'static str) -> (Rect, Rect) {
    let button = Rect::from_center_size(at, BUTTON);
    let mut fixture = Fixture::new(move |ui| {
        let _ = Button::new("R").tooltip(text).show_at(ui, button);
    });
    fixture.window(window).root_value(TipLook::Card).settle();
    fixture.frame(vec![moved(at)]).advance(DELAY).settle();
    let tips = fixture.by_role(Role::TOOLTIP);
    let [tip] = &tips[..] else { panic!("one tooltip shows, not {}", tips.len()) };
    (tip.rect, button)
}

#[trial]
fn the_card_look_keeps_a_gap_on_whichever_side_it_opens() {
    let (tip, button) = card_at(WINDOW, MIDDLE, TIP);
    assert!(tip.top() > button.bottom(), "clear of the button above it: {tip:?} {button:?}");
    let (tip, button) = card_at(WINDOW, Pos2::new(MIDDLE.x, WINDOW.y - BUTTON.y), TIP);
    assert!(tip.bottom() < button.top(), "and of the button below it where it opens above: {tip:?} {button:?}");
}

#[trial]
fn a_long_card_wraps_before_it_spans_a_wide_window() {
    const LONG: &str = "A tooltip that explains a setting in a few sentences. It says what the setting does, when it helps, and \
                        what else changes with it, so its text would run on in one long line across a wide window.";
    let wide = |width| card_at(Vec2::new(width, WINDOW.y), MIDDLE, LONG).0.width();
    assert!((wide(3000.0) - wide(6000.0)).abs() < 1.0, "a wider window makes it no wider");
}
