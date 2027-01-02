//! The Hand drag's limit with Overscroll on (photocraft#12025): the drag may take the document past the canvas edge,
//! but stops when 100 screen points of it stay in view at the opposite edge. The rows come from the reference
//! application: a 3000 x 2000 document in an image area of about 1473 x 817 screen points, where the view centre stops
//! 636.5 points past the left and right image edge and 308.5 points past the top and bottom, the same at 100 % and at
//! 200 %.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use craft_behavior::kurbo::{Point, Rect as DocRect, Size};
use craft_behavior::{Axis, CanvasView};
use craft_ui::canvas::{
    Canvas, CanvasScrollbars, CanvasTool, CoveredEdges, HandTool, Momentary, NavigationOptions, NoTool, ToolHost, ViewTarget, tool_pass,
};
use craft_ui::contract::{Bind, Show as _, ShowContainer as _};
use craft_ui::testing::input::key_press;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Event, Key, Modifiers, MouseWheelSource, MouseWheelUnit, Pos2, Rect, TouchPhase, Vec2};

/// The document of the issue's measured rows: 3000 by 2000 px.
const DOCUMENT: Size = Size::new(3000.0, 2000.0);

/// The image area it was measured in: about 1473 by 817 screen points.
const VIEW: Rect = Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1473.0, 817.0));

/// What the reference application leaves in view at the opposite edge, in screen points.
const LEFT_IN_VIEW: f64 = 100.0;

/// The step of one pass, in seconds: the clock step `Fixture::frame` takes on its own.
const FRAME: f64 = 1.0 / 60.0;

/// The slack of a centre read after a drag, in points: the canvas shows its view at whole device pixels and a drag
/// starts from the shown view, so the centre stands under a point away from the pointer's distance.
const SHOWN: f64 = 1.0;

/// `set` applied to the default navigation options.
fn options(set: impl FnOnce(&mut NavigationOptions)) -> NavigationOptions {
    let mut options = NavigationOptions::default();
    set(&mut options);
    options
}

/// Overscroll on with no glide, so a drag's own view is what the trial reads.
fn overscroll() -> NavigationOptions {
    options(|o| (o.overscroll, o.flick_panning) = (true, false))
}

/// The document's length on `axis`.
fn length(document: Size, axis: Axis) -> f64 {
    if axis == Axis::X { document.width } else { document.height }
}

/// The canvas's own length on `axis`.
fn view_side(axis: Axis) -> f64 {
    if axis == Axis::X { f64::from(VIEW.width()) } else { f64::from(VIEW.height()) }
}

/// How far the view centre may sit past an image edge on `axis`, in document units: the view's half less
/// [`LEFT_IN_VIEW`], at `zoom`. The issue's rows give 636.5 and 308.5 points at zoom 1, and the same at zoom 2.
fn room(axis: Axis, zoom: f64) -> f64 {
    (view_side(axis) / 2.0 - LEFT_IN_VIEW) / zoom
}

/// The centre the limit leaves after the document's start edge on `axis` has been panned past.
fn past_start(axis: Axis, zoom: f64) -> f64 {
    -room(axis, zoom)
}

/// ... and after its end edge.
fn past_end(axis: Axis, document: Size, zoom: f64) -> f64 {
    length(document, axis) + room(axis, zoom)
}

/// The centre's coordinate on `axis`.
fn coord(center: Point, axis: Axis) -> f64 {
    if axis == Axis::X { center.x } else { center.y }
}

/// The other canvas axis.
fn across(axis: Axis) -> Axis {
    if axis == Axis::X { Axis::Y } else { Axis::X }
}

/// The longest drag the image area holds on `axis`, in points.
fn full_drag(axis: Axis) -> f32 {
    if axis == Axis::X { 1400.0 } else { 740.0 }
}

/// A press and a drag of `points` along `axis`, `toward_start` being toward the document's lower edge: the pointer
/// starts 20 points inside the far edge of the image area and moves `points` across it. Dragging right moves the
/// centre left.
fn gesture(axis: Axis, toward_start: bool, points: f32) -> (Pos2, Pos2) {
    let side = if axis == Axis::X { VIEW.width() } else { VIEW.height() };
    let at = |along: f32| {
        if axis == Axis::X { Pos2::new(along, VIEW.center().y) } else { Pos2::new(VIEW.center().x, along) }
    };
    let from = if toward_start { 20.0 } else { side - 20.0 };
    (at(from), at(from + if toward_start { points } else { -points }))
}

/// The middle button going down (`pressed`) or up at `at`, with the pointer there. The testing kit has no
/// middle-button helper.
fn middle(at: Pos2, pressed: bool) -> Event {
    Event::PointerButton { pos: at, button: egui::PointerButton::Middle, pressed, modifiers: Modifiers::NONE }
}

/// A canvas over `document` shown at `VIEW`, its tool `tool`, the momentary set `momentary` when the arm is the Space
/// Hand, and the canvas's navigation `navigation`. The view starts centred on the document at `zoom`.
struct Rig {
    fixture: Fixture,
    view: Rc<Cell<CanvasView>>,
    /// The view to ease from on the next pass, set by [`ease_to`](Self::ease_to).
    ease_from: Rc<Cell<Option<CanvasView>>>,
}

