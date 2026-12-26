//! Smart guides of the Artboard tool (photocraft#19826): drawing a board and moving one report the snap lines of the
//! edges and centre they line up with, and a move outlines the boards it lines up with and itself.
//!
//! The document is the issue's: 1000 x 800 with "Artboard 1" at 100,100 to 400,400; the boards' edges and centres
//! and the document's bounds and centre are the targets, as the app adds them. The canvas, the overlay and the tool host
//! run as an app runs them, the overlay's report reaching the host in the same pass.

use super::overlay::ShiftLock;
use super::{ArtboardEvent, ArtboardItem, ArtboardOverlay, ArtboardTool};
use crate::ui::slice::snapped_handle_tests::over;
use craft_behavior::geometry::{SnapKind, SnapLine, SnapOptions, SnapTarget, SnapTargets};
use craft_behavior::kurbo::{Point, Rect, Size, Vec2};
use craft_behavior::{Axis, CanvasView, EditEvent};
use craft_ui::canvas::{Canvas, NavigationOptions, Snap, ToolHost, tool_pass};
use craft_ui::contract::{Show as _, ShowContainer as _};
use craft_ui::testing::{Fixture, pointer, trial};
use egui::{Modifiers, Pos2};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

const SIZE: Size = Size::new(1000.0, 800.0);
const BOARD_1: Rect = Rect::new(100.0, 100.0, 400.0, 400.0);
/// Where the issue's second board ends up: both y snapped to Artboard 1's.
const BOARD_2: Rect = Rect::new(599.0, 100.0, 799.0, 400.0);

struct Host {
    tool: ArtboardTool,
    items: Vec<ArtboardItem>,
    selected: Vec<usize>,
    options: SnapOptions,
    /// A board that is no snap target, so that its own edges cannot hold it where it is.
    untargeted: Option<usize>,
    view: Option<CanvasView>,
    /// The lines the host reported in the last pass.
    snapped: Vec<SnapLine>,
    /// The boards the overlay outlined in the last pass.
    outlined: Vec<Rect>,
    events: Vec<ArtboardEvent>,
}

struct Rig {
    fixture: Fixture,
    host: Rc<RefCell<Host>>,
}

/// The targets the app builds: the document's bounds and centre, and the edges and centre of each board but `untargeted`.
fn targets(items: &[ArtboardItem], untargeted: Option<usize>, options: &SnapOptions) -> SnapTargets {
    let mut targets = SnapTargets::new().reach_past_spans().with_document(options, Rect::from_origin_size(Point::ORIGIN, SIZE), [], None);
    if options.on && options.layers {
        for (_, item) in items.iter().enumerate().filter(|(index, _)| Some(*index) != untargeted) {
            targets.add_rect(item.rect, SnapKind::LayerEdge, SnapKind::LayerCenter);
        }
    }
    targets
}

impl Rig {
    fn new(items: Vec<ArtboardItem>, selected: Vec<usize>, options: SnapOptions) -> Self {
        let host = Rc::new(RefCell::new(Host {
            tool: ArtboardTool::new(),
            items,
            selected,
            options,
            untargeted: None,
            view: None,
            snapped: Vec::new(),
            outlined: Vec::new(),
            events: Vec::new(),
        }));
        let shown = Rc::clone(&host);
        let mut fixture = Fixture::new(move |ui| {
            let mut guard = shown.borrow_mut();
            let host = &mut *guard;
            let room = ui.available_rect_before_wrap();
            let view = CanvasView::new(room, Point::new(500.0, 400.0), 0.5);
            host.view = Some(view);
            let mut navigation = NavigationOptions::default();
            navigation.overscroll = true;
            let snap = Snap::new(Arc::new(targets(&host.items, host.untargeted, &host.options)), host.options);
            let canvas = Canvas::new("Document").document(SIZE).navigation(navigation).view(view).snap(snap);
            let (items, selected, tool) = (&host.items[..], &host.selected[..], &mut host.tool);
            let mut hosted = None;
            let mut overlay_out = None;
            canvas.show(ui, |ui, body| {
                let overlay = ArtboardOverlay::new("Artboards", items, selected).show_at(ui, body.rect);
                tool.items(items).selected(selected).overlay_snapped(overlay.snapped.clone());
                if let Some(pass) = tool_pass(&body.env) {
                    hosted = Some(ToolHost::new().run(ui, &pass, &mut *tool));
                }
                overlay_out = Some((overlay.events, overlay.outlined));
            });
            let (overlay_events, outlined) = overlay_out.unwrap_or_default();
            host.events.extend(overlay_events);
            host.events.extend(host.tool.take_events());
            host.outlined = outlined;
            host.snapped = hosted.map(|response| response.snapped).unwrap_or_default();
        });
        fixture.settle();
        Rig { fixture, host }
    }

