//! A tooltip the pointer opened stands clear of the pointer's picture (`PointerExtent`), whose hot spot is on the
//! control and whose body reaches past it.

use super::kit::PlainStyle;
use crate::menu::above_palettes::Floating;
use craft_host::target::{Backend, Caps, Os, ShellInfo};
use craft_i18n::Direction;
use craft_ui::buttons::Button;
use craft_ui::contract::tooltip::{DELAY, TipStyle};
use craft_ui::contract::{Common, Component, Cx, MeasureCx, PaintUi, Props as _, Role, Show as _, ShowContainer as _, TooltipAt, TooltipSpec};
use craft_ui::runtime::InstallSpec;
use craft_ui::runtime::cursor::PointerExtent;
use craft_ui::runtime::env::Scale;
use craft_ui::style::StyleCx;
use craft_ui::testing::layout::allocate;
use craft_ui::testing::pointer::moved;
use craft_ui::testing::windows::FakeSystem;
use craft_ui::testing::{Fixture, trial};
use craft_ui_test_kit::windows::Windows;
use egui::emath::TSTransform;
use egui::{Key, LayerId, Modifiers, Pos2, Rect, Response, Shape, UiBuilder, Vec2, ViewportInfo};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

const WINDOW: Vec2 = Vec2::new(600.0, 400.0);
const BUTTON: Vec2 = Vec2::new(24.0, 24.0);
const TIP: &str = "Symbols and their instances";
const MIDDLE: Pos2 = Pos2::new(300.0, 200.0);
/// A pointer larger than the standard one, its hot spot at its top left.
const LARGE: Vec2 = Vec2::new(40.0, 48.0);

fn button_at(center: Pos2) -> Rect {
    Rect::from_center_size(center, BUTTON)
}

/// A button at `button` whose tooltip shows by `at`, in a window whose pointer is `LARGE`.
fn fixture(button: Rect, at: TooltipAt) -> Fixture {
    let mut fixture = Fixture::new(move |ui| {
        let _ = Button::new("S").tooltip(TooltipSpec::new(TIP).at(at)).show_at(ui, button);
    });
    let extent = PointerExtent::new(LARGE, Vec2::ZERO).expect("a pointer with a size");
    fixture.window(WINDOW).root_value(extent);
    fixture
}

fn tip(fixture: &Fixture) -> Rect {
    let tips = fixture.by_role(Role::TOOLTIP);
    let [tip] = &tips[..] else { panic!("one tooltip shows, not {}", tips.len()) };
    tip.rect
}

/// The tooltip once the pointer rested at `at` for the delay.
fn rest(fixture: &mut Fixture, at: Pos2) -> Rect {
    fixture.settle();
    fixture.frame(vec![moved(at)]).advance(DELAY).settle();
    tip(fixture)
}

/// Whether the pointer's picture of `size` with its hot spot at `at` covers part of `tip`.
fn covered(tip: Rect, at: Pos2, size: Vec2) -> bool {
    // Half a point is the pixel a card's place rounds to.
    tip.shrink(0.5).intersects(Rect::from_min_size(at, size))
}

#[trial]
fn a_tooltip_opened_by_the_pointer_stands_under_the_pointers_picture() {
    let button = button_at(MIDDLE);
    for direction in [Direction::Ltr, Direction::Rtl] {
        for at in [button.center_top() + Vec2::Y, button.center(), button.center_bottom() - Vec2::Y] {
            let mut fixture = fixture(button, TooltipAt::Control);
            fixture.direction(direction);
            let tip = rest(&mut fixture, at);
            assert!(!covered(tip, at, LARGE), "{direction:?}, pointer at {at:?}: {tip:?}");
            assert!(tip.top() >= button.bottom(), "still under the control: {tip:?}");
            let (tip_edge, edge) = if direction == Direction::Ltr { (tip.left(), button.left()) } else { (tip.right(), button.right()) };
            assert!((tip_edge - edge).abs() < 1.0, "still at the control's start: {tip:?} {button:?}");
        }
    }
}

