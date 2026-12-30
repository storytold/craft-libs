//! The selection tools on the tool host: each test drives one tool through a `ToolFixture` with injected pointer input
//! and a fake `SelectionProbe`, then reads the events the tool reports.

use craft_behavior::geometry::{Constraint, SelectionOperation, SnapKind, SnapOptions, SnapTarget, SnapTargets};
use craft_behavior::{Axis, CancelReason, EditEvent, PixelSize, PointerButton};
use craft_imaging::ui::select::{
    DragKind, EdgeSearch, EdgeTracer, LassoTool, MagneticLassoTool, MagneticSettings, MarqueeKind, MarqueeTool, PolygonLassoTool, SelectEvent,
    SelectPhase, SelectSnap, SelectToolPass, SelectionDrag, SelectionProbe, SelectionShape,
};
use craft_keymap::{Mods, Platform};
use craft_ui::canvas::{CanvasTool, Snap, ToolAccess, ToolContext, ToolHost, ToolInput, ToolKey, ToolPath, ToolPointer};
use craft_ui::primitives::Draw;
use craft_ui::testing::{ToolFixture, pointer, trial};
use egui::{Key, Modifiers, Pos2, Rect as ScreenRect, pos2};
use kurbo::{Point, Rect, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

const SIZE: PixelSize = PixelSize::new(400, 300);
const NONE: Mods = Mods::NONE;

/// A document with an optional rectangle selection and an optional floating piece where it is shown.
#[derive(Default)]
struct Fake {
    selection: Option<Rect>,
    floating: Option<Rect>,
    document: u64,
    /// The cursor Cmd shows inside the selection when the active layer has no pixels to cut.
    uncut: Option<craft_behavior::Cursor>,
}

impl Fake {
    fn empty() -> Self {
        Fake { document: 1, ..Fake::default() }
    }

    fn selected(selection: Rect) -> Self {
        Fake { selection: Some(selection), ..Fake::empty() }
    }

    /// A selection whose pixels float, shown at `piece`.
    fn floating(selection: Rect, piece: Rect) -> Self {
        Fake { floating: Some(piece), ..Fake::selected(selection) }
    }
}

impl SelectionProbe for Fake {
    fn document(&self) -> u64 {
        self.document
    }

    fn size(&self) -> PixelSize {
        SIZE
    }

    fn has_selection(&self) -> bool {
        self.selection.is_some()
    }

    fn inside_selection(&self, at: Point) -> bool {
        self.selection.is_some_and(|rect| rect.contains(at))
    }

    fn bounds(&self) -> Option<Rect> {
        self.selection
    }

    fn floating(&self) -> bool {
        self.floating.is_some()
    }

    fn on_floating(&self, at: Point) -> bool {
        self.floating.is_some_and(|piece| piece.contains(at))
    }

    fn uncut_layer_cursor(&self) -> Option<craft_behavior::Cursor> {
        self.uncut.clone()
    }
}

/// What the tests read from every tool.
trait Reports {
    fn events(&mut self) -> Vec<SelectEvent>;
    fn phase(&self) -> SelectPhase;
    fn reset(&mut self);
}

macro_rules! reports {
    ($tool:ty $(, $param:ident: $bound:path)?) => {
        impl$(<$param: $bound>)? Reports for $tool {
            fn events(&mut self) -> Vec<SelectEvent> {
                self.take_events()
            }

            fn phase(&self) -> SelectPhase {
                self.phase()
            }

            fn reset(&mut self) {
                self.reset();
            }
        }
    };
}

reports!(MarqueeTool);
reports!(LassoTool);
reports!(PolygonLassoTool);
reports!(MagneticLassoTool<T>, T: EdgeTracer);

/// A tool with its probe, owning both so a fixture can hold them: every call builds the pass the app builds.
struct Owned<T> {
    tool: RefCell<T>,
    probe: Fake,
}

impl<T: Reports> Owned<T> {
    fn new(tool: T, probe: Fake) -> Self {
        Owned { tool: RefCell::new(tool), probe }
    }

    fn tool(&mut self) -> &mut T {
        self.tool.get_mut()
    }

    fn events(&mut self) -> Vec<SelectEvent> {
        self.tool().events()
    }

    fn phase(&self) -> SelectPhase {
        self.tool.borrow().phase()
    }
}

impl<T: Reports + 'static> CanvasTool for Owned<T>
where
    for<'a> SelectToolPass<'a, T>: CanvasTool,
{
    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        SelectToolPass::new(self.tool.get_mut(), &self.probe).each_pass(cx);
    }

    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> craft_ui::canvas::ToolAction {
        SelectToolPass::new(self.tool.get_mut(), &self.probe).press(pointer, cx)
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        SelectToolPass::new(self.tool.get_mut(), &self.probe).drag(pointer, cx);
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        SelectToolPass::new(self.tool.get_mut(), &self.probe).release(pointer, cx);
    }

    fn hover(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        SelectToolPass::new(self.tool.get_mut(), &self.probe).hover(pointer, cx);
    }

    fn cancel(&mut self, reason: CancelReason, cx: &mut ToolContext<'_>) {
        SelectToolPass::new(self.tool.get_mut(), &self.probe).cancel(reason, cx);
    }

    fn key(&mut self, key: &ToolKey, cx: &mut ToolContext<'_>) -> bool {
        SelectToolPass::new(self.tool.get_mut(), &self.probe).key(key, cx)
    }

    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        SelectToolPass::new(&mut *self.tool.borrow_mut(), &self.probe).paint(draw, cx);
    }

    fn cursor(&self, cx: &ToolContext<'_>) -> craft_behavior::Cursor {
        SelectToolPass::new(&mut *self.tool.borrow_mut(), &self.probe).cursor(cx)
    }

    fn takes(&self, button: PointerButton, mods: Mods) -> bool {
        SelectToolPass::new(&mut *self.tool.borrow_mut(), &self.probe).takes(button, mods)
    }

    fn claims(&self) -> craft_ui::canvas::ToolClaims {
        SelectToolPass::new(&mut *self.tool.borrow_mut(), &self.probe).claims()
    }

    fn takes_every_move(&self) -> bool {
        SelectToolPass::new(&mut *self.tool.borrow_mut(), &self.probe).takes_every_move()
    }

    fn access(&self, cx: &ToolContext<'_>) -> Option<ToolAccess> {
        SelectToolPass::new(&mut *self.tool.borrow_mut(), &self.probe).access(cx)
    }

    fn command_form(&self) -> ToolPath {
        SelectToolPass::new(&mut *self.tool.borrow_mut(), &self.probe).command_form()
    }
}

type Rig<T> = ToolFixture<Owned<T>>;

/// The view in which a canvas's document point and screen point coincide.
fn same_points(room: ScreenRect) -> craft_behavior::CanvasView {
    let centre = room.center();
    craft_behavior::CanvasView::new(room, Point::new(f64::from(centre.x), f64::from(centre.y)), 1.0)
}

/// A canvas whose document point and screen point coincide.
fn rig<T: Reports + 'static>(label: &'static str, tool: T, probe: Fake) -> Rig<T>
where
    for<'a> SelectToolPass<'a, T>: CanvasTool,
{
    ToolFixture::with_view(label, Owned::new(tool, probe), same_points, |_, _| {})
}

/// [`rig`] on a canvas that snaps to a vertical guide at x = 100, on macOS, where Control alone suspends snapping.
fn snapped_rig<T: Reports + 'static>(label: &'static str, tool: T, probe: Fake) -> Rig<T>
where
    for<'a> SelectToolPass<'a, T>: CanvasTool,
{
    let mut targets = SnapTargets::new();
    targets.add(SnapTarget::new(Axis::Y, 100.0, SnapKind::Guide));
    let snap = Snap::new(Arc::new(targets), SnapOptions::default());
    let mut rig = ToolFixture::with_snap(label, Owned::new(tool, probe), same_points, snap, |_, _| {});
    rig.fixture().os(Platform::Mac);
    rig.fixture().frame(Vec::new());
    rig
}

/// [`rig`] on a canvas that snaps to `targets`, on macOS.
fn snapped_to<T: Reports + 'static>(label: &'static str, tool: T, probe: Fake, targets: SnapTargets) -> Rig<T>
where
    for<'a> SelectToolPass<'a, T>: CanvasTool,
{
    let snap = Snap::new(Arc::new(targets), SnapOptions::default());
    let mut rig = ToolFixture::with_snap(label, Owned::new(tool, probe), same_points, snap, |_, _| {});
    rig.fixture().os(Platform::Mac);
    rig.fixture().frame(Vec::new());
    rig
}

/// Vertical snap lines of each kind: a layer's edges at x = 100 and 160 and its centre at 130, the document's edge at
/// 200 and a guide at 250.
fn kinds_apart() -> SnapTargets {
    let mut targets = SnapTargets::new();
    for (x, kind) in [
        (100.0, SnapKind::LayerEdge),
        (130.0, SnapKind::LayerCenter),
        (160.0, SnapKind::LayerEdge),
        (200.0, SnapKind::Bounds),
        (250.0, SnapKind::Guide),
    ] {
        targets.add(SnapTarget::new(Axis::Y, x, kind));
    }
    targets
}

fn at(point: (f64, f64)) -> Pos2 {
    pos2(point.0 as f32, point.1 as f32)
}

fn inject<T: Reports + 'static>(rig: &mut Rig<T>, input: ToolInput)
where
    for<'a> SelectToolPass<'a, T>: CanvasTool,
{
    let (ctx, id) = (rig.fixture().ctx().clone(), rig.canvas_id());
    ToolHost::inject(&ctx, id, input);
    rig.fixture().run_injected();
}

fn down<T: Reports + 'static>(rig: &mut Rig<T>, point: (f64, f64), mods: Mods)
where
    for<'a> SelectToolPass<'a, T>: CanvasTool,
{
    inject(rig, ToolInput::down(PointerButton::Primary, at(point)).mods(mods));
}

fn drag_to<T: Reports + 'static>(rig: &mut Rig<T>, point: (f64, f64), mods: Mods)
where
    for<'a> SelectToolPass<'a, T>: CanvasTool,
{
    inject(rig, ToolInput::moved(at(point)).mods(mods));
}

fn up<T: Reports + 'static>(rig: &mut Rig<T>, point: (f64, f64), mods: Mods)
where
    for<'a> SelectToolPass<'a, T>: CanvasTool,
{
    inject(rig, ToolInput::up(at(point)).mods(mods));
}

fn click<T: Reports + 'static>(rig: &mut Rig<T>, point: (f64, f64), mods: Mods)
where
    for<'a> SelectToolPass<'a, T>: CanvasTool,
{
    down(rig, point, mods);
    up(rig, point, mods);
}

/// A press, a drag and a release; the events.
fn stroke(rig: &mut Rig<MarqueeTool>, from: (f64, f64), to: (f64, f64), at_press: Mods, later: Mods) -> Vec<SelectEvent> {
    down(rig, from, at_press);
    drag_to(rig, to, later);
    up(rig, to, later);
    rig.tool_mut().events()
}

/// Holds `mods` from now on; one pass shows them to the tool.
fn hold<T: Reports + 'static>(rig: &mut Rig<T>, mods: Modifiers)
where
    for<'a> SelectToolPass<'a, T>: CanvasTool,
{
    rig.fixture().hold(mods).frame(Vec::new());
}

/// Gives the canvas the keyboard with a click that the tool then forgets.
fn focus<T: Reports + 'static>(rig: &mut Rig<T>)
where
    for<'a> SelectToolPass<'a, T>: CanvasTool,
{
    let corner = rig.canvas().rect.left_top() + egui::vec2(2.0, 2.0);
    rig.press_at(corner).release_at(corner);
    let mut tool = rig.tool_mut();
    tool.tool().reset();
    tool.events();
    drop(tool);
    // One pass drops the node the click's outline left in the tree.
    rig.fixture().frame(Vec::new());
}

fn press_key<T: Reports + 'static>(rig: &mut Rig<T>, key: Key, mods: Modifiers)
where
    for<'a> SelectToolPass<'a, T>: CanvasTool,
{
    rig.fixture().key(key, mods);
}

fn commit(rect: (f64, f64, f64, f64), operation: SelectionOperation) -> SelectEvent {
    SelectEvent::commit(SelectionShape::Rectangle(Rect::new(rect.0, rect.1, rect.2, rect.3)), operation)
}

fn polygon(points: &[(f64, f64)], operation: SelectionOperation) -> SelectEvent {
    SelectEvent::commit(SelectionShape::Polygon(points.iter().map(|&(x, y)| Point::new(x, y)).collect()), operation)
}

/// "begin", "update 1,0", "commit 2,0", "cancel"; other events as `Debug`.
fn tags(events: &[SelectEvent]) -> Vec<String> {
    events
        .iter()
        .map(|event| match event {
            SelectEvent::DragSelection(EditEvent::Begin { .. }) => "begin".to_owned(),
            SelectEvent::DragSelection(EditEvent::Update { value, .. }) => format!("update {},{}", value.delta[0], value.delta[1]),
            SelectEvent::DragSelection(EditEvent::Commit { after, .. }) => format!("commit {},{}", after.delta[0], after.delta[1]),
            SelectEvent::DragSelection(EditEvent::Cancel { .. }) => "cancel".to_owned(),
            other => format!("{other:?}"),
        })
        .collect()
}

/// Cancels the gesture the tool holds, as the app does on a tool switch.
fn cancel_with<T: Reports + 'static>(rig: &mut Rig<T>, reason: CancelReason)
where
    for<'a> SelectToolPass<'a, T>: CanvasTool,
{
    let (ctx, id) = (rig.fixture().ctx().clone(), rig.canvas_id());
    let _ = ToolHost::new().cancel(&ctx, id, &mut *rig.tool_mut(), reason);
    rig.fixture().frame(Vec::new());
}

// ---- the shared tool row ----

// ---- the marquees ----

/// The rectangle of the one `Commit` in `events`.
fn committed_rect(events: &[SelectEvent]) -> Rect {
    match events {
        [SelectEvent::Commit { shape: SelectionShape::Rectangle(rect), .. }] => *rect,
        _ => panic!("one rectangle commit: {events:?}"),
    }
}

/// A Fixed Ratio rectangle dragged past each edge of the document (400 x 300) stays inside it at its ratio, also from
/// a press between pixels, and the outline of the drag is what the release commits (photocraft#27082).
#[trial]
fn a_fixed_ratio_marquee_keeps_its_ratio_inside_the_document() {
    let document = Rect::new(0.0, 0.0, 400.0, 300.0);
    let mut marquee = rig("Marquee", MarqueeTool::new(MarqueeKind::Rectangle), Fake::empty());
    for ratio in [(2.0, 1.0), (1.0, 1.0), (16.0, 9.0)] {
        marquee.tool_mut().tool().constraint(Constraint::Ratio(ratio.0, ratio.1));
        for (from, to) in
            [((340.4, 100.5), (480.0, 290.0)), ((300.0, 250.6), (390.0, 420.0)), ((60.3, 200.0), (-90.0, 20.0)), ((200.0, 40.7), (20.0, -150.0))]
        {
            down(&mut marquee, from, NONE);
            drag_to(&mut marquee, to, NONE);
            let shown = marquee.tool().phase();
            up(&mut marquee, to, NONE);
            let rect = committed_rect(&marquee.tool_mut().events());
            let case = format!("{ratio:?} {from:?} to {to:?}: {rect:?}");
            assert_eq!(shown, SelectPhase::Marquee { rect: Some(rect) }, "{case}");
            assert_eq!(document.union(rect), document, "inside, {case}");
            // Rounding out to whole pixels adds less than two pixels to a side; a square stays one.
            let ratio = ratio.0 / ratio.1;
            let slack = if ratio == 1.0 { 0.0 } else { 2.0 * ratio };
            assert!((rect.width() - rect.height() * ratio).abs() <= slack, "at the ratio, {case}");
        }
    }
}