    /// The screen point of document point (`x`, `y`).
    fn at(&self, x: f64, y: f64) -> Pos2 {
        let view = self.host.borrow().view.expect("the canvas ran");
        view.to_screen(Point::new(x, y))
    }

    /// Presses at document point `from` and moves through `path` with the button held.
    fn hold_drag(&mut self, from: (f64, f64), path: &[(f64, f64)]) {
        self.fixture.hold(Modifiers::NONE);
        let from = self.at(from.0, from.1);
        self.fixture.frame(vec![pointer::moved(from)]);
        self.fixture.frame(vec![pointer::press(from)]);
        for &(x, y) in path {
            let to = self.at(x, y);
            self.fixture.frame(vec![pointer::moved(to)]);
        }
    }

    fn release(&mut self, at: (f64, f64)) {
        let at = self.at(at.0, at.1);
        self.fixture.frame(vec![pointer::release(at)]);
        self.fixture.frame(Vec::new());
    }

    /// The horizontal lines (`Axis::X`, they line up y) the host reported in the last pass.
    fn rows(&self) -> Vec<SnapLine> {
        self.host.borrow().snapped.iter().filter(|line| line.along == Axis::X).copied().collect()
    }
}

fn row_at(rows: &[SnapLine], y: f64) -> Option<SnapLine> {
    rows.iter().find(|line| (line.position - y).abs() < 1e-6).copied()
}

/// A board filled with content, so a press on its body moves it (a press off its content goes to the app's move tool).
fn filled(name: &str, rect: Rect) -> ArtboardItem {
    let mut item = ArtboardItem::new(name, rect);
    item.content = vec![rect];
    item
}

fn the_first_board() -> Vec<ArtboardItem> {
    vec![filled("Artboard 1", BOARD_1)]
}

fn both_boards() -> Vec<ArtboardItem> {
    vec![filled("Artboard 1", BOARD_1), filled("Artboard 2", BOARD_2)]
}

fn committed_draw(events: &[ArtboardEvent]) -> Option<Rect> {
    events.iter().rev().find_map(|event| match event {
        ArtboardEvent::Draw(EditEvent::Commit { after, .. }) => Some(*after),
        _ => None,
    })
}

/// The issue's draw: 4 px below Artboard 1's top to 4 px above its bottom. While the button is down the host reports
/// the lines of the new board's top and bottom on Artboard 1's, and of its centre on Artboard 1's centre; the board
/// itself lands with both y snapped, as before.
#[trial]
fn drawing_a_board_reports_the_lines_it_lines_up_with() {
    let mut rig = Rig::new(the_first_board(), vec![0], SnapOptions::default());
    rig.hold_drag((599.0, 104.0), &[(700.0, 250.0), (799.0, 396.0)]);
    let rows = rig.rows();
    let top = row_at(&rows, BOARD_1.y0).expect("a line on the shared top edge");
    let bottom = row_at(&rows, BOARD_1.y1).expect("a line on the shared bottom edge");
    let centre = row_at(&rows, BOARD_1.center().y).expect("a line through both centres");
    // Each line reaches from Artboard 1 over to the board being drawn.
    for line in [top, centre] {
        let (a, b) = line.span.expect("a line between the two boards");
        assert!(a <= BOARD_1.center().x && b >= BOARD_2.x0, "{line:?} runs from Artboard 1 to the new board");
    }
    assert!(bottom.span.is_none_or(|(a, b)| a <= BOARD_1.x1 && b >= BOARD_2.x0), "{bottom:?}");
    assert!(rig.host.borrow().snapped.iter().all(|line| line.along == Axis::X), "no x lines up: {:?}", rig.host.borrow().snapped);

    // The pointer resting on the held button keeps the lines.
    rig.fixture.frame(Vec::new());
    assert!(row_at(&rig.rows(), BOARD_1.y0).is_some(), "the lines stay while the drag rests");

    rig.release((799.0, 396.0));
    let drawn = committed_draw(&rig.host.borrow().events).expect("the drag drew a board");
    assert_eq!((drawn.y0, drawn.y1), (BOARD_1.y0, BOARD_1.y1), "both y snapped to Artboard 1's");
    assert!(rig.host.borrow().snapped.is_empty(), "the lines end with the drag");
}