#[trial]
fn a_host_that_sets_no_pointer_gets_room_for_the_standard_one() {
    let button = button_at(MIDDLE);
    let top_of_tip = |at: Pos2| {
        let mut fixture = fixture(button, TooltipAt::Control);
        fixture.root_value(PointerExtent::default());
        rest(&mut fixture, at).top()
    };
    let (high, low) = (top_of_tip(button.center_top() + Vec2::Y), top_of_tip(button.center_bottom() - Vec2::Y));
    assert!(low > high, "a pointer lower on the control moves its tooltip down: {low} {high}");
}

#[trial]
fn a_tooltip_with_no_room_under_the_pointer_opens_over_the_control() {
    let bottom = button_at(Pos2::new(MIDDLE.x, WINDOW.y - LARGE.y));
    let at = bottom.center();
    let above = rest(&mut fixture(bottom, TooltipAt::Control), at);
    assert!(above.bottom() <= bottom.top() + 0.5, "{above:?} {bottom:?}");

    let end = button_at(Pos2::new(WINDOW.x - BUTTON.x, MIDDLE.y));
    let inside = rest(&mut fixture(end, TooltipAt::Control), end.center());
    assert!(inside.right() <= WINDOW.x && !covered(inside, end.center(), LARGE), "at the window's end edge: {inside:?}");
}

/// A tooltip whose least height does not fit under the pointer's picture covers it, and moves off it once the picture is
/// small enough.
#[trial]
fn a_tooltip_with_a_least_height_moves_off_the_pointer_when_there_is_room() {
    let button = button_at(Pos2::new(MIDDLE.x, 60.0));
    let body = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&body);
    let mut fixture = Fixture::new(move |ui| {
        let _ = Button::new("S").show_at_with_tip(ui, button, |ui| {
            let size = Vec2::new(80.0, ui.available_height().max(280.0));
            seen.set(allocate(ui, size));
        });
    });
    let extent = |size| PointerExtent::new(size, Vec2::ZERO).expect("a pointer with a size");
    let tall = Vec2::new(LARGE.x, 100.0);
    fixture.window(WINDOW).root_value(extent(tall)).settle();
    fixture.frame(vec![moved(button.center())]).advance(DELAY).settle();
    assert!(covered(body.get(), button.center(), LARGE), "CONTROL: no room for it under the pointer: {:?}", body.get());
    fixture.root_value(extent(LARGE)).settle();
    let off = body.get();
    assert!(!covered(off, button.center(), LARGE), "the room under the pointer holds it now: {off:?}");
    assert!((off.bottom() - WINDOW.y).abs() < 1.0, "it fills that room: {off:?}");
}

/// A tooltip as tall as its room covers the pointer's picture while that leaves it less than half of the room, and moves
/// off the picture again once it is smaller.
#[trial]
fn a_tooltip_as_tall_as_its_room_moves_off_the_pointer_again_after_a_larger_one() {
    let button = button_at(Pos2::new(MIDDLE.x, 60.0));
    let body = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&body);
    let mut fixture = Fixture::new(move |ui| {
        let _ = Button::new("S").show_at_with_tip(ui, button, |ui| {
            let size = Vec2::new(80.0, ui.available_height());
            seen.set(allocate(ui, size));
        });
    });
    let extent = |size| PointerExtent::new(size, Vec2::ZERO).expect("a pointer with a size");
    let huge = Vec2::new(LARGE.x, 200.0);
    fixture.window(WINDOW).root_value(extent(LARGE)).settle();
    fixture.frame(vec![moved(button.center())]).advance(DELAY).settle();
    let off = body.get();
    assert!(!covered(off, button.center(), LARGE), "CONTROL: it stands under the pointer: {off:?}");
    fixture.root_value(extent(huge)).settle();
    assert!(covered(body.get(), button.center(), huge), "CONTROL: too little room is left under the pointer: {:?}", body.get());
    fixture.root_value(extent(LARGE)).settle();
    assert_eq!(body.get(), off, "it stands under the smaller pointer as before");
}

