//! `Guides` on a `Canvas`: which presses take a guide, and where a dragged guide lands or goes.

use craft_behavior::geometry::{SnapKind, SnapOptions, SnapTarget, SnapTargets};
use craft_behavior::kurbo::{Point, Rect as DocRect};
use craft_behavior::{Axis, CancelReason, CanvasView, RulerUnits, Ticks};
use craft_ui::canvas::{
    Canvas, CanvasTool, Guide, GuideKey, INCH_SIXTEENTHS, RulerText, Rulers, Snap, StepLadder, TickRule, ToolAction, ToolContext, ToolPath,
    ToolPointer, minor_step,
};
use craft_ui::canvas_controls::reading::{GuideReading, running};
use craft_ui::canvas_controls::{CanvasControlWords, GuideReadout, Guides, Measure, SmartGuides, SmartLine};
use craft_ui::contract::{Bind, BodyCx, Props as _, Show as _, ShowContainer as _};
use craft_ui::primitives::{Draw, StrokeWidth};
use craft_ui::runtime::env::UnitKind;
use craft_ui::style::{DataColor, StyleColor};
use craft_ui::testing::{Fixture, ToolFixture, pointer, tool_fixture, trial};
use egui::{Id, Key, Modifiers, Pos2, Rect, Vec2, pos2, vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

/// A tool that counts the presses that reach it.
#[derive(Default)]
struct Recorder {
    presses: usize,
}

impl CanvasTool for Recorder {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        self.presses += 1;
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Select Area... command")
    }
}

type Shared<T> = Rc<RefCell<T>>;

/// The view at `zoom` that shows the room's centre at the same document point, so at zoom 1 document and screen
/// points coincide.
fn view_at(zoom: f64) -> impl Fn(Rect) -> CanvasView + 'static {
    move |room: Rect| {
        let centre = room.center();
        CanvasView::new(room, Point::new(f64::from(centre.x), f64::from(centre.y)), zoom)
    }
}

fn guide(key: u64, along: Axis, position: f64) -> Guide {
    Guide::new(GuideKey::new(key), along, position)
}

/// The id the fixture names its "Document" canvas with, which the guides are keyed by.
fn canvas_of(_: &BodyCx<'_>) -> Id {
    tool_fixture::canvas_id("Document")
}

/// The guide at `position` running `along`, if there is one.
fn at(guides: &Shared<Vec<Guide>>, along: Axis, position: f64) -> Option<Guide> {
    guides.borrow().iter().find(|guide| guide.along == along && (guide.position - position).abs() < 1e-9).cloned()
}

// With `interactive` off and `moves_with_command` on, a Cmd drag on an unlocked guide moves it and the tool gets
// nothing; a plain press on it, and a Cmd press on a locked guide, reach the tool.
#[trial]
fn a_command_press_takes_a_guide_when_the_guides_are_not_interactive() {
    let mut locked = guide(2, Axis::Y, 400.0);
    locked.locked = true;
    let guides: Shared<Vec<Guide>> = Rc::new(RefCell::new(vec![guide(1, Axis::Y, 200.0), locked]));
    let shown = Rc::clone(&guides);
    let mut fixture = ToolFixture::with_view("Document", Recorder::default(), view_at(1.0), move |ui, cx| {
        let _ = Guides::new("Guides", canvas_of(cx), Bind::bound(&mut *shown.borrow_mut())).moves_with_command(true).show_at(ui, cx.rect);
    });

    fixture.fixture().hold(Modifiers::COMMAND);
    fixture.drag_from(pos2(200.0, 300.0), vec2(40.0, 0.0));
    assert!(at(&guides, Axis::Y, 240.0).is_some(), "a Cmd drag moves the guide: {:?}", guides.borrow());
    assert_eq!(fixture.tool().presses, 0, "the tool gets nothing");

    fixture.fixture().hold(Modifiers::NONE);
    fixture.drag_from(pos2(240.0, 300.0), vec2(40.0, 0.0));
    assert!(at(&guides, Axis::Y, 240.0).is_some(), "a plain drag leaves the guide: {:?}", guides.borrow());
    assert_eq!(fixture.tool().presses, 1, "a plain press reaches the tool");

    fixture.fixture().hold(Modifiers::COMMAND);
    fixture.drag_from(pos2(400.0, 300.0), vec2(40.0, 0.0));
    fixture.fixture().hold(Modifiers::NONE);
    assert!(at(&guides, Axis::Y, 400.0).is_some_and(|guide| guide.locked), "the locked guide stays: {:?}", guides.borrow());
    assert_eq!(fixture.tool().presses, 2, "a Cmd press on a locked guide reaches the tool");

    // A tool drag begun off every guide with no key crosses the guide at 240: the guide declares no part, so the tool
    // keeps the drag and the guide stays.
    fixture.drag_from(pos2(100.0, 300.0), vec2(200.0, 0.0));
    assert!(at(&guides, Axis::Y, 240.0).is_some(), "a tool drag across a guide leaves it: {:?}", guides.borrow());
    assert_eq!(fixture.tool().presses, 3, "the press reaches the tool");
}

#[trial]
fn shift_dragging_new_and_existing_guides_respects_master_snap() {
    for (on, whole_pixels, created, moved) in [(true, false, 300.0, 330.0), (false, false, 303.25, 327.75), (false, true, 303.0, 328.0)] {
        let guides: Shared<Vec<Guide>> = Rc::default();
        let shown = Rc::clone(&guides);
        let view = Rc::new(Cell::new(None));
        let seen = Rc::clone(&view);
        let mut options = SnapOptions::default();
        options.on = on;
        let snap = Snap::new(Arc::new(SnapTargets::new()), options).whole_pixels(whole_pixels);
        let origin = Rc::new(RefCell::new(Point::ZERO));
        let mut fixture = ToolFixture::with_rulers("Document", Recorder::default(), view_at(1.0), snap, origin, move |ui, cx| {
            seen.set(craft_ui::canvas::canvas_space(&cx.env).map(|space| space.view));
            let _ = Guides::new("Guides", canvas_of(cx), Bind::bound(&mut *shown.borrow_mut())).interactive(true).bounds(BOUNDS).show_at(ui, cx.rect);
        });
        fixture.fixture().room(Vec2::new(700.0, 500.0)).settle();
        let document = view.get().expect("the guide control has a canvas view");
        let screen = |x, y| document.to_screen(Point::new(x, y));
        let top = pos2(screen(300.0, 303.0).x, fixture.canvas().rect.min.y + 4.0);

        drag_with(&mut fixture, Modifiers::SHIFT, top, screen(300.0, 303.25));
        let created_guide = at(&guides, Axis::X, created).expect("ruler drag follows the master Snap switch");

        drag_with(&mut fixture, Modifiers::SHIFT, screen(400.0, created), screen(400.0, 327.75));
        let moved_guide = at(&guides, Axis::X, moved).expect("an existing guide follows the same switch");
        assert_eq!(moved_guide.key, created_guide.key);
        assert_eq!(guides.borrow().len(), 1);
    }
}

