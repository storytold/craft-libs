//! A document that does not start at zero (`ViewTarget::over`): the canvas shows and scrolls it as it does the same
//! document at zero.

use craft_behavior::CanvasView;
use craft_behavior::kurbo::{Point, Rect as DocRect, Vec2 as DocVec};
use craft_host::target::Os;
use craft_ui::canvas::{
    Autoscroll, Canvas, NavigationOptions, PageKey, ToolHost, ViewCommands, ViewRequest, ViewTarget, ZoomTool, canvas_space, tool_pass,
};
use craft_ui::contract::ShowContainer as _;
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Event, Key, Modifiers, Pos2, Rect, Vec2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::tools::options;

const PC: Os = Os::Windows;
const ROOM: Vec2 = vec2(800.0, 600.0);
const AT_ZERO: DocRect = DocRect::new(0.0, 0.0, 3000.0, 2000.0);
/// Where the shifted document starts: above and left of zero, so a canvas that fits or clamps to a document at zero
/// shows another part of it.
const SHIFT: DocVec = DocVec::new(-700.0, -1300.0);

/// A canvas over a document with the Zoom tool, and the view it shows.
struct Rig {
    fixture: Fixture,
    view: Rc<Cell<CanvasView>>,
}

impl Rig {
    /// The canvas over `document` under `navigation`, whose view starts at `start`; `queued` runs once.
    fn new(document: DocRect, navigation: NavigationOptions, start: CanvasView, queued: Option<ViewCommands>) -> Self {
        let view = Rc::new(Cell::new(start));
        let shown = Rc::clone(&view);
        let queue = Cell::new(queued);
        let tool = RefCell::new(ZoomTool::new(navigation));
        let mut fixture = Fixture::new(move |ui| {
            let given = shown.get();
            let requests: Vec<ViewRequest> = queue.take().map(ViewRequest::Place).into_iter().collect();
            let mut replied = None;
            let canvas = Canvas::new("Document").document(ViewTarget::over(document)).navigation(navigation).queued(&requests).view(given);
            let canvas = canvas.show(ui, |ui, body| {
                if let Some(space) = canvas_space(&body.env) {
                    assert_eq!(space.document_bounds(), Some(document), "the body sees the document");
                }
                if let Some(pass) = tool_pass(&body.env) {
                    replied = ToolHost::new().run(ui, &pass, &mut *tool.borrow_mut()).view;
                }
            });
            shown.set(replied.or(canvas.output.view).unwrap_or(given));
        });
        // The keys follow a PC, not the host's OS; a gesture that checks another OS's keys sets that OS.
        fixture.os(PC).pixels_per_point(1.0).room(ROOM).settle();
        Rig { fixture, view }
    }
}

/// What a gesture leaves of the view of the document at `AT_ZERO + shift`, taken back by the shift. The view starts on
/// the document point `at` (of the document at zero) at `zoom`; `None` has never been shown.
fn after(
    shift: DocVec,
    navigation: NavigationOptions,
    start: Option<(Point, f64)>,
    queued: Option<ViewCommands>,
    gesture: impl Fn(&mut Rig),
) -> CanvasView {
    let rect = if start.is_some() { Rect::from_min_size(Pos2::ZERO, ROOM) } else { Rect::ZERO };
    let (at, zoom) = start.unwrap_or((Point::ZERO, 1.0));
    let mut rig = Rig::new(AT_ZERO + shift, navigation, CanvasView::new(rect, at + shift, zoom), queued);
    gesture(&mut rig);
    rig.fixture.idle(2);
    let mut view = rig.view.get();
    view.center -= shift;
    view
}

/// Asserts that `gesture` leaves the shifted document where it leaves the one at zero, having moved the view.
fn same(name: &str, navigation: NavigationOptions, start: Option<(Point, f64)>, queued: Option<ViewCommands>, gesture: impl Fn(&mut Rig)) {
    let [zero, shifted] = [DocVec::ZERO, SHIFT].map(|shift| after(shift, navigation, start, queued, &gesture));
    if let Some((at, zoom)) = start {
        assert!((zero.center - at).hypot() > 1.0 || (zero.zoom / zoom - 1.0).abs() > 1e-3, "{name}: the view moves, {zero:?}");
    }
    assert!(
        (zero.center - shifted.center).hypot() < 0.01 && (zero.zoom / shifted.zoom - 1.0).abs() < 1e-6,
        "{name}: at zero {zero:?}, shifted {shifted:?}"
    );
}