/// The body of a tooltip under the pointer has the room left there, not the room under the control, so one that grows
/// is not laid out past the window's end.
#[trial]
fn a_tooltip_under_the_pointer_offers_its_body_the_room_left_there() {
    const BODY: Vec2 = Vec2::new(80.0, 30.0);
    let button = button_at(Pos2::new(MIDDLE.x, 290.0));
    let offered = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&offered);
    let mut fixture = Fixture::new(move |ui| {
        let _ = Button::new("S").show_at_with_tip(ui, button, |ui| {
            seen.set(ui.max_rect());
            allocate(ui, BODY);
        });
    });
    let extent = PointerExtent::new(LARGE, Vec2::ZERO).expect("a pointer with a size");
    fixture.window(WINDOW).root_value(extent).settle();
    fixture.frame(vec![moved(button.center())]).advance(DELAY).settle();
    let (body, pointer) = (offered.get(), Rect::from_min_size(button.center(), LARGE));
    assert!((body.top() - pointer.bottom()).abs() < 1.0, "under the pointer: {body:?} {pointer:?}");
    assert!(body.bottom() <= WINDOW.y + 0.5, "no more room than the window has there: {body:?}");
    assert!(body.height() >= BODY.y, "room for the body it has: {body:?}");
}

/// Where the body of the tooltip of `button` lies once the pointer rested on the button at `at`: as tall as `height` says
/// for the room it is offered.
fn body_beside(button: Rect, at: Pos2, height: fn(f32) -> f32) -> Rect {
    let body = Rc::new(Cell::new(Rect::NOTHING));
    let seen = Rc::clone(&body);
    let mut fixture = Fixture::new(move |ui| {
        let _ = Button::new("S").show_at_with_tip(ui, button, |ui| {
            let size = Vec2::new(80.0, height(ui.available_height()));
            seen.set(allocate(ui, size));
        });
    });
    let extent = PointerExtent::new(LARGE, Vec2::ZERO).expect("a pointer with a size");
    fixture.window(WINDOW).root_value(extent).settle();
    fixture.frame(vec![moved(at)]).advance(DELAY).settle();
    body.get()
}

/// A body as tall as its room is offered the room past the pointer, so it stands there. One whose own height is more than
/// that room, one that would get less than half of its room there and one the pointer does not reach stay at the control
/// with the room they have beside it.
#[trial]
fn a_tooltip_as_tall_as_its_room_stands_clear_of_the_pointer() {
    // The room under the control is the larger one.
    let button = button_at(Pos2::new(MIDDLE.x, 100.0));
    for aside in [Vec2::ZERO, Vec2::new(0.0, 0.45)] {
        let at = button.center() + aside;
        let filled = body_beside(button, at, |room| room);
        assert!(!covered(filled, at, LARGE), "pointer at {at:?}: {filled:?}");
        let left = WINDOW.y - (at.y + LARGE.y);
        assert!((filled.height() - left).abs() <= 1.0, "it fills the room of {left} under the pointer: {filled:?}");
    }

    // A point less than the room under the control.
    let tall = body_beside(button, button.center(), |room| room.min(287.0));
    assert!((tall.top() - button.bottom()).abs() < 1.0, "whole at the control only: {tall:?}");
    assert_eq!(tall.height(), 287.0);

    // A least height between the two rooms: it cannot stand off the pointer, so it has the whole room under the control.
    let least = body_beside(button, button.center(), |room| room.max(280.0));
    assert!((least.height() - (WINDOW.y - button.bottom())).abs() < 1.0, "it keeps the room under the control: {least:?}");

    let wide = Rect::from_min_max(Pos2::new(200.0, button.top()), Pos2::new(400.0, button.bottom()));
    let aside = body_beside(wide, Pos2::new(380.0, wide.center().y), |room| room);
    assert!((aside.height() - (WINDOW.y - wide.bottom())).abs() < 1.0, "the pointer is beside it, so it keeps its room: {aside:?}");

    let long = Rect::from_min_max(Pos2::new(MIDDLE.x, 10.0), Pos2::new(MIDDLE.x + BUTTON.x, 340.0));
    let short = body_beside(long, long.center_bottom() - Vec2::Y, |room| room);
    assert!((short.height() - (WINDOW.y - long.bottom())).abs() < 1.0, "it keeps the room under the control: {short:?}");
}