// A guide drag's reading comes from the note on the guides' running gesture, read by the canvas id outside the pass:
// the dragged guide's axis and position while the drag runs, nothing once the release commits it or Escape cancels it.
#[trial]
fn the_running_guide_reading_follows_the_drag_and_goes_when_it_ends() {
    let guides: Shared<Vec<Guide>> = Rc::new(RefCell::new(vec![guide(1, Axis::Y, 200.0)]));
    let shown = Rc::clone(&guides);
    let mut fixture = ToolFixture::with_view("Document", Recorder::default(), view_at(1.0), move |ui, cx| {
        let _ = Guides::new("Guides", canvas_of(cx), Bind::bound(&mut *shown.borrow_mut())).interactive(true).show_at(ui, cx.rect);
    });
    let canvas = fixture.canvas_id();
    let reading = |fixture: &mut ToolFixture<Recorder>| running(fixture.fixture().ctx(), canvas);
    let vertical = |position: f64| Some(GuideReading::new(Axis::Y, position));
    assert_eq!(reading(&mut fixture), None, "no drag, no reading");

    fixture.fixture().frame(vec![pointer::moved(pos2(200.0, 300.0))]);
    fixture.fixture().frame(vec![pointer::press(pos2(200.0, 300.0))]);
    fixture.fixture().frame(vec![pointer::moved(pos2(220.0, 300.0))]);
    fixture.fixture().frame(vec![pointer::moved(pos2(240.0, 300.0))]);
    assert_eq!(reading(&mut fixture), vertical(240.0), "the dragged guide's axis and position");
    fixture.fixture().frame(vec![pointer::release(pos2(240.0, 300.0))]);
    fixture.fixture().frame(Vec::new());
    assert!(at(&guides, Axis::Y, 240.0).is_some(), "the release commits the drag: {:?}", guides.borrow());
    assert_eq!(reading(&mut fixture), None, "a committed drag leaves no reading");

    fixture.fixture().frame(vec![pointer::press(pos2(240.0, 300.0))]);
    fixture.fixture().frame(vec![pointer::moved(pos2(260.0, 300.0))]);
    fixture.fixture().frame(vec![pointer::moved(pos2(280.0, 300.0))]);
    assert_eq!(reading(&mut fixture), vertical(280.0));
    fixture.fixture().key(Key::Escape, Modifiers::NONE).settle();
    assert_eq!(reading(&mut fixture), None, "a cancelled drag leaves no reading");
    assert!(at(&guides, Axis::Y, 240.0).is_some(), "Escape puts the guide back: {:?}", guides.borrow());
    fixture.fixture().frame(vec![pointer::release(pos2(280.0, 300.0))]);
}

/// Where guides may live, in document units.
const BOUNDS: DocRect = DocRect::new(100.0, 100.0, 600.0, 400.0);

/// A canvas at `zoom` that snaps to horizontal guide targets at y = 224.3 and y = 250.3, its rulers shown by the canvas and its body
/// showing interactive guides kept inside [`BOUNDS`], in a room that holds the bounds with a margin, so a release outside them
/// still lands on the canvas.
fn ruled(zoom: f64, guides: &Shared<Vec<Guide>>) -> ToolFixture<Recorder> {
    ruled_with(zoom, guides, GuideReadout::Ruler, Some(BOUNDS), false).0
}

/// The ruler fixture and its scoped words, with the readout, bounds and pass count chosen by the trial.
fn ruled_with(
    zoom: f64,
    guides: &Shared<Vec<Guide>>,
    readout: GuideReadout,
    bounds: Option<DocRect>,
    twice: bool,
) -> (ToolFixture<Recorder>, Arc<CanvasControlWords>) {
    let words: Shared<Option<Arc<CanvasControlWords>>> = Rc::default();
    let seen_words = Rc::clone(&words);
    let mut targets = SnapTargets::new();
    targets.add(SnapTarget::new(Axis::X, 224.3, SnapKind::Guide));
    targets.add(SnapTarget::new(Axis::X, 250.3, SnapKind::Guide));
    let snap = Snap::new(Arc::new(targets), SnapOptions::default());
    let (shown, zero) = (Rc::clone(guides), Rc::new(RefCell::new(Point::ZERO)));
    // The view lies inside the strips: it keeps the document point under the screen point it was given, so at zoom 1
    // document and screen points coincide, from the second pass on (the strips' inset is the first pass's body).
    let inset = Rc::new(Cell::new(Vec2::ZERO));
    let moved = Rc::clone(&inset);
    let view = move |room: Rect| {
        let centre = room.center() + inset.get() / 2.0;
        CanvasView::new(room, Point::new(f64::from(centre.x), f64::from(centre.y)), zoom)
    };
    let mut fixture = ToolFixture::with_rulers("Document", Recorder::default(), view, snap, zero, move |ui, cx| {
        *seen_words.borrow_mut() = Some(cx.env.words::<CanvasControlWords>());
        moved.set(cx.rect.min.to_vec2());
        let mut guides = shown.borrow_mut();
        let mut control = Guides::new("Guides", canvas_of(cx), Bind::bound(&mut *guides)).interactive(true).readout(readout);
        if let Some(bounds) = bounds {
            control = control.bounds(bounds);
        }
        let _ = control.show_at(ui, cx.rect);
        if twice && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the guide trial runs the frame twice");
        }
    });
    fixture.fixture().room(Vec2::new(700.0, 500.0)).settle();
    let words = words.borrow().clone().expect("the canvas body resolves its words");
    (fixture, words)
}

#[trial]
fn a_guide_dragged_under_the_centre_readout_names_its_side_and_its_distance_from_the_bounds_centre() {
    // At zoom 1 the inset-adjusted view makes document and screen points coincide. BOUNDS has centre
    // (350, 250): x = 230 is 120 left of centre, while y = 130 is 120 above it.
    let read = |mode, bounds, along, position, pending, twice| {
        let initial = if along == Axis::Y { 200.0 } else { 180.0 };
        let guides: Shared<Vec<Guide>> = Rc::new(RefCell::new(if pending { Vec::new() } else { vec![guide(1, along, initial)] }));
        let (mut fixture, words) = ruled_with(1.0, &guides, mode, bounds, twice);
        let before: Vec<String> = fixture.fixture().texts().iter().map(|run| run.text.clone()).collect();
        let from = if pending {
            let room = fixture.canvas().rect;
            pos2(450.0, room.min.y + 4.0)
        } else if along == Axis::Y {
            pos2(initial as f32, 300.0)
        } else {
            pos2(450.0, initial as f32)
        };
        let to = if along == Axis::Y { pos2(position, 300.0) } else { pos2(450.0, position) };
        fixture.fixture().frame(vec![pointer::moved(from)]);
        fixture.fixture().frame(vec![pointer::press(from)]);
        // Control turns snapping off. It goes down after the press: on macOS a Control press is a secondary click.
        fixture.fixture().hold(Modifiers::CTRL);
        fixture.fixture().frame(vec![pointer::moved(from.lerp(to, 0.5))]);
        fixture.fixture().frame(vec![pointer::moved(to)]);
        let painted: Vec<String> =
            fixture.fixture().texts().iter().filter(|run| !run.text.is_empty() && !before.contains(&run.text)).map(|run| run.text.clone()).collect();
        fixture.fixture().frame(vec![pointer::release(to)]);
        fixture.fixture().frame(Vec::new());
        assert!(painted.iter().all(|text| fixture.fixture().texts().iter().all(|run| &run.text != text)), "the readout ends with the drag");
        let landed = guides.borrow().clone();
        assert_eq!(landed.len(), 1, "one press places or moves one guide, including a rerun");
        assert!(landed.iter().any(|guide| guide.along == along && (guide.position - f64::from(position)).abs() < 1e-6));
        (painted, words)
    };
    let ruler = |along| read(GuideReadout::Ruler, None, along, 120.0, false, false);
    let (horizontal_distance, words) = ruler(Axis::Y);
    let (vertical_distance, _) = ruler(Axis::X);
    assert!(horizontal_distance.iter().any(|text| text == words.x.as_str()));
    assert!(vertical_distance.iter().any(|text| text == words.y.as_str()));
    let distance = horizontal_distance.iter().find(|text| text.as_str() != words.x.as_str()).expect("the ruler paints its value");
    assert!(vertical_distance.contains(distance), "both pixel rulers give the distance in the same units");
    for (along, position, sentence) in [
        (Axis::Y, 230.0, &words.left_of_centre),
        (Axis::Y, 470.0, &words.right_of_centre),
        (Axis::X, 130.0, &words.above_centre),
        (Axis::X, 370.0, &words.below_centre),
    ] {
        let (text, _) = read(GuideReadout::FromCentre, Some(BOUNDS), along, position, false, false);
        let expected = sentence.fill(&[("distance", distance.as_str())]);
        assert!(text.contains(&expected), "absolute ruler distance and side: {text:?}");
    }
    for (along, centre) in [(Axis::Y, 350.0), (Axis::X, 250.0)] {
        for position in [centre - 0.01, centre, centre + 0.01] {
            let (text, scoped_words) = read(GuideReadout::FromCentre, Some(BOUNDS), along, position, false, false);
            assert!(
                text.iter().any(|text| text == scoped_words.at_centre.as_str()),
                "a distance that displays as zero has the centre word: {text:?}"
            );
        }
        assert_eq!(read(GuideReadout::FromCentre, None, along, 120.0, false, false).0, ruler(along).0, "no bounds uses the ruler");
    }
    let above = words.above_centre.fill(&[("distance", distance.as_str())]);
    let (pending, _) = read(GuideReadout::FromCentre, Some(BOUNDS), Axis::X, 130.0, true, false);
    assert!(pending.contains(&above), "ruler-created guides use the same readout");
    let (default_pending, _) = read(GuideReadout::Ruler, Some(BOUNDS), Axis::X, 130.0, true, false);
    assert!(
        !default_pending.contains(&above) && default_pending.iter().all(|text| text != words.at_centre.as_str()),
        "centre sentences belong to the named option"
    );
    // A rerun paints the held drag once; the release checks in read also guard against placing a second guide.
    for (along, position, pending, sentence) in [(Axis::Y, 470.0, false, &words.right_of_centre), (Axis::X, 130.0, true, &words.above_centre)] {
        let (text, _) = read(GuideReadout::FromCentre, Some(BOUNDS), along, position, pending, true);
        let expected = sentence.fill(&[("distance", distance.as_str())]);
        assert_eq!(
            text.iter().filter(|text| text.as_str() == expected.as_str()).count(),
            1,
            "the final pass paints one readout for the held drag: {text:?}"
        );
    }
}