impl Rig {
    fn new<T: CanvasTool + 'static>(tool: T, navigation: NavigationOptions, momentary: Option<Momentary>, document: Size, zoom: f64) -> Self {
        Self::with_target(tool, navigation, momentary, ViewTarget::new(document), zoom)
    }

    /// [`new`](Self::new) for the document `target` describes, such as one whose view the canvas's chrome covers.
    fn with_target<T: CanvasTool + 'static>(
        tool: T,
        navigation: NavigationOptions,
        momentary: Option<Momentary>,
        target: ViewTarget,
        zoom: f64,
    ) -> Self {
        let tool = Rc::new(RefCell::new(tool));
        let set = Rc::new(RefCell::new(momentary));
        let document = target.bounds().size();
        let start = CanvasView::new(VIEW, Point::new(document.width / 2.0, document.height / 2.0), zoom);
        let view = Rc::new(Cell::new(start));
        let ease_from = Rc::new(Cell::new(None));
        let (shown_tool, shown_set, shown_view, shown_ease) = (Rc::clone(&tool), Rc::clone(&set), Rc::clone(&view), Rc::clone(&ease_from));
        let mut fixture = Fixture::new(move |ui| {
            let current = shown_view.get();
            let mut reply = None;
            let mut canvas = Canvas::new("Document").document(target).navigation(navigation).view(current);
            if let Some(from) = shown_ease.take() {
                canvas = canvas.ease_from(from, None);
            }
            let shown = canvas.show_at(ui, VIEW, |ui, body| {
                if let Some(pass) = tool_pass(&body.env) {
                    let mut held = shown_set.borrow_mut();
                    let mut host = ToolHost::new();
                    if let Some(set) = held.as_mut() {
                        host = host.momentary(set);
                    }
                    reply = Some(host.run(ui, &pass, &mut *shown_tool.borrow_mut()));
                }
            });
            shown_view.set(reply.as_ref().and_then(|reply| reply.view).or(shown.output.view).unwrap_or(current));
        });
        fixture.room(VIEW.size()).settle();
        Rig { fixture, view, ease_from }
    }

    fn view(&self) -> CanvasView {
        self.view.get()
    }

    /// Starts a zoom ease to `zoom` from the view shown and runs its first frame, leaving the ease running for the
    /// next press. The target stays given after the first frame, so the ease keeps paying out.
    fn ease_to(&mut self, zoom: f64) {
        let from = self.view();
        let mut target = from;
        target.zoom = zoom;
        self.ease_from.set(Some(from));
        self.view.set(target);
        self.tick(FRAME, Vec::new());
    }

    /// The view's rect the canvas gave back: the trials measure the issue's image area, so check the rig really has it.
    fn rect(&self) -> Rect {
        self.view().rect
    }

    /// One frame `dt` seconds after the previous one: the fixture's frame moves the clock by [`FRAME`], the rig by the
    /// rest.
    fn tick(&mut self, dt: f64, events: Vec<Event>) {
        self.fixture.advance(dt - FRAME);
        self.fixture.frame(events);
    }

    /// Hovers and presses at `at` in separate frames.
    fn press(&mut self, at: Pos2) {
        self.tick(FRAME, vec![pointer::moved(at)]);
        self.fixture.frame_held(vec![pointer::press(at)]);
    }

    /// Moves from `from` to `to` in `steps` frames of `dt` seconds.
    fn drag_to(&mut self, from: Pos2, to: Pos2, steps: usize, dt: f64) {
        for step in 1..=steps {
            let at = from + (to - from) * (step as f32 / steps as f32);
            self.tick(dt, vec![pointer::moved(at)]);
        }
    }

    /// Releases at `at` in a frame `dt` seconds on, then one idle frame of the same step.
    fn release(&mut self, at: Pos2, dt: f64) {
        self.tick(dt, vec![pointer::release(at)]);
        self.tick(dt, Vec::new());
    }

    /// One primary-button Hand drag from `from` to `to`, and idle frames after it.
    fn drag(&mut self, from: Pos2, to: Pos2, steps: usize) {
        self.press(from);
        self.drag_to(from, to, steps, FRAME);
        self.release(to, FRAME);
    }

    /// One middle-button drag from `from` to `to`.
    fn middle_drag(&mut self, from: Pos2, to: Pos2, steps: usize) {
        self.tick(FRAME, vec![pointer::moved(from)]);
        self.tick(FRAME, vec![middle(from, true)]);
        self.drag_to(from, to, steps, FRAME);
        self.tick(FRAME, vec![middle(to, false)]);
        self.tick(FRAME, Vec::new());
    }
}

/// With Overscroll on, a Hand drag stops with 100 points of the image in view at the opposite edge, on each axis, to
/// each edge, at 100 % and at 200 %: the issue's rows of 636.5 and 308.5 screen points beyond the image edge.
#[trial]
fn a_hand_drag_with_overscroll_on_stops_with_100_points_of_the_image_in_view() {
    for zoom in [1.0, 2.0] {
        for axis in [Axis::X, Axis::Y] {
            for toward_start in [true, false] {
                let mut rig = Rig::new(HandTool::new(overscroll()), overscroll(), None, DOCUMENT, zoom);
                assert_eq!(rig.rect(), VIEW, "the rig shows the issue's image area");
                // Five drags of the whole image area: together they pass the limit on either axis at either zoom.
                let (from, to) = gesture(axis, toward_start, full_drag(axis));
                for _ in 0..5 {
                    rig.drag(from, to, 7);
                }
                let want = if toward_start { past_start(axis, zoom) } else { past_end(axis, DOCUMENT, zoom) };
                let got = coord(rig.view().center, axis);
                let past = (if toward_start { got } else { got - length(DOCUMENT, axis) }).abs() * zoom;
                assert!(
                    (got - want).abs() < SHOWN,
                    "zoom {zoom}, {axis:?} toward start {toward_start}: the centre stops at {want}, it came to {got} \
                     ({past} points past the image edge against the measured {})",
                    if axis == Axis::X { 636.5 } else { 308.5 }
                );
            }
        }
    }
}

