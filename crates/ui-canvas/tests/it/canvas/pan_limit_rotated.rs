//! Rotated Hand pans keep the document's screen-aligned bounds within reach.

use std::cell::Cell;
use std::rc::Rc;

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Rect as DocRect, Size};
use craft_ui::canvas::{
    Canvas, CanvasSpace, CanvasTool, HandTool, Momentary, NavigationOptions, ToolAction, ToolContext, ToolHost, ToolPointer, ViewTarget, ZoomTool,
    tool_pass,
};
use craft_ui::contract::ShowContainer as _;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Event, Key, Modifiers, PointerButton, Pos2, Rect, Vec2};

const DOCUMENT: Size = Size::new(3000.0, 2000.0);

#[trial]
fn equal_rotated_bounds_smaller_than_the_margin_do_not_panic_during_a_hand_pan() {
    // 44.8 has distinct binary32 rounding for (side * 0.5) and (side + side * 0.5 - side).
    let side = 44.8_f32;
    let rect = Rect::from_min_size(Pos2::ZERO, Vec2::splat(side));
    let document = Size::new(f64::from(side), f64::from(side));
    let view = CanvasView::new(rect, Point::new(document.width * 0.5, document.height * 0.5), 1.0).rotation(90.0);
    let bounds = Rect::from_points(&view.quad(DocRect::from_origin_size(Point::ZERO, document)));
    assert_eq!(bounds.size(), rect.size(), "the valid rotated image and viewport have equal extents");
    for pixels_per_point in [1.0, 2.0] {
        let space = CanvasSpace::new(view, pixels_per_point).with_document(Some(document));
        let mut cx = ToolContext::new(rect, Some(space));
        let mut options = NavigationOptions::default();
        options.overscroll = true;
        options.flick_panning = false;
        let mut hand = HandTool::new(options);
        let pointer = ToolPointer::new(rect.center(), craft_behavior::PointerButton::Primary, 0.0);
        assert_eq!(hand.press(&pointer, &mut cx), ToolAction::Claimed);
        hand.drag(&pointer, &mut cx);
        hand.release(&pointer, &mut cx);
        assert_eq!(cx.space().map(|space| space.view.center), Some(view.center), "an image already wholly visible needs no correction");
    }
}

#[derive(Clone, Copy, Debug)]
enum Method {
    Hand,
    Space,
    Middle,
}

struct Rig {
    fixture: Fixture,
    view: Rc<Cell<CanvasView>>,
    method: Method,
}

impl Rig {
    fn new(method: Method, rotation: f64, zoom: f64, flick: bool, flip: bool, aspect: f64) -> Self {
        Self::target(method, rotation, zoom, flick, flip, aspect, DOCUMENT.into())
    }

    fn target(method: Method, rotation: f64, zoom: f64, flick: bool, flip: bool, aspect: f64, target: ViewTarget) -> Self {
        let view = Rc::new(Cell::new(CanvasView::new(Rect::ZERO, Point::new(1500.0, 1000.0), zoom).rotation(rotation).flip_x(flip).aspect(aspect)));
        let shown = Rc::clone(&view);
        let mut options = NavigationOptions::default();
        options.overscroll = true;
        options.flick_panning = flick;
        let mut hand = HandTool::new(options);
        let mut zoom_tool = ZoomTool::new(options);
        let mut momentary = Momentary::new(options);
        let mut fixture = Fixture::new(move |ui| {
            let mut current = shown.get();
            current.rect = ui.available_rect_before_wrap();
            let mut reply = None;
            let canvas = Canvas::new("Document").document(target).navigation(options).view(current).show(ui, |ui, body| {
                if let Some(pass) = tool_pass(&body.env) {
                    let selected: &mut dyn CanvasTool = if matches!(method, Method::Hand) { &mut hand } else { &mut zoom_tool };
                    reply = Some(ToolHost::new().momentary(&mut momentary).run(ui, &pass, selected));
                }
            });
            shown.set(reply.and_then(|reply| reply.view).or(canvas.output.view).unwrap_or(current));
        });
        fixture.room(Vec2::new(1475.0, 924.0)).settle();
        Self { fixture, view, method }
    }