/// A drag with `mods` held from `from` to `to`.
fn drag_with(fixture: &mut ToolFixture<Recorder>, mods: Modifiers, from: Pos2, to: Pos2) {
    fixture.fixture().hold(mods);
    fixture.drag_from(from, to - from);
    fixture.fixture().hold(Modifiers::NONE);
}

// At zoom 1 (document and screen points coincide): a guide dragged out of the top ruler is horizontal and snaps to the
// target; with Alt it is vertical; with Shift it lands on a ruler tick, a whole pixel, and not on the target; with
// Shift just inside the document's edge it lands on the edge and stays. A drag out released back on a ruler or
// outside the bounds adds nothing, and a guide dragged off the bounds is removed. At zoom 8 a Shift drag still lands
// on a whole pixel.
#[trial]
fn a_dragged_guide_is_removed_off_the_bounds_or_on_a_ruler_and_alt_and_shift_change_where_it_lands() {
    let guides: Shared<Vec<Guide>> = Rc::new(RefCell::new(Vec::new()));
    let mut fixture = ruled(1.0, &guides);
    let rect = fixture.canvas().rect;
    // Inside the top strip, clear of the corner, and inside the left strip.
    let top = |x: f32| pos2(x, rect.min.y + 4.0);
    let left = |y: f32| pos2(rect.min.x + 4.0, y);

    drag_with(&mut fixture, Modifiers::NONE, top(300.0), pos2(300.0, 247.6));
    assert!(at(&guides, Axis::X, 250.3).is_some(), "out of the top ruler: horizontal, snapped: {:?}", guides.borrow());

    // 222.6 is 1.7 from the target at 224.3; the ruler's minor ticks at zoom 1 are 10 pixels apart.
    drag_with(&mut fixture, Modifiers::SHIFT, top(300.0), pos2(300.0, 222.6));
    let ticked: Vec<f64> =
        guides.borrow().iter().filter(|guide| guide.along == Axis::X && guide.position != 250.3).map(|guide| guide.position).collect();
    assert!(
        matches!(ticked.as_slice(), [tick] if tick.fract() == 0.0 && (tick - 222.6).abs() <= 10.0),
        "Shift lands on a tick, not on the snap target: {:?}",
        guides.borrow()
    );

    drag_with(&mut fixture, Modifiers::ALT, top(350.0), pos2(350.0, 300.0));
    assert!(at(&guides, Axis::Y, 350.0).is_some(), "Alt turns a guide out of the top ruler vertical: {:?}", guides.borrow());

    drag_with(&mut fixture, Modifiers::SHIFT, top(300.0), pos2(300.0, 399.4));
    assert!(at(&guides, Axis::X, 400.0).is_some(), "Shift inside the edge lands on it and stays: {:?}", guides.borrow());

    let count = guides.borrow().len();
    let from = left(300.0);
    fixture.fixture().frame(vec![pointer::moved(from)]);
    fixture.fixture().frame(vec![pointer::press(from)]);
    fixture.fixture().frame(vec![pointer::moved(pos2(380.0, 300.0))]);
    fixture.fixture().frame(vec![pointer::moved(from + Vec2::new(0.0, 10.0))]);
    fixture.fixture().frame(vec![pointer::release(from + Vec2::new(0.0, 10.0))]);
    fixture.fixture().frame(Vec::new());
    assert_eq!(guides.borrow().len(), count, "a guide dropped back on its ruler is not added: {:?}", guides.borrow());

    drag_with(&mut fixture, Modifiers::NONE, top(300.0), pos2(300.0, 480.0));
    assert_eq!(guides.borrow().len(), count, "a guide dropped outside the bounds is not added: {:?}", guides.borrow());

    drag_with(&mut fixture, Modifiers::NONE, pos2(450.0, 250.3), pos2(450.0, 450.3));
    assert!(at(&guides, Axis::X, 250.3).is_none(), "a guide dragged off the bounds is removed: {:?}", guides.borrow());
    assert_eq!(guides.borrow().len(), count - 1);

    let deep: Shared<Vec<Guide>> = Rc::new(RefCell::new(Vec::new()));
    let mut fixture = ruled(8.0, &deep);
    let rect = fixture.canvas().rect;
    let centre = rect.center();
    drag_with(&mut fixture, Modifiers::SHIFT, pos2(centre.x, rect.min.y + 4.0), centre + Vec2::new(0.0, 13.0));
    let landed: Vec<f64> = deep.borrow().iter().map(|guide| guide.position).collect();
    assert!(matches!(landed.as_slice(), [tick] if tick.fract() == 0.0), "Shift deep in lands on a whole pixel: {landed:?}");
}