/// Inside that limit the drag still follows the pointer one to one, and leaves the other axis where it was.
#[trial]
fn inside_the_limit_a_hand_drag_still_pans_one_to_one_and_leaves_the_other_axis() {
    for zoom in [1.0, 2.0] {
        for axis in [Axis::X, Axis::Y] {
            for toward_start in [true, false] {
                let mut rig = Rig::new(HandTool::new(overscroll()), overscroll(), None, DOCUMENT, zoom);
                let before = rig.view().center;
                // One drag of the image area stays inside the limit on every row of the issue.
                let (from, to) = gesture(axis, toward_start, full_drag(axis));
                rig.drag(from, to, 7);
                let after = rig.view().center;
                let want = f64::from(full_drag(axis)) / zoom;
                let sign = if toward_start { -1.0 } else { 1.0 };
                assert!(
                    (coord(after, axis) - (coord(before, axis) + sign * want)).abs() < SHOWN,
                    "zoom {zoom}, {axis:?} toward start {toward_start}: the drag pans 1:1 and the centre moves away \
                     from the pointer: {before:?} -> {after:?}"
                );
                assert!(
                    (coord(after, across(axis)) - coord(before, across(axis))).abs() < SHOWN,
                    "zoom {zoom}: the {axis:?} drag leaves the other axis alone: {before:?} -> {after:?}"
                );
            }
        }
    }
}

/// The limit stands on its own axis: at it the other axis can still be dragged, and the axis at its limit stays there.
#[trial]
fn the_limit_clamps_one_axis_and_leaves_the_other_free() {
    for axis in [Axis::X, Axis::Y] {
        let mut rig = Rig::new(HandTool::new(overscroll()), overscroll(), None, DOCUMENT, 1.0);
        let (from, to) = gesture(axis, true, full_drag(axis));
        for _ in 0..5 {
            rig.drag(from, to, 7);
        }
        let at_limit = coord(rig.view().center, axis);
        assert!((at_limit - past_start(axis, 1.0)).abs() < SHOWN, "the {axis:?} drag stands at its limit: {at_limit}");
        // A shorter drag along the other axis, still inside its own limit.
        let (from, to) = gesture(across(axis), true, 400.0);
        let before = rig.view().center;
        rig.drag(from, to, 7);
        let after = rig.view().center;
        assert!(
            (coord(after, across(axis)) - (coord(before, across(axis)) - 400.0)).abs() < SHOWN,
            "the {axis:?} stands at its limit while the other pans: {before:?} -> {after:?}"
        );
        assert!((coord(after, axis) - at_limit).abs() < SHOWN, "and the {axis:?} stays at its limit: {after:?}");
    }
}

/// A document window's scroll bars cover the view's right and bottom edges: the Hand drag keeps its 100 points of the
/// image in the part of the view they leave, as the middle-button drag does, not under the bars.
#[trial]
fn a_hand_drag_keeps_the_100_points_clear_of_the_covered_edges() {
    const BAR: f32 = 16.0;
    let target = ViewTarget::new(DOCUMENT).covered(CoveredEdges::new(0.0, 0.0, BAR, BAR));
    for axis in [Axis::X, Axis::Y] {
        for middle_button in [false, true] {
            let mut rig = Rig::with_target(HandTool::new(overscroll()), overscroll(), None, target, 1.0);
            // Toward the start the image runs off the view's top-left, so the strip left in view is at the covered
            // bottom-right.
            let (from, to) = gesture(axis, true, full_drag(axis));
            for _ in 0..5 {
                if middle_button {
                    rig.middle_drag(from, to, 7);
                } else {
                    rig.drag(from, to, 7);
                }
            }
            let view = rig.view();
            let (centre_on_screen, centre) =
                if axis == Axis::X { (f64::from(view.rect.center().x), view.center.x) } else { (f64::from(view.rect.center().y), view.center.y) };
            // Where the image's start edge stands on screen, and where the bar's inner edge does.
            let image_start = centre_on_screen - centre * view.zoom;
            let uncovered_end = view_side(axis) - f64::from(BAR);
            let in_view = uncovered_end - image_start;
            assert!(
                (in_view - LEFT_IN_VIEW).abs() < SHOWN,
                "{axis:?}, middle button {middle_button}: {LEFT_IN_VIEW} points of the image stay clear of the bar, {in_view} did: {view:?}"
            );
        }
    }
}

/// Space held pans with the same Hand tool, and stops at the same limit.
#[trial]
fn the_space_held_hand_stops_at_the_same_limit_with_overscroll_on() {
    let navigation = overscroll();
    let mut rig = Rig::new(NoTool, navigation, Some(Momentary::new(navigation)), DOCUMENT, 1.0);
    let (from, to) = gesture(Axis::X, true, full_drag(Axis::X));
    rig.tick(FRAME, vec![pointer::moved(from)]);
    rig.tick(FRAME, vec![key_press(Key::Space, Modifiers::NONE)]);
    for _ in 0..5 {
        rig.press(from);
        rig.drag_to(from, to, 7, FRAME);
        rig.release(to, FRAME);
    }
    let got = rig.view().center.x;
    assert!((got - past_start(Axis::X, 1.0)).abs() < SHOWN, "Space's Hand stops 636.5 points past the image's left edge, it came to {got}");
}

/// The middle button pans the view too, and stops at the same limit.
#[trial]
fn the_middle_button_drag_stops_at_the_same_limit_with_overscroll_on() {
    let mut rig = Rig::new(NoTool, overscroll(), None, DOCUMENT, 1.0);
    let (from, to) = gesture(Axis::X, true, full_drag(Axis::X));
    for _ in 0..5 {
        rig.middle_drag(from, to, 7);
    }
    let got = rig.view().center.x;
    assert!((got - past_start(Axis::X, 1.0)).abs() < SHOWN, "the middle drag stops 636.5 points past the image's left edge, it came to {got}");
    assert!((rig.view().center.y - 1000.0).abs() < SHOWN, "the middle drag keeps the other axis: {:?}", rig.view());
}