fn still(_: &mut Rig) {}

/// The document point shown at the start of the gestures, with the zoom they start from.
const START: Option<(Point, f64)> = Some((Point::new(1400.0, 900.0), 1.0));

#[trial]
fn a_first_fit_shows_the_whole_document_wherever_it_starts() {
    let mut rig = Rig::new(AT_ZERO + SHIFT, NavigationOptions::default(), CanvasView::new(Rect::ZERO, Point::ZERO, 1.0), None);
    rig.fixture.idle(2);
    let view = rig.view.get();
    let document = AT_ZERO + SHIFT;
    assert!((view.center - document.center()).hypot() < 0.01, "centred on the document: {view:?}");
    let corners = [document.origin(), Point::new(document.x1, document.y1)].map(|corner| view.to_screen(corner));
    assert!(corners.iter().all(|corner| view.rect.contains(*corner)), "all of it shows: {corners:?}");
    same("first fit", NavigationOptions::default(), None, None, still);
}

#[trial]
fn the_commands_and_keys_reach_the_same_part_of_the_document() {
    let overscroll = |on| options(|o| (o.overscroll, o.animated_zoom) = (on, false));
    let pressed = |os, key, modifiers| {
        move |rig: &mut Rig| {
            rig.fixture.os(os);
            rig.fixture.key(Key::Tab, Modifiers::NONE);
            rig.fixture.key(key, modifiers);
        }
    };
    // The overscroll limits are Ctrl+Home and Ctrl+End off macOS and Cmd+Home and Cmd+End on it.
    let platforms = [(PC, Modifiers::CTRL | Modifiers::COMMAND), (Os::Mac, Modifiers::MAC_CMD | Modifiers::COMMAND)];
    for on in [true, false] {
        for command in [ViewCommands::FitOnScreen, ViewCommands::FillScreen] {
            same(&format!("{command:?}"), overscroll(on), START, Some(command), still);
        }
        for (os, lead) in platforms {
            for key in [Key::Home, Key::End, Key::PageDown] {
                same(&format!("{os:?} {key:?} overscroll {on}"), overscroll(on), START, None, pressed(os, key, Modifiers::NONE));
            }
            for key in [Key::Home, Key::End] {
                same(&format!("{os:?} limit {key:?} overscroll {on}"), overscroll(on), START, None, pressed(os, key, lead));
            }
        }
    }
}

#[trial]
fn the_scroll_limits_are_the_documents_edges() {
    let navigation = options(|o| o.overscroll = false);
    for at in [Point::new(-9000.0, -9000.0), Point::new(9000.0, 9000.0)] {
        same("a view off the document", navigation, Some((at, 1.0)), None, still);
    }
    // With Overscroll on the page keys stop where the scroll bars' range stops.
    let pages = |rig: &mut Rig| {
        rig.fixture.key(Key::Tab, Modifiers::NONE);
        for _ in 0..10 {
            rig.fixture.key(Key::PageUp, Modifiers::NONE);
        }
    };
    same("the page keys", options(|o| o.overscroll = true), START, None, pages);

    let document = AT_ZERO + SHIFT;
    let mut view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, ROOM), document.center(), 1.0);
    for _ in 0..40 {
        Autoscroll::scroll_in(&mut view, vec2(-100.0, -100.0), document);
    }
    assert!(view.to_screen(document.origin()).distance(view.rect.min) < 0.01, "an autoscroll stops at the document's corner: {view:?}");
    let mut view = CanvasView::new(view.rect, Point::ZERO, 1.0);
    assert!(PageKey::End.apply_in(&mut view, document));
    assert!(view.to_screen(Point::new(document.x1, document.y1)).distance(view.rect.max) < 0.01, "End shows the document's end: {view:?}");
}