    fn bounds(&self) -> Rect {
        Rect::from_points(&self.view.get().quad(DocRect::from_origin_size(Point::ZERO, DOCUMENT)))
    }

    fn button(&self, at: Pos2, pressed: bool) -> Event {
        Event::PointerButton {
            pos: at,
            button: if matches!(self.method, Method::Middle) { PointerButton::Middle } else { PointerButton::Primary },
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    fn drag(&mut self, delta: Vec2, release: bool) {
        let at = self.view.get().rect.center();
        self.fixture.frame(vec![pointer::moved(at)]);
        if matches!(self.method, Method::Space) {
            self.fixture.frame(vec![Event::Key { key: Key::Space, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE }]);
        }
        self.fixture.frame_held(vec![self.button(at, true)]);
        for step in 1..=8 {
            self.fixture.frame(vec![pointer::moved(at + delta * (step as f32 / 8.0))]);
        }
        if release {
            self.fixture.frame(vec![self.button(at + delta, false)]);
        }
    }
}

#[trial]
fn a_rotated_middle_drag_does_not_clamp_an_unbounded_target_with_a_size() {
    let extent = DocRect::from_origin_size(Point::ZERO, DOCUMENT);
    let unbounded = ViewTarget::unbounded(extent);
    let mut with_size = unbounded;
    with_size.document = DOCUMENT;
    let mut reference = Rig::target(Method::Middle, 23.0, 1.0, false, false, 1.0, unbounded);
    let mut sized = Rig::target(Method::Middle, 23.0, 1.0, false, false, 1.0, with_size);
    let start = reference.view.get().center;
    let delta = Vec2::new(10000.0, 0.0);
    reference.drag(delta, true);
    sized.drag(delta, true);
    let free = reference.view.get().center;
    assert!((free - start).hypot() > 5000.0, "the reference moved well beyond a bounded canvas");
    assert_eq!(sized.view.get().center, free, "a positive size does not give an unbounded canvas edges");
}

#[trial]
fn rotated_hand_space_and_middle_drags_stop_at_each_screen_edge_at_each_zoom() {
    for method in [Method::Hand, Method::Space, Method::Middle] {
        for rotation in [-67.0, 23.0, 90.0] {
            for zoom in [1.0 / 3.0, 2.0] {
                for delta in [Vec2::new(10000.0, 0.0), Vec2::new(-10000.0, 0.0), Vec2::new(0.0, 10000.0), Vec2::new(0.0, -10000.0)] {
                    let mut rig = Rig::new(method, rotation, zoom, false, false, 1.0);
                    rig.drag(delta, false);
                    let visible = rig.bounds().intersect(rig.view.get().rect);
                    let overlap = if delta.x != 0.0 { visible.width() } else { visible.height() };
                    assert!((overlap - 100.0).abs() < 1.0, "{method:?}, {rotation}, {zoom}, {delta:?}: visible {visible:?}");
                    rig.fixture.frame(vec![rig.button(rig.view.get().rect.center() + delta, false)]);
                    let released = rig.bounds().intersect(rig.view.get().rect);
                    assert!((released.size() - visible.size()).length() < 1.0, "releasing keeps the limit");
                }
            }
        }
    }
}

#[trial]
fn rotated_panning_inside_the_limits_follows_screen_directions() {
    for method in [Method::Hand, Method::Space, Method::Middle] {
        for flip in [false, true] {
            let mut rig = Rig::new(method, -67.0, 1.0 / 3.0, false, flip, 2.0);
            let mark = rig.view.get().to_screen(Point::new(1500.0, 1000.0));
            let delta = Vec2::new(60.0, -40.0);
            rig.drag(delta, true);
            let moved = rig.view.get().to_screen(Point::new(1500.0, 1000.0)) - mark;
            assert!((moved - delta).length() < 1.0, "{method:?}, flip {flip}: {moved:?}");
        }
    }
}

#[trial]
fn a_mirrored_aspect_corrected_rotated_drag_keeps_the_screen_margin() {
    let mut rig = Rig::new(Method::Hand, -67.0, 1.0 / 3.0, false, true, 2.0);
    rig.drag(Vec2::new(10000.0, -10000.0), true);
    let visible = rig.bounds().intersect(rig.view.get().rect);
    assert!((visible.width() - 100.0).abs() < 1.0 && (visible.height() - 100.0).abs() < 1.0, "{visible:?}");
}

#[trial]
fn a_turned_view_keeps_as_many_points_as_an_upright_one_on_a_two_times_display() {
    // The turned limit is the upright rule on the turned bounds, so both keep the same screen points at any display
    // scale.
    for method in [Method::Hand, Method::Space, Method::Middle] {
        for delta in [Vec2::new(10000.0, 0.0), Vec2::new(-10000.0, 0.0), Vec2::new(0.0, 10000.0), Vec2::new(0.0, -10000.0)] {
            let overlap = |rotation: f64| {
                let mut rig = Rig::new(method, rotation, 1.0 / 3.0, false, false, 1.0);
                rig.fixture.pixels_per_point(2.0).settle();
                assert!((rig.fixture.ctx().pixels_per_point() - 2.0).abs() < f32::EPSILON, "the trial runs at 2x display scale");
                rig.drag(delta, true);
                let visible = rig.bounds().intersect(rig.view.get().rect);
                if delta.x != 0.0 { visible.width() } else { visible.height() }
            };
            let (turned, upright) = (overlap(-67.0), overlap(0.0));
            assert!(upright > 0.0 && (turned - upright).abs() < 1.0, "{method:?}, {delta:?}: turned {turned}, upright {upright}");
        }
    }
}

#[trial]
fn a_rotated_image_smaller_than_the_margin_stays_wholly_in_view() {
    let mut rig = Rig::new(Method::Hand, -67.0, 0.02, false, false, 1.0);
    let small = rig.bounds().size();
    assert!(small.x < 100.0 && small.y < 100.0, "the bounding box is smaller than the margin");
    rig.drag(Vec2::new(-10000.0, 10000.0), true);
    let bounds = rig.bounds();
    let visible = bounds.intersect(rig.view.get().rect);
    assert!((visible.size() - bounds.size()).length() < 1.0, "the whole small bounding box stays visible: {bounds:?}, {visible:?}");
}

#[trial]
fn a_turned_view_already_past_the_limit_is_not_pulled_back_and_moves_back_one_to_one() {
    for method in [Method::Hand, Method::Middle] {
        let mut rig = Rig::new(method, -67.0, 1.0 / 3.0, false, false, 1.0);
        // As a turn or a zoom may leave it: only 30 points of the bounds in view at the right edge.
        let mut past = rig.view.get();
        let shift = past.rect.right() - 30.0 - rig.bounds().left();
        past.center -= past.unmap_vec(Vec2::new(shift, 0.0));
        rig.view.set(past);
        let left = rig.bounds().left();
        rig.drag(Vec2::new(50.0, 0.0), true);
        assert!((rig.bounds().left() - left).abs() < 1.0, "{method:?}: a drag further out stays put, without a jump back");
        rig.drag(Vec2::new(-40.0, 0.0), true);
        assert!((rig.bounds().left() - (left - 40.0)).abs() < 1.0, "{method:?}: a drag back in follows the pointer");
    }
}

#[trial]
fn a_rotated_flick_stops_at_the_limit_and_does_not_resume_after_the_view_moves_back() {
    for method in [Method::Hand, Method::Space] {
        let mut rig = Rig::new(method, -67.0, 1.0 / 3.0, true, false, 1.0);
        let mut near = rig.view.get();
        let shift = near.rect.right() - 300.0 - rig.bounds().left();
        near.center -= near.unmap_vec(Vec2::new(shift, 0.0));
        rig.view.set(near);
        rig.drag(Vec2::new(120.0, 0.0), true);
        let released = rig.bounds().left();
        rig.fixture.idle(30);
        let limit = rig.bounds();
        assert!(limit.left() > released, "the release starts a glide");
        assert!((rig.view.get().rect.right() - limit.left() - 100.0).abs() < 1.0, "{method:?}: {limit:?}");
        let mut back = rig.view.get();
        back.center += back.unmap_vec(Vec2::new(80.0, 0.0));
        rig.view.set(back);
        rig.fixture.idle(5);
        assert!((rig.view.get().center - back.center).hypot() < 1.0 / back.zoom, "the limit ended the glide");
    }
}