/// A board drawn where nothing lines up reports no line, and with snapping off a board drawn on Artboard 1's edges
/// reports none either: the lines come with the snapping.
#[trial]
fn a_board_that_lines_up_with_nothing_or_with_snapping_off_reports_no_line() {
    let mut rig = Rig::new(the_first_board(), vec![0], SnapOptions::default());
    rig.hold_drag((620.0, 520.0), &[(700.0, 600.0), (780.0, 680.0)]);
    assert!(rig.host.borrow().snapped.is_empty(), "{:?}", rig.host.borrow().snapped);
    rig.release((780.0, 680.0));

    let mut off = SnapOptions::default();
    off.on = false;
    let mut rig = Rig::new(the_first_board(), vec![0], off);
    rig.hold_drag((599.0, 100.0), &[(700.0, 250.0), (799.0, 400.0)]);
    assert!(rig.host.borrow().snapped.is_empty(), "{:?}", rig.host.borrow().snapped);
    rig.release((799.0, 400.0));
}

/// The issue's move: Artboard 2 dragged down by its content and back to 4 px below where it was. It snaps back, the host
/// reports the shared top, bottom and centre lines, and the overlay outlines the moved board and Artboard 1.
#[trial]
fn moving_a_board_reports_its_lines_and_outlines_both_boards() {
    let mut rig = Rig::new(both_boards(), vec![1], SnapOptions::default());
    let grab = (BOARD_2.center().x, BOARD_2.center().y);
    rig.hold_drag(grab, &[(grab.0, grab.1 + 30.0), (grab.0, grab.1 + 4.0)]);
    let rows = rig.rows();
    for y in [BOARD_1.y0, BOARD_1.y1, BOARD_1.center().y] {
        assert!(row_at(&rows, y).is_some(), "a line at y={y}: {rows:?}");
    }
    let centre = row_at(&rows, BOARD_1.center().y).expect("the centre line");
    let (a, b) = centre.span.expect("a centre-to-centre line");
    assert!(a <= BOARD_1.center().x && b >= BOARD_2.center().x, "{centre:?} runs from centre to centre");
    let outlined = rig.host.borrow().outlined.clone();
    assert!(outlined.contains(&BOARD_2), "the moved board, snapped back, is outlined: {outlined:?}");
    assert!(outlined.contains(&BOARD_1), "the board it lines up with is outlined: {outlined:?}");

    rig.fixture.frame(Vec::new());
    assert!(!rig.host.borrow().outlined.is_empty(), "the outlines stay while the drag rests");

    rig.release((grab.0, grab.1 + 4.0));
    assert!(rig.host.borrow().outlined.is_empty() && rig.host.borrow().snapped.is_empty(), "the guides end with the move");
}

/// A board moved off every target outlines nothing, and with Smart Guides off a move that lines up outlines nothing
/// either (the host draws no line then, as for every tool).
#[trial]
fn a_move_that_lines_up_with_nothing_or_with_smart_guides_off_outlines_nothing() {
    let mut rig = Rig::new(both_boards(), vec![1], SnapOptions::default());
    let grab = (BOARD_2.center().x, BOARD_2.center().y);
    rig.hold_drag(grab, &[(grab.0 + 20.0, grab.1 + 120.0), (grab.0 + 37.0, grab.1 + 133.0)]);
    assert!(rig.host.borrow().outlined.is_empty(), "{:?}", rig.host.borrow().outlined);
    rig.release((grab.0 + 37.0, grab.1 + 133.0));

    let mut quiet = SnapOptions::default();
    quiet.smart_guides = false;
    let mut rig = Rig::new(both_boards(), vec![1], quiet);
    rig.hold_drag(grab, &[(grab.0, grab.1 + 30.0), (grab.0, grab.1 + 4.0)]);
    assert!(rig.host.borrow().outlined.is_empty(), "{:?}", rig.host.borrow().outlined);
    rig.release((grab.0, grab.1 + 4.0));
}