/// An image smaller than the view (Fit Screen) can still be panned with Overscroll on: it is not centred, and it stops
/// with the same 100 points of it in view at the far edge.
#[trial]
fn a_document_smaller_than_the_view_can_still_be_panned_with_overscroll_on() {
    let small = Size::new(1000.0, 800.0);
    let mut rig = Rig::new(HandTool::new(overscroll()), overscroll(), None, small, 1.0);
    let before = rig.view().center;
    // A short drag: inside the limit, so the fitting image follows the pointer.
    let (from, to) = gesture(Axis::X, true, 400.0);
    rig.drag(from, to, 7);
    let panned = rig.view().center;
    assert!((panned.x - (before.x - 400.0)).abs() < SHOWN, "a fitting image pans with the pointer: {before:?} -> {panned:?}");
    // On past the limit: the same 100 points of the small image stay in view at the far edge.
    let (from, to) = gesture(Axis::X, true, full_drag(Axis::X));
    for _ in 0..3 {
        rig.drag(from, to, 7);
    }
    let at = rig.view().center;
    assert!((at.x - past_start(Axis::X, 1.0)).abs() < SHOWN, "and it stops there, not in the middle: {at:?}");
    assert!((at.y - before.y).abs() < SHOWN, "the axis nobody dragged stays: {before:?} -> {at:?}");
}

/// A mirrored view (View, Flip Horizontal) stops at the same limit: the pointer's drag moves the centre the mirror's
/// way, and the range is the document's own.
#[trial]
fn a_mirrored_view_stops_at_the_same_limit_with_overscroll_on() {
    let mut rig = Rig::new(HandTool::new(overscroll()), overscroll(), None, DOCUMENT, 1.0);
    let mut mirrored = rig.view();
    mirrored.flip_x = true;
    rig.view.set(mirrored);
    rig.tick(FRAME, Vec::new());
    // Dragging right moves the centre toward the document's end edge in a mirrored view.
    let (from, to) = gesture(Axis::X, true, full_drag(Axis::X));
    for _ in 0..5 {
        rig.drag(from, to, 7);
    }
    let got = rig.view().center.x;
    assert!(
        (got - past_end(Axis::X, DOCUMENT, 1.0)).abs() < SHOWN,
        "the mirrored drag stops 636.5 points past the image's end edge, it came to {got}"
    );
}

/// The limit holds inside one held drag, not only at its release: the pass where the pointer passes the biting point
/// stops there with the button still down, and the release keeps it there.
#[trial]
fn the_drag_stops_at_the_limit_while_the_button_is_still_down() {
    let mut rig = Rig::new(HandTool::new(overscroll()), overscroll(), None, DOCUMENT, 1.0);
    // One gesture: the centre comes to 100 document units from the image's left edge, inside the range.
    let (from, to) = gesture(Axis::X, true, full_drag(Axis::X));
    rig.drag(from, to, 7);
    assert!((rig.view().center.x - 100.0).abs() < SHOWN, "the first drag leaves the centre at 100: {:?}", rig.view().center);
    // A second gesture, held: the first half is still inside the range, the rest stops at the limit before any release.
    rig.press(from);
    let middle = egui::pos2(from.x + 700.0, from.y);
    rig.drag_to(from, middle, 4, FRAME);
    let inside = rig.view().center.x;
    assert!((inside - -600.0).abs() < SHOWN, "inside the range the held drag still follows the pointer: {inside}");
    rig.drag_to(middle, to, 4, FRAME);
    let held = rig.view().center.x;
    assert!((held - past_start(Axis::X, 1.0)).abs() < SHOWN, "the held drag stops at the limit, before its release: {held}");
    rig.release(to, FRAME);
    assert!((rig.view().center.x - held).abs() < SHOWN, "and the release keeps it there: {held} -> {}", rig.view().center.x);
}

/// The limit is the thumb's range on the x axis even when the pixels are not square (View, Pixel Aspect Ratio
/// Correction): at aspect 2 the drag stops where a thumb drag stops, at -318.25 document units on this canvas rather
/// than the -268.25 a margin not divided by the aspect would give.
#[trial]
fn an_aspect_corrected_drag_stops_where_the_thumb_does() {
    let mut rig = Rig::new(HandTool::new(overscroll()), overscroll(), None, DOCUMENT, 1.0);
    let mut corrected = rig.view();
    corrected.aspect = 2.0;
    rig.view.set(corrected);
    rig.tick(FRAME, Vec::new());
    let (from, to) = gesture(Axis::X, true, full_drag(Axis::X));
    for _ in 0..5 {
        rig.drag(from, to, 7);
    }
    let panned = rig.view().center.x;
    let thumb = thumb_centre_x(2.0);
    assert!((panned - thumb).abs() < SHOWN, "at aspect 2 the drag stops where the thumb does: drag {panned}, thumb {thumb}");
}