// A double press on a strip places a guide at once, at the pointer, with the drag-out's Alt and Shift rules. The
// pointer lies on the strip, so the guide lands only where the bounds take it: Alt turns it to the strip's across
// axis, which runs inside them. A press and drag out of a strip still adds exactly one guide.
#[trial]
fn a_double_press_on_a_ruler_places_a_guide_at_once() {
    let placed = |mods: Modifiers, at: &dyn Fn(Rect) -> Pos2| -> Vec<Guide> {
        let guides: Shared<Vec<Guide>> = Rc::new(RefCell::new(Vec::new()));
        let mut fixture = ruled(1.0, &guides);
        let rect = fixture.canvas().rect;
        fixture.fixture().hold(mods);
        fixture.double_press_at(at(rect));
        fixture.fixture().hold(Modifiers::NONE);
        guides.borrow().clone()
    };
    let top = |x: f32| move |rect: Rect| pos2(x, rect.min.y + 4.0);
    let left = |y: f32| move |rect: Rect| pos2(rect.min.x + 4.0, y);

    let turned = placed(Modifiers::ALT, &top(300.4));
    assert!(
        matches!(turned.as_slice(), [one] if one.along == Axis::Y && (one.position - 300.4).abs() < 1e-3),
        "Alt on the top ruler places a vertical guide at the pointer: {turned:?}"
    );
    let ticked = placed(Modifiers::ALT | Modifiers::SHIFT, &top(300.4));
    assert!(matches!(ticked.as_slice(), [one] if one.position.fract() == 0.0), "Shift lands on a whole pixel: {ticked:?}");
    let side = placed(Modifiers::ALT, &left(300.4));
    assert!(matches!(side.as_slice(), [one] if one.along == Axis::X), "Alt on the left ruler places a horizontal guide: {side:?}");
    assert!(placed(Modifiers::ALT, &top(650.0)).is_empty(), "a double press outside the bounds adds none");

    let guides: Shared<Vec<Guide>> = Rc::new(RefCell::new(Vec::new()));
    let mut fixture = ruled(1.0, &guides);
    let rect = fixture.canvas().rect;
    drag_with(&mut fixture, Modifiers::NONE, pos2(300.0, rect.min.y + 4.0), pos2(300.0, 247.6));
    assert_eq!(guides.borrow().len(), 1, "a press and drag out of a strip adds exactly one guide: {:?}", guides.borrow());
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct LevelLine {
    row: f32,
    span: [f32; 2],
    stroke: egui::Stroke,
}

fn level_lines(shapes: &[egui::Shape]) -> Vec<LevelLine> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::LineSegment { points: [a, b], stroke } if (a.y - b.y).abs() < 0.5 && (a.x - b.x).abs() > 100.0 => {
                Some(LevelLine { row: a.y, span: [a.x, b.x], stroke: *stroke })
            }
            _ => None,
        })
        .collect()
}

fn lines_at(lines: &[LevelLine], y: f32) -> Vec<LevelLine> {
    lines.iter().copied().filter(|line| (line.row - y).abs() <= 1.0).collect()
}

fn brightness(color: egui::Color32) -> u32 {
    u32::from(color.r()) + u32::from(color.g()) + u32::from(color.b())
}

// While a guide is dragged, its live position is visible on light artwork and a dark pasteboard.
// Releasing a ruler drag places an unselected guide. When moving that guide, the starting position remains a reference until release.
#[trial]
fn a_dragged_guide_is_visible_at_the_pointer_and_a_new_guide_is_not_selected() {
    for ppp in [1.0, 1.25] {
        check_dragged_guide(ppp);
    }
}

fn check_dragged_guide(ppp: f32) {
    let guides: Shared<Vec<Guide>> = Rc::new(RefCell::new(Vec::new()));
    let selected: Shared<Vec<GuideKey>> = Rc::default();
    let (shown, picked) = (Rc::clone(&guides), Rc::clone(&selected));
    let snap = Snap::new(Arc::new(SnapTargets::new()), SnapOptions::default());
    let zero = Rc::new(RefCell::new(Point::ZERO));
    let mut fixture = ToolFixture::with_rulers("Document", Recorder::default(), view_at(1.0), snap, zero, move |ui, cx| {
        let mut list = shown.borrow_mut();
        let current = picked.borrow().clone();
        let built = Guides::new("Guides", canvas_of(cx), Bind::bound(&mut *list)).interactive(true).selected_guides(&current);
        if let Some(select) = built.show_at(ui, cx.rect).select {
            *picked.borrow_mut() = select.into_iter().collect();
        }
    });
    fixture.fixture().pixels_per_point(ppp);
    fixture.fixture().room(Vec2::new(700.0, 500.0)).settle();
    let rect = fixture.canvas().rect;
    let (x, from, to) = (rect.center().x, rect.min.y + 4.0, rect.center().y);

    fixture.fixture().frame(vec![pointer::moved(pos2(x, from))]);
    fixture.fixture().frame(vec![pointer::press(pos2(x, from))]);
    fixture.fixture().frame(vec![pointer::moved(pos2(x, to - 20.0))]);
    let dragging = level_lines(&fixture.fixture().frame_shapes_with(vec![pointer::moved(pos2(x, to))]));
    fixture.fixture().frame(vec![pointer::release(pos2(x, to))]);
    fixture.fixture().frame(Vec::new());
    assert_eq!(guides.borrow().len(), 1, "the release adds the guide: {:?}", guides.borrow());
    assert!(selected.borrow().is_empty(), "the new guide is not selected: {:?}", selected.borrow());
    let placed = level_lines(&fixture.fixture().frame_shapes());
    let guide = lines_at(&placed, to)[0];
    let live = lines_at(&dragging, to);
    let [outline, core] = live.as_slice() else { panic!("expected an outlined preview: {live:?}") };
    assert_eq!(outline.span, core.span);
    assert!((outline.row - core.row).abs() * ppp < 0.5);
    assert!((core.span[1] - core.span[0]).abs() >= (guide.span[1] - guide.span[0]).abs() - 1.0);
    assert!((core.stroke.width * ppp - 1.0).abs() < 0.01);
    assert!(((outline.stroke.width - core.stroke.width) * ppp - 2.0).abs() < 0.01, "a visible pixel on either side at {ppp}: {live:?}");
    for background in [craft_theme::Rgba::rgb(40, 40, 40), craft_theme::Rgba::WHITE] {
        assert!(
            live.iter().any(|line| craft_theme::contrast_ratio(line.stroke.color.into(), background) >= 3.0),
            "the preview across the canvas and pasteboard must contrast with {background:?}: {live:?}"
        );
    }
    assert!(brightness(core.stroke.color) < brightness(guide.stroke.color), "the live line keeps its darker centre stroke");

    fixture.fixture().frame(vec![pointer::moved(pos2(x, to))]);
    fixture.fixture().frame(vec![pointer::press(pos2(x, to))]);
    fixture.fixture().frame(vec![pointer::moved(pos2(x, to + 20.0))]);
    let moving = level_lines(&fixture.fixture().frame_shapes_with(vec![pointer::moved(pos2(x, to + 40.0))]));
    let (old, new) = (lines_at(&moving, to), lines_at(&moving, to + 40.0));
    assert!(
        matches!(old.as_slice(), [line] if brightness(line.stroke.color) > brightness(core.stroke.color)),
        "while moving, the guide stays drawn at its old place: {old:?}"
    );
    assert_eq!(new.len(), live.len());
    for (moved, original) in new.iter().zip(&live) {
        assert_eq!((moved.span, moved.stroke), (original.span, original.stroke), "moving a guide shows the same preview");
    }
    fixture.fixture().frame(vec![pointer::release(pos2(x, to + 40.0))]);
    fixture.fixture().frame(Vec::new());
    let moved = level_lines(&fixture.fixture().frame_shapes());
    assert!(lines_at(&moved, to).is_empty() && !lines_at(&moved, to + 40.0).is_empty(), "the release moves the guide: {moved:?}");
}

// A guide moved past its bounds onto the pasteboard keeps its edit at the bounds' edge, but the dark line stays at the
// pointer, beyond that edge, as it does for a guide dragged out of a ruler.
#[trial]
fn a_guide_dragged_past_its_bounds_has_the_dark_line_at_the_pointer_beyond_the_edge() {
    let guides: Shared<Vec<Guide>> = Rc::new(RefCell::new(vec![guide(1, Axis::X, 200.0)]));
    let mut fixture = ruled(1.0, &guides);
    let (x, edge) = (450.0, BOUNDS.max_y() as f32);
    let past = edge + 40.0;
    assert!(fixture.canvas().rect.contains(pos2(x, past)), "the pointer stays on the pasteboard, inside the canvas");
    fixture.fixture().frame(vec![pointer::moved(pos2(x, 200.0))]);
    fixture.fixture().frame(vec![pointer::press(pos2(x, 200.0))]);
    fixture.fixture().frame(vec![pointer::moved(pos2(x, 300.0))]);
    let dragging = level_lines(&fixture.fixture().frame_shapes_with(vec![pointer::moved(pos2(x, past))]));
    let kept = guides.borrow()[0].position;
    assert!(kept <= f64::from(edge), "the edit keeps the guide inside the bounds: {kept}");
    let Some(guide_line) = lines_at(&dragging, 200.0).first().copied() else { panic!("the guide stays at its old place: {dragging:?}") };
    let dark: Vec<f32> =
        dragging.iter().filter(|line| brightness(line.stroke.color) < brightness(guide_line.stroke.color)).map(|line| line.row).collect();
    assert!(
        matches!(dark.as_slice(), [row] if (row - past).abs() <= 1.0 && *row > edge),
        "the dark line is at the pointer, past the edge at {edge}: {dragging:?}"
    );
    fixture.fixture().frame(vec![pointer::release(pos2(x, past))]);
}