#[trial]
fn a_zoom_keeps_the_same_point() {
    let navigation = options(|o| (o.animated_zoom, o.scrubby_zoom, o.overscroll) = (false, false, true));
    // Off the document's end, a pinch keeps the document's nearest point in place.
    let off = Some((Point::new(3200.0, 2100.0), 1.0));
    same("a pinch off the document", navigation, off, None, |rig| {
        let room = rig.view.get().rect;
        rig.fixture.frame(vec![pointer::moved(room.max - vec2(20.0, 20.0))]);
        rig.fixture.frame(vec![Event::Zoom(1.5)]);
    });
    // Shift at the release of the Zoom tool fills the view with a rectangle on the document.
    same("a filled rectangle", navigation, START, None, |rig| {
        let middle = rig.view.get().rect.center();
        let (from, to) = (middle - vec2(150.0, 50.0), middle + vec2(150.0, 50.0));
        rig.fixture.hold(Modifiers::SHIFT);
        rig.fixture.frame(vec![pointer::moved(from)]);
        rig.fixture.frame_held(vec![pointer::press(from)]);
        rig.fixture.frame(vec![pointer::moved(middle)]);
        rig.fixture.frame(vec![pointer::moved(to)]);
        rig.fixture.frame(vec![pointer::release(to)]);
    });
}

#[trial]
fn size_adapters_preserve_signed_document_extents() {
    use craft_behavior::kurbo::Size;
    use craft_ui::canvas::CanvasSpace;
    let view = CanvasView::new(Rect::from_min_size(Pos2::ZERO, ROOM), Point::ZERO, 1.0);
    for size in [Size::new(100.0, 200.0), Size::new(-100.0, 200.0), Size::new(100.0, -200.0), Size::ZERO] {
        let space = CanvasSpace::new(view, 1.0).with_document(Some(size));
        assert_eq!(space.document(), Some(size));
        assert_eq!(ViewTarget::new(size).bounds().size(), size);
    }
    assert_eq!(CanvasSpace::new(view, 1.0).with_document(None).document_bounds(), None);
}

#[trial]
fn size_adapters_reject_invalid_navigation_extents() {
    use craft_behavior::ZoomScheme;
    use craft_behavior::kurbo::Size;
    use craft_ui::canvas::{WheelAction, WheelNavigation};
    let scheme = ZoomScheme::PHOTOSHOP;
    let start = CanvasView::new(Rect::from_min_size(Pos2::ZERO, ROOM), Point::new(500.0, 400.0), 1.0);
    let pointer = start.to_screen(Point::new(-50.0, 250.0));
    let options = NavigationOptions::default();
    for size in [Size::new(-1000.0, 2000.0), Size::new(1000.0, -2000.0), Size::ZERO, Size::new(f64::INFINITY, 2000.0)] {
        let mut view = start;
        assert_eq!(Autoscroll::scroll(&mut view, vec2(100.0, 100.0), size), None);
        assert!(!PageKey::EndLimit.apply(&mut view, size));
        assert_eq!(view, start);
        let action = WheelAction::Zoom(0.001);
        assert_eq!(WheelNavigation::zoom_anchor(&view, action, pointer, size, &options), Some(pointer));
        let mut expected = start;
        craft_behavior::canvas::zoom::about(&mut expected, pointer, scheme.clamp(0.001, size), false, 1.0);
        WheelNavigation::apply(&mut view, action, pointer, size, 1.0, &scheme, &options);
        assert_eq!(view, expected, "{size:?}");
    }
    let mut view = start;
    assert!(Autoscroll::scroll(&mut view, vec2(100.0, 100.0), Size::new(2000.0, 2000.0)).is_some());
    assert!(PageKey::End.apply(&mut view, Size::new(-1000.0, 2000.0)));
    assert!(view.to_screen(Point::new(-1000.0, 2000.0)).distance(view.rect.max) < 0.01);
}

#[trial]
fn size_adapters_keep_invalid_zoom_rectangles_on_the_fit_path() {
    use craft_behavior::ZoomScheme;
    use craft_behavior::kurbo::Size;
    use craft_ui::canvas::ZoomDrag;
    let scheme = ZoomScheme::PHOTOSHOP;
    let start = CanvasView::new(Rect::from_min_size(Pos2::ZERO, ROOM), Point::new(-500.0, 1000.0), 1.0);
    for size in [Size::new(-2000.0, 2000.0), Size::new(2000.0, -2000.0), Size::ZERO] {
        let mut results = [start; 2];
        for (view, fill) in results.iter_mut().zip([false, true]) {
            let middle = view.rect.center();
            let mut drag = ZoomDrag::begin(view, middle - vec2(150.0, 50.0), false, 1.0);
            drag.drag(view, middle + vec2(150.0, 50.0), size, 1.0, &scheme);
            drag.fill(fill);
            drag.release(view, false, size, 1.0, 2.0, &scheme);
        }
        assert_eq!(results[0], results[1], "{size:?}");
        assert!(results[0].zoom > start.zoom);
    }
}