/// Where a thumb drag at the end of its track puts the view centre on the x axis, for the same canvas at the pixel
/// aspect `aspect`: the scroll bars' own extreme.
fn thumb_centre_x(aspect: f64) -> f64 {
    let start = CanvasView::new(VIEW, Point::new(DOCUMENT.width / 2.0, DOCUMENT.height / 2.0), 1.0).aspect(aspect);
    let view = Rc::new(Cell::new(start));
    let observed = Rc::clone(&view);
    let mut fixture = Fixture::new(move |ui| {
        let mut next = observed.get();
        let shown = Canvas::new("Document").document(DOCUMENT).navigation(overscroll()).view(next).show_at(ui, VIEW, |_, _| {});
        next = shown.output.view.unwrap_or(next);
        let doc = DocRect::from_origin_size(Point::ZERO, DOCUMENT);
        let _ = CanvasScrollbars::new("Scroll bars", Bind::bound(&mut next), doc).overscroll(true).document_chrome().show_at(ui, VIEW);
        observed.set(next);
    });
    fixture.room(VIEW.size()).settle();
    let track = fixture.by_label("Horizontal scroll bar").expect("the horizontal track").rect;
    let at = track.center();
    fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]);
    for step in 1..=20 {
        fixture.frame(vec![pointer::moved(at + egui::Vec2::new(-150.0 * step as f32, 0.0))]);
    }
    fixture.frame(vec![pointer::release(at + egui::Vec2::new(-3000.0, 0.0))]).settle();
    view.get().center.x
}

/// Overscroll off keeps today's clamp: the drag stops with the image's edge at the canvas edge, no pasteboard room.
#[trial]
fn overscroll_off_keeps_today_s_clamp_at_the_image_edges() {
    let off = options(|o| o.flick_panning = false);
    for axis in [Axis::X, Axis::Y] {
        let mut rig = Rig::new(HandTool::new(off), off, None, DOCUMENT, 1.0);
        let (from, to) = gesture(axis, true, full_drag(axis));
        for _ in 0..5 {
            rig.drag(from, to, 7);
        }
        let half = view_side(axis) / 2.0;
        let got = coord(rig.view().center, axis);
        assert!((got - half).abs() < SHOWN, "{axis:?} with Overscroll off stops at the image edge: {got}");
    }
}

/// A turned view stops at its own limit (photocraft#18745): 100 points of the turned document's screen-aligned bounds
/// stay in view, where the level view's limit would not apply.
#[trial]
fn a_turned_view_stops_with_100_points_of_its_turned_bounds_in_view() {
    let mut rig = Rig::new(HandTool::new(overscroll()), overscroll(), None, DOCUMENT, 1.0);
    let mut turned = rig.view();
    turned.rotation = 30.0;
    rig.view.set(turned);
    rig.tick(FRAME, Vec::new());
    let (from, to) = gesture(Axis::X, true, full_drag(Axis::X));
    for _ in 0..5 {
        rig.drag(from, to, 7);
    }
    let view = rig.view();
    let bounds = Rect::from_points(&view.quad(DocRect::from_origin_size(Point::ZERO, DOCUMENT)));
    let kept = bounds.intersect(view.rect).width();
    assert!((f64::from(kept) - LEFT_IN_VIEW).abs() <= SHOWN, "the turned bounds keep {kept} points in view");
}

/// A flick released at the limit stays there, as the same release does with Flick Panning off (photocraft#32944).
#[trial]
fn a_flick_released_at_the_limit_stays_there_with_flick_panning_on_and_off() {
    for flick in [true, false] {
        let label = if flick { "Flick Panning on" } else { "Flick Panning off" };
        let navigation = options(|o| (o.overscroll, o.flick_panning) = (true, flick));
        let mut rig = Rig::new(HandTool::new(navigation), navigation, None, DOCUMENT, 1.0);
        let (from, to) = gesture(Axis::X, true, full_drag(Axis::X));
        // Five fast drags: the drag stands at the limit, and the pointer is still moving at the release.
        for _ in 0..5 {
            rig.press(from);
            rig.drag_to(from, to, 4, FRAME);
            rig.release(to, FRAME);
        }
        let at_release = rig.view().center.x;
        for _ in 0..30 {
            rig.tick(FRAME, Vec::new());
        }
        let after = rig.view().center.x;
        assert!((after - past_start(Axis::X, 1.0)).abs() < SHOWN, "{label}: the view stands at the drag's limit: {after}");
        assert_eq!(after, at_release, "{label}: the release moves it no further: {at_release} -> {after}");
    }
}

/// A flick released inside the limits glides to the limit of the axis that reaches it, without passing it or bouncing,
/// and runs on along the other axis (photocraft#32944).
#[trial]
fn a_glide_stops_at_the_limit_of_one_axis_and_runs_on_along_the_other() {
    let navigation = options(|o| o.overscroll = true);
    let mut rig = Rig::new(HandTool::new(navigation), navigation, None, DOCUMENT, 1.0);
    let from = Pos2::new(1100.0, 600.0);
    let to = Pos2::new(400.0, 400.0);
    rig.press(from);
    rig.drag_to(from, to, 8, FRAME);
    rig.tick(FRAME, vec![pointer::release(to)]);
    let limit = past_end(Axis::X, DOCUMENT, 1.0);
    let mut last = rig.view().center;
    assert!(last.x < limit - 100.0, "the release is well inside the limit: {last:?}");
    let mut at_limit = None;
    for _ in 0..150 {
        rig.tick(FRAME, Vec::new());
        let center = rig.view().center;
        assert!(center.x < limit + SHOWN, "the glide does not pass the limit {limit}: {center:?}");
        assert!(center.x >= last.x, "and does not bounce off it: {last:?} -> {center:?}");
        if at_limit.is_none() && center.x > limit - SHOWN {
            at_limit = Some(center);
        }
        last = center;
    }
    let at_limit = at_limit.expect("the glide reaches the limit");
    assert!(last.y > at_limit.y + 50.0, "the other axis glides on: {at_limit:?} -> {last:?}");
    assert!(last.y < past_end(Axis::Y, DOCUMENT, 1.0) - SHOWN, "and ends inside its own limit: {last:?}");
}