// Delete on a focused guide removes it, and the focus the removal hands to the next guide selects nothing: no guide is
// selected after a delete, as in Photoshop.
#[trial]
fn a_deleted_guide_hands_focus_on_without_selecting_the_next_guide() {
    let guides: Shared<Vec<Guide>> = Rc::new(RefCell::new(vec![guide(1, Axis::Y, 200.0), guide(2, Axis::Y, 400.0)]));
    let selected: Shared<Option<GuideKey>> = Rc::default();
    let (shown, picked) = (Rc::clone(&guides), Rc::clone(&selected));
    let mut fixture = ToolFixture::with_view("Document", Recorder::default(), view_at(1.0), move |ui, cx| {
        let mut list = shown.borrow_mut();
        let current: Vec<GuideKey> = picked.borrow().iter().copied().collect();
        let built = Guides::new("Guides", canvas_of(cx), Bind::bound(&mut *list)).interactive(true).selected_guides(&current);
        if let Some(select) = built.show_at(ui, cx.rect).select {
            *picked.borrow_mut() = select;
        }
    });
    fixture.press_at(pos2(200.0, 300.0)).release_at(pos2(200.0, 300.0));
    assert_eq!(*selected.borrow(), Some(GuideKey::new(1)), "a click selects the guide");
    fixture.fixture().key(Key::Delete, Modifiers::NONE).idle(3);
    assert!(at(&guides, Axis::Y, 200.0).is_none(), "Delete removes it: {:?}", guides.borrow());
    assert_eq!(*selected.borrow(), None, "and selects no other guide");
}

// A right-click on an unlocked guide is the guide's: the guides report its menu request and the tool host under them
// reports none. Off the guide the right-click reaches the host, which asks for its own menu.
#[trial]
fn a_right_click_on_a_guide_asks_for_the_guide_menu_not_the_tools() {
    use craft_ui::canvas::{Canvas, ToolHost, tool_pass};
    use craft_ui::testing::Fixture;
    use craft_ui::testing::tool_fixture::DOCUMENT;
    let guides: Shared<Vec<Guide>> = Rc::new(RefCell::new(vec![guide(1, Axis::Y, 200.0)]));
    let asked: Shared<(Option<GuideKey>, bool)> = Rc::new(RefCell::new((None, false)));
    let (shown, seen) = (Rc::clone(&guides), Rc::clone(&asked));
    let tool = RefCell::new(Recorder::default());
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let canvas = Canvas::new("Document").id(tool_fixture::canvas_id("Document")).document(DOCUMENT).view(view_at(1.0)(room));
        let _ = canvas.show(ui, |ui, body| {
            let out = Guides::new("Guides", canvas_of(body), Bind::bound(&mut *shown.borrow_mut())).interactive(true).show_at(ui, body.rect);
            let mut seen = seen.borrow_mut();
            seen.0 = seen.0.or(out.context.map(|(key, _)| key));
            if let Some(pass) = tool_pass(&body.env) {
                seen.1 |= ToolHost::new().run(ui, &pass, &mut *tool.borrow_mut()).context.is_some();
            }
        });
    });
    fixture.settle();
    let mut right_click = |at: Pos2| {
        *asked.borrow_mut() = (None, false);
        fixture.frame(vec![pointer::moved(at)]);
        fixture.frame(vec![pointer::secondary(at, true)]);
        fixture.frame(vec![pointer::secondary(at, false)]);
        fixture.settle();
        *asked.borrow()
    };
    assert_eq!(right_click(pos2(200.0, 300.0)), (Some(GuideKey::new(1)), false), "on the guide: its menu, not the tool's");
    assert_eq!(right_click(pos2(400.0, 300.0)), (None, true), "off the guide: the tool's menu");
}

/// A tool that paints a dashed smart guide extension along y 100 and a line in the theme's dash pattern along y 200.
struct DashedPair;

impl CanvasTool for DashedPair {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        let lines = [SmartLine::new(Point::new(100.0, 100.0), Point::new(500.0, 100.0)).dashed()];
        cx.paint_smart_guides(&SmartGuides::new(&lines, &[]));
        draw.dashed(&[pos2(100.0, 200.0), pos2(500.0, 200.0)], draw.dashes(), StrokeWidth::Thin, StyleColor(egui::Color32::RED));
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the guide commands")
    }
}

// A smart guide extension is dashed in the theme's dash pattern, as the guides and every other dashed line, so it reads
// as a dashed line and not as dots.
#[trial]
fn a_smart_guide_extension_takes_the_themes_dash_pattern() {
    let mut fixture = ToolFixture::with_view("Document", DashedPair, view_at(1.0), |_, _| {});
    let shapes = fixture.fixture().frame_shapes();
    let starts = |y: f32| {
        let mut xs: Vec<f32> = shapes
            .iter()
            .map(egui::Shape::visual_bounding_rect)
            .filter(|bounds| bounds.height() < 3.0 && bounds.width() < 20.0 && (bounds.center().y - y).abs() < 1.5)
            .map(|bounds| bounds.min.x)
            .collect();
        xs.sort_by(f32::total_cmp);
        xs
    };
    let pitch = |xs: &[f32]| xs.windows(2).map(|pair| pair[1] - pair[0]).fold(f32::INFINITY, f32::min);
    let (smart, theme) = (starts(100.0), starts(200.0));
    assert!(smart.len() > 2 && theme.len() > 2, "both lines are dashed: {smart:?} {theme:?}");
    assert!((pitch(&smart) - pitch(&theme)).abs() < 0.5, "the extension repeats as the theme's dashes: {smart:?} against {theme:?}");
}

// A selected guide is drawn in the theme's selected-guide colour, which stands apart from the guide colour and is not
// the theme's accent; the guide beside it keeps the guide colour (photocraft#19592).
#[trial]
fn a_selected_guide_is_drawn_in_the_selected_guide_colour_not_the_accent() {
    use craft_theme::{Contrast, Mode};
    use craft_ui::testing::style::tokens;
    let guides: Shared<Vec<Guide>> = Rc::new(RefCell::new(vec![guide(1, Axis::Y, 200.0), guide(2, Axis::Y, 400.0)]));
    let shown = Rc::clone(&guides);
    let selected = [GuideKey::new(1)];
    let mut fixture = ToolFixture::with_view("Document", Recorder::default(), view_at(1.0), move |ui, cx| {
        let mut list = shown.borrow_mut();
        let _ = Guides::new("Guides", canvas_of(cx), Bind::bound(&mut *list)).interactive(true).selected_guides(&selected).show_at(ui, cx.rect);
    });
    let shapes = fixture.fixture().frame_shapes();
    let upright_at = |x: f32| -> Vec<egui::Color32> {
        shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::LineSegment { points: [a, b], stroke } if (a.x - x).abs() < 1.5 && (b.x - x).abs() < 1.5 && (a.y - b.y).abs() > 50.0 => {
                    Some(stroke.color)
                }
                _ => None,
            })
            .collect()
    };
    let rgba = |color: craft_theme::Rgba| {
        let [r, g, b, a] = color.0;
        egui::Color32::from_rgba_unmultiplied(r, g, b, a)
    };
    for mode in [Mode::Dark, Mode::Light] {
        let overlay = tokens(mode, Contrast::Standard).color;
        let (chosen, line, accent) = (overlay.overlay.guide_selected, overlay.overlay.guide, overlay.accent.solid);
        assert!(chosen != line && chosen != accent, "{mode:?}: the selected-guide colour is its own: {chosen:?} {line:?} {accent:?}");
    }
    let theme = tokens(Mode::Dark, Contrast::Standard).color;
    let (selected_line, other_line) = (upright_at(200.0), upright_at(400.0));
    assert_eq!(selected_line, vec![rgba(theme.overlay.guide_selected)], "the selected guide takes the selected-guide colour");
    assert_eq!(other_line, vec![rgba(theme.overlay.guide)], "the other guide keeps the guide colour");
}

