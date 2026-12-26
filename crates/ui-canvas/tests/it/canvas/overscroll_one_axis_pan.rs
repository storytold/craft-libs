//! With Overscroll on, a pan along one axis leaves the view's center on the other axis exactly where it was: the
//! overscroll limit moves only an axis whose visible range it had to bring back inside the pasteboard.

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Size};
use craft_ui::canvas::{Canvas, NavigationOptions};
use craft_ui::contract::ShowContainer as _;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Event, Key, Modifiers, vec2};
use std::cell::Cell;
use std::rc::Rc;

const DOCUMENT: Size = Size::new(612.0, 792.0);
/// A zoom that two eased 1.1 wheel notches reach.
const ZOOM: f64 = 1.210_000_000_000_000_4;
/// A center on the pasteboard above and left of the document whose vertical coordinate does not survive being
/// recomputed from the ends of the visible range.
const START: Point = Point::new(-137.851_239_669_421_5, -109.586_776_859_504_11);

fn rig() -> (Fixture, Rc<Cell<CanvasView>>) {
    let view = Rc::new(Cell::new(CanvasView::new(egui::Rect::ZERO, START, ZOOM)));
    let shown = Rc::clone(&view);
    let mut options = NavigationOptions::default();
    options.overscroll = true;
    options.flick_panning = false;
    let mut fixture = Fixture::new(move |ui| {
        let mut given = shown.get();
        given.rect = ui.available_rect_before_wrap();
        let canvas = Canvas::new("Document").document(DOCUMENT).navigation(options).view(given).show(ui, |_, _| {});
        shown.set(canvas.output.view.unwrap_or(given));
    });
    fixture.room(vec2(1204.0, 735.0)).settle();
    fixture.key(Key::Tab, Modifiers::NONE);
    (fixture, view)
}

fn sideways_line() -> Event {
    Event::MouseWheel {
        unit: egui::MouseWheelUnit::Line,
        delta: vec2(1.0, 0.0),
        phase: egui::TouchPhase::Move,
        modifiers: Modifiers::NONE,
        source: egui::MouseWheelSource::Wheel,
    }
}

#[trial]
fn a_sideways_wheel_pan_keeps_the_vertical_center_bit_for_bit() {
    let (mut fixture, view) = rig();
    for k in 0..64_u32 {
        let mut start = view.get();
        start.center = Point::new(START.x, START.y + f64::from(k) * 0.731_058_578_630_004_9);
        view.set(start);
        fixture.frame(vec![pointer::moved(start.rect.center()), sideways_line()]);
        let after = view.get();
        assert_ne!(after.center.x, start.center.x, "the wheel line pans sideways at y {}", start.center.y);
        assert_eq!(after.center.y.to_bits(), start.center.y.to_bits(), "{} became {}", start.center.y, after.center.y);
    }
}