/// A board in line with the moved one but beyond the end of every guide the move reports is not outlined: the outlines
/// mark the boards the drawn guides reach.
#[trial]
fn a_board_no_guide_reaches_is_not_outlined() {
    // Its top is on the shared top edge, whose guide runs from Artboard 1 to the moved board only.
    let far = Rect::new(900.0, BOARD_1.y0, 980.0, BOARD_1.y0 + 80.0);
    let mut items = both_boards();
    items.push(filled("Artboard 3", far));
    let mut rig = Rig::new(items, vec![1], SnapOptions::default());
    let grab = (BOARD_2.center().x, BOARD_2.center().y);
    rig.hold_drag(grab, &[(grab.0, grab.1 + 30.0), (grab.0, grab.1 + 4.0)]);
    let top = row_at(&rig.rows(), BOARD_1.y0).expect("the shared top edge's guide");
    assert!(top.span.is_some_and(|(_, to)| to < far.x0), "the guide stops short of Artboard 3: {top:?}");
    let outlined = rig.host.borrow().outlined.clone();
    assert!(outlined.contains(&BOARD_1), "{outlined:?}");
    assert!(!outlined.contains(&far), "Artboard 3 lines up but no guide reaches it: {outlined:?}");
    rig.release((grab.0, grab.1 + 4.0));
}

/// A board whose centre sits on Artboard 1's centre row but is only near the canvas centre line (x=500): the guide
/// from Artboard 1's centre ends at the board's centre where it is, not where the near centre line would pull it.
#[trial]
fn a_centre_guide_runs_to_the_board_as_drawn() {
    let mut rig = Rig::new(the_first_board(), vec![0], SnapOptions::default());
    rig.hold_drag((470.0, 104.0), &[(500.0, 250.0), (540.0, 396.0)]);
    let centre = row_at(&rig.rows(), BOARD_1.center().y).expect("the centre-to-centre guide");
    rig.release((540.0, 396.0));
    let drawn = committed_draw(&rig.host.borrow().events).expect("the drag drew a board");
    let (_, to) = centre.span.expect("a guide between the two centres");
    assert!((to - drawn.center().x).abs() < 0.5, "the guide ends at the drawn board's centre {}: {centre:?}", drawn.center().x);
}

/// A label drag Shift holds to the horizontal axis is not pulled off it by a board whose edges are within snapping
/// reach above or below (photocraft#25456).
#[trial]
fn a_shift_locked_label_drag_does_not_snap_off_its_axis() {
    let start = Rect::new(599.0, BOARD_1.y0 + 4.0, 799.0, BOARD_1.y1 + 4.0);
    let mut rig = Rig::new(vec![filled("Artboard 1", BOARD_1), filled("Artboard 2", start)], vec![1], SnapOptions::default());
    rig.host.borrow_mut().untargeted = Some(1);
    // The view shows half size: 10 screen points above the corner, on the name.
    let grab = (start.x0 + 16.0, start.y0 - 20.0);
    rig.hold_drag(grab, &[(grab.0 + 30.0, grab.1)]);
    rig.fixture.hold(Modifiers::SHIFT);
    // Further down than snapping reaches (14), so only the lock can bring the board back to its row.
    let to = (grab.0 + 70.0, grab.1 + 18.0);
    let pos = rig.at(to.0, to.1);
    rig.fixture.frame(vec![pointer::moved(pos)]);
    rig.release(to);
    rig.fixture.hold(Modifiers::NONE);
    let events = rig.host.borrow().events.clone();
    let by = events.iter().rev().find_map(|event| match event {
        ArtboardEvent::Move { event: EditEvent::Commit { after, .. }, .. } => Some(*after),
        _ => None,
    });
    assert_eq!(by, Some(Vec2::new(70.0, 0.0)), "the board moves along its row only: {events:?}");
}