/// The colour [`Measured`] paints in, so its shapes are told from the fixture's.
const MEASURED: egui::Color32 = egui::Color32::from_rgb(0x0b, 0xd4, 0x31);

/// A tool that paints a dotted extension down x 300 from y 100 to 140, a level distance along y 200 from x 100 to 300
/// and an upright one down x 400 from y 100 to 300.
struct Measured;

impl CanvasTool for Measured {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, cx: &ToolContext<'_>) {
        let lines = [SmartLine::new(Point::new(300.0, 100.0), Point::new(300.0, 140.0)).dotted()];
        let measures = [
            Measure::new(Point::new(100.0, 200.0), Point::new(300.0, 200.0)).labelled("200 px"),
            Measure::new(Point::new(400.0, 100.0), Point::new(400.0, 300.0)).labelled("200 px"),
        ];
        cx.paint_smart_guides(&SmartGuides::new(&lines, &measures).color(DataColor::new(MEASURED)));
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the guide commands")
    }
}

// A distance's label sits beside the line's middle, clear of an upright line, and centred on a level one with as many
// pixels above it as below; a dotted extension is dots as long as the line is wide, with gaps as long.
#[trial]
fn a_distance_label_sits_beside_the_middle_and_a_dotted_extension_alternates_dots_and_gaps() {
    for ppp in [1.0, 2.0] {
        let mut fixture = ToolFixture::with_view("Document", Measured, view_at(1.0), |_, _| {});
        fixture.fixture().pixels_per_point(ppp);
        let shapes = fixture.fixture().frame_shapes();
        // A label is a few rects that touch, one band across it and a shorter one above and below, so each corner is notched.
        let parts: Vec<Rect> = shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Rect(rect) if rect.fill == MEASURED => Some(rect.rect),
                _ => None,
            })
            .collect();
        let mut labels: Vec<Rect> = Vec::new();
        for part in parts {
            match labels.iter_mut().find(|label| label.expand(0.01).intersects(part)) {
                Some(label) => *label = label.union(part),
                None => labels.push(part),
            }
        }
        let [level, upright] = labels[..] else { panic!("two labels at {ppp}: {labels:?}") };
        // A line through y (points) covers this physical pixel row or column; a line `ppp` pixels wide is centred on a
        // pixel's middle when that is odd and on a pixel edge when even.
        let pixel = |v: f32| (v * ppp).floor();
        let px = |v: f32| v * ppp;
        let centre = if ppp % 2.0 == 1.0 { pixel(200.0) + 0.5 } else { px(200.0).round() };
        // Level line at y 200: the label is centred on the line, beside the middle (x 200), not over it.
        assert_eq!(centre - px(level.top()), px(level.bottom()) - centre, "as much label above the line as below at {ppp}: {level:?}");
        assert!(px(level.left()) > pixel(200.0) + 1.0, "the label starts right of the middle at {ppp}: {level:?}");
        // Upright line at x 400: the label is clear of it, its middle row the line's middle (y 200).
        assert!(px(upright.left()) > pixel(400.0) + 1.0, "the label leaves the upright line free at {ppp}: {upright:?}");
        assert_eq!(centre - px(upright.top()), px(upright.bottom()) - centre, "centred on the middle at {ppp}: {upright:?}");
        assert_eq!(px(level.left()) - pixel(200.0), px(upright.left()) - pixel(400.0), "one rule for both axes at {ppp}");
        assert!(level.height() > level.width() / 4.0 && (level.min.x * ppp).fract() == 0.0, "a whole-pixel label at {ppp}: {level:?}");

        // The dotted extension: dots down x 300 between y 100 and 140.
        let mut dots: Vec<Rect> = shapes
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::Mesh(mesh) if mesh.vertices.iter().all(|v| v.color == MEASURED) => {
                    Some(mesh.vertices.chunks(4).map(|quad| Rect::from_points(&quad.iter().map(|v| v.pos).collect::<Vec<_>>())))
                }
                _ => None,
            })
            .flatten()
            .collect();
        dots.sort_by(|a, b| a.top().total_cmp(&b.top()));
        assert!(dots.len() > 5, "the extension is dotted at {ppp}: {dots:?}");
        assert!(dots.iter().all(|dot| (dot.height() - dot.width()).abs() < 1e-3 && dot.top() >= 100.0 && dot.bottom() <= 140.0), "{dots:?}");
        for pair in dots.windows(2) {
            assert!((pair[1].top() - pair[0].bottom() - pair[0].height()).abs() < 1e-3, "each gap is a dot long at {ppp}: {pair:?}");
        }
    }
}

/// A tool that paints, in [`MEASURED`], a level distance along y 200 from x 100 to 300 with an arrowhead at its end,
/// an upright one down x 400 from y 100 to 300 with an arrowhead at its start, and a plain level one along y 260.
struct EdgeMeasured;

impl CanvasTool for EdgeMeasured {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, cx: &ToolContext<'_>) {
        let measures = [
            Measure::new(Point::new(100.0, 200.0), Point::new(300.0, 200.0)).with_end_arrowhead(),
            Measure::new(Point::new(400.0, 100.0), Point::new(400.0, 300.0)).with_start_arrowhead(),
            Measure::new(Point::new(100.0, 260.0), Point::new(300.0, 260.0)),
        ];
        cx.paint_smart_guides(&SmartGuides::new(&[], &measures).color(DataColor::new(MEASURED)));
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the guide commands")
    }
}

/// The slanted segments stroked in `color` among `shapes`.
fn slanted_in(shape: &egui::Shape, color: egui::Color32, legs: &mut Vec<[Pos2; 2]>) {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| slanted_in(shape, color, legs)),
        egui::Shape::LineSegment { points, stroke } if stroke.color == color && (points[1] - points[0]).abs().min_elem() > 0.5 => {
            legs.push(*points);
        }
        _ => {}
    }
}

