//! The shortest drag that draws a slice, measured on screen (storytold/photocraft#26614).

use super::*;
use craft_behavior::CanvasView;
use craft_ui::testing::{ToolFixture, pointer, trial};
use egui::{Pos2, vec2};

/// The Slice tool over `items` on a canvas at `zoom`.
fn slicing(zoom: f64, items: &[SliceItem]) -> ToolFixture<SliceTool> {
    let mut tool = SliceTool::new();
    tool.mode(SliceMode::Slice).items(items);
    ToolFixture::with_view("Slices", tool, move |room| CanvasView::new(room, Point::ZERO, zoom), |_, _| {})
}

/// The events of a drag by `by` screen points from a whole screen point inside the canvas, so the travel is exact.
fn dragged(fixture: &mut ToolFixture<SliceTool>, by: egui::Vec2) -> Vec<SliceEvent> {
    dragged_from(fixture, vec2(40.0, 40.0), by)
}

/// The events of a drag by `by` screen points from `offset` past a whole screen point at the canvas's corner.
fn dragged_from(fixture: &mut ToolFixture<SliceTool>, offset: egui::Vec2, by: egui::Vec2) -> Vec<SliceEvent> {
    let from: Pos2 = fixture.canvas().rect.min.round() + offset;
    fixture.drag_from(from, by);
    fixture.tool_mut().take_events()
}

/// The slice the events commit.
fn committed(events: &[SliceEvent]) -> Option<Rect> {
    events.iter().find_map(|event| match event {
        SliceEvent::Draw(EditEvent::Commit { after, .. }) => Some(*after),
        _ => None,
    })
}

/// A drag of one, two or three screen points reports no `Draw` event, so the app makes no slice and no history step,
/// and a drag of four on either axis commits a slice. Zoomed out, three points span twelve document pixels; zoomed in,
/// four span half of one.
#[trial]
fn a_drag_draws_a_slice_past_three_screen_points_at_any_zoom() {
    for zoom in [0.25, 1.0, 8.0] {
        for (x, y) in [(1.0, 1.0), (2.0, 0.0), (0.0, 3.0), (3.0, 3.0), (-3.0, -3.0)] {
            let events = dragged(&mut slicing(zoom, &[]), vec2(x, y));
            assert!(events.iter().all(|event| !matches!(event, SliceEvent::Draw(_))), "zoom {zoom}, drag ({x}, {y}): {events:?}");
            assert!(events.iter().any(|event| matches!(event, SliceEvent::Select { .. })), "zoom {zoom}, drag ({x}, {y}): {events:?}");
        }
        for (x, y) in [(4.0, 4.0), (4.0, 0.5), (0.5, 4.0), (-4.0, -4.0)] {
            let events = dragged(&mut slicing(zoom, &[]), vec2(x, y));
            let slice = committed(&events);
            assert!(slice.is_some_and(|rect| rect.width() > 0.0 && rect.height() > 0.0), "zoom {zoom}, drag ({x}, {y}): {events:?}");
        }
    }
}

/// A drag the slop swallows is a click: it selects the slice under the point, also where the drag spans many document
/// pixels.
#[trial]
fn a_short_drag_selects_the_slice_under_the_point() {
    // A slice that lies under every point of the canvas.
    let items = [SliceItem::new(1, Some(7), Rect::new(-1e6, -1e6, 1e6, 1e6), SliceOrigin::User)];
    for zoom in [0.25, 1.0] {
        let events = dragged(&mut slicing(zoom, &items), vec2(3.0, 3.0));
        assert!(events.iter().any(|event| matches!(event, SliceEvent::Select { number: Some(1), .. })), "zoom {zoom}: {events:?}");
    }
}

/// A press between screen points does not move the boundary: the travel is measured from the press itself, so the
/// rounding of the press's way into the document and back does not turn a three-point drag into a slice.
#[trial]
fn a_three_point_drag_from_a_fractional_press_draws_no_slice() {
    for zoom in [0.3, 1.0, 3.0, 8.0] {
        for tenth in 1..10u8 {
            let offset = vec2(40.0, 40.0) + egui::Vec2::splat(f32::from(tenth) / 10.0);
            for by in [vec2(3.0, 3.0), vec2(-3.0, -3.0)] {
                let events = dragged_from(&mut slicing(zoom, &[]), offset, by);
                assert!(events.iter().all(|event| !matches!(event, SliceEvent::Draw(_))), "zoom {zoom}, press {offset:?}, drag {by:?}: {events:?}");
            }
        }
    }
}