/// A glide inside the limits runs as far in a window whose scroll bars cover two edges as without them. The center
/// passes zero at a fractional zoom, where measuring the limit in the uncovered part rounds it (photocraft#32944).
#[trial]
fn a_glide_inside_the_limits_runs_as_far_beside_covered_edges() {
    let navigation = options(|o| o.overscroll = true);
    let glided = |covered: CoveredEdges, rotation: f64| {
        let target = ViewTarget::new(DOCUMENT).covered(covered);
        let mut rig = Rig::with_target(HandTool::new(navigation), navigation, None, target, 1.3);
        let mut start = rig.view();
        (start.center.x, start.rotation) = (60.0, rotation);
        rig.view.set(start);
        let (from, to) = (Pos2::new(620.0, 400.0), Pos2::new(700.0, 400.0));
        rig.press(from);
        rig.drag_to(from, to, 8, FRAME);
        rig.tick(FRAME, vec![pointer::release(to)]);
        let released = rig.view().center;
        for _ in 0..90 {
            rig.tick(FRAME, Vec::new());
        }
        (rig.view().center - released).hypot()
    };
    for rotation in [0.0, 30.0] {
        let (open, beside_bars) = (glided(CoveredEdges::default(), rotation), glided(CoveredEdges::new(0.0, 0.0, 16.0, 16.0), rotation));
        assert!(open > 50.0, "turned {rotation}: the flick glides: {open}");
        assert!((beside_bars - open).abs() < SHOWN, "turned {rotation}: {beside_bars} beside the bars, {open} without them");
    }
}

/// With Overscroll on the wheel stops at the scroll bars' range, the same limit as the Hand drag (craft-libs#4702).
#[trial]
fn a_wheel_scroll_with_overscroll_on_stops_at_the_scroll_bar_range() {
    let mut rig = Rig::new(HandTool::new(overscroll()), overscroll(), None, DOCUMENT, 1.0);
    rig.tick(FRAME, vec![pointer::moved(VIEW.center())]);
    for _ in 0..10 {
        rig.tick(FRAME, vec![pointer::wheel_lines(20.0)]);
    }
    let got = rig.view().center.y;
    let limit = past_start(Axis::Y, 1.0);
    assert!((got - limit).abs() <= SHOWN, "the wheel stops at the drag's limit: {got} against {limit}");
}

/// One wheel line up with Alt held, which zooms in about the pointer.
fn alt_wheel() -> Event {
    Event::MouseWheel {
        unit: MouseWheelUnit::Line,
        delta: Vec2::new(0.0, 1.0),
        phase: TouchPhase::Move,
        modifiers: Modifiers::ALT,
        source: MouseWheelSource::Wheel,
    }
}

/// A flick released after a wheel zoom during the drag glides on at the wheel's zoom.
#[trial]
fn a_flick_after_a_wheel_zoom_during_the_drag_glides_at_the_new_zoom() {
    let navigation = options(|o| (o.overscroll, o.flick_panning, o.animated_zoom) = (true, true, false));
    let mut rig = Rig::new(HandTool::new(navigation), navigation, None, DOCUMENT, 1.0);
    let (from, middle, to) = (Pos2::new(900.0, 400.0), Pos2::new(860.0, 400.0), Pos2::new(700.0, 400.0));
    rig.press(from);
    rig.drag_to(from, middle, 2, FRAME);
    rig.tick(FRAME, vec![alt_wheel()]);
    let zoomed = rig.view().zoom;
    assert!(zoomed > 1.0, "the wheel zooms during the drag: {zoomed}");
    rig.drag_to(middle, to, 8, FRAME);
    let dragged = rig.view();
    rig.tick(FRAME, vec![pointer::release(to)]);
    for _ in 0..30 {
        rig.tick(FRAME, Vec::new());
    }
    let glided = rig.view();
    assert!(glided.center.x > dragged.center.x + 10.0, "the flick glides on: {dragged:?} -> {glided:?}");
    assert!((glided.zoom - zoomed).abs() < 1e-9, "at the wheel's zoom {zoomed}: {glided:?}");
}

/// Escape during a Hand drag puts back the view of the press, also after a wheel zoom during the drag.
#[trial]
fn escape_after_a_wheel_zoom_during_a_hand_drag_restores_the_press_view() {
    let navigation = options(|o| (o.overscroll, o.flick_panning, o.animated_zoom) = (true, false, false));
    let mut rig = Rig::new(HandTool::new(navigation), navigation, None, DOCUMENT, 1.0);
    let pressed = rig.view();
    let (from, to) = (Pos2::new(900.0, 400.0), Pos2::new(800.0, 400.0));
    rig.press(from);
    rig.drag_to(from, to, 3, FRAME);
    rig.tick(FRAME, vec![alt_wheel()]);
    rig.drag_to(to, from, 3, FRAME);
    assert!(rig.view().zoom > 1.0, "the drag keeps the wheel's zoom: {:?}", rig.view());
    rig.tick(FRAME, vec![key_press(Key::Escape, Modifiers::NONE)]);
    assert_eq!(rig.view(), pressed, "Escape restores the view of the press");
}

/// A wheel scroll during a Hand drag stays when the drag goes on: a sideways move after it changes only the horizontal
/// position.
#[trial]
fn a_wheel_scroll_during_a_hand_drag_stays_when_the_drag_goes_on() {
    let navigation = options(|o| (o.overscroll, o.flick_panning, o.eased_wheel) = (true, false, false));
    let mut rig = Rig::new(HandTool::new(navigation), navigation, None, DOCUMENT, 1.0);
    let (from, middle, to) = (Pos2::new(900.0, 400.0), Pos2::new(800.0, 400.0), Pos2::new(700.0, 400.0));
    rig.press(from);
    rig.drag_to(from, middle, 3, FRAME);
    let panned = rig.view();
    rig.tick(FRAME, vec![pointer::wheel_lines(-2.0)]);
    let scrolled = rig.view();
    assert!(scrolled.center.y > panned.center.y + SHOWN, "the wheel scrolls during the drag: {panned:?} -> {scrolled:?}");
    rig.drag_to(middle, to, 3, FRAME);
    rig.release(to, FRAME);
    let released = rig.view();
    assert!((released.center.y - scrolled.center.y).abs() < SHOWN, "the scroll stays: {scrolled:?} -> {released:?}");
    assert!((released.center.x - scrolled.center.x - 100.0).abs() < SHOWN, "and the drag pans on from it: {scrolled:?} -> {released:?}");
}