// A distance marked to end in an arrowhead there (photocraft#19848, a distance to the canvas edge) gets an open head
// at that end only: two legs from a tip on the end, one each side of the line, reaching back along it as far as across
// it, the same size in points at every zoom and display scale. Unmarked ends and distances keep their caps.
#[trial]
fn a_marked_distance_end_gets_an_open_arrowhead_of_one_size_at_every_zoom() {
    let mut reach = Vec::new();
    for (zoom, ppp) in [(1.0, 1.0), (2.0, 1.0), (0.5, 2.0)] {
        let mut fixture = ToolFixture::with_view("Document", EdgeMeasured, view_at(zoom), |_, _| {});
        fixture.fixture().pixels_per_point(ppp);
        let mut legs = Vec::new();
        for shape in &fixture.fixture().frame_shapes() {
            slanted_in(shape, MEASURED, &mut legs);
        }
        assert_eq!(legs.len(), 4, "two legs at each of the two marked ends, none elsewhere, at {zoom} {ppp}: {legs:?}");
        // Each leg runs from a tip it shares with one other leg, at 45 degrees to the line.
        let mut heads: Vec<(Pos2, Vec<Vec2>)> = Vec::new();
        for leg in &legs {
            let tip = [leg[0], leg[1]]
                .into_iter()
                .find(|p| legs.iter().filter(|other| other[0].distance(*p) < 0.01 || other[1].distance(*p) < 0.01).count() == 2)
                .unwrap_or_else(|| panic!("each leg meets another at its tip at {zoom} {ppp}: {legs:?}"));
            let back = if leg[0] == tip { leg[1] - tip } else { leg[0] - tip };
            assert!((back.x.abs() - back.y.abs()).abs() < 0.05, "45 degrees to the line at {zoom} {ppp}: {back:?}");
            reach.push(back.x.abs());
            match heads.iter_mut().find(|(t, _)| t.distance(tip) < 0.01) {
                Some((_, backs)) => backs.push(back),
                None => heads.push((tip, vec![back])),
            }
        }
        // The level head (left of the upright one) points right, at the distance's end: its legs open back to the
        // left, one above the line and one below. The upright head points up, at the distance's start.
        heads.sort_by(|a, b| a.0.x.total_cmp(&b.0.x));
        let [(level_tip, level), (upright_tip, upright)] = &heads[..] else { panic!("one head per marked end at {zoom} {ppp}: {heads:?}") };
        assert!(upright_tip.y < level_tip.y, "the upright head is at its top end: {heads:?}");
        assert!(level.iter().all(|back| back.x < 0.0) && level[0].y * level[1].y < 0.0, "{level:?}");
        assert!(upright.iter().all(|back| back.y > 0.0) && upright[0].x * upright[1].x < 0.0, "{upright:?}");
    }
    assert!(reach.iter().all(|r| *r > 2.0 && (r - reach[0]).abs() < 0.05), "one size in points at every zoom and scale: {reach:?}");
}

/// A press at `from` with Shift held, one move to `to` and the release there, as separate frames.
fn shift_drag(fixture: &mut Fixture, from: Pos2, to: Pos2) {
    fixture.hold(Modifiers::SHIFT);
    for event in [pointer::moved(from), pointer::press(from), pointer::moved(to), pointer::release(to)] {
        fixture.frame(vec![event]);
    }
    fixture.hold(Modifiers::NONE);
    fixture.settle();
}

/// A canvas at `zoom` whose rulers count `text` on both axes, `scale` of their units for each of `text`'s, with
/// interactive guides in its body, and the ticks its strips draw before the pointer comes in (whose marker would read
/// as one).
struct TickRuled {
    fixture: Fixture,
    guides: Shared<Vec<Guide>>,
    zero: Rc<RefCell<Point>>,
    /// Where the rulers last reported the guide a drag out of a strip places, to the host and to the body.
    reported: Rc<Cell<Option<f64>>>,
    document: CanvasView,
    /// The view inside the strips.
    content: Rect,
    /// The top strip's ticks, at their x.
    top_ticks: Vec<f32>,
    /// The left strip's ticks, at their y.
    left_ticks: Vec<f32>,
}

impl TickRuled {
    fn new(text: RulerText, zoom: f64, scale: (f64, f64)) -> Self {
        let ruled = Self::unchecked(text, zoom, scale);
        assert!(!ruled.top_ticks.is_empty() && !ruled.left_ticks.is_empty(), "both strips draw ticks");
        ruled
    }

    /// The canvas of [`TickRuled::new`], whether or not its strips draw ticks.
    fn unchecked(text: RulerText, zoom: f64, scale: (f64, f64)) -> Self {
        let guides: Shared<Vec<Guide>> = Rc::default();
        let zero = Rc::new(RefCell::new(Point::ZERO));
        let (shown, held) = (Rc::clone(&guides), Rc::clone(&zero));
        let (view, content) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(Rect::NOTHING)));
        let (seen_view, seen_content) = (Rc::clone(&view), Rc::clone(&content));
        let reported = Rc::new(Cell::new(None));
        let seen_reported = Rc::clone(&reported);
        let snap = Snap::new(Arc::new(SnapTargets::new()), SnapOptions::default());
        let mut fixture = Fixture::new(move |ui| {
            let room = ui.available_rect_before_wrap();
            let at = CanvasView::new(room, Point::new(f64::from(room.center().x), f64::from(room.center().y)), zoom);
            let mut zero = held.borrow_mut();
            let strips = Rulers::new("Rulers", Bind::bound(&mut *zero)).unit_scale(scale);
            let id = tool_fixture::canvas_id("Document");
            let canvas = Canvas::new("Document").id(id).view(at).snap(snap.clone()).with_rulers(Some(strips)).rulers(text, text);
            let shown_canvas = canvas.show(ui, |ui, cx| {
                seen_view.set(craft_ui::canvas::canvas_space(&cx.env).map(|space| space.view));
                let _ = Guides::new("Guides", id, Bind::bound(&mut *shown.borrow_mut())).interactive(true).show_at(ui, cx.rect);
            });
            if let Some(rulers) = shown_canvas.output.rulers {
                seen_content.set(rulers.content_rect());
                if let Some(at) = rulers.guide.and_then(|guide| guide.at) {
                    seen_reported.set(Some(at));
                }
            }
        });
        fixture.room(Vec2::new(700.0, 500.0)).settle();
        let (document, content) = (view.get().expect("the body has a canvas view"), content.get());
        let lines: Vec<Rect> = fixture
            .frame_shapes()
            .iter()
            .filter_map(|shape| match shape {
                egui::Shape::LineSegment { points, .. } => Some(Rect::from_two_pos(points[0], points[1])),
                _ => None,
            })
            .collect();
        let top_ticks: Vec<f32> = lines
            .iter()
            .filter(|line| line.max.y <= content.min.y + 0.5 && line.width() < 0.5 && line.min.x >= content.min.x)
            .map(|line| line.min.x)
            .collect();
        let left_ticks: Vec<f32> = lines
            .iter()
            .filter(|line| line.max.x <= content.min.x + 0.5 && line.height() < 0.5 && line.min.y >= content.min.y)
            .map(|line| line.min.y)
            .collect();
        TickRuled { fixture, guides, zero, reported, document, content, top_ticks, left_ticks }
    }

    fn screen(&self, x: f64, y: f64) -> Pos2 {
        self.document.to_screen(Point::new(x, y))
    }

    /// Whether the left strip draws a tick at document y `y`.
    fn drawn_left(&self, y: f64) -> bool {
        let at = self.screen(0.0, y).y;
        self.left_ticks.iter().any(|tick| (tick - at).abs() <= 0.75)
    }

    /// Whether the top strip draws a tick at document x `x`.
    fn drawn_top(&self, x: f64) -> bool {
        let at = self.screen(x, 0.0).x;
        self.top_ticks.iter().any(|tick| (tick - at).abs() <= 0.75)
    }

    /// A Shift drag out of the top strip at x 300 to document y `y`.
    fn drag_out_to(&mut self, y: f64) {
        let (from, to) = (pos2(self.screen(300.0, 0.0).x, self.content.min.y - 4.0), self.screen(300.0, y));
        shift_drag(&mut self.fixture, from, to);
    }

    /// The guides' positions.
    fn positions(&self) -> Vec<f64> {
        self.guides.borrow().iter().map(|guide| guide.position).collect()
    }
}