/// A drag that went past the slop stays a drag when it comes back inside it, also where the way out drew no rectangle
/// yet (a move straight along one axis from a whole pixel has no height).
#[trial]
fn a_drag_that_left_the_slop_along_one_axis_draws_when_it_comes_back() {
    let mut fixture = slicing(1.0, &[]);
    let from: Pos2 = fixture.canvas().rect.min.round() + vec2(40.0, 40.0);
    fixture.press_at(from).move_to(from + vec2(10.0, 0.0)).move_to(from + vec2(2.5, 2.5)).release_at(from + vec2(2.5, 2.5));
    let events = fixture.tool_mut().take_events();
    assert!(committed(&events).is_some_and(|rect| rect.width() > 0.0 && rect.height() > 0.0), "{events:?}");
}

/// The way out and back may fall within one pass of the host: the tool still sees it, so the release draws.
#[trial]
fn a_drag_out_and_back_within_one_pass_draws_a_slice() {
    let mut fixture = slicing(1.0, &[]);
    let from: Pos2 = fixture.canvas().rect.min.round() + vec2(40.0, 40.0);
    fixture.press_at(from);
    fixture.fixture().frame(vec![pointer::moved(from + vec2(10.0, 10.0)), pointer::moved(from + vec2(2.5, 2.5))]);
    fixture.release_at(from + vec2(2.5, 2.5));
    let events = fixture.tool_mut().take_events();
    assert!(committed(&events).is_some_and(|rect| rect.width() > 0.0 && rect.height() > 0.0), "{events:?}");
}

/// The host hands the tool the moves inside the click slop too, so a press in the band at the canvas edge that only
/// jitters inside the slop does not ask the app to scroll; a drag past the slop does.
#[trial]
fn a_click_near_the_canvas_edge_does_not_scroll_the_view() {
    use craft_ui::canvas::{Canvas, ToolHost, tool_pass};
    use craft_ui::contract::ShowContainer as _;
    use craft_ui::runtime::access::Role;
    use craft_ui::testing::Fixture;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    let mut tool = SliceTool::new();
    tool.mode(SliceMode::Slice);
    let tool = Rc::new(RefCell::new(tool));
    let scrolls = Rc::new(Cell::new(0_usize));
    let (hosted, seen) = (Rc::clone(&tool), Rc::clone(&scrolls));
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let view = CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
        let mut reply = None;
        let _ = Canvas::new("Document").view(view).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                reply = Some(ToolHost::new().run(ui, &pass, &mut *hosted.borrow_mut()));
            }
        });
        seen.set(seen.get() + usize::from(reply.unwrap_or_default().past_edge.is_some()));
    });
    fixture.settle();
    let canvas = fixture.by_role(Role::CANVAS)[0].rect;
    // Inside the edge band, off the corner.
    let at = Pos2::new(canvas.right() - 8.0, canvas.center().y);
    fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]);
    fixture.frame(vec![pointer::moved(at + vec2(1.0, 0.0))]).frame(vec![pointer::moved(at)]);
    assert_eq!(scrolls.get(), 0, "a press that stays inside the click slop never scrolls");
    fixture.frame(vec![pointer::release(at)]).frame(Vec::new());

    fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]);
    fixture.frame(vec![pointer::moved(at + vec2(20.0, 0.0))]);
    assert!(scrolls.get() > 0, "a drag past the slop into the band scrolls");
    fixture.frame(vec![pointer::release(at + vec2(20.0, 0.0))]).frame(Vec::new());
}

/// The travel is the pointer's own: a view that pans under a held, still pointer moves the document point under it
/// (half a pixel here, four screen points at 800 %), and the release is still a click. A pointer that then goes past
/// the slop draws.
#[trial]
fn a_view_that_pans_under_a_still_pointer_draws_no_slice() {
    use std::cell::Cell;
    use std::rc::Rc;

    // Inside the fixture's document, so the canvas shows the view as given.
    let middle = Point::new(600.0, 450.0);
    let centre = Rc::new(Cell::new(middle));
    let shown = Rc::clone(&centre);
    let mut tool = SliceTool::new();
    tool.mode(SliceMode::Slice);
    let mut fixture = ToolFixture::with_view("Slices", tool, move |room| CanvasView::new(room, shown.get(), 8.0), |_, _| {});
    let from: Pos2 = fixture.canvas().rect.min.round() + vec2(40.0, 40.0);

    fixture.press_at(from);
    centre.set(middle + (0.5, 0.5));
    fixture.move_to(from).release_at(from);
    let events = fixture.tool_mut().take_events();
    assert!(events.iter().all(|event| !matches!(event, SliceEvent::Draw(_))), "{events:?}");
    assert!(events.iter().any(|event| matches!(event, SliceEvent::Select { .. })), "{events:?}");

    fixture.press_at(from);
    centre.set(middle);
    fixture.move_to(from + vec2(4.0, 4.0)).release_at(from + vec2(4.0, 4.0));
    let events = fixture.tool_mut().take_events();
    assert!(committed(&events).is_some_and(|rect| rect.width() > 0.0 && rect.height() > 0.0), "{events:?}");
}