/// A wheel scroll while the drag stands half a device pixel off stays when the button is released at the same place.
#[trial]
fn a_wheel_scroll_at_a_half_pixel_drag_offset_stays_after_release() {
    let navigation = options(|o| (o.overscroll, o.flick_panning, o.eased_wheel) = (true, false, false));
    for (pixels_per_point, offset) in [(1.0, 10.5), (1.25, 34.0)] {
        let mut rig = Rig::new(HandTool::new(navigation), navigation, None, DOCUMENT, 1.0);
        rig.fixture.pixels_per_point(pixels_per_point).settle();
        let from = Pos2::new(900.0, 400.0);
        let to = from + Vec2::new(0.0, offset);
        rig.press(from);
        rig.drag_to(from, to, 1, FRAME);
        let dragged = rig.view();
        rig.tick(FRAME, vec![pointer::wheel_lines(-1.0)]);
        let scrolled = rig.view();
        assert!(scrolled.center.y > dragged.center.y, "at {pixels_per_point} px/pt, the wheel scrolls down during the drag");
        rig.release(to, FRAME);
        let released = rig.view();
        assert!(
            (released.center - scrolled.center).hypot() < 0.1,
            "at {pixels_per_point} px/pt, the release keeps the scrolled view: {scrolled:?} -> {released:?}"
        );
    }
}

/// An app that keeps the view's center in single precision rounds it after every frame. Far from the origin at a high
/// zoom that rounding is not a scroll, and it does not add up in the drag.
#[trial]
fn a_hand_drag_ignores_the_rounding_of_a_center_kept_in_single_precision() {
    let navigation = overscroll();
    let drag = |rounds: bool| {
        let mut rig = Rig::new(HandTool::new(navigation), navigation, None, Size::new(60_000.0, 40_000.0), 90.0);
        let (from, by) = (Pos2::new(900.0, 400.0), Vec2::new(-7.3, 3.7));
        rig.press(from);
        let mut shown = rig.view();
        for step in 1..=60 {
            if rounds {
                let mut kept = shown;
                kept.center = Point::new(f64::from(shown.center.x as f32), f64::from(shown.center.y as f32));
                rig.view.set(kept);
            }
            rig.tick(FRAME, vec![pointer::moved(from + by * step as f32)]);
            shown = rig.view();
        }
        shown.center
    };
    let (exact, rounded) = (drag(false), drag(true));
    assert!((exact.x - 30_000.0).abs() > 4.0, "setup: the drag pans the view: {exact:?}");
    assert!((exact - rounded).hypot() * 90.0 < 0.01, "the drag pans by the pointer's distance: {exact:?} -> {rounded:?}");
}

/// Subpixel Hand moves add up while wheel scrolls move the view along the same axis.
#[trial]
fn a_hand_drag_keeps_subpixel_motion_during_consecutive_wheel_scrolls() {
    let navigation = options(|o| (o.overscroll, o.flick_panning, o.eased_wheel) = (true, false, false));
    let scroll = |drag| {
        let mut rig = Rig::new(HandTool::new(navigation), navigation, None, DOCUMENT, 1.0);
        let (from, to) = (Pos2::new(900.0, 400.0), Pos2::new(900.0, 440.0));
        rig.press(from);
        rig.drag_to(from, to, 2, FRAME);
        for step in 1..=5 {
            let mut events = Vec::new();
            if drag {
                events.push(pointer::moved(to + Vec2::new(0.0, step as f32 * 0.4)));
            }
            events.push(pointer::wheel_lines(-1.0));
            rig.tick(FRAME, events);
        }
        rig.view().center.y
    };
    let (scrolled, dragged) = (scroll(false), scroll(true));
    assert!((scrolled - dragged - 2.0).abs() < 0.25, "five moves of 0.4 points pan two pixels: {scrolled} -> {dragged}");
}

/// With Overscroll off, the view stays at the edge while the pointer is still past where it reached the edge.
/// A wheel scroll along the other screen axis keeps that behavior in upright and turned views.
#[trial]
fn a_hand_drag_that_comes_back_from_past_the_edge_stays_at_the_edge() {
    let off = options(|o| (o.overscroll, o.flick_panning, o.eased_wheel) = (false, false, false));
    for rotation in [0.0, 30.0] {
        for scroll in [false, true] {
            let mut rig = Rig::new(HandTool::new(off), off, None, DOCUMENT, 1.0);
            let mut start = rig.view();
            start.rotation = rotation;
            rig.view.set(start);
            let (from, to) = gesture(Axis::X, true, full_drag(Axis::X));
            rig.press(from);
            rig.drag_to(from, to, 7, FRAME);
            let at_edge = rig.view();
            if scroll {
                rig.tick(FRAME, vec![pointer::wheel_lines(-2.0)]);
            }
            let scrolled = rig.view();
            let wheel = at_edge.map_vec(scrolled.center - at_edge.center);
            assert_eq!(f64::from(wheel.y) > SHOWN, scroll, "The wheel scrolls down when used.");
            let back = to - Vec2::new(200.0, 0.0);
            rig.drag_to(to, back, 4, FRAME);
            let returned = rig.view();
            let horizontal = at_edge.map_vec(returned.center - at_edge.center).x;
            let vertical = scrolled.map_vec(returned.center - scrolled.center).y;
            assert!(f64::from(horizontal.abs()) < SHOWN, "The view stays at the edge at {rotation} degrees.");
            assert!(f64::from(vertical.abs()) < SHOWN, "The view keeps the vertical scroll at {rotation} degrees.");
            rig.release(back, FRAME);
        }
    }
}