/// A guide that pulls over part of a board's path keeps its snap when the snap on the locked axis, which a Shift lock
/// throws away, would have taken the box past the guide's end.
#[trial]
fn a_shift_locked_move_judges_a_guide_where_the_board_lands_not_where_the_locked_axis_would_snap_it() {
    // A guide at x 350 pulling over y 0 to 400, one at x 400 across the canvas (so both edges of the board snap), and
    // two across the canvas at y 402 and 442 (so both edges would snap down, past y 400).
    let mut targets = SnapTargets::new();
    targets.add(SnapTarget::new(Axis::Y, 350.0, SnapKind::Guide).pulls_within((0.0, 400.0)));
    targets.add(SnapTarget::new(Axis::Y, 400.0, SnapKind::Guide));
    targets.add(SnapTarget::new(Axis::X, 402.0, SnapKind::Guide));
    targets.add(SnapTarget::new(Axis::X, 442.0, SnapKind::Guide));
    let snap = over(&targets);
    // A board at y 399 to 439, pulled 13 right with Shift held: its left edge comes to 353.
    let rect = Rect::new(340.0, 399.0, 390.0, 439.0);
    let mut lock = ShiftLock { armed: true, locked: None };
    let by = lock.moved(false, rect, Vec2::new(13.0, 0.0), true, &snap);
    assert_eq!(by, Vec2::new(10.0, 0.0), "the board stays in the guide's extent, so its left edge snaps to the guide");
}

/// With the move locked to the vertical axis, a guide only the thrown-away x snap would bring the box into reach of
/// does not pull it in y.
#[trial]
fn a_shift_locked_vertical_move_is_not_pulled_by_a_guide_only_the_locked_axis_would_reach() {
    // A guide at y 442 pulling over x 0 to 100, and guides at x 100, x 150 and y 412 across the canvas.
    let mut targets = SnapTargets::new();
    targets.add(SnapTarget::new(Axis::X, 442.0, SnapKind::Guide).pulls_within((0.0, 100.0)));
    targets.add(SnapTarget::new(Axis::Y, 100.0, SnapKind::Guide));
    targets.add(SnapTarget::new(Axis::Y, 150.0, SnapKind::Guide));
    targets.add(SnapTarget::new(Axis::X, 412.0, SnapKind::Guide));
    let snap = over(&targets);
    // A box at x 104 to 154 would snap to x 100 and so into the guide's extent, but Shift keeps it at x 104.
    let rect = Rect::new(104.0, 400.0, 154.0, 430.0);
    let mut lock = ShiftLock { armed: true, locked: None };
    let by = lock.moved(false, rect, Vec2::new(0.0, 10.0), true, &snap);
    assert_eq!(by, Vec2::new(0.0, 10.0), "the box never reaches the guide, so it does not snap");
}

/// A Shift corner resize of an artboard snaps x where the proportionally scaled corner lands, and lets a guide go that
/// does not reach it.
#[trial]
fn a_shift_corner_resize_of_an_artboard_judges_a_guide_where_the_corner_lands() {
    let rect = Rect::new(0.0, 0.0, 100.0, 50.0);
    let room = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 300.0));
    let view = CanvasView::new(room, Point::ORIGIN, 1.0);
    let dragged = Point::new(112.1, 52.4);
    let pos = view.to_screen(dragged);
    let resized_with = |extent: (f64, f64)| {
        let mut targets = SnapTargets::new();
        targets.add(SnapTarget::new(Axis::Y, 110.0, SnapKind::Guide).pulls_within(extent));
        super::overlay::resize_to(&view, rect, [1, 1], pos, craft_keymap::Mods::SHIFT, &over(&targets))
    };
    // Without snapping the corner lands at (112, 56); snapped to x 110 it lands at (110, 55).
    assert_eq!(resized_with((52.2, 60.0)).width(), 110.0, "the guide reaches the snapped corner");
    assert_eq!(resized_with((51.0, 54.0)).width(), 112.0, "the guide stops short of the snapped corner");
}

/// A corner resize that flips past the opposite edge still judges a limited guide where the dragged corner lands.
#[trial]
fn a_flipped_corner_resize_tracks_the_dragged_corner() {
    let rect = Rect::new(0.0, 0.0, 100.0, 50.0);
    let room = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(400.0, 300.0));
    let view = CanvasView::new(room, Point::ORIGIN, 1.0);
    let pos = view.to_screen(Point::new(-12.0, -12.0));
    let mut targets = SnapTargets::new();
    targets.add(SnapTarget::new(Axis::Y, -10.0, SnapKind::Guide).pulls_within((-20.0, -5.0)));
    let rect = super::overlay::resize_to(&view, rect, [1, 1], pos, craft_keymap::Mods::NONE, &over(&targets));
    assert_eq!(rect.x0, -10.0, "the dragged left edge meets the guide");
    assert_eq!(rect.x1, 0.0);
}