/// The same body in a palette, whose tooltips show in a window of their own.
#[trial]
fn a_palettes_tooltip_as_tall_as_its_room_stands_clear_of_the_pointer() {
    // The room under the palette's button is the larger one.
    let palette = Rect::from_min_size(Pos2::new(40.0, 40.0), Vec2::new(200.0, 120.0));
    let button = button_at(Pos2::new(30.0, 30.0));
    for os in [Os::Windows, Os::Linux, Os::Mac] {
        let shell = ShellInfo::default().os(os).backend(Backend::X11).caps(Caps::native(os));
        let windows = Windows::with(InstallSpec::new(shell, Arc::new(FakeSystem::new())));
        let main = Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(800.0, 600.0)));
        windows.root_info(ViewportInfo { focused: Some(false), inner_rect: main, ..ViewportInfo::default() });
        let place = Some(palette);
        windows.child_info(ViewportInfo { focused: Some(true), inner_rect: place, outer_rect: place, ..ViewportInfo::default() });
        let shown = Cell::new(None);
        let frame = |events| {
            windows.frame(vec![], events, |ui| {
                Floating::palette().show(ui, |ui, _| {
                    // The window is as large as its content, and a control shown at a rect takes no room in it.
                    allocate(ui, palette.size());
                    let _ = Button::new("S").show_at_with_tip(ui, button, |ui| {
                        let room = ui.available_height();
                        allocate(ui, Vec2::new(80.0, room));
                        shown.set(Some(ui.ctx().viewport_id()));
                    });
                });
            })
        };
        for _ in 0..4 {
            frame(vec![]);
        }
        frame(vec![moved(button.center())]);
        // The kit runs sixty frames a second.
        for _ in 0..(DELAY * 60.0) as usize + 40 {
            frame(vec![]);
        }
        let window = shown.get().expect("a rest shows the tooltip");
        let tip = windows.facts(window).inner_rect.expect("the tooltip has a window");
        // The standard arrow and hand, on the desktop.
        let at = button.center() + palette.min.to_vec2();
        assert!(!covered(tip, at, Vec2::new(16.0, 24.0)), "{os:?}, pointer at {at:?}: {tip:?}");
        assert!(tip.top() > at.y && tip.height() > 400.0, "{os:?}: it fills the room under the pointer: {tip:?}");
    }
}

#[trial]
fn a_shown_tooltip_does_not_follow_the_pointer() {
    let button = button_at(MIDDLE);
    let mut fixture = fixture(button, TooltipAt::Control);
    let opened = rest(&mut fixture, button.center());
    fixture.frame(vec![moved(button.center_bottom() - Vec2::Y)]).settle();
    assert_eq!(tip(&fixture), opened, "the pointer moved on the control");
}

#[trial]
fn a_tooltip_opened_by_the_keyboard_hangs_at_the_control_wherever_the_pointer_is() {
    let button = button_at(MIDDLE);
    let by_keyboard = |pointer: Pos2| {
        let mut fixture = fixture(button, TooltipAt::Control);
        fixture.settle();
        fixture.frame(vec![moved(pointer)]);
        fixture.key(Key::Tab, Modifiers::NONE).advance(DELAY).settle();
        tip(&fixture)
    };
    let beside = button.center_bottom() + Vec2::new(0.0, BUTTON.y / 4.0);
    assert_eq!(by_keyboard(beside), by_keyboard(Pos2::new(5.0, 5.0)), "a pointer resting under the control moves nothing");
}