/// A turn or a flip the app makes during a Hand drag stays, and the drag pans on in the changed view.
#[trial]
fn a_hand_drag_continues_from_an_app_turn_or_flip() {
    for (rotation, flip_x) in [(30.0, false), (0.0, true)] {
        let mut rig = Rig::new(HandTool::new(overscroll()), overscroll(), None, DOCUMENT, 1.0);
        let from = Pos2::new(900.0, 400.0);
        let held = from + Vec2::new(-40.0, 20.0);
        rig.press(from);
        rig.drag_to(from, held, 2, FRAME);
        let mut changed = rig.view();
        changed.rotation = rotation;
        changed.flip_x = flip_x;
        rig.view.set(changed);
        let to = held + Vec2::new(-60.0, 30.0);
        rig.drag_to(held, to, 3, FRAME);
        let dragged = rig.view();
        rig.release(to, FRAME);
        for view in [dragged, rig.view()] {
            assert!((view.rotation - rotation).abs() < 1e-6, "The view keeps the app's rotation.");
            assert_eq!(view.flip_x, flip_x, "The view keeps the app's flip state.");
            let panned = changed.map_vec(changed.center - view.center);
            assert!(f64::from((panned - (to - held)).length()) < SHOWN, "The view pans by the pointer's movement after the app changes it.");
        }
    }
}

/// An Alt-wheel zoom during a Hand drag at the overscroll limit persists through the drag that follows it, and that
/// drag still stops at the limit at the new zoom (photocraft#35359). The held drag stands at the limit, so a drag
/// that recomputes from the press would lose the zoom, and one that ignores the limit would pass it.
#[trial]
fn alt_wheel_zoom_persists_during_a_hand_drag_at_the_overscroll_limit() {
    let mut rig = Rig::new(HandTool::new(overscroll()), overscroll(), None, DOCUMENT, 1.0);
    let (from, to) = gesture(Axis::X, true, full_drag(Axis::X));
    // The first drag leaves the centre at 100.
    rig.drag(from, to, 7);
    assert!((rig.view().center.x - 100.0).abs() < SHOWN, "The first drag leaves the centre at 100.");
    rig.press(from);
    rig.drag_to(from, to, 7, FRAME);
    let at_limit = rig.view().center.x;
    assert!((at_limit - past_start(Axis::X, 1.0)).abs() < SHOWN, "The held drag reaches the limit.");
    rig.tick(FRAME, vec![alt_wheel()]);
    let zoomed = rig.view();
    assert!(zoomed.zoom > 1.0, "The Alt-wheel zooms while the drag is held.");
    let limit = past_start(Axis::X, zoomed.zoom);
    let further = to + Vec2::new(50.0, 0.0);
    rig.drag_to(to, further, 3, FRAME);
    let dragged = rig.view();
    assert!((dragged.zoom - zoomed.zoom).abs() < 1e-9, "The drag keeps the wheel's zoom.");
    assert!((dragged.center.x - limit).abs() < SHOWN, "The drag reaches the limit {limit} at the new zoom: {dragged:?}");
    rig.release(further, FRAME);
    let released = rig.view();
    assert!((released.zoom - zoomed.zoom).abs() < 1e-9, "The release keeps the wheel's zoom.");
    assert!((released.center.x - limit).abs() < SHOWN, "The release stays at the limit {limit}: {released:?}");
}

/// A press that interrupts a zoom ease takes over from the displayed zoom, and the drags that follow keep the
/// cumulative whole-device-pixel rounding of the press: two moves of 10.4 points pan 10 then 21 points in total, not
/// 10 then 10. The first drag emits the displayed zoom; mistaking that own emission for a fresh zoom would reset the
/// anchor to the last pointer and lose the second move's fraction.
#[trial]
fn a_hand_drag_interrupting_a_zoom_ease_keeps_cumulative_whole_pixel_rounding() {
    let navigation = options(|o| (o.overscroll, o.flick_panning, o.animated_zoom) = (true, false, true));
    let mut rig = Rig::new(HandTool::new(navigation), navigation, None, DOCUMENT, 1.0);
    rig.ease_to(2.0);
    let from = Pos2::new(500.0, VIEW.center().y);
    let first = from + Vec2::new(10.4, 0.0);
    let second = from + Vec2::new(20.8, 0.0);
    rig.press(from);
    rig.drag_to(from, first, 1, FRAME);
    let after_first = rig.view();
    assert!(after_first.zoom > 1.0 && after_first.zoom < 2.0, "the press interrupts the ease at the displayed zoom: {after_first:?}");
    rig.drag_to(first, second, 1, FRAME);
    let after_second = rig.view();
    assert!((after_second.zoom - after_first.zoom).abs() < 1e-9, "the second drag keeps the interrupted zoom: {after_first:?} -> {after_second:?}");
    let want = after_first.center.x - 11.0 / after_first.zoom;
    assert!(
        (after_second.center.x - want).abs() < 0.25,
        "the second drag rounds from the press: {after_first:?} -> {after_second:?}, want centre x {want}"
    );
    rig.release(second, FRAME);
    let released = rig.view();
    assert!((released.zoom - after_first.zoom).abs() < 1e-9, "the release keeps the interrupted zoom: {after_first:?} -> {released:?}");
    assert!((released.center.x - want).abs() < 0.25, "the release rounds from the press too: {after_second:?} -> {released:?}, want centre x {want}");
}