/// A Fixed Ratio drag along the document's edge that never gets inside selects nothing, as a click does.
#[trial]
fn a_fixed_ratio_drag_beside_the_document_selects_nothing() {
    let mut marquee = rig("Marquee", MarqueeTool::new(MarqueeKind::Rectangle), Fake::empty());
    marquee.tool_mut().tool().constraint(Constraint::Ratio(1.0, 1.0));
    let events = stroke(&mut marquee, (0.0, 100.5), (-90.0, 200.5), NONE, NONE);
    assert_eq!(events, [SelectEvent::Deselect]);
}

/// A 1 : 1 drag along one axis inside the document, which its ratio leaves with no area, selects the pixel under the
/// press as before, also with Add or Subtract.
#[trial]
fn a_fixed_ratio_drag_along_one_axis_inside_the_document_selects_a_pixel() {
    let selected = Fake::selected(Rect::new(300.0, 250.0, 350.0, 290.0));
    let mut marquee = rig("Marquee", MarqueeTool::new(MarqueeKind::Rectangle), selected);
    marquee.tool_mut().tool().constraint(Constraint::Ratio(1.0, 1.0));
    let events = stroke(&mut marquee, (20.5, 40.5), (60.5, 40.5), NONE, NONE);
    assert_eq!(events, [commit((20.0, 40.0, 21.0, 41.0), SelectionOperation::New)]);
    let events = stroke(&mut marquee, (20.5, 40.5), (60.5, 40.5), Mods::SHIFT, Mods::SHIFT);
    assert_eq!(events, [commit((20.0, 40.0, 21.0, 41.0), SelectionOperation::Add)]);
}

/// A 1 : 1 drag along one axis from a press outside the document selects nothing, whichever side it is on: New
/// deselects, Add and Subtract leave the selection. The canvas shows the document at a quarter of its size in its middle, so a
/// press can be beside it.
#[trial]
fn a_fixed_ratio_drag_along_one_axis_outside_the_document_selects_nothing() {
    fn quarter_size(room: ScreenRect) -> craft_behavior::CanvasView {
        craft_behavior::CanvasView::new(room, Point::new(200.0, 150.0), 0.25)
    }
    let selected = Fake::selected(Rect::new(300.0, 250.0, 350.0, 290.0));
    let mut marquee = ToolFixture::with_view("Marquee", Owned::new(MarqueeTool::new(MarqueeKind::Rectangle), selected), quarter_size, |_, _| {});
    marquee.tool_mut().tool().constraint(Constraint::Ratio(1.0, 1.0));
    marquee.fixture().frame(Vec::new());
    // The screen point that shows a document point.
    let screen = |point: (f64, f64)| (point.0 / 4.0 + 50.0, point.1 / 4.0 + 37.5);
    // The document points of the press and the pointer.
    for (from, to) in [
        ((-50.5, 40.5), (-10.5, 40.5)),
        ((-50.5, -30.5), (-10.5, -30.5)),
        ((-20.0, 40.5), (-20.0, 80.5)),
        ((400.0, 40.5), (450.0, 40.5)),
        ((100.5, 300.0), (140.5, 300.0)),
    ] {
        let (from, to) = (screen(from), screen(to));
        let events = stroke(&mut marquee, from, to, NONE, NONE);
        assert_eq!(events, [SelectEvent::Deselect], "{from:?} to {to:?}");
        for mods in [Mods::SHIFT, Mods::ALT] {
            let events = stroke(&mut marquee, from, to, mods, mods);
            assert_eq!(events, [], "{from:?} to {to:?} with {mods:?}");
        }
    }
    // The control: the same drag from a press inside the document selects the pixel under the press.
    let events = stroke(&mut marquee, screen((20.5, 40.5)), screen((60.5, 40.5)), NONE, NONE);
    assert_eq!(events, [commit((20.0, 40.0, 21.0, 41.0), SelectionOperation::New)]);
}

/// With a selection, the same drag with Add or Subtract reports nothing, so the selection stays.
#[trial]
fn a_fixed_ratio_drag_beside_the_document_keeps_the_selection_with_add_or_subtract() {
    let selected = Fake::selected(Rect::new(300.0, 250.0, 350.0, 290.0));
    let mut marquee = rig("Marquee", MarqueeTool::new(MarqueeKind::Rectangle), selected);
    marquee.tool_mut().tool().constraint(Constraint::Ratio(1.0, 1.0));
    for mods in [Mods::SHIFT, Mods::ALT] {
        let events = stroke(&mut marquee, (0.0, 100.5), (-90.0, 200.5), mods, mods);
        assert_eq!(events, [], "{mods:?}");
    }
}