#[trial]
fn a_tooltip_at_the_pointer_stands_under_its_picture() {
    let at = MIDDLE;
    let tip = rest(&mut fixture(button_at(at), TooltipAt::Pointer), at);
    assert!(!covered(tip, at, LARGE) && tip.top() > at.y, "{tip:?}");
}

/// The standard hand reaches 6 pixels left of the finger it points with, where a tooltip that opens back from the
/// pointer ends.
#[trial]
fn a_right_to_left_tooltip_at_the_standard_pointer_clears_the_hand() {
    let mut fixture = fixture(button_at(MIDDLE), TooltipAt::Pointer);
    fixture.direction(Direction::Rtl).root_value(PointerExtent::default());
    let tip = rest(&mut fixture, MIDDLE);
    let hand = Rect::from_min_size(MIDDLE - Vec2::new(6.0, 0.0), Vec2::new(18.0, 24.0));
    assert!(!tip.shrink(0.5).intersects(hand), "{tip:?} {hand:?}");
}

/// The system's pointer keeps its size on the display when the interface zooms, so it takes half the points at twice
/// the zoom.
#[trial]
fn the_room_for_the_pointer_does_not_grow_with_the_interface_zoom() {
    const ZOOM: f32 = 2.0;
    let button = button_at(MIDDLE / ZOOM);
    let at = button.center_bottom() - Vec2::Y;
    let mut fixture = fixture(button, TooltipAt::Control);
    fixture.scale(Scale::new(ZOOM));
    let tip = rest(&mut fixture, at);
    assert!(!covered(tip, at, LARGE / ZOOM), "{tip:?}");
    assert!(tip.top() < at.y + LARGE.y, "no further than the pointer reaches: {tip:?}");
}

/// Paints a tooltip card at `at`, as a gesture does for its readout.
#[derive(craft_ui::contract::Component)]
struct Readout {
    #[common]
    common: Common,
    at: Pos2,
}