// A host that draws inches in sixteenths ([`RulerText::with_tick_rule`]) gets Shift's snap on that rule's ticks: a
// guide dragged out of a ruler, a guide moved, and the zero point dragged out of the corner each land on a multiple of
// the rule's minor step that a strip draws a tick at, and that no metric (tenths) tick reaches.
#[trial]
fn shift_snaps_guides_and_the_zero_point_to_the_ticks_of_the_hosts_tick_rule() {
    let rule = TickRule::Inches(&INCH_SIXTEENTHS);
    let text = RulerText::new(RulerUnits::new(1.0 / 72.0, Ticks::decimal(false)), UnitKind::Inches).with_tick_rule(rule);
    // Deep enough in that an inch takes sixteenths.
    let zoom = 2.0;
    let mut ruled = TickRuled::new(text, zoom, (1.0, 1.0));

    let (minor, metric) = (minor_step(&text.units, rule, zoom), minor_step(&text.units, TickRule::Metric, zoom));
    let whole = |value: f64| (value - value.round()).abs() < 1e-3;
    // `position` in document pixels from the zero point lies on the rule's ticks and off the metric ones.
    let on_the_rule = |position: f64| {
        let inches = text.units.distance(position, 0.0);
        whole(inches / minor) && !whole(inches / metric)
    };

    // A guide dragged out of the top ruler: where the rulers report it and where the guides place it.
    ruled.drag_out_to(301.0);
    let report = ruled.reported.get();
    assert!(
        report.is_some_and(|y| on_the_rule(y) && ruled.drawn_left(y)),
        "the rulers report a Shift drag out on a drawn tick of the rule: {report:?}"
    );
    let out = ruled.positions();
    assert!(
        matches!(out.as_slice(), [y] if on_the_rule(*y) && ruled.drawn_left(*y)),
        "a Shift drag out of the ruler lands on a drawn tick of the rule ({minor} in), off the metric {metric} in: {out:?} over {:?}",
        ruled.left_ticks
    );

    // The same guide moved.
    let from = out[0];
    let (press, release) = (ruled.screen(300.0, from), ruled.screen(300.0, 330.0));
    shift_drag(&mut ruled.fixture, press, release);
    let moved = ruled.positions();
    assert!(
        matches!(moved.as_slice(), [y] if *y != from && on_the_rule(*y) && ruled.drawn_left(*y)),
        "a Shift move of a guide lands on a drawn tick of the rule: {moved:?}"
    );

    // The zero point dragged out of the corner.
    let (press, release) = (ruled.content.min - Vec2::splat(4.0), ruled.screen(283.0, 283.0));
    shift_drag(&mut ruled.fixture, press, release);
    let landed = *ruled.zero.borrow();
    assert!(
        on_the_rule(landed.x) && on_the_rule(landed.y) && ruled.drawn_top(landed.x) && ruled.drawn_left(landed.y),
        "a Shift drag of the zero point lands on drawn ticks of the rule: {landed:?}"
    );
}

// Rulers that count more of their units than the canvas's (`Rulers::unit_scale`) draw a coarser grid, and a Shift drag
// lands a guide on it: the guides place a dragged-out guide where the rulers report it, and move a guide, onto the
// ticks the strips draw.
#[trial]
fn shift_snaps_guides_to_the_ticks_of_scaled_rulers() {
    let text =
        RulerText::new(RulerUnits::new(1.0 / 72.0, Ticks::decimal(false)), UnitKind::Inches).with_tick_rule(TickRule::Inches(&INCH_SIXTEENTHS));
    let mut ruled = TickRuled::new(text, 2.0, (2.5, 2.5));

    ruled.drag_out_to(262.0);
    let (report, out) = (ruled.reported.get(), ruled.positions());
    assert!(
        matches!((report, out.as_slice()), (Some(reported), [y]) if (y - reported).abs() < 1e-9 && ruled.drawn_left(*y)),
        "the guide lands where the rulers report it, on a drawn tick: reported {report:?}, placed {out:?} over {:?}",
        ruled.left_ticks
    );

    let from = out[0];
    let (press, release) = (ruled.screen(300.0, from), ruled.screen(300.0, 330.0));
    shift_drag(&mut ruled.fixture, press, release);
    let moved = ruled.positions();
    assert!(
        matches!(moved.as_slice(), [y] if *y != from && ruled.drawn_left(*y)),
        "a Shift move lands on a drawn tick of the scaled rulers: {moved:?} over {:?}",
        ruled.left_ticks
    );
}

// A Shift drag of the zero point onto a tick that lies between thousandths of a document unit (quarter centimetres of
// a point document) keeps the tick's own coordinates.
#[trial]
fn a_shift_snapped_zero_point_stays_on_a_fractional_tick() {
    let text = RulerText::new(RulerUnits::new(2.54 / 72.0, Ticks::decimal(false)), UnitKind::Centimetres).with_tick_rule(TickRule::Centimetres);
    let zoom = 2.0;
    let mut ruled = TickRuled::new(text, zoom, (1.0, 1.0));
    let (press, release) = (ruled.content.min - Vec2::splat(4.0), ruled.screen(290.0, 290.0));
    shift_drag(&mut ruled.fixture, press, release);
    let landed = *ruled.zero.borrow();
    let minor = minor_step(&text.units, TickRule::Centimetres, zoom);
    let ticks = |position: f64| text.units.distance(position, 0.0) / minor;
    assert!(
        landed != Point::ZERO && [landed.x, landed.y].iter().all(|v| (ticks(*v) - ticks(*v).round()).abs() < 1e-9),
        "the zero point lands exactly on a tick: {landed:?} is {} and {} ticks",
        ticks(landed.x),
        ticks(landed.y)
    );
}

// A host's frame ladder that ticks every frame at a fiftieth of a point per frame asks both strips for more ticks than
// a ruler draws, so they draw none: Shift then has no tick to land on, and a guide dragged out of a ruler, a guide
// moved and the zero point dragged out of the corner each stay where the pointer lets go, off the unseen frame grid.
#[trial]
fn shift_leaves_guides_and_the_zero_point_where_the_ruler_draws_no_ticks() {
    // 50 frames to the document unit at 100%: a frame is 0.02 points wide.
    let text = RulerText::new(RulerUnits::new(50.0, Ticks::decimal(false)), UnitKind::Pixels)
        .with_tick_rule(TickRule::Steps(StepLadder::new(30, 0.01, 0.01)));
    let zoom = 1.0;
    let mut ruled = TickRuled::unchecked(text, zoom, (1.0, 1.0));
    assert!(ruled.top_ticks.is_empty() && ruled.left_ticks.is_empty(), "neither strip draws a tick: {:?} {:?}", ruled.top_ticks, ruled.left_ticks);
    assert!((minor_step(&text.units, text.rule, zoom) - 1.0).abs() < 1e-9, "the ladder ticks every frame");
    // `position` (document units from the zero point) lies on the unseen grid of whole frames.
    let on_the_grid = |position: f64| {
        let frames = text.units.distance(position, 0.0);
        (frames - frames.round()).abs() < 1e-3
    };
    // A document y the pointer lets go at, between two frames.
    let off = 301.01;
    let released = |placed: f64| (placed - off).abs() < 1e-3 && !on_the_grid(placed);

    ruled.drag_out_to(off);
    let out = ruled.positions();
    assert!(matches!(out.as_slice(), [y] if released(*y)), "a Shift drag out of the ruler stays where the pointer lets go: {out:?}");

    let (press, release) = (ruled.screen(300.0, out[0]), ruled.screen(300.0, off + 20.0));
    shift_drag(&mut ruled.fixture, press, release);
    let moved = ruled.positions();
    assert!(
        matches!(moved.as_slice(), [y] if (y - (off + 20.0)).abs() < 1e-3 && !on_the_grid(*y)),
        "a Shift move of a guide stays where the pointer lets go: {moved:?}"
    );

    let (press, release) = (ruled.content.min - Vec2::splat(4.0), ruled.screen(283.01, 283.01));
    shift_drag(&mut ruled.fixture, press, release);
    let landed = *ruled.zero.borrow();
    assert!(
        [landed.x, landed.y].iter().all(|v| (v - 283.01).abs() < 1e-3 && !on_the_grid(*v)),
        "a Shift drag of the zero point stays where the pointer lets go: {landed:?}"
    );
}