/// The host hands the tool the moves inside the click slop too: they leave what the tool shows as it was at the
/// press, so a click that jitters previews no slice the release will not draw. Zoomed out, two points span eight
/// document pixels. Past the slop the preview follows the pointer.
#[trial]
fn a_press_that_jitters_inside_the_slop_shows_no_preview() {
    use craft_ui::runtime::access::Role;

    let mut fixture = slicing(0.25, &[]);
    let from: Pos2 = fixture.canvas().rect.min.round() + vec2(40.0, 40.0);
    let shown = |fixture: &mut ToolFixture<SliceTool>| -> Vec<egui::Rect> {
        fixture.fixture().by_role(Role::GRAPHICS_OBJECT).iter().map(|target| target.rect).collect()
    };
    fixture.press_at(from);
    let pressed = shown(&mut fixture);
    fixture.move_to(from + vec2(2.0, 2.0));
    assert_eq!(shown(&mut fixture), pressed, "a move inside the slop changes nothing shown");
    fixture.move_to(from + vec2(10.0, 10.0));
    assert_ne!(shown(&mut fixture), pressed, "a move past the slop shows the new slice");
    fixture.release_at(from + vec2(10.0, 10.0));
}

/// A press between pixels rounds outward to one pixel, but it is still a click: while the pointer stays inside the
/// slop the tool paints what it paints with no press, and shows no size. Past the slop it paints the new slice.
#[trial]
fn a_click_between_pixels_shows_no_preview() {
    use craft_ui::runtime::access::Role;

    let mut fixture = slicing(8.0, &[]);
    let from: Pos2 = fixture.canvas().rect.min.round() + vec2(40.3, 40.3);
    fixture.fixture().frame(vec![pointer::moved(from)]);
    let resting = fixture.fixture().frame_shapes().len();
    fixture.press_at(from);
    assert_eq!(fixture.fixture().frame_shapes().len(), resting, "a press inside the slop paints no slice");
    assert!(fixture.fixture().by_role(Role::GRAPHICS_OBJECT).is_empty(), "a press inside the slop shows no size");
    fixture.move_to(from + vec2(10.0, 10.0));
    assert!(fixture.fixture().frame_shapes().len() > resting, "a drag past the slop paints the new slice");
    fixture.release_at(from + vec2(10.0, 10.0));
}

/// Fixed Size is drawn from the press, so its preview follows the pointer inside the slop too: a move up and left of
/// the press turns the slice that way, and the release commits the slice that was shown.
#[trial]
fn a_fixed_size_preview_follows_the_pointer_inside_the_slop() {
    use craft_behavior::geometry::Constraint;
    use craft_ui::runtime::access::Role;

    let mut tool = SliceTool::new();
    tool.mode(SliceMode::Slice).settings(SliceToolSettings::new(Constraint::Size(20.0, 10.0)));
    // At 100 % with the document's origin at the room's corner, so a document point is the corner plus the point.
    let view = |room: egui::Rect| CanvasView::new(room, Point::new(f64::from(room.width()) / 2.0, f64::from(room.height()) / 2.0), 1.0);
    let mut fixture = ToolFixture::with_view("Slices", tool, view, |_, _| {});
    let corner = fixture.canvas().rect.min;
    let from: Pos2 = corner + vec2(40.5, 40.5);
    let shown = |fixture: &mut ToolFixture<SliceTool>| fixture.fixture().by_role(Role::GRAPHICS_OBJECT).first().map(|target| target.rect);

    fixture.press_at(from);
    let pressed = shown(&mut fixture);
    fixture.move_to(from + vec2(-1.0, -1.0));
    let moved = shown(&mut fixture);
    assert!(
        pressed.zip(moved).is_some_and(|(pressed, moved)| moved.left() < pressed.left() && moved.top() < pressed.top()),
        "{pressed:?} then {moved:?}"
    );
    fixture.release_at(from + vec2(-1.0, -1.0));
    let slice = committed(&fixture.tool_mut().take_events());
    let on_screen =
        slice.map(|rect| egui::Rect::from_min_size(corner + vec2(rect.x0 as f32, rect.y0 as f32), vec2(rect.width() as f32, rect.height() as f32)));
    assert!(
        on_screen.zip(moved).is_some_and(|(rect, moved)| (rect.min - moved.min).length() < 1.0 && (rect.size() - moved.size()).length() < 1.0),
        "the release commits the slice that was shown: {slice:?}, {moved:?}"
    );
}