impl Component for Readout {
    const ROLE: Role = Role::IMAGE;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: ReadoutStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        WINDOW
    }

    fn paint(&mut self, ui: &mut PaintUi<'_>, _: &Cx<'_, Self>) {
        let look = TipStyle::of(ui);
        look.paint(ui, TIP, self.at);
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

#[trial]
fn a_card_painted_at_the_pointer_stands_clear_of_its_picture() {
    // Half a point is the pixel a card's place rounds to.
    const ROUNDING: f32 = 0.5;
    // A pinch or a zoomed body scales the layer a gesture paints in; the pointer keeps its size on the screen.
    for scale in [1.0, 0.5, 2.0] {
        let under = painted_card(MIDDLE, LARGE, Vec2::ZERO, scale);
        assert!(under.top() >= MIDDLE.y + LARGE.y - ROUNDING, "under the pointer at {scale}: {under:?}");

        // A pointer drawn round its hot spot reaches over it too.
        let low = Pos2::new(MIDDLE.x, WINDOW.y - LARGE.y / 2.0);
        let over = painted_card(low, LARGE, LARGE / 2.0, scale);
        assert!(over.bottom() <= low.y - LARGE.y / 2.0 + ROUNDING, "over the pointer near the bottom at {scale}: {over:?}");
    }
}

#[trial]
fn a_card_with_no_room_past_a_pointers_picture_stands_by_its_hot_spot() {
    let tall = Vec2::new(LARGE.x, WINDOW.y - 10.0);
    let card = painted_card(MIDDLE, tall, tall / 2.0, 1.0);
    let by_hot_spot = painted_card(MIDDLE, Vec2::ONE, Vec2::ZERO, 1.0);
    assert!(by_hot_spot.top() > MIDDLE.y, "a pointer of one pixel leaves the card under its hot spot: {by_hot_spot:?}");
    assert_eq!(card, by_hot_spot, "whole on neither side of the picture");

    // Room above for the card, not for its whole distance to the pointer.
    let high = Pos2::new(MIDDLE.x, card.height() + 2.0);
    let above = painted_card(high, tall, Vec2::ZERO, 1.0);
    assert!(above.bottom() <= high.y, "over the picture, nearer than usual: {above:?}");

    // The same below the picture, which reaches up from its hot spot to the top of the window.
    let low = Pos2::new(MIDDLE.x, WINDOW.y - card.height() - 2.0);
    let below = painted_card(low, Vec2::new(LARGE.x, low.y), Vec2::new(0.0, low.y), 1.0);
    // Half a point is the pixel a card's place rounds to.
    assert!(below.top() >= low.y && below.bottom() <= WINDOW.y + 0.5, "under the picture, nearer than usual: {below:?}");
}

/// A drag that leaves its panel upward takes the pointer above the panel's clip.
#[trial]
fn a_card_whose_pointer_is_above_the_clip_stays_at_the_clips_top() {
    let card = painted_card(Pos2::new(MIDDLE.x, -LARGE.y * 2.0), LARGE, Vec2::ZERO, 1.0);
    assert!(card.top().abs() < 1.0, "at the edge nearest the pointer: {card:?}");
}

/// Where the card of a [`Readout`] at `at` stands, both on the screen, painted in a layer of `scale` that fills the
/// window under a pointer of `size` with its hot spot at `hotspot`: the card's surface, the smallest one behind the
/// whole text.
fn painted_card(at: Pos2, size: Vec2, hotspot: Vec2, scale: f32) -> Rect {
    let mut fixture = Fixture::new(move |ui| {
        let layer = LayerId::new(ui.layer_id().order, ui.scope_id().with("scaled layer"));
        ui.ctx().set_transform_layer(layer, TSTransform::from_scaling(scale));
        let room = Rect::from_min_size(Pos2::ZERO, WINDOW / scale);
        let mut scaled = ui.new_child(UiBuilder::new().id_salt("scaled").layer_id(layer).max_rect(room));
        scaled.set_clip_rect(room);
        Readout { common: Common::new(), at: at / scale }.show_at(&mut scaled, room);
    });
    let extent = PointerExtent::new(size, hotspot).expect("a pointer with a size");
    fixture.window(WINDOW).root_value(extent).settle();
    let text = fixture.texts().iter().find(|run| run.text == TIP).map(|run| run.rect).expect("the card shows its text");
    let surfaces = fixture.frame_shapes().into_iter().filter_map(|shape| match shape {
        Shape::Rect(card) if card.fill.a() > 0 && card.blur_width == 0.0 && card.rect.contains_rect(text) => Some(card.rect),
        _ => None,
    });
    surfaces.min_by(|a, b| a.area().total_cmp(&b.area())).expect("the text has a card behind it")
}

#[trial]
fn a_pointer_extent_needs_a_size_and_a_hot_spot_inside_it() {
    assert!(PointerExtent::new(LARGE, LARGE / 2.0).is_some());
    for (size, hotspot) in [
        (Vec2::ZERO, Vec2::ZERO),
        (-LARGE, Vec2::ZERO),
        (Vec2::new(f32::NAN, LARGE.y), Vec2::ZERO),
        (Vec2::INFINITY, Vec2::ZERO),
        (LARGE, LARGE * 2.0),
    ] {
        assert_eq!(PointerExtent::new(size, hotspot), None, "{size:?} {hotspot:?}");
    }
}

/// Beside its control: the tooltip stands on the side text starts from, level with the control, so what is above and
/// below the control stays uncovered.
#[trial]
fn a_tooltip_beside_its_control_leaves_above_and_below_uncovered() {
    let button = button_at(MIDDLE);
    for direction in [Direction::Ltr, Direction::Rtl] {
        let mut fixture = fixture(button, TooltipAt::Beside);
        fixture.direction(direction);
        let tip = rest(&mut fixture, button.center());
        let clear = if direction == Direction::Ltr { tip.right() <= button.left() + 0.5 } else { tip.left() >= button.right() - 0.5 };
        assert!(clear, "{direction:?}: {tip:?} beside {button:?}");
        assert!(tip.top() < button.bottom() && tip.bottom() > button.top(), "{direction:?}: level with its control: {tip:?}");
    }
}