/// A Fixed Ratio box held at the document's edge and moved with Space snaps at its size.
#[trial]
fn a_fixed_ratio_box_at_the_edge_snaps_with_space_at_its_size() {
    let mut targets = SnapTargets::new();
    targets.add(SnapTarget::new(Axis::Y, 397.0, SnapKind::Guide));
    let mut marquee = snapped_to("Marquee", MarqueeTool::new(MarqueeKind::Rectangle), Fake::empty(), targets);
    marquee.tool_mut().tool().constraint(Constraint::Ratio(1.0, 1.0));
    down(&mut marquee, (340.0, 100.0), NONE);
    drag_to(&mut marquee, (480.0, 240.0), NONE);
    assert_eq!(marquee.tool().phase(), SelectPhase::Marquee { rect: Some(Rect::new(340.0, 100.0, 400.0, 160.0)) });
    let space = egui::Event::Key { key: Key::Space, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
    marquee.fixture().frame(vec![space]);
    drag_to(&mut marquee, (480.0, 241.0), NONE);
    assert_eq!(marquee.tool().phase(), SelectPhase::Marquee { rect: Some(Rect::new(337.0, 101.0, 397.0, 161.0)) });
}

// Normal style: Shift pressed after the press squares, Alt pressed after it centres. With nothing selected Shift and
// Alt held at the press square and centre from the first move; with a selection they pick the operation only. Fixed
// Ratio and Fixed Size give whole-pixel rectangles, and a Shift square pressed between pixels has equal sides. The
// Single Row and Single Column Marquees keep a one-pixel drag. On a floating piece a plain press drags the outline and
// Cmd the piece; a Single Row press inside the selection drags the outline, and one released where it was pressed
// selects the row under it.
#[trial]
fn marquee_corners_follow_constraint_and_modifiers() {
    let mut marquee = rig("Marquee", MarqueeTool::new(MarqueeKind::Rectangle), Fake::empty());
    let events = stroke(&mut marquee, (10.5, 10.5), (50.5, 30.5), NONE, NONE);
    assert_eq!(events, [commit((10.0, 10.0, 51.0, 31.0), SelectionOperation::New)]);

    let events = stroke(&mut marquee, (10.5, 10.5), (50.5, 30.5), NONE, Mods::SHIFT);
    assert_eq!(events, [commit((10.0, 10.0, 31.0, 31.0), SelectionOperation::New)], "Shift after the press squares");

    let events = stroke(&mut marquee, (100.0, 100.0), (110.0, 120.0), NONE, Mods::ALT);
    assert_eq!(events, [commit((90.0, 80.0, 110.0, 120.0), SelectionOperation::New)], "Alt after the press centres");

    // #11389: with nothing selected the press modifiers count from the first move.
    let events = stroke(&mut marquee, (10.5, 10.5), (50.5, 30.5), Mods::SHIFT, Mods::SHIFT);
    assert_eq!(events, [commit((10.0, 10.0, 31.0, 31.0), SelectionOperation::Add)], "Shift at the press squares with nothing selected");
    let events = stroke(&mut marquee, (100.0, 100.0), (110.0, 120.0), Mods::ALT, Mods::ALT);
    assert_eq!(events, [commit((90.0, 80.0, 110.0, 120.0), SelectionOperation::New)], "Alt at the press centres with nothing selected");

    // #5472: a square pressed between pixels.
    let square = committed_rect(&stroke(&mut marquee, (10.3, 10.7), (50.6, 30.2), NONE, Mods::SHIFT));
    assert!(square.width() > 0.0 && square.width() == square.height(), "{square:?}");

    marquee.tool_mut().tool().constraint(Constraint::Ratio(2.0, 1.0));
    // #18142: the largest 2 : 1 box inside the drag, bound here by its width.
    let events = stroke(&mut marquee, (10.0, 10.0), (50.0, 40.0), NONE, NONE);
    assert_eq!(events, [commit((10.0, 10.0, 50.0, 30.0), SelectionOperation::New)]);

    marquee.tool_mut().tool().constraint(Constraint::Size(10.0, 10.0));
    let events = stroke(&mut marquee, (20.0, 20.0), (40.4, 60.4), NONE, NONE);
    assert_eq!(events, [commit((40.0, 60.0, 50.0, 70.0), SelectionOperation::New)], "the box follows the pointer");
    // #6015: Fixed Size between pixels is exactly its size.
    let fixed = committed_rect(&stroke(&mut marquee, (20.3, 20.6), (40.7, 60.2), NONE, NONE));
    assert_eq!((fixed.width(), fixed.height()), (10.0, 10.0), "{fixed:?}");

    // photocraft#27082: a Fixed Ratio ellipse and a Normal rectangle still run past the edge.
    let mut ellipse = rig("Marquee", MarqueeTool::new(MarqueeKind::Ellipse), Fake::empty());
    ellipse.tool_mut().tool().constraint(Constraint::Ratio(1.0, 1.0));
    let events = stroke(&mut ellipse, (340.0, 100.0), (480.0, 290.0), NONE, NONE);
    assert_eq!(events, [SelectEvent::commit(SelectionShape::Ellipse(Rect::new(340.0, 100.0, 480.0, 240.0)), SelectionOperation::New)]);
    marquee.tool_mut().tool().constraint(Constraint::Free);
    let events = stroke(&mut marquee, (340.0, 100.0), (480.0, 290.0), NONE, NONE);
    assert_eq!(events, [commit((340.0, 100.0, 480.0, 290.0), SelectionOperation::New)]);

    // With a selection the press modifiers pick the operation and neither square nor centre.
    let mut marquee = rig("Marquee", MarqueeTool::new(MarqueeKind::Rectangle), Fake::selected(Rect::new(300.0, 250.0, 350.0, 290.0)));
    let events = stroke(&mut marquee, (10.5, 10.5), (50.5, 30.5), Mods::SHIFT, Mods::SHIFT);
    assert_eq!(events, [commit((10.0, 10.0, 51.0, 31.0), SelectionOperation::Add)], "Shift at the press is Add, not square");
    let events = stroke(&mut marquee, (100.0, 100.0), (110.0, 120.0), Mods::ALT, Mods::ALT);
    assert_eq!(events, [commit((100.0, 100.0, 110.0, 120.0), SelectionOperation::Subtract)], "Alt at the press is Subtract, not centred");

    // #2391: a one-pixel line drag is a selection.
    let mut marquee = rig("Marquee", MarqueeTool::new(MarqueeKind::SingleRow), Fake::empty());
    let events = stroke(&mut marquee, (30.5, 20.5), (31.5, 20.5), NONE, NONE);
    assert_eq!(events, [commit((0.0, 20.0, 400.0, 21.0), SelectionOperation::New)]);
    marquee.tool_mut().tool().kind(MarqueeKind::SingleColumn);
    let events = stroke(&mut marquee, (30.5, 20.5), (30.5, 21.5), NONE, NONE);
    assert_eq!(events, [commit((30.0, 0.0, 31.0, 300.0), SelectionOperation::New)]);

    // #11368: on a floating piece (the selection shown 20 pixels to the right) a plain press drags the outline and Cmd
    // the piece; a press beside the piece, still inside the selection, starts a new marquee.
    let piece = Rect::new(120.0, 100.0, 220.0, 200.0);
    let mut marquee = rig("Marquee", MarqueeTool::new(MarqueeKind::Rectangle), Fake::floating(Rect::new(100.0, 100.0, 200.0, 200.0), piece));
    down(&mut marquee, (210.0, 150.0), NONE);
    assert_eq!(marquee.tool().phase(), SelectPhase::Dragging(SelectionDrag::new(DragKind::Outline, [0, 0])), "a plain press on the piece");
    up(&mut marquee, (210.0, 150.0), NONE);
    assert_eq!(tags(&marquee.tool_mut().events()), ["begin", "commit 0,0"]);
    down(&mut marquee, (210.0, 150.0), Mods::CMD);
    assert_eq!(marquee.tool().phase(), SelectPhase::Dragging(SelectionDrag::new(DragKind::pixels(false), [0, 0])), "a Cmd press on the piece");
    up(&mut marquee, (210.0, 150.0), Mods::CMD);
    marquee.tool_mut().events();
    down(&mut marquee, (110.0, 150.0), NONE);
    assert!(matches!(marquee.tool().phase(), SelectPhase::Marquee { .. }), "beside the piece: {:?}", marquee.tool().phase());
    up(&mut marquee, (110.0, 150.0), NONE);
    marquee.tool_mut().events();

    // #11392: a Single Row press inside the selection drags the outline; released where it was pressed it selects the
    // row under the press (the drag's Cancel, then the Commit).
    let mut marquee = rig("Marquee", MarqueeTool::new(MarqueeKind::SingleRow), Fake::selected(Rect::new(100.0, 100.0, 200.0, 200.0)));
    down(&mut marquee, (150.0, 150.5), NONE);
    drag_to(&mut marquee, (170.0, 150.5), NONE);
    up(&mut marquee, (170.0, 150.5), NONE);
    assert_eq!(tags(&marquee.tool_mut().events()), ["begin", "update 20,0", "commit 20,0"]);
    click(&mut marquee, (150.0, 120.5), NONE);
    let events = marquee.tool_mut().events();
    assert_eq!(tags(&events[..2]), ["begin", "cancel"], "{events:?}");
    assert_eq!(events[2..], [commit((0.0, 120.0, 400.0, 121.0), SelectionOperation::New)]);
}

// Cmd inside the selection drags pixels, Cmd+Alt a copy; Cmd outside it is the Move tool's, so the host starts no
// gesture.

// A selection drag reports Begin, whole-pixel Updates (only when the rounded delta changes) and Commit; a cancel reports
// Cancel and nothing else; a release without travel commits a zero delta.
#[trial]
fn marquee_selection_drag_reports_whole_pixel_deltas_and_cancel() {
    let mut rig = rig("Marquee", MarqueeTool::new(MarqueeKind::Rectangle), Fake::selected(Rect::new(100.0, 100.0, 200.0, 200.0)));
    // The first move goes past the press arena's slop, so the press is a drag; the later ones move by parts of a pixel.
    down(&mut rig, (150.0, 150.0), NONE);
    drag_to(&mut rig, (160.2, 150.2), NONE);
    drag_to(&mut rig, (160.6, 150.0), NONE);
    drag_to(&mut rig, (160.7, 150.0), NONE);
    up(&mut rig, (162.0, 150.0), NONE);
    // The release elsewhere is a move there, then the button coming up.
    assert_eq!(tags(&rig.tool_mut().events()), ["begin", "update 10,0", "update 11,0", "update 12,0", "commit 12,0"]);

    click(&mut rig, (150.0, 150.0), NONE);
    assert_eq!(tags(&rig.tool_mut().events()), ["begin", "commit 0,0"]);

    down(&mut rig, (150.0, 150.0), NONE);
    drag_to(&mut rig, (170.0, 150.0), NONE);
    cancel_with(&mut rig, CancelReason::Removed);
    let events = rig.tool_mut().events();
    assert_eq!(tags(&events), ["begin", "update 20,0", "cancel"]);
    assert!(matches!(events.last(), Some(SelectEvent::DragSelection(EditEvent::Cancel { reason: CancelReason::Removed, .. }))), "{events:?}");
    assert_eq!(rig.tool().phase(), SelectPhase::Idle);
}

// A marquee corner snaps to the guide at x = 100. A dragged selection snaps by its bounds, once and before the delta
// rounds: from (35, 45) to (93, 45) its centre lands on the guide (55 pixels), where a second snap of the pointer
// itself would have moved it 70. Control suspends both.
#[trial]
fn a_marquee_corner_and_a_dragged_selection_snap_to_a_guide() {
    let mut rig = snapped_rig("Marquee", MarqueeTool::new(MarqueeKind::Rectangle), Fake::empty());
    let events = stroke(&mut rig, (20.0, 20.0), (96.0, 60.0), NONE, NONE);
    assert_eq!(events, [commit((20.0, 20.0, 100.0, 60.0), SelectionOperation::New)], "the corner snaps to the guide");
    down(&mut rig, (20.0, 20.0), NONE);
    hold(&mut rig, Modifiers::CTRL);
    drag_to(&mut rig, (96.0, 60.0), Mods::CTRL);
    up(&mut rig, (96.0, 60.0), Mods::CTRL);
    hold(&mut rig, Modifiers::NONE);
    assert_eq!(rig.tool_mut().events(), [commit((20.0, 20.0, 96.0, 60.0), SelectionOperation::New)], "Control suspends the corner snap");

    let mut rig = snapped_rig("Marquee", MarqueeTool::new(MarqueeKind::Rectangle), Fake::selected(Rect::new(30.0, 30.0, 60.0, 60.0)));
    down(&mut rig, (35.0, 45.0), NONE);
    drag_to(&mut rig, (93.0, 45.0), NONE);
    up(&mut rig, (93.0, 45.0), NONE);
    assert_eq!(tags(&rig.tool_mut().events()), ["begin", "update 55,0", "commit 55,0"], "the bounds snap once");
    down(&mut rig, (35.0, 45.0), NONE);
    hold(&mut rig, Modifiers::CTRL);
    drag_to(&mut rig, (93.0, 45.0), Mods::CTRL);
    up(&mut rig, (93.0, 45.0), Mods::CTRL);
    hold(&mut rig, Modifiers::NONE);
    assert_eq!(tags(&rig.tool_mut().events()), ["begin", "update 58,0", "commit 58,0"], "Control suspends the box snap");

    // A click inside a selection whose edge lies within the tolerance of the guide moves nothing and calls no snap of
    // its bounds.
    let near = Rect::new(72.0, 30.0, 97.0, 60.0);
    let mut rig = snapped_rig("Marquee", MarqueeTool::new(MarqueeKind::Rectangle), Fake::selected(near));
    click(&mut rig, (80.0, 45.0), NONE);
    assert_eq!(tags(&rig.tool_mut().events()), ["begin", "commit 0,0"], "a click commits a zero delta");
    let mut rig = snapped_rig("Marquee", MarqueeTool::new(MarqueeKind::SingleRow), Fake::selected(near));
    click(&mut rig, (80.0, 45.5), NONE);
    let events = rig.tool_mut().events();
    assert_eq!(tags(&events[..2]), ["begin", "cancel"], "{events:?}");
    assert_eq!(events[2..], [commit((0.0, 45.0, 400.0, 46.0), SelectionOperation::New)], "the click selects the row");
    // The clicked line snaps as a point: 4.5 pixels left of the guide, the column on it.
    let mut rig = snapped_rig("Marquee", MarqueeTool::new(MarqueeKind::SingleColumn), Fake::selected(near));
    click(&mut rig, (95.5, 45.0), NONE);
    let events = rig.tool_mut().events();
    assert_eq!(events[2..], [commit((100.0, 0.0, 101.0, 300.0), SelectionOperation::New)], "the click selects the guide's column");
}

// storytold/photocraft#16862: under Photoshop's rules a marquee's corners snap to no layer edge or centre and not to the
// document's edge, and still to a guide. Every kind (the default) pulls them onto all of them.
#[trial]
fn photoshop_s_marquee_corners_leave_out_layers_and_the_document_edge() {
    let mut marquee = MarqueeTool::new(MarqueeKind::Rectangle);
    marquee.snapping(SelectSnap::PHOTOSHOP);
    let mut rig = snapped_to("Marquee", marquee, Fake::empty(), kinds_apart());
    let events = stroke(&mut rig, (104.0, 20.0), (157.0, 60.0), NONE, NONE);
    assert_eq!(events, [commit((104.0, 20.0, 157.0, 60.0), SelectionOperation::New)], "the layer's edges stay apart");
    let events = stroke(&mut rig, (104.0, 20.0), (127.0, 60.0), NONE, NONE);
    assert_eq!(events, [commit((104.0, 20.0, 127.0, 60.0), SelectionOperation::New)], "the layer's centre stays apart");
    let events = stroke(&mut rig, (104.0, 20.0), (197.0, 60.0), NONE, NONE);
    assert_eq!(events, [commit((104.0, 20.0, 197.0, 60.0), SelectionOperation::New)], "the document's edge stays apart");
    let events = stroke(&mut rig, (104.0, 20.0), (247.0, 60.0), NONE, NONE);
    assert_eq!(events, [commit((104.0, 20.0, 250.0, 60.0), SelectionOperation::New)], "the guide snaps");

    let mut rig = snapped_to("Marquee", MarqueeTool::new(MarqueeKind::Rectangle), Fake::empty(), kinds_apart());
    let events = stroke(&mut rig, (104.0, 20.0), (157.0, 60.0), NONE, NONE);
    assert_eq!(events, [commit((100.0, 20.0, 160.0, 60.0), SelectionOperation::New)], "every kind pulls onto the edges");
    let events = stroke(&mut rig, (104.0, 20.0), (197.0, 60.0), NONE, NONE);
    assert_eq!(events, [commit((100.0, 20.0, 200.0, 60.0), SelectionOperation::New)], "and onto the document's edge");
}

// storytold/photocraft#28579: a line marquee selects the line under the pointer beside every target but a guide or the
// grid, whatever the tool's rules, for a press outside the selection and a click inside it.
#[trial]
fn line_marquees_snap_to_guides_and_the_grid_only() {
    let mut targets = kinds_apart();
    targets.add(SnapTarget::new(Axis::Y, 60.0, SnapKind::Center));
    targets.add(SnapTarget::new(Axis::Y, 80.0, SnapKind::Selection));
    targets.add(SnapTarget::new(Axis::Y, 300.0, SnapKind::Grid));
    let column = |x: f64| commit((x, 0.0, x + 1.0, 300.0), SelectionOperation::New);
    // Beside the layer's edges and centre, the document's edge and centre and the selection's edge, then the guide at
    // 250 and the grid line at 300.
    let clicks = [(102.5, 102.0), (127.5, 127.0), (157.5, 157.0), (197.5, 197.0), (62.5, 62.0), (77.5, 77.0), (247.5, 250.0), (302.5, 300.0)];
    for rules in [SelectSnap::ALL, SelectSnap::PHOTOSHOP] {
        for selected in [false, true] {
            let probe = if selected { Fake::selected(Rect::new(10.0, 10.0, 390.0, 290.0)) } else { Fake::empty() };
            let mut tool = MarqueeTool::new(MarqueeKind::SingleColumn);
            tool.snapping(rules);
            let mut rig = snapped_to("Marquee", tool, probe, targets.clone());
            for (x, selects) in clicks {
                click(&mut rig, (x, 45.0), NONE);
                let events = rig.tool_mut().events();
                assert_eq!(events.last(), Some(&column(selects)), "a click at {x}, inside a selection: {selected}, {rules:?}");
            }
        }
    }
}

// storytold/photocraft#16863: under Photoshop's rules a dragged selection's bounds snap to no layer edge or centre, and
// still to the document's edge, for the Marquee, the Lasso and the Polygonal Lasso (Cmd: its plain press does not drag).
// The selection is 30 wide from x = 30.
#[trial]
fn photoshop_s_selection_drag_leaves_out_layers_but_not_the_document_edge() {
    fn drags<T: Reports + 'static>(mut rig: Rig<T>, mods: Mods, name: &str, moves: &[(f64, &str)])
    where
        for<'a> SelectToolPass<'a, T>: CanvasTool,
    {
        let modifiers = if mods.cmd { Modifiers::MAC_CMD } else { Modifiers::NONE };
        for (to, tag) in moves {
            hold(&mut rig, modifiers);
            down(&mut rig, (35.0, 45.0), mods);
            drag_to(&mut rig, (*to, 45.0), mods);
            up(&mut rig, (*to, 45.0), mods);
            hold(&mut rig, Modifiers::NONE);
            let events = rig.tool_mut().events();
            assert_eq!(tags(&events).last().map(String::as_str), Some(*tag), "{name} to {to}: {events:?}");
        }
    }
    let selected = || Fake::selected(Rect::new(30.0, 30.0, 60.0, 60.0));
    // Left edge 4 right of the layer's edge at 100; centre 3 left of its centre at 130; right edge 3 left of the
    // document's edge at 200.
    let photoshop = [(109.0, "commit 74,0"), (117.0, "commit 82,0"), (172.0, "commit 140,0")];
    let every = [(109.0, "commit 70,0"), (117.0, "commit 85,0"), (172.0, "commit 140,0")];

    let mut marquee = MarqueeTool::new(MarqueeKind::Rectangle);
    marquee.snapping(SelectSnap::PHOTOSHOP);
    drags(snapped_to("Marquee", marquee, selected(), kinds_apart()), NONE, "Marquee", &photoshop);
    let mut lasso = LassoTool::new();
    lasso.snapping(SelectSnap::PHOTOSHOP);
    drags(snapped_to("Lasso", lasso, selected(), kinds_apart()), NONE, "Lasso", &photoshop);
    let mut polygon = PolygonLassoTool::new();
    polygon.snapping(SelectSnap::PHOTOSHOP);
    drags(snapped_to("Polygonal Lasso", polygon, selected(), kinds_apart()), Mods::CMD, "Polygonal Lasso", &photoshop);

    drags(snapped_to("Marquee", MarqueeTool::new(MarqueeKind::Rectangle), selected(), kinds_apart()), NONE, "default Marquee", &every);
}

// Inside the click distance a selection drag still moves: one that snapping pulls back to its start (its edge on the
// guide, moved 2 pixels off it) changed nothing and ends with a cancel, not the click's zero commit, so the Single Row
// Marquee selects no row. A press whose pointer stays within half a pixel of it is a click, snapped or not.
#[trial]
fn a_selection_drag_that_snaps_back_is_no_click_and_a_jittered_press_is() {
    let on_guide = Rect::new(75.0, 30.0, 100.0, 60.0);
    for kind in [MarqueeKind::Rectangle, MarqueeKind::SingleRow] {
        let mut rig = snapped_rig("Marquee", MarqueeTool::new(kind), Fake::selected(on_guide));
        down(&mut rig, (80.0, 45.5), NONE);
        drag_to(&mut rig, (82.0, 45.5), NONE);
        up(&mut rig, (82.0, 45.5), NONE);
        assert_eq!(tags(&rig.tool_mut().events()), ["begin", "cancel"], "{kind:?}: snapped back, no click");

        down(&mut rig, (80.0, 45.5), NONE);
        drag_to(&mut rig, (80.2, 45.2), NONE);
        up(&mut rig, (80.2, 45.2), NONE);
        let events = rig.tool_mut().events();
        match kind {
            MarqueeKind::SingleRow => {
                assert_eq!(tags(&events[..2]), ["begin", "cancel"], "{events:?}");
                assert_eq!(events[2..], [commit((0.0, 45.0, 400.0, 46.0), SelectionOperation::New)], "the jittered click selects the row");
            }
            _ => assert_eq!(tags(&events), ["begin", "commit 0,0"], "{kind:?}: a jittered press is a click"),
        }
    }
}

// ---- the Lasso ----

// An open New outline hides the selection it will replace: the lasso reports it from the Alt-click on, not before or after.
#[trial]
fn an_open_new_lasso_outline_replaces_the_selection() {
    let mut rig = rig("Lasso", LassoTool::new(), Fake::empty());
    focus(&mut rig);
    assert!(!rig.tool_mut().tool().replaces_selection());
    rig.press_at(at((100.0, 100.0))).move_to(at((140.0, 100.0)));
    hold(&mut rig, Modifiers::ALT);
    rig.release_at(at((140.0, 100.0)));
    assert!(rig.tool_mut().tool().replaces_selection(), "the outline is open with the operation New");
    hold(&mut rig, Modifiers::NONE);
    assert!(!rig.tool_mut().tool().replaces_selection(), "closing it ends the replacement");
}

// Alt pressed during a freehand drag turns on straight segments, Alt-clicks add vertices and releasing Alt closes. A
// first press with Alt and nothing selected starts straight segments and stays New; Backspace and a secondary press
// each retract one vertex, and a click on the last point closes. Alt stays down across presses and releases, as a
// hand holds it, so the pointer and the keyboard here are the hand's (an injected release lets go of its modifiers).
#[trial]
fn lasso_alt_clicks_make_straight_segments_that_retract_and_close() {
    let hand_click = |rig: &mut Rig<LassoTool>, point: (f64, f64)| {
        rig.press_at(at(point)).release_at(at(point));
    };
    let mut rig = rig("Lasso", LassoTool::new(), Fake::empty());
    focus(&mut rig);
    rig.press_at(at((100.0, 100.0))).move_to(at((140.0, 100.0)));
    hold(&mut rig, Modifiers::ALT);
    rig.release_at(at((140.0, 100.0)));
    assert_eq!(rig.tool().phase(), SelectPhase::Outline { points: 2 }, "with Alt down the release keeps the outline open");
    hand_click(&mut rig, (140.0, 140.0));
    hand_click(&mut rig, (100.0, 140.0));
    assert!(rig.tool_mut().events().is_empty(), "Alt-clicks add vertices");
    hold(&mut rig, Modifiers::NONE);
    let events = rig.tool_mut().events();
    assert_eq!(events, [polygon(&[(100.0, 100.0), (140.0, 100.0), (140.0, 140.0), (100.0, 140.0)], SelectionOperation::New)], "releasing Alt closes");

    hold(&mut rig, Modifiers::ALT);
    for point in [(100.0, 100.0), (200.0, 100.0), (200.0, 200.0), (100.0, 200.0), (150.0, 250.0)] {
        hand_click(&mut rig, point);
    }
    assert_eq!(rig.tool().phase(), SelectPhase::Outline { points: 5 }, "a first Alt press with nothing selected starts straight segments");
    press_key(&mut rig, Key::Backspace, Modifiers::ALT);
    assert_eq!(rig.tool().phase(), SelectPhase::Outline { points: 4 }, "Backspace retracts");
    let right = at((300.0, 300.0));
    rig.fixture().frame(vec![pointer::moved(right)]).frame(vec![pointer::secondary(right, true)]).frame(vec![pointer::secondary(right, false)]);
    assert_eq!(rig.tool().phase(), SelectPhase::Outline { points: 3 }, "a secondary press retracts");
    hand_click(&mut rig, (200.0, 200.0));
    let events = rig.tool_mut().events();
    assert_eq!(
        events,
        [polygon(&[(100.0, 100.0), (200.0, 100.0), (200.0, 200.0)], SelectionOperation::New)],
        "a click on the last point closes, New"
    );
    hold(&mut rig, Modifiers::NONE);
    assert!(rig.tool_mut().events().is_empty(), "nothing is left to close");
}

// A plain press inside the selection drags the outline instead of drawing.

// A click outside the selection deselects only when its operation is New: a Shift, Alt or Shift+Alt click, or a plain
// click with Add on the bar, keeps the selection (#13612). A drag from the same point still selects.
#[trial]
fn a_lasso_click_deselects_only_in_new_mode() {
    let selected = Rect::new(20.0, 20.0, 100.0, 100.0);
    let shift_alt = Mods { shift: true, alt: true, ..NONE };
    for (mods, deselects) in [(NONE, true), (Mods::SHIFT, false), (Mods::ALT, false), (shift_alt, false)] {
        let mut clicked = rig("Lasso", LassoTool::new(), Fake::selected(selected));
        click(&mut clicked, (200.0, 150.0), mods);
        let expected = if deselects { vec![SelectEvent::Deselect] } else { Vec::new() };
        assert_eq!(clicked.tool_mut().events(), expected, "a click with {mods:?}");
    }

    let mut adding = rig("Lasso", LassoTool::new(), Fake::selected(selected));
    adding.tool_mut().tool().operation(SelectionOperation::Add);
    click(&mut adding, (200.0, 150.0), NONE);
    assert!(adding.tool_mut().events().is_empty(), "a plain click with Add on the bar keeps the selection");

    let mut drawing = rig("Lasso", LassoTool::new(), Fake::selected(selected));
    down(&mut drawing, (200.0, 150.0), NONE);
    for point in [(260.0, 150.0), (260.0, 200.0), (230.0, 220.0)] {
        drag_to(&mut drawing, point, NONE);
    }
    up(&mut drawing, (200.0, 200.0), NONE);
    assert!(
        matches!(drawing.tool_mut().events().as_slice(), [SelectEvent::Commit { operation: SelectionOperation::New, .. }]),
        "a drag from outside the selection still selects"
    );
}

// A freehand outline drawn inside the click distance still closes into a selection: the lasso follows the pointer from
// the press, and only an outline of fewer than three points is a click.
#[trial]
fn a_lasso_drawn_inside_the_click_distance_selects() {
    let mut rig = rig("Lasso", LassoTool::new(), Fake::empty());
    down(&mut rig, (100.0, 100.0), NONE);
    for point in [(101.0, 100.0), (100.0, 100.75)] {
        drag_to(&mut rig, point, NONE);
    }
    up(&mut rig, (100.0, 100.75), NONE);
    assert!(
        matches!(rig.tool_mut().events().as_slice(), [SelectEvent::Commit { operation: SelectionOperation::New, .. }]),
        "a lasso a pixel across selects"
    );
}

// The outline keeps the operation its first press latched: Alt at the press over a selection subtracts, and letting go
// of Alt during the drag changes neither the operation the tool reports nor the commit's. No outline, no operation.
#[trial]
fn the_lasso_reports_the_operation_its_outline_latched() {
    let mut rig = rig("Lasso", LassoTool::new(), Fake::selected(Rect::new(20.0, 20.0, 100.0, 100.0)));
    assert_eq!(rig.tool_mut().tool().outline_operation(), None);
    down(&mut rig, (200.0, 150.0), Mods::ALT);
    drag_to(&mut rig, (260.0, 150.0), Mods::ALT);
    assert_eq!(rig.tool_mut().tool().outline_operation(), Some(SelectionOperation::Subtract));
    for point in [(260.0, 200.0), (230.0, 220.0)] {
        drag_to(&mut rig, point, NONE);
    }
    assert_eq!(rig.tool_mut().tool().outline_operation(), Some(SelectionOperation::Subtract), "Alt let go keeps the latched operation");
    up(&mut rig, (200.0, 200.0), NONE);
    assert!(
        matches!(rig.tool_mut().events().as_slice(), [SelectEvent::Commit { operation: SelectionOperation::Subtract, .. }]),
        "the commit subtracts"
    );
    assert_eq!(rig.tool_mut().tool().outline_operation(), None, "the closed outline has no operation");
}

// ---- the Polygonal Lasso ----

// Shift puts a segment on the axis or the 45 degree line from the last vertex, not for the first vertex and not with
// Alt.
#[trial]
fn polygon_shift_constrains_to_45_degrees() {
    let mut rig = rig("Polygonal Lasso", PolygonLassoTool::new(), Fake::empty());
    focus(&mut rig);
    hold(&mut rig, Modifiers::SHIFT);
    click(&mut rig, (50.0, 50.0), Mods::SHIFT);
    // Shift held since the first click only set Add: it snaps once released and pressed again.
    hold(&mut rig, Modifiers::NONE);
    drag_to(&mut rig, (100.0, 60.0), NONE);
    hold(&mut rig, Modifiers::SHIFT);
    // 11 degrees from the last vertex goes onto the axis, keeping the pointer's x.
    click(&mut rig, (150.0, 70.0), Mods::SHIFT);
    hold(&mut rig, Modifiers::SHIFT | Modifiers::ALT);
    click(&mut rig, (140.0, 170.0), Mods { shift: true, alt: true, ..NONE });
    hold(&mut rig, Modifiers::NONE);
    press_key(&mut rig, Key::Enter, Modifiers::NONE);
    let events = rig.tool_mut().events();
    let [SelectEvent::Commit { shape: SelectionShape::Polygon(points), operation, .. }] = events.as_slice() else { panic!("one commit: {events:?}") };
    assert_eq!(*operation, SelectionOperation::Add);
    assert_eq!(points.len(), 3);
    assert_eq!(points[0], Point::new(50.0, 50.0), "the first vertex is never turned");
    assert_eq!(points[1], Point::new(150.0, 50.0));
    assert_eq!(points[2], Point::new(140.0, 170.0), "Shift with Alt keeps the point");
}

// One outline: Alt at the first click with a selection latches Subtract for every later click; Backspace and a
// secondary press each retract a vertex; an Alt drag adds freehand points; a double click closes. A second outline
// closes on a click on its start, with the operation New.
#[trial]
fn a_polygonal_lasso_closes_by_double_click_or_its_start_and_retracts_by_backspace_or_secondary_press() {
    let mut rig = rig("Polygonal Lasso", PolygonLassoTool::new(), Fake::selected(Rect::new(300.0, 250.0, 350.0, 290.0)));
    focus(&mut rig);
    hold(&mut rig, Modifiers::ALT);
    click(&mut rig, (100.0, 100.0), Mods::ALT);
    hold(&mut rig, Modifiers::NONE);
    for point in [(200.0, 100.0), (250.0, 150.0), (260.0, 160.0)] {
        click(&mut rig, point, NONE);
    }
    press_key(&mut rig, Key::Backspace, Modifiers::NONE);
    assert_eq!(rig.tool().phase(), SelectPhase::Outline { points: 3 }, "Backspace retracts");
    inject(&mut rig, ToolInput::down(PointerButton::Secondary, at((300.0, 50.0))));
    inject(&mut rig, ToolInput::up(at((300.0, 50.0))));
    assert_eq!(rig.tool().phase(), SelectPhase::Outline { points: 2 }, "a secondary press retracts");
    hold(&mut rig, Modifiers::ALT);
    down(&mut rig, (200.0, 200.0), Mods::ALT);
    drag_to(&mut rig, (180.0, 220.0), Mods::ALT);
    drag_to(&mut rig, (160.0, 230.0), Mods::ALT);
    up(&mut rig, (160.0, 230.0), Mods::ALT);
    hold(&mut rig, Modifiers::NONE);
    assert!(rig.tool_mut().events().is_empty(), "the outline stays open");
    rig.double_press_at(at((120.0, 200.0)));
    let events = rig.tool_mut().events();
    let drawn = [(100.0, 100.0), (200.0, 100.0), (200.0, 200.0), (180.0, 220.0), (160.0, 230.0), (120.0, 200.0)];
    assert_eq!(events, [polygon(&drawn, SelectionOperation::Subtract)], "a double click closes; the Alt drag is freehand");

    for point in [(100.0, 100.0), (200.0, 100.0), (200.0, 200.0), (100.0, 100.0)] {
        click(&mut rig, point, NONE);
    }
    let events = rig.tool_mut().events();
    assert_eq!(events, [polygon(&[(100.0, 100.0), (200.0, 100.0), (200.0, 200.0)], SelectionOperation::New)], "a click on the start closes");
}

/// The square the vertex-history trials draw, its first vertex Shift-clicked (Add).
const SQUARE: [(f64, f64); 4] = [(100.0, 100.0), (200.0, 100.0), (200.0, 200.0), (100.0, 200.0)];

/// The open outline's points.
fn outline(rig: &mut Rig<PolygonLassoTool>) -> Vec<(f64, f64)> {
    rig.tool_mut().tool().points().iter().map(|p| (p.x, p.y)).collect()
}

/// A Polygonal Lasso over a selection with the first `n` vertices of [`SQUARE`] placed, the first Shift-clicked.
fn square_begun(n: usize) -> Rig<PolygonLassoTool> {
    let mut rig = rig("Polygonal Lasso", PolygonLassoTool::new(), Fake::selected(Rect::new(300.0, 250.0, 350.0, 290.0)));
    focus(&mut rig);
    hold(&mut rig, Modifiers::SHIFT);
    click(&mut rig, SQUARE[0], Mods::SHIFT);
    hold(&mut rig, Modifiers::NONE);
    for point in &SQUARE[1..n] {
        click(&mut rig, *point, NONE);
    }
    rig
}

// Vertex history: Undo retracts as Backspace does and Redo puts the vertices back in order, a new vertex forgets them;
// undoing the only vertex cancels, leaving nothing to redo.
#[trial]
fn polygonal_lasso_vertex_undo_and_redo() {
    let mut rig = square_begun(4);
    {
        let mut owned = rig.tool_mut();
        let tool = owned.tool();
        assert!(tool.can_undo_vertex() && !tool.can_redo_vertex());
        assert!(tool.undo_vertex() && tool.undo_vertex());
        assert_eq!(tool.phase(), SelectPhase::Outline { points: 2 });
        assert!(tool.redo_vertex());
    }
    assert_eq!(outline(&mut rig), SQUARE[..3], "Redo puts back the last vertex undone first");
    press_key(&mut rig, Key::Backspace, Modifiers::NONE);
    assert!(rig.tool_mut().tool().can_redo_vertex(), "Backspace is a retract Redo puts back");
    click(&mut rig, (150.0, 250.0), NONE);
    assert!(!rig.tool_mut().tool().can_redo_vertex(), "a new vertex forgets the retracted ones");
    assert!(rig.tool_mut().tool().undo_vertex() && rig.tool_mut().tool().redo_vertex());
    assert!(!rig.tool_mut().tool().redo_vertex(), "the Backspace's vertex was forgotten");
    assert_eq!(outline(&mut rig), [SQUARE[0], SQUARE[1], (150.0, 250.0)]);
    for _ in 0..3 {
        assert!(rig.tool_mut().tool().undo_vertex());
    }
    assert_eq!(rig.tool().phase(), SelectPhase::Idle, "undoing the only vertex cancels");
    assert!(!rig.tool_mut().tool().can_redo_vertex() && !rig.tool_mut().tool().can_reopen());
    assert!(rig.tool_mut().events().is_empty());
}

// A closed outline reopens as it was just before the close, with its operation, carries on and closes again; while
// unchanged it recloses with no event.
#[trial]
fn a_closed_polygonal_lasso_outline_reopens_and_recloses() {
    let mut rig = square_begun(3);
    assert!(!rig.tool_mut().tool().can_reopen(), "nothing closed yet");
    // A double click adds its vertex and closes; the Add latched by Shift comes back with the points.
    rig.double_press_at(at(SQUARE[3]));
    assert_eq!(rig.tool_mut().events(), [polygon(&SQUARE, SelectionOperation::Add)]);
    {
        let mut owned = rig.tool_mut();
        let tool = owned.tool();
        assert!(!tool.can_undo_vertex() && tool.reopen());
        assert_eq!(tool.phase(), SelectPhase::Outline { points: 4 });
        assert_eq!(tool.outline_operation(), Some(SelectionOperation::Add));
        assert!(!tool.can_reopen() && tool.reclose(), "unchanged, it closes again");
        assert_eq!(tool.phase(), SelectPhase::Idle);
        assert!(tool.events().is_empty(), "with no event");
        assert!(tool.reopen() && tool.undo_vertex(), "and reopens again");
        assert!(!tool.can_reclose(), "an edited outline doesn't reclose");
        assert!(tool.redo_vertex() && tool.can_reclose());
    }
    assert_eq!(outline(&mut rig), SQUARE);
    click(&mut rig, (50.0, 150.0), NONE);
    press_key(&mut rig, Key::Enter, Modifiers::NONE);
    let mut longer = SQUARE.to_vec();
    longer.push((50.0, 150.0));
    assert_eq!(rig.tool_mut().events(), [polygon(&longer, SelectionOperation::Add)], "the reopened outline carries on and closes again");
    assert!(rig.tool_mut().tool().can_reopen());
}

// A reopened outline that is escaped can be reopened again, and a two-point line closed with Enter reopens too.
#[trial]
fn polygonal_lasso_history_keeps_every_closed_outline() {
    let mut rig = rig("Polygonal Lasso", PolygonLassoTool::new(), Fake::selected(Rect::new(300.0, 250.0, 350.0, 290.0)));
    focus(&mut rig);
    for point in [(100.0, 100.0), (200.0, 100.0), (260.0, 120.0)] {
        click(&mut rig, point, NONE);
    }
    press_key(&mut rig, Key::Enter, Modifiers::NONE);
    rig.tool_mut().events();
    {
        let mut owned = rig.tool_mut();
        let tool = owned.tool();
        assert!(tool.reopen());
    }
    press_key(&mut rig, Key::Escape, Modifiers::NONE);
    assert_eq!(rig.tool().phase(), SelectPhase::Idle);
    assert!(rig.tool_mut().tool().can_reopen() && rig.tool_mut().tool().reopen(), "escaped, it can be reopened again");
    assert_eq!(outline(&mut rig), [(100.0, 100.0), (200.0, 100.0), (260.0, 120.0)]);
    press_key(&mut rig, Key::Escape, Modifiers::NONE);
    // A two-point line: Enter commits it, and it reopens with its points.
    click(&mut rig, (20.0, 20.0), NONE);
    click(&mut rig, (80.0, 20.0), NONE);
    press_key(&mut rig, Key::Enter, Modifiers::NONE);
    assert!(!rig.tool_mut().events().is_empty(), "the line is committed");
    assert!(rig.tool_mut().tool().reopen(), "a two-point line reopens");
    assert_eq!(outline(&mut rig), [(20.0, 20.0), (80.0, 20.0)]);
}

// The closed outline is forgotten when a new outline begins, another document is active, or on a reset.
#[trial]
fn a_closed_polygonal_lasso_outline_is_forgotten() {
    let close = |rig: &mut Rig<PolygonLassoTool>| {
        for point in &SQUARE[..3] {
            click(rig, *point, NONE);
        }
        press_key(rig, Key::Enter, Modifiers::NONE);
        rig.tool_mut().events();
        assert!(rig.tool_mut().tool().can_reopen());
    };
    let mut rig = square_begun(1);
    press_key(&mut rig, Key::Escape, Modifiers::NONE);
    close(&mut rig);
    click(&mut rig, (20.0, 20.0), NONE);
    press_key(&mut rig, Key::Escape, Modifiers::NONE);
    assert!(!rig.tool_mut().tool().can_reopen(), "a new outline began");
    close(&mut rig);
    rig.tool_mut().probe.document = 2;
    rig.fixture().frame(Vec::new());
    assert!(!rig.tool_mut().tool().can_reopen(), "another document");
    close(&mut rig);
    rig.tool_mut().tool().reset();
    assert!(!rig.tool_mut().tool().can_reopen(), "a reset");
}

// A Cmd-click on an open outline of two or more vertices adds its point as the last vertex and closes.
#[trial]
fn a_cmd_click_closes_a_polygonal_lasso_at_its_point() {
    let mut rig = rig("Polygonal Lasso", PolygonLassoTool::new(), Fake::empty());
    focus(&mut rig);
    click(&mut rig, (100.0, 100.0), NONE);
    click(&mut rig, (300.0, 100.0), NONE);
    hold(&mut rig, Modifiers::COMMAND);
    click(&mut rig, (300.0, 300.0), Mods::CMD);
    hold(&mut rig, Modifiers::NONE);
    let events = rig.tool_mut().events();
    assert_eq!(events, [polygon(&[(100.0, 100.0), (300.0, 100.0), (300.0, 300.0)], SelectionOperation::New)]);
    assert_eq!(rig.tool().phase(), SelectPhase::Idle, "the outline is closed");
}

// photocraft#21652: with only the first vertex set, Cmd shows the close badge and the Cmd-click ends the outline
// without a vertex, away from the first vertex and on it. A New outline deselects; the others leave the selection.
#[trial]
fn a_cmd_click_on_a_lone_first_vertex_ends_a_polygonal_lasso() {
    use craft_behavior::CursorBadge;
    let selected = || Fake::selected(Rect::new(400.0, 300.0, 500.0, 400.0));
    let deselects = [SelectEvent::Deselect];
    for (probe, first, at, expected) in [
        (selected(), Modifiers::NONE, (300.0, 100.0), &deselects[..]),
        (selected(), Modifiers::NONE, (100.0, 100.0), &deselects[..]),
        (selected(), Modifiers::SHIFT, (300.0, 100.0), &[]),
        (selected(), Modifiers::ALT, (300.0, 100.0), &[]),
        (Fake::empty(), Modifiers::NONE, (300.0, 100.0), &[]),
    ] {
        let case = format!("first click with {first:?}, Cmd-click at {at:?}");
        let mut rig = rig("Polygonal Lasso", PolygonLassoTool::new(), probe);
        focus(&mut rig);
        hold(&mut rig, first);
        click(&mut rig, (100.0, 100.0), Mods { shift: first.shift, alt: first.alt, ..NONE });
        assert_eq!(rig.tool().phase(), SelectPhase::Outline { points: 1 }, "{case}");
        hold(&mut rig, Modifiers::COMMAND);
        drag_to(&mut rig, at, Mods::CMD);
        assert_eq!(pointer_badge(cursor_now(&mut rig)), Some(CursorBadge::Close), "{case}: the cursor");
        click(&mut rig, at, Mods::CMD);
        hold(&mut rig, Modifiers::NONE);
        assert_eq!(rig.tool().phase(), SelectPhase::Idle, "{case}: the outline ended");
        assert_eq!(rig.tool_mut().events(), expected, "{case}");
    }
}

// photocraft#18116: with no outline open, a plain New press inside the selection drags its outline as the Lasso's does
// (a click is a zero move, which the app takes as Deselect) and shows the move cursor; Shift (Add) starts an outline
// there, and so does any press once an outline is open.
#[trial]
fn a_polygonal_lasso_press_inside_the_selection_drags_its_outline() {
    use craft_behavior::CursorIcon;
    let mut tool = rig("Polygonal Lasso", PolygonLassoTool::new(), Fake::selected(Rect::new(100.0, 100.0, 200.0, 200.0)));
    focus(&mut tool);
    click(&mut tool, (150.0, 150.0), NONE);
    assert_eq!(tags(&tool.tool_mut().events()), ["begin", "commit 0,0"], "a click inside");
    assert_eq!(tool.tool().phase(), SelectPhase::Idle, "no outline opened");

    down(&mut tool, (150.0, 150.0), NONE);
    drag_to(&mut tool, (200.0, 200.0), NONE);
    up(&mut tool, (200.0, 200.0), NONE);
    assert_eq!(tags(&tool.tool_mut().events()), ["begin", "update 50,50", "commit 50,50"], "a drag inside");

    hold(&mut tool, Modifiers::SHIFT);
    click(&mut tool, (150.0, 150.0), Mods::SHIFT);
    hold(&mut tool, Modifiers::NONE);
    assert_eq!(tool.tool().phase(), SelectPhase::Outline { points: 1 }, "Shift inside starts an Add outline");
    click(&mut tool, (160.0, 160.0), NONE);
    assert_eq!(tool.tool().phase(), SelectPhase::Outline { points: 2 }, "an open outline takes a plain press inside");
    assert!(tool.tool_mut().events().is_empty());

    let mut covered = rig("Polygonal Lasso", PolygonLassoTool::new(), Fake::selected(Rect::new(-1e4, -1e4, 1e4, 1e4)));
    assert_eq!(lasso_cursor(&mut covered, Modifiers::NONE), Some(CursorIcon::Move.into()), "the move cursor over the selection");
    assert_ne!(lasso_cursor(&mut covered, Modifiers::SHIFT), Some(CursorIcon::Move.into()), "Add draws");
}

// Enter or a double-click on an outline of two vertices commits the line, which the app turns into an empty
// selection (photocraft#18113); one vertex and Enter commits nothing.
#[trial]
fn a_polygonal_lasso_of_two_vertices_closes_into_a_line() {
    let mut rig = rig("Polygonal Lasso", PolygonLassoTool::new(), Fake::selected(Rect::new(300.0, 250.0, 350.0, 290.0)));
    focus(&mut rig);
    click(&mut rig, (100.0, 100.0), NONE);
    click(&mut rig, (200.0, 100.0), NONE);
    press_key(&mut rig, Key::Enter, Modifiers::NONE);
    let line = [(100.0, 100.0), (200.0, 100.0)];
    assert_eq!(rig.tool_mut().events(), [polygon(&line, SelectionOperation::New)], "Enter commits the two vertices");
    assert_eq!(rig.tool().phase(), SelectPhase::Idle, "the outline is closed");

    click(&mut rig, (100.0, 100.0), NONE);
    rig.double_press_at(at((200.0, 100.0)));
    assert_eq!(rig.tool_mut().events(), [polygon(&line, SelectionOperation::New)], "a double-click at the second vertex commits them");

    click(&mut rig, (100.0, 100.0), NONE);
    press_key(&mut rig, Key::Enter, Modifiers::NONE);
    assert!(rig.tool_mut().events().is_empty(), "one vertex and Enter commits nothing");
    assert_eq!(rig.tool().phase(), SelectPhase::Idle, "and drops the outline");
}

// A new outline replaces the selection while it is open: true only for the operation New.

// ---- the Magnetic Lasso ----

const CENTRE: Point = Point::new(200.0, 150.0);
const RADIUS: f64 = 80.0;

/// What the fake tracer was asked.
#[derive(Debug, Default)]
struct Log {
    snaps: Cell<usize>,
    /// The `from` of every `trace`: the fastening points, with repeats.
    froms: RefCell<Vec<Point>>,
    searches: RefCell<Vec<EdgeSearch>>,
}

impl Log {
    /// The distinct points traces started from.
    fn starts(&self) -> usize {
        let mut seen: Vec<Point> = Vec::new();
        for &p in self.froms.borrow().iter() {
            if !seen.iter().any(|q| q.distance(p) < 1e-6) {
                seen.push(p);
            }
        }
        seen.len()
    }

    fn clear(&self) {
        self.snaps.set(0);
        self.froms.borrow_mut().clear();
        self.searches.borrow_mut().clear();
    }
}

/// Edges lie on a circle of radius 80 round (200, 150): `snap` finds the nearest circle point within the width, `trace`
/// walks the shorter arc.
#[derive(Clone, Debug)]
struct Circle {
    log: Rc<Log>,
}

fn on_circle(p: Point) -> bool {
    ((p - CENTRE).hypot() - RADIUS).abs() < 0.5
}

impl EdgeTracer for Circle {
    fn snap(&mut self, at: Point, search: EdgeSearch) -> Option<Point> {
        self.log.snaps.set(self.log.snaps.get() + 1);
        self.log.searches.borrow_mut().push(search);
        let d = at - CENTRE;
        let len = d.hypot();
        ((len - RADIUS).abs() <= search.width && len > 0.0).then(|| CENTRE + d * (RADIUS / len))
    }

    fn trace(&mut self, from: Point, to: Point, _guide: &[Point], search: EdgeSearch) -> Vec<Point> {
        self.log.froms.borrow_mut().push(from);
        self.log.searches.borrow_mut().push(search);
        if !on_circle(from) || !on_circle(to) {
            return vec![from, to];
        }
        let angle = |p: Point| (p.y - CENTRE.y).atan2(p.x - CENTRE.x);
        let mut delta = angle(to) - angle(from);
        if delta > std::f64::consts::PI {
            delta -= std::f64::consts::TAU;
        } else if delta < -std::f64::consts::PI {
            delta += std::f64::consts::TAU;
        }
        let n = ((delta.abs() * RADIUS / 2.0).ceil() as usize).max(1);
        let mut points: Vec<Point> = (1..n).map(|k| CENTRE + circle_offset(angle(from) + delta * k as f64 / n as f64)).collect();
        points.insert(0, from);
        points.push(to);
        points
    }
}

fn circle_offset(angle: f64) -> Vec2 {
    Vec2::new(angle.cos(), angle.sin()) * RADIUS
}

fn on(angle: f64) -> Point {
    CENTRE + circle_offset(angle)
}

fn magnetic() -> (Rig<MagneticLassoTool<Circle>>, Rc<Log>) {
    let log = Rc::new(Log::default());
    let mut rig = rig("Magnetic Lasso", MagneticLassoTool::new(Circle { log: Rc::clone(&log) }), Fake::empty());
    focus(&mut rig);
    log.clear();
    (rig, log)
}

fn pt(point: Point) -> (f64, f64) {
    (point.x, point.y)
}

// photocraft#33368: with no outline open, a plain New press inside the selection drags its outline as the Lasso's does (a
// click is a zero move, which the app takes as Deselect); Shift (Add) starts an outline there, and an open outline takes
// a plain press inside.
#[trial]
fn a_magnetic_lasso_press_inside_the_selection_drags_its_outline() {
    let circle = Circle { log: Rc::new(Log::default()) };
    let mut tool = rig("Magnetic Lasso", MagneticLassoTool::new(circle), Fake::selected(Rect::new(100.0, 100.0, 200.0, 200.0)));
    focus(&mut tool);
    click(&mut tool, (120.0, 120.0), NONE);
    assert_eq!(tags(&tool.tool_mut().events()), ["begin", "commit 0,0"], "a click inside");
    assert_eq!(tool.tool().phase(), SelectPhase::Idle, "no outline opened");

    down(&mut tool, (120.0, 120.0), NONE);
    drag_to(&mut tool, (170.0, 170.0), NONE);
    assert_eq!(tool.tool().phase(), SelectPhase::Dragging(SelectionDrag::new(DragKind::Outline, [50, 50])));
    up(&mut tool, (170.0, 170.0), NONE);
    assert_eq!(tags(&tool.tool_mut().events()), ["begin", "update 50,50", "commit 50,50"], "a drag inside");

    hold(&mut tool, Modifiers::SHIFT);
    click(&mut tool, (120.0, 120.0), Mods::SHIFT);
    hold(&mut tool, Modifiers::NONE);
    let started = tool.tool().tool.borrow().outline().map(|o| (o.operation, o.anchors.len()));
    assert_eq!(started, Some((SelectionOperation::Add, 1)), "Shift inside starts an Add outline");
    click(&mut tool, (180.0, 120.0), NONE);
    let anchors = tool.tool().tool.borrow().outline().map(|o| o.anchors.len());
    assert!(anchors > Some(1), "an open outline takes a plain press inside: {anchors:?}");
    assert!(tool.tool_mut().events().is_empty());
}

// A selection drag the pass finds on another document ends with a `Cancel`, so the app's open edit is closed; the
// release after it adds nothing.
#[trial]
fn a_magnetic_lasso_selection_drag_cancels_when_the_document_changes() {
    let circle = Circle { log: Rc::new(Log::default()) };
    let mut tool = rig("Magnetic Lasso", MagneticLassoTool::new(circle), Fake::selected(Rect::new(100.0, 100.0, 200.0, 200.0)));
    focus(&mut tool);
    down(&mut tool, (120.0, 120.0), NONE);
    tool.tool_mut().probe.document = 2;
    drag_to(&mut tool, (170.0, 170.0), NONE);
    assert_eq!(tool.tool().phase(), SelectPhase::Idle);
    up(&mut tool, (170.0, 170.0), NONE);
    let events = tool.tool_mut().events();
    assert_eq!(tags(&events), ["begin", "cancel"], "the drag on the old document is closed");
    assert!(matches!(events.last(), Some(SelectEvent::DragSelection(EditEvent::Cancel { reason: CancelReason::HostChanged, .. }))), "{events:?}");
}

// A double click on the outline's start spends only its second press: a third press of the run, outside the new
// selection, starts an outline.
#[trial]
fn a_third_press_after_a_closing_double_click_starts_an_outline() {
    let (mut rig, _) = magnetic();
    click(&mut rig, pt(on(0.0)), NONE);
    glide_along(&mut rig, 0.0, std::f64::consts::TAU);
    rig.fixture().advance(1.0);
    rig.tool_mut().probe = Fake::selected(Rect::new(0.0, 0.0, 10.0, 10.0));
    let here = at(pt(on(0.0)));
    rig.fixture().frame(vec![pointer::moved(here)]);
    for _ in 0..2 {
        rig.fixture().frame(vec![pointer::press(here)]);
        rig.fixture().frame(vec![pointer::release(here)]);
    }
    assert_eq!(rig.tool().phase(), SelectPhase::Idle, "the second press only closes");
    rig.fixture().frame(vec![pointer::press(here)]);
    assert_eq!(rig.tool().phase(), SelectPhase::Outline { points: 1 }, "the third press starts an outline");
}

/// A hover to `point`.
fn glide(rig: &mut Rig<MagneticLassoTool<Circle>>, point: Point, mods: Mods) {
    inject(rig, ToolInput::moved(at(pt(point))).mods(mods));
}

/// The pointer moves along the circle from angle `from` to angle `to` in small samples, as a hand follows an edge.
fn glide_along(rig: &mut Rig<MagneticLassoTool<Circle>>, from: f64, to: f64) {
    let samples = ((to - from).abs() / 0.05).ceil() as usize;
    for k in 1..=samples {
        glide(rig, on(from + (to - from) * k as f64 / samples as f64), NONE);
    }
}

// Points fasten every `spacing` along the edge at frequencies 0, 57 and 100, and a long jump is walked in at most 256
// steps of `spacing / 2`.
#[trial]
fn magnetic_fastens_every_spacing_and_walks_jumps() {
    let start = on(0.0);
    let fastened = |frequency: f32| {
        let (mut rig, log) = magnetic();
        rig.tool_mut().tool().settings_mut().frequency = frequency;
        click(&mut rig, pt(start), NONE);
        // The pointer follows 2.5 rad (200 px of arc) of the circle.
        glide_along(&mut rig, 0.0, 2.5);
        log.starts()
    };
    let (slow, normal, fast) = (fastened(0.0), fastened(57.0), fastened(100.0));
    assert!(slow < normal && normal < fast, "{slow} {normal} {fast}");
    // 200 px at 47 px: the start and four fastened points.
    assert!((4..=6).contains(&normal), "{normal}");
    // A jump of 1220 points at a step of 4 is longer than 256 steps; the canvas is wide enough that it ends over it.
    let (mut rig, log) = magnetic();
    rig.fixture().room(egui::vec2(1600.0, 400.0)).frame(Vec::new());
    rig.tool_mut().tool().settings_mut().frequency = 100.0;
    click(&mut rig, pt(start), NONE);
    glide(&mut rig, Point::new(1500.0, 150.0), NONE);
    assert_eq!(log.snaps.get(), 1 + 256, "the start, then 256 steps");
}

/// The points of the one `Commit` with the operation New in `events`.
fn committed_polygon(events: &[SelectEvent]) -> Vec<Point> {
    match events {
        [SelectEvent::Commit { shape: SelectionShape::Polygon(points), operation: SelectionOperation::New, .. }] => points.clone(),
        _ => panic!("one New polygon commit: {events:?}"),
    }
}

// An outline traced along the circle closes on a click on its start, on a double click and on Enter, each into a
// polygon on the circle's edge. Backspace removes the fastening points one by one, the first one last: one press per
// fastening point drops the outline, and nothing is committed.
#[trial]
fn magnetic_closes_by_start_click_double_click_or_enter_and_retracts_to_the_first() {
    let on_edge = |points: &[Point]| points.len() >= 3 && points.iter().all(|&p| on_circle(p));

    let (mut rig, _) = magnetic();
    click(&mut rig, pt(on(0.0)), NONE);
    // Round the circle back to the start, so the pointer reaches the start along the edge.
    glide_along(&mut rig, 0.0, std::f64::consts::TAU);
    // A second apart, so the click on the start is not a double click.
    rig.fixture().advance(1.0);
    click(&mut rig, pt(on(0.0)), NONE);
    let points = committed_polygon(&rig.tool_mut().events());
    assert!(on_edge(&points), "a click on the start closes: {points:?}");
    assert_eq!(rig.tool().phase(), SelectPhase::Idle);

    let (mut rig, _) = magnetic();
    click(&mut rig, pt(on(0.0)), NONE);
    glide_along(&mut rig, 0.0, 1.5);
    rig.double_press_at(at(pt(on(1.5))));
    let points = committed_polygon(&rig.tool_mut().events());
    assert!(on_edge(&points), "a double click closes: {points:?}");

    // A double click on the start closes with its first press; the second is no click inside the new selection.
    let (mut rig, _) = magnetic();
    click(&mut rig, pt(on(0.0)), NONE);
    glide_along(&mut rig, 0.0, std::f64::consts::TAU);
    rig.fixture().advance(1.0);
    rig.tool_mut().probe = Fake::selected(Rect::new(0.0, 0.0, 400.0, 300.0));
    rig.double_press_at(at(pt(on(0.0))));
    let events = rig.tool_mut().events();
    assert!(matches!(events.as_slice(), [SelectEvent::Commit { .. }]), "a double click on the start only closes: {events:?}");
    assert_eq!(rig.tool().phase(), SelectPhase::Idle);

    let (mut rig, _) = magnetic();
    click(&mut rig, pt(on(0.0)), NONE);
    glide_along(&mut rig, 0.0, 1.5);
    press_key(&mut rig, Key::Enter, Modifiers::NONE);
    let points = committed_polygon(&rig.tool_mut().events());
    assert!(on_edge(&points), "Enter closes: {points:?}");

    let (mut rig, log) = magnetic();
    click(&mut rig, pt(on(0.0)), NONE);
    glide_along(&mut rig, 0.0, 2.5);
    let fastened = log.starts();
    assert!(fastened >= 3, "{fastened}");
    let mut presses = 0;
    loop {
        let phase = rig.tool().phase();
        if phase == SelectPhase::Idle || presses > fastened {
            break;
        }
        assert!(matches!(phase, SelectPhase::Outline { .. }), "{phase:?}");
        press_key(&mut rig, Key::Backspace, Modifiers::NONE);
        presses += 1;
    }
    assert_eq!(presses, fastened, "one Backspace per fastening point, the first one last");
    assert!(rig.tool_mut().events().is_empty(), "retracting commits nothing");
}

/// The Magnetic Lasso's live segment is the straight line from the outline's last point to `pointer`.
fn straight_to(rig: &mut Rig<MagneticLassoTool<Circle>>, pointer: Point) -> bool {
    let mut owned = rig.tool_mut();
    let o = owned.tool().outline().expect("an outline is open");
    o.straight && o.live.len() == 2 && o.live.first() == o.path.last() && o.live[1].distance(pointer) < 0.01
}

/// An outline traced along the circle, then an Alt-drag from the circle in towards the centre, the button still down.
fn alt_drag_inward(rig: &mut Rig<MagneticLassoTool<Circle>>) -> Point {
    click(rig, pt(on(0.0)), NONE);
    glide_along(rig, 0.0, 1.0);
    hold(rig, Modifiers::ALT);
    let end = CENTRE + Vec2::new(10.0, 10.0);
    rig.press_at(at(pt(on(1.0)))).move_to(at(pt(end)));
    end
}

// An Alt-drag whose last move was too short to add a point shows the straight line to the pointer from its release
// on, before any hover.
#[trial]
fn a_magnetic_alt_drag_release_starts_the_straight_line_at_once() {
    let (mut rig, _) = magnetic();
    let end = alt_drag_inward(&mut rig);
    let close = end + Vec2::new(0.2, 0.0);
    rig.move_to(at(pt(close)));
    // The release's pass alone: with the pointer still, no hover follows to draw the line.
    let release = egui::Event::PointerButton { pos: at(pt(close)), button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::ALT };
    rig.fixture().frame(vec![release]);
    assert!(
        straight_to(&mut rig, close),
        "the line reaches the pointer: {:?}",
        rig.tool_mut().tool().outline().map(|o| (o.path.last().copied(), o.live.to_vec()))
    );
}

// The pointer moves on in the release's own pass: the straight line runs to where the button came up, not to the drag's
// last move.
#[trial]
fn a_magnetic_alt_drag_release_runs_the_straight_line_to_the_release_point() {
    let (mut rig, _) = magnetic();
    let end = alt_drag_inward(&mut rig);
    let up_at = end + Vec2::new(-15.0, 20.0);
    let release = egui::Event::PointerButton { pos: at(pt(up_at)), button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::ALT };
    rig.fixture().frame(vec![pointer::moved(at(pt(up_at))), release]);
    assert!(
        straight_to(&mut rig, up_at),
        "the line reaches the release point: {:?}",
        rig.tool_mut().tool().outline().map(|o| (o.path.last().copied(), o.live.to_vec()))
    );
}

// The first point snaps to the edge a few points from the press that placed it, farther than the slop: a click back
// where the outline began closes it, as a click on the start itself does.
#[trial]
fn a_click_where_the_magnetic_outline_began_closes_it() {
    let (mut rig, _) = magnetic();
    let began = CENTRE + circle_offset(0.0) * ((RADIUS + 5.0) / RADIUS);
    click(&mut rig, pt(began), NONE);
    glide_along(&mut rig, 0.0, std::f64::consts::TAU);
    rig.fixture().advance(1.0);
    click(&mut rig, pt(began), NONE);
    let points = committed_polygon(&rig.tool_mut().events());
    assert!(points.len() >= 3 && points.iter().all(|&p| on_circle(p)), "a click where the outline began closes: {points:?}");
}

// The close square is ±3 screen points on each screen axis, also on a rotated view: at 45°, 2.5 points off on both
// axes shows the close badge and a click there closes; 4 points off along the screen's x axis does neither
// (photocraft#19895).
#[trial]
fn the_magnetic_close_square_stays_upright_on_a_rotated_view() {
    use craft_behavior::CursorBadge;
    let turned = |room: ScreenRect| same_points(room).rotation(45.0);
    let tool = MagneticLassoTool::new(Circle { log: Rc::new(Log::default()) });
    let mut rig = ToolFixture::with_view("Magnetic Lasso", Owned::new(tool, Fake::empty()), turned, |_, _| {});
    focus(&mut rig);
    let centre = rig.canvas().center();
    let off = |dx: f64, dy: f64| (f64::from(centre.x) + dx, f64::from(centre.y) + dy);
    click(&mut rig, off(0.0, 0.0), NONE);
    for p in [off(40.0, 0.0), off(40.0, 40.0), off(0.0, 40.0), off(0.0, 10.0)] {
        drag_to(&mut rig, p, NONE);
    }
    drag_to(&mut rig, off(4.0, 0.0), NONE);
    assert_ne!(pointer_badge(cursor_now(&mut rig)), Some(CursorBadge::Close), "4 screen points off along x");
    drag_to(&mut rig, off(2.5, 2.5), NONE);
    assert_eq!(pointer_badge(cursor_now(&mut rig)), Some(CursorBadge::Close), "2.5 screen points off on both axes");
    rig.fixture().advance(1.0);
    click(&mut rig, off(4.0, 0.0), NONE);
    assert!(rig.tool_mut().events().is_empty(), "a click 4 screen points off fastens a point");
    rig.fixture().advance(1.0);
    click(&mut rig, off(2.5, 2.5), NONE);
    assert!(committed_polygon(&rig.tool_mut().events()).len() >= 3, "a click 2.5 screen points off on both axes closes");
}

// `[` and `]` change the width by 1 within 1..=256 while an outline is open.

// With `pressure_width` on, a pen sample at pressure 0.5 halves the searched width (minus one); a mouse sample never
// narrows it.

// While the outline is open the tool is one accessible object with its point count (fastening points and the live trace).

// The Magnetic Lasso's cursor follows the canvas's precise cursor (Other Cursors > Precise, swapped by Caps Lock):
// the width circle while it is on, the lasso icon otherwise (#11690).
#[trial]
fn the_magnetic_lasso_shows_the_width_circle_under_the_precise_cursor() {
    use craft_behavior::{Cursor, PaintedCursor};
    let (mut rig, _) = magnetic();
    let over = rig.canvas().center();
    let ctx = rig.fixture().ctx().clone();
    rig.fixture().frame(vec![pointer::moved(over)]);
    for caps_lock in [false, true, false] {
        craft_ui::runtime::windows::WindowHost::of(&ctx).set_caps_lock(Some(caps_lock));
        rig.fixture().frame(Vec::new());
        rig.fixture().frame(Vec::new());
        let cursor = craft_ui::runtime::cursor::current(&ctx);
        let circle = matches!(cursor, Some(Cursor::Painted(PaintedCursor::Circle { .. })));
        assert_eq!(circle, caps_lock, "Caps Lock {caps_lock}: {cursor:?}");
    }
}

// Under the precise cursor the width circle carries a centre mark on the hotspot and no operation badge; at the
// minimum width the pointer is four dots round the hotspot instead (photocraft#19898).
#[trial]
fn the_magnetic_lasso_precise_cursor_marks_its_centre_and_shows_dots_at_width_one() {
    use craft_behavior::{Cursor, PaintedCursor};
    let (mut rig, _) = magnetic();
    let over = rig.canvas().center();
    let ctx = rig.fixture().ctx().clone();
    rig.fixture().frame(vec![pointer::moved(over)]);
    craft_ui::runtime::windows::WindowHost::of(&ctx).set_caps_lock(Some(true));
    let cursor_at = |rig: &mut Rig<MagneticLassoTool<Circle>>, width: f32| {
        rig.tool_mut().tool().settings_mut().width = width;
        rig.fixture().frame(vec![pointer::moved(over + egui::vec2(width, 0.0))]);
        rig.fixture().frame(Vec::new());
        craft_ui::runtime::cursor::current(&ctx)
    };
    let circle = cursor_at(&mut rig, 10.0);
    assert!(
        matches!(circle, Some(Cursor::Painted(PaintedCursor::Circle { centre: true, badge: None, .. }))),
        "width 10: a marked circle without a badge, {circle:?}"
    );
    for width in [1.0, 1.3] {
        let dots = cursor_at(&mut rig, width);
        assert_eq!(dots, Some(Cursor::Painted(PaintedCursor::FourDots)), "width {width}");
    }
}

// The Lasso and the Polygonal Lasso follow the canvas's precise cursor too (Other Cursors > Precise, swapped by Caps
// Lock): the crosshair, its centre the point the outline takes, while it is on; the arrow with the lasso icon otherwise.
// Before, Caps Lock left the arrow and icon in place.
#[trial]
fn the_lassos_show_the_crosshair_under_the_precise_cursor() {
    use craft_behavior::{Cursor, CursorIcon, PaintedCursor, PointerGlyph};
    fn check<T: Reports + 'static>(mut rig: Rig<T>, what: &str)
    where
        for<'a> SelectToolPass<'a, T>: CanvasTool,
    {
        let over = rig.canvas().center();
        let ctx = rig.fixture().ctx().clone();
        rig.fixture().frame(vec![pointer::moved(over)]);
        for caps_lock in [false, true, false] {
            craft_ui::runtime::windows::WindowHost::of(&ctx).set_caps_lock(Some(caps_lock));
            rig.fixture().frame(Vec::new());
            rig.fixture().frame(Vec::new());
            let cursor = craft_ui::runtime::cursor::current(&ctx);
            let crosshair = matches!(
                cursor,
                Some(Cursor::System(CursorIcon::Crosshair) | Cursor::Painted(PaintedCursor::Badged { base: CursorIcon::Crosshair, .. }))
            );
            let arrow = matches!(cursor, Some(Cursor::Painted(PaintedCursor::PointerTool { pointer: PointerGlyph::Arrow, .. })));
            assert_eq!(crosshair, caps_lock, "{what}, Caps Lock {caps_lock}: {cursor:?}");
            assert_eq!(arrow, !caps_lock, "{what}, Caps Lock {caps_lock}: {cursor:?}");
        }
    }
    check(rig("Lasso", LassoTool::new(), Fake::empty()), "Lasso");
    check(rig("Polygonal Lasso", PolygonLassoTool::new(), Fake::empty()), "Polygonal Lasso");
}

/// The cursor `rig` shows over the middle of its canvas with `mods` held.
fn lasso_cursor<T: Reports + 'static>(rig: &mut Rig<T>, mods: Modifiers) -> Option<craft_behavior::Cursor>
where
    for<'a> SelectToolPass<'a, T>: CanvasTool,
{
    let ctx = rig.fixture().ctx().clone();
    let over = rig.canvas().center();
    rig.fixture().frame(vec![pointer::moved(over)]);
    hold(rig, mods);
    rig.fixture().frame(Vec::new());
    craft_ui::runtime::cursor::current(&ctx)
}

// Cmd inside the selection shows the scissors, unless the active layer has no pixels to cut (a type layer): then the
// probe's cursor (the app's Move tool cursor), as the reference application does (photocraft#18121). Cmd+Alt keeps the
// copy badge and no Cmd the move cursor.
#[trial]
fn cmd_inside_the_selection_shows_the_probes_cursor_over_a_layer_without_pixels() {
    use craft_behavior::{Cursor, CursorBadge, CursorIcon, PaintedCursor};
    let everywhere = Rect::new(-1.0e4, -1.0e4, 1.0e4, 1.0e4);
    let scissors = Cursor::from(PaintedCursor::badged(CursorIcon::Default, CursorBadge::Scissors));
    let mut pixels = rig("Marquee", MarqueeTool::new(MarqueeKind::Rectangle), Fake::selected(everywhere));
    assert_eq!(lasso_cursor(&mut pixels, Modifiers::COMMAND), Some(scissors.clone()), "a pixel layer: the scissors");
    let mover = Cursor::System(CursorIcon::Grab);
    let type_layer = Fake { uncut: Some(mover.clone()), ..Fake::selected(everywhere) };
    let mut text = rig("Marquee", MarqueeTool::new(MarqueeKind::Rectangle), type_layer);
    assert_eq!(lasso_cursor(&mut text, Modifiers::COMMAND), Some(mover.clone()), "a type layer: the probe's cursor");
    assert_ne!(lasso_cursor(&mut text, Modifiers::COMMAND | Modifiers::ALT), Some(mover.clone()), "Cmd+Alt keeps the copy badge");
    assert_eq!(lasso_cursor(&mut text, Modifiers::NONE), Some(Cursor::System(CursorIcon::Move)), "no Cmd: the move cursor");
    let mut lasso = rig("Lasso", LassoTool::new(), Fake { uncut: Some(mover.clone()), ..Fake::selected(everywhere) });
    assert_eq!(lasso_cursor(&mut lasso, Modifiers::COMMAND), Some(mover), "the Lasso too");
}

// With no outline open and the pointer outside the selection (or nothing selected), Cmd hands the press to the Move
// tool, so the Lasso, the Polygonal Lasso, the Magnetic Lasso and the Marquee show the Move tool's cursor (the arrow
// with the Move icon) for Cmd and Cmd+Shift, and Cmd+Alt the move-duplicate cursor the selection shows inside;
// releasing Cmd brings the tool's own cursor back. Inside the selection Cmd keeps the tool's cursor for it, and an open
// outline keeps its own cursor (photocraft#20372, #19882).
#[trial]
fn cmd_outside_the_selection_shows_the_move_tools_cursor_on_the_selection_tools() {
    use craft_behavior::{Cursor, PaintedCursor};
    use craft_ui::primitives::ToolIcon;
    fn moves(cursor: &Option<Cursor>) -> bool {
        matches!(cursor, Some(Cursor::Painted(PaintedCursor::PointerTool { icon, .. })) if *icon == ToolIcon::Move.icon())
    }
    fn outside<T: Reports + 'static>(mut rig: Rig<T>, what: &str, duplicate: &Option<Cursor>)
    where
        for<'a> SelectToolPass<'a, T>: CanvasTool,
    {
        let own = lasso_cursor(&mut rig, Modifiers::NONE);
        assert!(!moves(&own), "{what}: no Cmd keeps the tool's cursor: {own:?}");
        let cmd = lasso_cursor(&mut rig, Modifiers::COMMAND);
        assert!(moves(&cmd), "{what}, Cmd: the Move tool's cursor: {cmd:?}");
        assert_eq!(lasso_cursor(&mut rig, Modifiers::COMMAND | Modifiers::SHIFT), cmd, "{what}: Cmd+Shift as Cmd");
        assert_eq!(&lasso_cursor(&mut rig, Modifiers::COMMAND | Modifiers::ALT), duplicate, "{what}: Cmd+Alt duplicates");
        assert_eq!(lasso_cursor(&mut rig, Modifiers::NONE), own, "{what}: releasing Cmd brings the tool's cursor back");
    }
    let everywhere = Rect::new(-1.0e4, -1.0e4, 1.0e4, 1.0e4);
    let far = Rect::new(1.0e4, 1.0e4, 1.0e4 + 10.0, 1.0e4 + 10.0);
    // The move-duplicate cursor: Cmd+Alt inside the selection.
    let duplicate = lasso_cursor(&mut rig("Lasso", LassoTool::new(), Fake::selected(everywhere)), Modifiers::COMMAND | Modifiers::ALT);
    assert!(duplicate.is_some() && !moves(&duplicate), "Cmd+Alt inside duplicates: {duplicate:?}");
    let tracer = || Circle { log: Rc::new(Log::default()) };
    macro_rules! check {
        ($what:literal, $tool:expr) => {
            let inside = lasso_cursor(&mut rig($what, $tool, Fake::selected(everywhere)), Modifiers::COMMAND);
            assert!(!moves(&inside), "{}, Cmd inside: the tool's cursor for Cmd stays: {inside:?}", $what);
            outside(rig($what, $tool, Fake::empty()), concat!($what, ", nothing selected"), &duplicate);
            outside(rig($what, $tool, Fake::selected(far)), concat!($what, ", outside the selection"), &duplicate);
        };
    }
    check!("Lasso", LassoTool::new());
    check!("Polygonal Lasso", PolygonLassoTool::new());
    check!("Magnetic Lasso", MagneticLassoTool::new(tracer()));
    check!("Rectangular Marquee", MarqueeTool::new(MarqueeKind::Rectangle));
    check!("Elliptical Marquee", MarqueeTool::new(MarqueeKind::Ellipse));
    let mut open = rig("Polygonal Lasso", PolygonLassoTool::new(), Fake::empty());
    let start = open.canvas().center() + egui::vec2(40.0, 40.0);
    click(&mut open, (f64::from(start.x), f64::from(start.y)), NONE);
    assert!(matches!(open.tool().phase(), SelectPhase::Outline { .. }), "the click opens an outline");
    assert!(!moves(&lasso_cursor(&mut open, Modifiers::COMMAND)), "an open outline keeps its own cursor under Cmd");
    let mut open = rig("Magnetic Lasso", MagneticLassoTool::new(tracer()), Fake::empty());
    click(&mut open, (f64::from(start.x), f64::from(start.y)), NONE);
    assert!(matches!(open.tool().phase(), SelectPhase::Outline { .. }), "the click opens a magnetic outline");
    assert!(!moves(&lasso_cursor(&mut open, Modifiers::COMMAND)), "an open magnetic outline keeps its own cursor under Cmd");
}

// The Move tool's cursor for Cmd is only for outside the selection: inside it, Cmd+Shift+Alt (no cut, no duplicate)
// keeps the tool's cursor rather than the move-duplicate one, and so does Cmd+Shift over a floating piece. The
// Marquee keeps its crosshair under the precise cursor (photocraft#19882).
#[trial]
fn cmd_inside_the_selection_and_the_precise_cursor_keep_the_tools_cursor() {
    use craft_behavior::{Cursor, CursorIcon, PaintedCursor};
    use craft_ui::primitives::ToolIcon;
    fn moves_or_duplicates(cursor: &Option<Cursor>) -> bool {
        matches!(cursor, Some(Cursor::Painted(PaintedCursor::PointerTool { icon, .. })) if *icon == ToolIcon::Move.icon())
            || matches!(cursor, Some(Cursor::Painted(PaintedCursor::Badged { base: CursorIcon::Default, .. })))
    }
    let everywhere = Rect::new(-1.0e4, -1.0e4, 1.0e4, 1.0e4);
    let all = Modifiers::COMMAND | Modifiers::SHIFT | Modifiers::ALT;
    let cursor = lasso_cursor(&mut rig("Lasso", LassoTool::new(), Fake::selected(everywhere)), all);
    assert!(!moves_or_duplicates(&cursor), "Lasso, Cmd+Shift+Alt inside: the tool's cursor: {cursor:?}");
    let cursor = lasso_cursor(&mut rig("Marquee", MarqueeTool::new(MarqueeKind::Rectangle), Fake::selected(everywhere)), all);
    assert!(!moves_or_duplicates(&cursor), "Marquee, Cmd+Shift+Alt inside: the tool's cursor: {cursor:?}");
    let piece = || Fake::floating(everywhere, everywhere);
    let shift = Modifiers::COMMAND | Modifiers::SHIFT;
    let cursor = lasso_cursor(&mut rig("Lasso", LassoTool::new(), piece()), shift);
    assert!(!moves_or_duplicates(&cursor), "Lasso, Cmd+Shift on a floating piece: the tool's cursor: {cursor:?}");
    let cursor = lasso_cursor(&mut rig("Marquee", MarqueeTool::new(MarqueeKind::Rectangle), piece()), shift);
    assert!(!moves_or_duplicates(&cursor), "Marquee, Cmd+Shift on a floating piece: the tool's cursor: {cursor:?}");
    let mut marquee = rig("Marquee", MarqueeTool::new(MarqueeKind::Rectangle), Fake::empty());
    let ctx = marquee.fixture().ctx().clone();
    craft_ui::runtime::windows::WindowHost::of(&ctx).set_caps_lock(Some(true));
    for mods in [Modifiers::COMMAND, Modifiers::COMMAND | Modifiers::ALT] {
        let cursor = lasso_cursor(&mut marquee, mods);
        let crosshair = matches!(
            cursor,
            Some(Cursor::System(CursorIcon::Crosshair) | Cursor::Painted(PaintedCursor::Badged { base: CursorIcon::Crosshair, .. }))
        );
        assert!(crosshair, "Marquee, precise cursor, {mods:?}: the crosshair stays: {cursor:?}");
    }
    craft_ui::runtime::windows::WindowHost::of(&ctx).set_caps_lock(Some(false));
}

// The lassos show an arrow with its tip where the outline starts and the tool's icon below right of it, as the reference
// application does; the operation's badge rides at the icon's lower right. With the icon alone on the pointer, its
// empty top-left corner was the hotspot, so the outline began beside the icon (photocraft#16671).
#[trial]
fn the_lassos_point_an_arrow_at_where_the_outline_starts() {
    use craft_behavior::{Cursor, CursorBadge, PaintedCursor, PointerGlyph};
    use craft_ui::primitives::ToolIcon;
    fn check(cursor: Option<Cursor>, icon: ToolIcon, badge: Option<CursorBadge>, what: &str) {
        match cursor {
            Some(Cursor::Painted(PaintedCursor::PointerTool { pointer, icon: shown, badge: b, .. })) => {
                assert_eq!(pointer, PointerGlyph::Arrow, "{what}: an arrow");
                assert_eq!(shown, icon.icon(), "{what}: the tool's icon");
                assert_eq!(b, badge, "{what}: the badge");
            }
            other => panic!("{what}: an arrow with the tool's icon, got {other:?}"),
        }
    }
    let selected = Rect::new(20.0, 20.0, 60.0, 60.0);
    let shift = Modifiers::SHIFT;
    let mut lasso = rig("Lasso", LassoTool::new(), Fake::selected(selected));
    check(lasso_cursor(&mut lasso, Modifiers::NONE), ToolIcon::Lasso, None, "Lasso");
    check(lasso_cursor(&mut lasso, shift), ToolIcon::Lasso, Some(CursorBadge::Add), "Lasso with Shift");
    let mut polygon = rig("Polygonal Lasso", PolygonLassoTool::new(), Fake::selected(selected));
    check(lasso_cursor(&mut polygon, Modifiers::NONE), ToolIcon::PolygonalLasso, None, "Polygonal Lasso");
    check(lasso_cursor(&mut polygon, Modifiers::ALT), ToolIcon::PolygonalLasso, Some(CursorBadge::Subtract), "Polygonal Lasso with Alt");
    let (mut magnetic, _) = magnetic();
    check(lasso_cursor(&mut magnetic, Modifiers::NONE), ToolIcon::MagneticLasso, None, "Magnetic Lasso");
}

/// The operation badge on a selection tool's pointer, if any.
fn pointer_badge(cursor: Option<craft_behavior::Cursor>) -> Option<craft_behavior::CursorBadge> {
    use craft_behavior::{Cursor, PaintedCursor};
    match cursor {
        Some(Cursor::Painted(PaintedCursor::PointerTool { badge, .. })) => badge,
        Some(Cursor::Painted(PaintedCursor::Badged { badge, .. })) => Some(badge),
        _ => None,
    }
}

// With nothing selected there is nothing to combine with, so neither Shift, Alt and both nor the options bar's mode
// buttons badge the Marquee's and the lassos' pointers, as in the reference application (photocraft#16816, #18119).
// Shift+Alt over Subtract was not measured and keeps its badge. With a selection, keys and buttons badge them (above).
#[trial]
fn keys_badge_nothing_while_nothing_is_selected() {
    let keys = [Modifiers::SHIFT, Modifiers::ALT, Modifiers::SHIFT | Modifiers::ALT];
    let mut marquee = rig("Marquee", MarqueeTool::new(MarqueeKind::Rectangle), Fake::empty());
    let mut lasso = rig("Lasso", LassoTool::new(), Fake::empty());
    let mut polygon = rig("Polygonal Lasso", PolygonLassoTool::new(), Fake::empty());
    let (mut magnetic, _) = magnetic();
    for mods in keys {
        assert_eq!(pointer_badge(lasso_cursor(&mut marquee, mods)), None, "Marquee with {mods:?}");
        assert_eq!(pointer_badge(lasso_cursor(&mut lasso, mods)), None, "Lasso with {mods:?}");
        assert_eq!(pointer_badge(lasso_cursor(&mut polygon, mods)), None, "Polygonal Lasso with {mods:?}");
        assert_eq!(pointer_badge(lasso_cursor(&mut magnetic, mods)), None, "Magnetic Lasso with {mods:?}");
    }
}

#[trial]
fn mode_buttons_badge_nothing_while_nothing_is_selected() {
    let keys = [Modifiers::NONE, Modifiers::SHIFT, Modifiers::ALT, Modifiers::SHIFT | Modifiers::ALT];
    let mut marquee = rig("Marquee", MarqueeTool::new(MarqueeKind::Rectangle), Fake::empty());
    let mut lasso = rig("Lasso", LassoTool::new(), Fake::empty());
    for mode in [SelectionOperation::Add, SelectionOperation::Subtract, SelectionOperation::Intersect] {
        marquee.tool_mut().tool().operation(mode);
        lasso.tool_mut().tool().operation(mode);
        for mods in keys {
            if mode == SelectionOperation::Subtract && mods.shift && mods.alt {
                continue;
            }
            assert_eq!(pointer_badge(lasso_cursor(&mut marquee, mods)), None, "Marquee, {mode:?} button, {mods:?}");
            assert_eq!(pointer_badge(lasso_cursor(&mut lasso, mods)), None, "Lasso, {mode:?} button, {mods:?}");
        }
    }
}

#[trial]
fn width_steps_by_one_and_shift_jumps_to_the_limits() {
    let mut settings = MagneticSettings::default();
    settings.step_width(1, false);
    assert_eq!(settings.width, 11.0, "a step adds one to the default width");
    settings.width = 10.4;
    settings.step_width(1, false);
    assert_eq!(settings.width, 11.0, "a step adds one to the rounded width");
    settings.width = 1.0;
    settings.step_width(-1, false);
    assert_eq!(settings.width, 1.0, "the step stops at the minimum");
    settings.width = 256.0;
    settings.step_width(1, false);
    assert_eq!(settings.width, 256.0, "the step stops at the maximum");
    settings.step_width(-1, true);
    assert_eq!(settings.width, 1.0, "Shift+[ goes to the minimum");
    settings.step_width(1, true);
    assert_eq!(settings.width, 256.0, "Shift+] goes to the maximum");
    settings.width = f32::NAN;
    settings.step_width(1, false);
    assert_eq!(settings.width, MagneticSettings::default().width, "a width that is no number goes back to the default");
}

// Cmd+Shift over the selection shows the scissors as Cmd does, while its press still cuts nothing; Cmd+Alt keeps the
// copy badge, and outside the selection or over a floating piece Cmd+Shift keeps the tool's own cursor.
#[trial]
fn cmd_shift_over_the_selection_shows_the_scissors_like_cmd() {
    use craft_behavior::{Cursor, CursorBadge, CursorIcon, PaintedCursor};
    use craft_imaging::ui::select::{PressRule, cursor_over, drag_kind};
    let cmd = Mods { cmd: true, ..NONE };
    let cmd_shift = Mods { shift: true, ..cmd };
    let cmd_alt = Mods { alt: true, ..cmd };
    let selection = Rect::new(100.0, 100.0, 200.0, 200.0);
    let probe = Fake::selected(selection);
    let (inside, outside) = (Point::new(150.0, 150.0), Point::new(300.0, 250.0));
    let over = |probe: &Fake, at: Point, mods: Mods| cursor_over(probe, at, mods, SelectionOperation::New, PressRule::Drags, None);
    let scissors = Some(Cursor::from(PaintedCursor::badged(CursorIcon::Default, CursorBadge::Scissors)));
    assert_eq!(over(&probe, inside, cmd), scissors, "Cmd inside");
    assert_eq!(over(&probe, inside, cmd_shift), over(&probe, inside, cmd), "Cmd+Shift inside, the same as Cmd");
    assert_eq!(over(&probe, inside, cmd_alt), Some(Cursor::from(PaintedCursor::badged(CursorIcon::Default, CursorBadge::Copy))), "Cmd+Alt inside");
    assert_eq!(drag_kind(&probe, inside, cmd_shift, SelectionOperation::New, PressRule::Drags), None, "a Cmd+Shift press still cuts nothing");
    assert_eq!(over(&probe, outside, cmd_shift), None, "Cmd+Shift outside: the tool's cursor");
    assert_eq!(over(&Fake::empty(), inside, cmd_shift), None, "Cmd+Shift with nothing selected");
    let floating = Fake::floating(selection, selection);
    assert_eq!(over(&floating, inside, cmd_shift), None, "Cmd+Shift over a floating piece, as before");
    let open = PressRule::clicks(true);
    assert_eq!(cursor_over(&probe, inside, cmd_shift, SelectionOperation::New, open, None), None, "an open outline takes no press inside");
}

/// The cursor `rig` shows now, after one pass.
fn cursor_now<T: Reports + 'static>(rig: &mut Rig<T>) -> Option<craft_behavior::Cursor>
where
    for<'a> SelectToolPass<'a, T>: CanvasTool,
{
    let ctx = rig.fixture().ctx().clone();
    rig.fixture().frame(Vec::new());
    craft_ui::runtime::cursor::current(&ctx)
}

// While a marquee drags the selection outline the cursor is the plain arrow, as in the reference application, and
// Shift or Alt pressed mid-drag does not change it; a Cmd drag of the pixels keeps its own arrow (photocraft#18122).
#[trial]
fn a_marquee_outline_drag_shows_the_plain_arrow() {
    use craft_behavior::{Cursor, CursorIcon, PaintedCursor};
    let selected = || Fake::selected(Rect::new(100.0, 100.0, 200.0, 200.0));
    for kind in [MarqueeKind::Rectangle, MarqueeKind::Ellipse, MarqueeKind::SingleRow, MarqueeKind::SingleColumn] {
        let mut outline = rig("Marquee", MarqueeTool::new(kind), selected());
        down(&mut outline, (150.0, 150.0), NONE);
        drag_to(&mut outline, (170.0, 160.0), NONE);
        assert_eq!(cursor_now(&mut outline), Some(Cursor::System(CursorIcon::Default)), "{kind:?}: the outline drag");
        for (held, mods) in [(Modifiers::SHIFT, Mods::SHIFT), (Modifiers::ALT, Mods::ALT)] {
            hold(&mut outline, held);
            drag_to(&mut outline, (175.0, 165.0), mods);
            assert_eq!(cursor_now(&mut outline), Some(Cursor::System(CursorIcon::Default)), "{kind:?}: {mods:?} mid-drag");
        }
        hold(&mut outline, Modifiers::NONE);
        up(&mut outline, (175.0, 165.0), NONE);

        let mut pixels = rig("Marquee", MarqueeTool::new(kind), selected());
        hold(&mut pixels, Modifiers::COMMAND);
        down(&mut pixels, (150.0, 150.0), Mods::CMD);
        drag_to(&mut pixels, (170.0, 160.0), Mods::CMD);
        assert_eq!(cursor_now(&mut pixels), Some(Cursor::Painted(PaintedCursor::arrow(true))), "{kind:?}: the pixel drag");
    }

    let mut lasso = rig("Lasso", LassoTool::new(), selected());
    down(&mut lasso, (150.0, 150.0), NONE);
    drag_to(&mut lasso, (170.0, 160.0), NONE);
    assert_eq!(cursor_now(&mut lasso), Some(Cursor::Painted(PaintedCursor::BlackArrow)), "the Lasso has its own outline arrow");
}

// While Alt and the button draw a freehand segment of an open Polygonal Lasso outline, the pointer shows the Lasso's
// icon with the badge the first click latched (none after a plain start, a plus after a Shift start), as the reference
// application measured; after the release the polygon icon returns. An outline begun with Alt was not measured and
// keeps the polygon icon (photocraft#20371).
#[trial]
fn a_polygonal_lasso_alt_drag_shows_the_lasso_icon() {
    use craft_behavior::{Cursor, CursorBadge, IconId, PaintedCursor};
    use craft_ui::primitives::ToolIcon;
    fn shown(cursor: Option<Cursor>) -> (IconId, Option<CursorBadge>) {
        match cursor {
            Some(Cursor::Painted(PaintedCursor::PointerTool { icon, badge, .. })) => (icon, badge),
            other => panic!("an arrow with a tool icon, got {other:?}"),
        }
    }
    let away = Rect::new(300.0, 250.0, 320.0, 270.0);
    let polygon = || ToolIcon::PolygonalLasso.icon();
    for (probe, start, badge, lasso, what) in [
        (Fake::empty(), Modifiers::NONE, None, true, "a plain start"),
        (Fake::selected(away), Modifiers::NONE, None, true, "a plain start over a selection"),
        (Fake::selected(away), Modifiers::SHIFT, Some(CursorBadge::Add), true, "a Shift start"),
        (Fake::empty(), Modifiers::ALT, None, false, "an Alt start"),
    ] {
        let mut rig = rig("Polygonal Lasso", PolygonLassoTool::new(), probe);
        focus(&mut rig);
        hold(&mut rig, start);
        click(&mut rig, (100.0, 100.0), Mods { shift: start.shift, alt: start.alt, ..NONE });
        hold(&mut rig, Modifiers::NONE);
        click(&mut rig, (200.0, 100.0), NONE);
        assert_eq!(shown(cursor_now(&mut rig)), (polygon(), badge), "{what}: between clicks");
        hold(&mut rig, Modifiers::ALT);
        assert_eq!(shown(cursor_now(&mut rig)), (polygon(), badge), "{what}: Alt with the button up");
        down(&mut rig, (200.0, 150.0), Mods::ALT);
        drag_to(&mut rig, (220.0, 170.0), Mods::ALT);
        assert_eq!(shown(cursor_now(&mut rig)), (if lasso { ToolIcon::Lasso.icon() } else { polygon() }, badge), "{what}: Alt with the button down");
        if lasso {
            drag_to(&mut rig, (101.0, 101.0), Mods::ALT);
            assert_eq!(shown(cursor_now(&mut rig)), (ToolIcon::Lasso.icon(), badge), "{what}: over the first vertex");
        }
        up(&mut rig, (220.0, 170.0), Mods::ALT);
        assert!(matches!(rig.tool().phase(), SelectPhase::Outline { .. }), "{what}: the outline stays open");
        assert_eq!(shown(cursor_now(&mut rig)), (polygon(), badge), "{what}: after the release");
    }
}

// Pressing Alt after starting a Polygonal Lasso outline without Alt draws freehand during that first press, so the
// cursor switches to the Lasso's icon with the latched badge until the button or Alt comes up (#6828).
#[trial]
fn alt_pressed_during_the_first_polygonal_press_shows_the_lasso_icon_while_drawing_freehand() {
    use craft_behavior::{Cursor, CursorBadge, IconId, PaintedCursor};
    use craft_ui::primitives::ToolIcon;
    fn shown(cursor: Option<Cursor>) -> (IconId, Option<CursorBadge>) {
        match cursor {
            Some(Cursor::Painted(PaintedCursor::PointerTool { icon, badge, .. })) => (icon, badge),
            other => panic!("an arrow with a tool icon, got {other:?}"),
        }
    }
    let away = Rect::new(300.0, 250.0, 320.0, 270.0);
    let polygon = || ToolIcon::PolygonalLasso.icon();
    for (probe, start, badge, lasso, what) in [
        (Fake::empty(), Modifiers::NONE, None, true, "a plain first press"),
        (Fake::selected(away), Modifiers::SHIFT, Some(CursorBadge::Add), true, "a Shift first press"),
        (Fake::empty(), Modifiers::ALT, None, false, "an Alt first press"),
    ] {
        let mut rig = rig("Polygonal Lasso", PolygonLassoTool::new(), probe);
        focus(&mut rig);
        hold(&mut rig, start);
        down(&mut rig, (100.0, 100.0), Mods { shift: start.shift, alt: start.alt, ..NONE });
        assert_eq!(shown(cursor_now(&mut rig)), (polygon(), badge), "{what}: at the press");

        hold(&mut rig, start | Modifiers::ALT);
        let drag_mods = Mods { shift: start.shift, alt: true, ..NONE };
        drag_to(&mut rig, (125.0, 110.0), drag_mods);
        drag_to(&mut rig, (150.0, 130.0), drag_mods);
        assert_eq!(
            shown(cursor_now(&mut rig)),
            (if lasso { ToolIcon::Lasso.icon() } else { polygon() }, badge),
            "{what}: Alt held during the first press's drag"
        );
        if lasso {
            assert!(
                matches!(rig.tool().phase(), SelectPhase::Outline { points, .. } if points > 2),
                "{what}: the first-press Alt drag added freehand points"
            );
        }

        up(&mut rig, (150.0, 130.0), drag_mods);
        assert_eq!(shown(cursor_now(&mut rig)), (polygon(), badge), "{what}: after releasing the first press");
    }
}

// While the Lasso draws straight segments (Alt held, the button up) the pointer shows the Polygonal Lasso's icon, as
// the reference application measured; with the button down, in a plain freehand drag and once releasing Alt closes the
// outline, the lasso icon. The badge there: none with nothing selected, a plus after a drag begun with Shift, and the
// intersect mark over a selection with a drag begun without keys, though closing still replaces (photocraft#19881).
#[trial]
fn the_lasso_shows_the_polygonal_icon_between_straight_segment_clicks() {
    use craft_behavior::{Cursor, CursorBadge, IconId, PaintedCursor};
    use craft_ui::primitives::ToolIcon;
    fn shown(cursor: Option<Cursor>) -> (IconId, Option<CursorBadge>) {
        match cursor {
            Some(Cursor::Painted(PaintedCursor::PointerTool { icon, badge, .. })) => (icon, badge),
            other => panic!("an arrow with a tool icon, got {other:?}"),
        }
    }
    let away = Rect::new(300.0, 250.0, 320.0, 270.0);
    for (probe, at_press, badge, what) in [
        (Fake::empty(), Modifiers::NONE, None, "nothing selected"),
        (Fake::selected(away), Modifiers::SHIFT, Some(CursorBadge::Add), "a drag begun with Shift"),
        (Fake::selected(away), Modifiers::NONE, Some(CursorBadge::Intersect), "a selection, no keys"),
    ] {
        let mut rig = rig("Lasso", LassoTool::new(), probe);
        focus(&mut rig);
        hold(&mut rig, at_press);
        rig.press_at(at((100.0, 100.0))).move_to(at((140.0, 100.0)));
        assert_eq!(shown(cursor_now(&mut rig)).0, ToolIcon::Lasso.icon(), "{what}: a plain freehand drag");
        hold(&mut rig, at_press | Modifiers::ALT);
        assert_eq!(shown(cursor_now(&mut rig)).0, ToolIcon::Lasso.icon(), "{what}: Alt with the button down");
        rig.release_at(at((140.0, 100.0)));
        assert!(matches!(rig.tool().phase(), SelectPhase::Outline { .. }), "{what}: straight segments are on");
        assert_eq!(shown(cursor_now(&mut rig)), (ToolIcon::PolygonalLasso.icon(), badge), "{what}: Alt with the button up");
        hold(&mut rig, Modifiers::NONE);
        assert_eq!(rig.tool().phase(), SelectPhase::Idle, "{what}: releasing Alt closes");
        assert_eq!(shown(cursor_now(&mut rig)).0, ToolIcon::Lasso.icon(), "{what}: the lasso icon is back");
    }
}
