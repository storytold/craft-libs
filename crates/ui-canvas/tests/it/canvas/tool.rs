//! `CanvasTool`, `ToolHost` and `tool_pick` (8.3): a drag is one `Begin`...`Commit`, Escape cancels it once, a press
//! on a canvas control never reaches the tool, and a group's letter picks and cycles its tools.

use craft_behavior::geometry::{SnapKind, SnapLine, SnapOptions, SnapTarget, SnapTargets};
use craft_behavior::kurbo::{Point, Size};
use craft_behavior::{Axis, CancelReason, CanvasView, Cursor, CursorIcon, GesturePhase, PointerButton, PointerKind, PointerSample};
use craft_keymap::{Chord, Key as ChordKey, Mods, Overrides};
use craft_ui::buttons::Button;
use craft_ui::canvas::{
    Autoscroll, Canvas, CanvasScrollbars, CanvasTool, ContextRequest, CropOverlay, HandTool, MiddlePress, Momentary, MomentaryCommands,
    MomentaryKeys, MomentaryTool, NavigationOptions, ReadoutCorner, ScrollBounds, Snap, StandInKey, ToolAction, ToolClaims, ToolContext, ToolHost,
    ToolHostResponse, ToolInput, ToolKey, ToolPath, ToolPointer, ToolRegion, ViewTarget, canvas_space, tool_pass,
};
use craft_ui::canvas_controls::Measure;
use craft_ui::contract::tooltip::DELAY;
use craft_ui::contract::{
    Bind, Common, Component, Cx, DragPreview, DropMark, DropTarget, MeasureCx, MemoProps, MemoView, Pointer as _, Props as _, Sampler as _,
    Show as _, ShowContainer as _,
};
use craft_ui::dialog::Dialog;
use craft_ui::display::Text;
use craft_ui::menu::{Menu, MenuItem};
use craft_ui::primitives::Draw;
use craft_ui::runtime::access::Role;
use craft_ui::runtime::commands::{self, AppCatalog, Binding, CommandDef, CommandGate, CommandInput, CommandSet as _, FirePhase, FireSource, Scope};
use craft_ui::runtime::drag;
use craft_ui::runtime::env::with_env;
use craft_ui::runtime::frame;
use craft_ui::runtime::windows::WindowHost;
use craft_ui::style::{DataColor, StyleCx};
use craft_ui::testing::focus::key_release;
use craft_ui::testing::input::key_press;
use craft_ui::testing::layout::in_region;
use craft_ui::testing::{Fixture, MemoRun, ToolFixture, last_frame_memo_runs, pointer, trial};
use craft_ui::text::NumberField;
use craft_ui_test_kit::contract::PlainStyle;
use egui::{Color32, Event, Id, Key, Modifiers, Pos2, Rect, Response, Shape, Vec2};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

const DOCUMENT: Size = Size::new(1200.0, 900.0);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Call {
    Press,
    Drag,
    Release,
    Cancel(CancelReason),
}

/// A tool that claims every press it takes and records what the host called.
#[derive(Default)]
struct Recorder {
    calls: Vec<Call>,
}

impl Recorder {
    fn count(&self, call: Call) -> usize {
        self.calls.iter().filter(|seen| **seen == call).count()
    }
}

impl CanvasTool for Recorder {
    fn claims(&self) -> ToolClaims {
        ToolClaims::NONE.deletes()
    }

    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        self.calls.push(Call::Press);
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {
        self.calls.push(Call::Drag);
    }

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {
        self.calls.push(Call::Release);
    }

    fn cancel(&mut self, reason: CancelReason, _: &mut ToolContext<'_>) {
        self.calls.push(Call::Cancel(reason));
    }

    fn key(&mut self, _: &ToolKey, _: &mut ToolContext<'_>) -> bool {
        true
    }

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    /// The primary button, and the secondary while Alt is held, as a brush takes them.
    fn takes(&self, button: PointerButton, mods: Mods) -> bool {
        button == PointerButton::Primary || (button == PointerButton::Secondary && mods.alt)
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Select Area... command")
    }
}

const BY: Vec2 = Vec2::new(60.0, 40.0);

/// A brush-like tool that keeps the pressure and the place each move hands it.
#[derive(Default)]
struct Pressures {
    drags: Vec<f32>,
    at: Vec<Pos2>,
}

impl CanvasTool for Pressures {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Claimed
    }

    fn drag(&mut self, pointer: &ToolPointer, _: &mut ToolContext<'_>) {
        self.drags.push(pointer.sample.pressure);
        self.at.push(pointer.pos);
    }

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn takes_every_move(&self) -> bool {
        true
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Brush tool")
    }
}

fn pen_touch(phase: egui::TouchPhase, pos: Pos2, force: Option<f32>) -> egui::Event {
    egui::Event::Touch { device_id: egui::TouchDeviceId(0), id: egui::TouchId(0), phase, pos, force }
}

#[trial]
fn a_force_less_touch_event_keeps_the_passes_last_reading() {
    let mut fixture = ToolFixture::new("Document", Pressures::default());
    let from = fixture.canvas().center();
    let (firm, light) = (0.9, 0.2);
    let step = Vec2::new(12.0, 0.0);
    let frames = fixture.fixture();
    frames.frame(vec![pointer::moved(from)]);
    frames.frame(vec![pen_touch(egui::TouchPhase::Start, from, Some(firm)), pointer::press(from)]);
    // A light reading, then a move of the same touch that carries no force, in one pass.
    frames.frame(vec![
        pen_touch(egui::TouchPhase::Move, from + step, Some(light)),
        pen_touch(egui::TouchPhase::Move, from + step * 2.0, None),
        pointer::moved(from + step * 2.0),
    ]);
    let to = from + step * 3.0;
    frames.frame(vec![pen_touch(egui::TouchPhase::End, to, None), pointer::moved(to), pointer::release(to)]);
    frames.frame(Vec::new());
    let tool = fixture.tool();
    assert!(
        tool.drags.iter().all(|pressure| *pressure < (firm + light) / 2.0),
        "every move reads the light reading, not the press's: {:?}",
        tool.drags
    );
}

#[trial]
fn the_last_move_of_a_pen_stroke_keeps_the_pens_pressure_when_the_lift_carries_none() {
    let mut fixture = ToolFixture::new("Document", Pressures::default());
    let from = fixture.canvas().center();
    let (firm, light) = (0.9, 0.2);
    let step = Vec2::new(12.0, 0.0);
    let frames = fixture.fixture();
    frames.frame(vec![pointer::moved(from)]);
    frames.frame(vec![pen_touch(egui::TouchPhase::Start, from, Some(firm)), pointer::press(from)]);
    frames.frame(vec![pen_touch(egui::TouchPhase::Move, from + step, Some(light)), pointer::moved(from + step)]);
    // A Windows Ink pen lifting: the pass holds the touch's end, which carries no force, the last move and the release.
    let to = from + step * 2.0;
    frames.frame(vec![pen_touch(egui::TouchPhase::End, to, None), pointer::moved(to), pointer::release(to)]);
    frames.frame(Vec::new());
    let tool = fixture.tool();
    let last = tool.drags.last().copied();
    assert!(
        last.is_some_and(|pressure| pressure < (firm + light) / 2.0),
        "the last move reads the pen's last pressure, nearer the light move than the firm press: {:?}",
        tool.drags
    );
}

#[trial]
fn a_pen_hovering_in_its_lifts_pass_neither_presses_the_strokes_end_nor_extends_it() {
    let mut fixture = ToolFixture::new("Document", Pressures::default());
    let from = fixture.canvas().center();
    let (firm, light) = (0.9, 0.2);
    let step = Vec2::new(12.0, 0.0);
    let frames = fixture.fixture();
    frames.frame(vec![pointer::moved(from)]);
    frames.frame(vec![pen_touch(egui::TouchPhase::Start, from, Some(firm)), pointer::press(from)]);
    frames.frame(vec![pen_touch(egui::TouchPhase::Move, from + step, Some(light)), pointer::moved(from + step)]);
    // A Windows pen lifting, in the order egui-winit hands it on: the last contact move, the touch's end and the
    // release, then the pen hovering on past the release in the same pass, with no force.
    let (to, hover) = (from + step * 2.0, from + step * 3.0);
    frames.frame(vec![
        pen_touch(egui::TouchPhase::Move, to, None),
        pointer::moved(to),
        pen_touch(egui::TouchPhase::End, to, None),
        pointer::release(to),
        egui::Event::PointerGone,
        pen_touch(egui::TouchPhase::Move, hover, None),
        pointer::moved(hover),
    ]);
    frames.frame(Vec::new());
    let tool = fixture.tool();
    assert!(
        tool.drags.iter().all(|pressure| *pressure < (firm + light) / 2.0),
        "every move reads the pen's light pressure, not a full or the press's: {:?}",
        tool.drags
    );
    assert!(tool.at.iter().all(|at| at.x <= to.x), "no move lands past the release: {:?} (release at {to:?})", tool.at);
}

#[trial]
fn a_drag_reaches_the_tool_as_one_press_drags_and_one_release() {
    let mut fixture = ToolFixture::new("Document", Recorder::default());
    fixture.drag(BY);
    let tool = fixture.tool();
    assert_eq!(tool.calls.first(), Some(&Call::Press), "a drag starts with the press: {:?}", tool.calls);
    assert_eq!(tool.calls.last(), Some(&Call::Release), "a drag ends with the release: {:?}", tool.calls);
    assert_eq!(tool.count(Call::Press), 1, "one press: {:?}", tool.calls);
    assert_eq!(tool.count(Call::Release), 1, "one release: {:?}", tool.calls);
    assert!(tool.count(Call::Drag) >= 1, "the moves reach the tool: {:?}", tool.calls);
    drop(tool);
    let phases = fixture.gestures();
    assert_eq!(phases.first(), Some(&GesturePhase::Begin), "{phases:?}");
    assert_eq!(phases.last(), Some(&GesturePhase::Commit), "{phases:?}");
    assert_eq!(phases.iter().filter(|phase| **phase == GesturePhase::Begin).count(), 1, "one Begin: {phases:?}");
    assert_eq!(phases.iter().filter(|phase| **phase == GesturePhase::Commit).count(), 1, "one Commit: {phases:?}");
}

#[trial]
fn escape_mid_drag_cancels_the_tool_once_and_its_release_reaches_nothing() {
    let mut fixture = ToolFixture::new("Document", Recorder::default());
    let from = fixture.canvas().rect.center();
    fixture.drag_and_escape_from(from, BY);
    let tool = fixture.tool();
    let calls = &tool.calls;
    assert_eq!(calls.first(), Some(&Call::Press), "the drag starts with the press: {calls:?}");
    assert_eq!(tool.count(Call::Cancel(CancelReason::Escape)), 1, "Escape cancels the gesture once: {calls:?}");
    assert_eq!(calls.iter().filter(|call| matches!(call, Call::Cancel(_))).count(), 1, "one cancel, with its reason: {calls:?}");
    let cancel = calls.iter().position(|call| matches!(call, Call::Cancel(_))).expect("the tool is cancelled");
    assert!(calls[cancel + 1..].is_empty(), "no drag or release reaches the tool after the cancel: {calls:?}");
    assert_eq!(tool.count(Call::Release), 0, "the release after Escape reaches no release: {calls:?}");
}

#[trial]
fn a_release_before_escape_in_one_frame_commits_the_drag() {
    let mut fixture = ToolFixture::new("Document", Recorder::default());
    let from = fixture.canvas().rect.center();
    let to = from + BY;
    fixture.press_at(from).move_to(to);
    fixture.fixture().frame(vec![pointer::release(to), key_press(Key::Escape, Modifiers::NONE)]).idle(2);
    let tool = fixture.tool();
    assert_eq!(tool.count(Call::Release), 1, "the earlier release commits: {:?}", tool.calls);
    assert_eq!(tool.count(Call::Cancel(CancelReason::Escape)), 0, "Escape does not cancel an ended drag: {:?}", tool.calls);
}

#[trial]
fn escape_before_a_release_in_one_frame_cancels_the_drag() {
    let mut fixture = ToolFixture::new("Document", Recorder::default());
    let from = fixture.canvas().rect.center();
    let to = from + BY;
    fixture.press_at(from).move_to(to);
    fixture.fixture().frame(vec![key_press(Key::Escape, Modifiers::NONE), pointer::release(to)]).idle(2);
    let tool = fixture.tool();
    assert_eq!(tool.count(Call::Cancel(CancelReason::Escape)), 1, "the earlier Escape cancels: {:?}", tool.calls);
    assert_eq!(tool.count(Call::Release), 0, "the later release does not commit: {:?}", tool.calls);
}

#[trial]
fn a_press_on_a_canvas_control_never_reaches_the_tool_and_one_away_from_it_does() {
    let crop = Rc::new(RefCell::new(craft_behavior::geometry::CropBox::upright(craft_behavior::kurbo::Rect::new(20.0, 20.0, 100.0, 80.0))));
    let shown = Rc::clone(&crop);
    let mut fixture = ToolFixture::with_body("Document", Recorder::default(), move |ui, body| {
        // The overlay takes the canvas's top left only: its whole-frame and turn parts cover nothing past it, where the
        // tool owns the press.
        let room = Rect::from_min_size(body.rect.min, Vec2::new(160.0, 120.0));
        let _ = CropOverlay::new("Crop", Bind::bound(&mut *shown.borrow_mut())).show_at(ui, room);
    });
    let corner = fixture.fixture().by_label("Crop corner, top left").expect("the crop shows its corners");
    fixture.fixture().click(&corner);
    assert!(fixture.tool().calls.is_empty(), "a click on a corner is the crop's: {:?}", fixture.tool().calls);

    let away = fixture.canvas().rect.right_bottom() - Vec2::splat(20.0);
    fixture.press_at(away).release_at(away);
    assert_eq!(fixture.tool().count(Call::Press), 1, "a press away from the corners reaches the tool: {:?}", fixture.tool().calls);
}

#[trial]
fn controls_pressing_reads_a_canvas_control_drag_not_the_tool() {
    let crop = Rc::new(RefCell::new(craft_behavior::geometry::CropBox::upright(craft_behavior::kurbo::Rect::new(20.0, 20.0, 100.0, 80.0))));
    let shown = Rc::clone(&crop);
    let mut fixture = ToolFixture::with_body("Document", Recorder::default(), move |ui, body| {
        let room = Rect::from_min_size(body.rect.min, Vec2::new(160.0, 120.0));
        let _ = CropOverlay::new("Crop", Bind::bound(&mut *shown.borrow_mut())).show_at(ui, room);
    });
    let canvas = fixture.canvas_id();
    let pressing = |fixture: &mut ToolFixture<Recorder>| ToolHost::controls_pressing(fixture.fixture().ctx(), canvas);
    let tool_held = |fixture: &mut ToolFixture<Recorder>| ToolHost::in_gesture(fixture.fixture().ctx(), canvas);

    let corner = fixture.fixture().by_label("Crop corner, top left").expect("the crop shows its corners").rect.center();
    fixture.press_at(corner).move_to(corner + Vec2::new(15.0, 10.0)).move_to(corner + Vec2::new(30.0, 20.0));
    assert!(pressing(&mut fixture), "a corner drag is a control's gesture");
    assert!(!tool_held(&mut fixture), "the tool holds no gesture under a control's drag");
    fixture.release_at(corner + Vec2::new(30.0, 20.0));
    assert!(!pressing(&mut fixture), "the release ends the control's gesture");

    let away = fixture.canvas().rect.right_bottom() - Vec2::splat(20.0);
    fixture.press_at(away).move_to(away - Vec2::new(30.0, 20.0));
    assert!(tool_held(&mut fixture), "a press away from the overlay is the tool's");
    assert!(!pressing(&mut fixture), "the tool's gesture is no control's");
    fixture.release_at(away - Vec2::new(30.0, 20.0));
}

/// A canvas control with no value, as a gizmo's handles are: its root takes the press and its drag, and it keeps no
/// value gesture.
#[derive(Component)]
struct Grip {
    #[common]
    common: Common,
}

impl Component for Grip {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: GripStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn sense(&self) -> craft_behavior::Sense {
        craft_behavior::Sense::DRAG
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A drag held on a canvas control with no value is a control's press, as one on a control with a value is, until its
/// release: a host that ends a control's drag before an Undo finds it.
#[trial]
fn controls_pressing_reads_a_held_drag_of_a_control_with_no_value() {
    let shown = Rc::new(Cell::new(Rect::NOTHING));
    let at = Rc::clone(&shown);
    let mut fixture = ToolFixture::with_body("Document", Recorder::default(), move |ui, body| {
        let room = Rect::from_min_size(body.rect.min, Vec2::new(80.0, 60.0));
        at.set(Grip { common: Common::new() }.show_at(ui, room).rect);
    });
    let canvas = fixture.canvas_id();
    let pressing = |fixture: &mut ToolFixture<Recorder>| ToolHost::controls_pressing(fixture.fixture().ctx(), canvas);

    let from = shown.get().center();
    let to = from + Vec2::new(30.0, 20.0);
    fixture.press_at(from).move_to(from + Vec2::new(15.0, 10.0)).move_to(to);
    assert!(fixture.tool().calls.is_empty(), "the press on the control is not the tool's: {:?}", fixture.tool().calls);
    assert!(pressing(&mut fixture), "a drag held on a control with no value is a control's press");
    fixture.release_at(to);
    assert!(!pressing(&mut fixture), "the release ends the control's press");
}

/// A tool that claims `regions` over the canvas controls and counts the presses it gets.
#[derive(Default)]
struct Claimer {
    regions: Vec<ToolRegion>,
    presses: usize,
}

impl CanvasTool for Claimer {
    fn regions(&self) -> Vec<ToolRegion> {
        self.regions.clone()
    }

    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        self.presses += 1;
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the tool's form")
    }
}

#[trial]
fn a_region_the_tool_claims_takes_a_press_over_a_canvas_control_and_the_control_keeps_the_rest() {
    let start = craft_behavior::kurbo::Rect::new(100.0, 80.0, 300.0, 220.0);
    let crop = Rc::new(RefCell::new(craft_behavior::geometry::CropBox::upright(start)));
    let shown = Rc::clone(&crop);
    // The region covers the frame's top left corner, in document units.
    let corner = vec![Point::new(85.0, 65.0), Point::new(115.0, 65.0), Point::new(115.0, 95.0), Point::new(85.0, 95.0)];
    let tool = Claimer { regions: vec![ToolRegion::polygon(corner)], presses: 0 };
    let view = |rect| CanvasView::new(rect, Point::new(200.0, 150.0), 1.0);
    let mut fixture = ToolFixture::with_view("Document", tool, view, move |ui, body| {
        let _ = CropOverlay::new("Crop", Bind::bound(&mut *shown.borrow_mut())).show_at(ui, body.rect);
    });
    let by = Vec2::new(20.0, 15.0);

    let claimed = fixture.fixture().by_label("Crop corner, top left").expect("the crop shows its corners").rect.center();
    fixture.press_at(claimed).move_to(claimed + by * 0.5).move_to(claimed + by).release_at(claimed + by);
    assert_eq!(fixture.tool().presses, 1, "a press in the claimed region is the tool's background press");
    assert_eq!(crop.borrow().rect, start, "the corner under the region does not move");

    let free = fixture.fixture().by_label("Crop corner, top right").expect("the crop shows its corners").rect.center();
    fixture.press_at(free).move_to(free + by * 0.5).move_to(free + by).release_at(free + by);
    assert_eq!(fixture.tool().presses, 1, "a press outside the region is the control's: the tool gets none");
    assert_ne!(crop.borrow().rect, start, "the corner outside the region moves");
}

#[trial]
fn a_gesture_cancelled_by_the_app_starts_no_new_one_while_the_button_stays_down() {
    let mut fixture = ToolFixture::new("Document", Recorder::default());
    let from = fixture.canvas().center();
    fixture.press_at(from);
    let (ctx, id) = (fixture.fixture().ctx().clone(), fixture.canvas_id());
    assert!(ToolHost::new().cancel(&ctx, id, &mut *fixture.tool_mut(), CancelReason::Dismissed).cancelled, "a gesture was running");

    fixture.move_to(from + BY).move_to(from + BY * 2.0).release_at(from + BY * 2.0);
    assert_eq!(fixture.tool().calls, [Call::Press, Call::Cancel(CancelReason::Dismissed)], "the held button is not the tool's any more");

    fixture.press_at(from).release_at(from);
    assert_eq!(fixture.tool().count(Call::Press), 2, "the next press starts a gesture again: {:?}", fixture.tool().calls);
}

#[trial]
fn a_body_hides_the_pointer_over_the_canvas_over_the_tools_cursor_while_it_asks() {
    let hide = Rc::new(Cell::new(false));
    let asks = Rc::clone(&hide);
    let room = Rc::new(Cell::new(Rect::NOTHING));
    let shown_room = Rc::clone(&room);
    let tool = RefCell::new(Recorder::default());
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        shown_room.set(room);
        let view = CanvasView::new(room, Point::new(600.0, 450.0), 1.0);
        Canvas::new("Document").document(DOCUMENT).view(view).show_at(ui, room.shrink(40.0), |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                let _ = ToolHost::new().run(ui, &pass, &mut *tool.borrow_mut());
                if asks.get() {
                    pass.hide_pointer(ui);
                }
            }
        });
    });
    fixture.settle();
    let hidden =
        |fixture: &Fixture| craft_ui::runtime::cursor::current(fixture.ctx()) == Some(Cursor::Painted(craft_behavior::PaintedCursor::Hidden));
    let (over, beside) = (room.get().center(), room.get().min + Vec2::splat(10.0));
    fixture.frame(vec![pointer::moved(over)]);
    fixture.frame(Vec::new());
    assert!(!hidden(&fixture), "precondition: the tool's cursor shows over the canvas");
    hide.set(true);
    fixture.frame(Vec::new());
    assert!(hidden(&fixture), "the body's request hides the pointer over the canvas");
    fixture.frame(vec![pointer::moved(beside)]);
    fixture.frame(Vec::new());
    assert!(!hidden(&fixture), "beside the canvas the pointer shows");
    fixture.frame(vec![pointer::moved(over)]);
    hide.set(false);
    fixture.frame(Vec::new());
    assert!(!hidden(&fixture), "once the body stops asking, the pointer shows again");
}

/// A tool with a rubber band that follows the hovering pointer, which asks for the hover autoscroll when `scrolls`.
struct Band {
    scrolls: bool,
    hovers: usize,
}

impl CanvasTool for Band {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Ignored
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn hover(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {
        self.hovers += 1;
    }

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn autoscrolls_on_hover(&self) -> bool {
        self.scrolls
    }

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Freehand("the band only follows the pointer")
    }
}

#[derive(Default)]
struct PointerScroller {
    sampled: Vec<Point>,
    inset: f32,
    snaps: bool,
}

impl CanvasTool for PointerScroller {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Claimed
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.sampled.push(cx.space().expect("the document view").view.to_doc(pointer.pos));
        if self.snaps {
            let mut targets = SnapTargets::new();
            targets.add(SnapTarget::new(Axis::Y, 100.0, SnapKind::LayerEdge));
            let (_, lines) = targets.snap_rect(craft_behavior::kurbo::Rect::new(99.0, 0.0, 109.0, 10.0), 2.0);
            cx.add_snapped(lines);
        }
    }

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn pointer_autoscroll_area(&self, mut view: Rect, _: &craft_ui::runtime::env::Env) -> Option<Rect> {
        view.max -= Vec2::splat(self.inset);
        Some(view)
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Freehand("the probe samples the pointer")
    }
}

#[trial]
fn pointer_autoscroll_samples_the_moved_view_and_steps_only_for_pointer_events() {
    let tool = Rc::new(RefCell::new(PointerScroller::default()));
    let (mut fixture, view) = scroll_canvas(Rc::clone(&tool), 0.0);
    fixture.pixels_per_point(1.0).settle();
    let initial = view.get().expect("the canvas ran");
    let inside = Pos2::new(initial.rect.right() - 1.0, initial.rect.center().y);
    let outside = Pos2::new(initial.rect.right() + 24.0, initial.rect.top() - 16.0);
    fixture.frame(vec![pointer::moved(initial.rect.center()), pointer::press(initial.rect.center())]);
    fixture.frame(vec![pointer::moved(inside)]).idle(2);
    assert_eq!(view.get().unwrap().center, initial.center, "the inner edge is still inside the image area");
    let sampled_before = tool.borrow().sampled.len();

    fixture.frame(vec![pointer::moved(outside), pointer::moved(outside + Vec2::X)]);
    let moved = view.get().unwrap();
    assert!(moved.center.x > initial.center.x && moved.center.y < initial.center.y, "both axes step at the corner");
    let move_step = initial.unmap_vec(Vec2::new(24.5, -16.0));
    assert!((moved.center - initial.center - move_step).hypot() < 0.01, "both half-distance steps add in screen space");
    assert_eq!(tool.borrow().sampled.len(), sampled_before + 2, "both moves reached the tool");
    let sample = *tool.borrow().sampled.last().unwrap();
    let expected = moved.to_doc(outside + Vec2::X);
    assert!((sample - expected).hypot() < 0.3, "sample {sample:?} follows the published view {expected:?}");

    fixture.idle(5);
    assert_eq!(view.get().unwrap().center, moved.center, "idle passes must not pan");
    assert_eq!(tool.borrow().sampled.len(), sampled_before + 2, "idle passes must not sample");

    fixture.frame(vec![pointer::release(outside + Vec2::X)]);
    let released = view.get().unwrap();
    assert!(released.center.x > moved.center.x && released.center.y < moved.center.y, "release takes one final step");
    let release_step = moved.unmap_vec(Vec2::new(12.5, -8.0));
    assert!((released.center - moved.center - release_step).hypot() < 0.01, "release adds only one half-distance step");
    assert_eq!(tool.borrow().sampled.len(), sampled_before + 3, "the scrolled release samples once");
}

#[trial]
fn pointer_autoscroll_uses_the_tool_area_inside_the_canvas_and_respects_document_bounds() {
    let inset = 24.0;
    let tool = Rc::new(RefCell::new(PointerScroller { inset, ..Default::default() }));
    let (mut fixture, view) = scroll_canvas(Rc::clone(&tool), 0.0);
    fixture.pixels_per_point(1.0).settle();
    let mut initial = view.get().expect("the canvas ran");
    let right_limit = DOCUMENT.width - f64::from(initial.rect.width()) / (2.0 * initial.zoom);
    initial.center.x = right_limit - 1.0;
    view.set(Some(initial));

    let center = initial.rect.center();
    let inside = Pos2::new(initial.rect.right() - inset - 2.0, center.y);
    let outside = Pos2::new(initial.rect.right() - 6.0, center.y);
    assert!(initial.rect.contains(outside), "the pointer stays inside the canvas");
    fixture.frame(vec![pointer::moved(center), pointer::press(center)]);
    fixture.frame(vec![pointer::moved(inside)]);
    let before = view.get().unwrap();
    assert_eq!(before.center, initial.center, "the pointer is still inside the tool area");

    fixture.frame(vec![pointer::moved(outside)]);
    let moved = view.get().unwrap();
    assert!(moved.center.x > before.center.x, "crossing the tool area scrolls inside the canvas");
    assert!((moved.center.x - right_limit).abs() < 0.01, "scroll stops at the document edge");
    let sampled = *tool.borrow().sampled.last().unwrap();
    assert!((sampled - moved.to_doc(outside)).hypot() < 0.3, "sampling uses the clamped view");
}

#[trial]
fn pointer_autoscroll_still_steps_a_turned_view_with_overscroll_on() {
    let tool = Rc::new(RefCell::new(PointerScroller::default()));
    let view = Rc::new(Cell::new(None::<CanvasView>));
    let (shown_tool, shown_view) = (Rc::clone(&tool), Rc::clone(&view));
    let mut navigation = NavigationOptions::default();
    navigation.overscroll = true;
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let current = shown_view.get().unwrap_or_else(|| {
            let mut start = CanvasView::new(room, Point::new(600.0, 450.0), 4.0);
            start.rotation = 90.0;
            start
        });
        let mut reply = None;
        let shown = Canvas::new("Document").document(DOCUMENT).navigation(navigation).view(current).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                reply = Some(ToolHost::new().run(ui, &pass, &mut *shown_tool.borrow_mut()));
            }
        });
        shown_view.set(Some(reply.unwrap_or_default().view.or(shown.output.view).unwrap_or(current)));
    });
    fixture.pixels_per_point(1.0).settle();
    let initial = view.get().expect("the canvas ran");
    let center = initial.rect.center();
    let outside = Pos2::new(initial.rect.right() + 24.0, center.y);
    fixture.frame(vec![pointer::moved(center), pointer::press(center)]);
    fixture.frame(vec![pointer::moved(outside)]);
    let moved = view.get().unwrap();
    let step = moved.map_vec(moved.center - initial.center);
    assert!(step.x > 0.0 && step.y.abs() < 0.01, "the view steps toward the pointer on screen: {step:?}");
    let sampled = *tool.borrow().sampled.last().expect("the move reached the tool");
    assert!((sampled - moved.to_doc(outside)).hypot() < 0.3, "sampling uses the scrolled view");
}

#[trial]
fn a_pointer_autoscroll_release_replaces_the_move_snap_lines_in_the_same_pass() {
    let tool = Rc::new(RefCell::new(PointerScroller { snaps: true, ..Default::default() }));
    let committed_lines = Rc::new(Cell::new(None));
    let observed = Rc::clone(&committed_lines);
    let (mut fixture, view) = scroll_canvas_observing(Rc::clone(&tool), 0.0, move |reply| {
        if reply.gesture == Some(GesturePhase::Commit) {
            observed.set(Some(reply.snapped.len()));
        }
    });
    fixture.pixels_per_point(1.0).settle();
    let initial = view.get().expect("the canvas ran");
    let center = initial.rect.center();
    let outside = Pos2::new(initial.rect.right() + 24.0, center.y);
    fixture.frame(vec![pointer::moved(center), pointer::press(center)]);
    // Report DragStart while the pointer is still inside. The next pass can then deliver
    // both its move and release without deferring the release behind DragStart.
    fixture.frame(vec![pointer::moved(center + Vec2::new(20.0, 0.0))]);
    assert_eq!(view.get().unwrap().center, initial.center, "starting the drag inside does not scroll");
    let before = tool.borrow().sampled.len();

    fixture.frame(vec![pointer::moved(outside), pointer::release(outside + Vec2::X)]);
    let released = view.get().expect("the canvas reported its released view");
    let step = initial.unmap_vec(Vec2::new(24.5, 0.0));
    assert!((released.center - initial.center - step).hypot() < 0.01, "move and release both scroll in this pass");
    assert_eq!(tool.borrow().sampled.len(), before + 2, "the move and release both sampled");
    assert_eq!(committed_lines.get(), Some(1), "only the final sample's snap line remains");
}

#[derive(Default)]
struct DragScrollProbe {
    hovered: Option<Pos2>,
    pressed: Option<Pos2>,
    drags: Vec<(Pos2, bool)>,
    released: Option<Pos2>,
    carrying: bool,
}

impl CanvasTool for DragScrollProbe {
    fn hover(&mut self, pointer: &ToolPointer, _: &mut ToolContext<'_>) {
        self.hovered = Some(pointer.pos);
    }

    fn press(&mut self, pointer: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        self.pressed = Some(pointer.pos);
        ToolAction::Claimed
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.carrying = !cx.space().expect("the document view").view.rect.contains(pointer.pos);
        self.drags.push((pointer.pos, self.autoscrolls()));
    }

    fn release(&mut self, pointer: &ToolPointer, _: &mut ToolContext<'_>) {
        self.released = Some(pointer.pos);
    }

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn takes_every_move(&self) -> bool {
        true
    }

    fn autoscrolls(&self) -> bool {
        !self.carrying
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Move tool")
    }
}

struct DragScrollFixture {
    fixture: Fixture,
    tool: Rc<RefCell<DragScrollProbe>>,
    view: Rc<Cell<Option<CanvasView>>>,
    reply: Rc<RefCell<ToolHostResponse>>,
}

impl DragScrollFixture {
    fn dragging() -> Self {
        let tool = Rc::new(RefCell::new(DragScrollProbe::default()));
        let reply = Rc::new(RefCell::new(ToolHostResponse::default()));
        let observed = Rc::clone(&reply);
        let (mut fixture, view) = scroll_canvas_observing(Rc::clone(&tool), 0.0, move |reply| {
            *observed.borrow_mut() = reply.clone();
        });
        fixture.pixels_per_point(1.0).settle();
        let initial = view.get().expect("the canvas ran");
        let center = initial.rect.center();
        fixture.frame(vec![pointer::moved(center)]);
        assert_eq!(tool.borrow().hovered, Some(center));
        fixture.frame(vec![pointer::press(center)]);
        assert_eq!(tool.borrow().pressed, Some(center));
        assert_eq!(reply.borrow().gesture, Some(GesturePhase::Begin));

        let held = center + BY;
        fixture.frame(vec![pointer::moved(held)]);
        assert_eq!(reply.borrow().gesture, Some(GesturePhase::Update));
        assert_eq!(tool.borrow().drags, [(held, true)], "the interior drag reached the tool and can autoscroll");
        let rig = Self { fixture, tool, view, reply };
        rig.assert_no_scroll(initial);
        rig
    }

    fn assert_no_scroll(&self, before: CanvasView) {
        let reply = self.reply.borrow();
        assert_eq!(
            (reply.past_edge, reply.scroll, self.view.get()),
            (None, None, Some(before)),
            "the frame must leave no edge request, scroll, or view movement"
        );
    }

    fn check_moves(&mut self, first: Pos2, last: Pos2, last_autoscrolls: bool) {
        let before = self.tool.borrow().drags.len();
        self.fixture.frame(vec![pointer::moved(first), pointer::moved(last)]);
        let tool = self.tool.borrow();
        assert_eq!(tool.drags[before..], [(first, true), (last, last_autoscrolls)], "check each delivered drag and its autoscroll eligibility");
        assert_eq!(self.reply.borrow().gesture, Some(GesturePhase::Update), "the gesture is still dragging");
    }

    fn release_without_scrolling(&mut self, at: Pos2, before: CanvasView) {
        self.fixture.frame(vec![pointer::release(at)]);
        assert_eq!(self.tool.borrow().released, Some(at));
        assert_eq!(self.reply.borrow().gesture, Some(GesturePhase::Commit));
        self.assert_no_scroll(before);
        self.fixture.idle(1);
        assert_eq!(self.reply.borrow().gesture, None);
        self.assert_no_scroll(before);
    }
}

#[trial]
fn a_drag_returning_from_the_edge_to_the_center_in_one_frame_does_not_autoscroll() {
    let mut control = DragScrollFixture::dragging();
    let before = control.view.get().unwrap();
    let center = before.rect.center();
    let edge = Pos2::new(before.rect.right() - 1.0, center.y);
    control.check_moves(center, edge, true);
    {
        let reply = control.reply.borrow();
        let past = reply.past_edge.expect("the last drag in the edge band reports edge depth");
        let scroll = reply.scroll.expect("the last drag in the edge band requests scroll");
        assert!(past.x > 0.0 && scroll.x > 0.0, "the edge request and scroll point right");
    }
    let moved = control.view.get().unwrap();
    assert!(moved.center.x > before.center.x, "the app's view moves toward the right edge");
    assert_eq!(moved.center.y, before.center.y);

    let mut rig = DragScrollFixture::dragging();
    let before = rig.view.get().unwrap();
    let center = before.rect.center();
    let edge = Pos2::new(before.rect.right() - 1.0, center.y);
    rig.check_moves(edge, center, true);
    rig.assert_no_scroll(before);
    rig.release_without_scrolling(center, before);
}

#[trial]
fn a_drag_that_starts_carrying_after_an_edge_move_in_one_frame_does_not_autoscroll() {
    let mut rig = DragScrollFixture::dragging();
    let before = rig.view.get().unwrap();
    let y = before.rect.center().y;
    let edge = Pos2::new(before.rect.right() - 1.0, y);
    let outside = Pos2::new(before.rect.right() + 24.0, y);
    rig.check_moves(edge, outside, false);
    rig.assert_no_scroll(before);
    rig.release_without_scrolling(outside, before);
}

type BandCanvas = (Fixture, Rc<RefCell<Band>>, Rc<Cell<Option<CanvasView>>>);

/// A canvas inset in the room, so the window has room outside it, shown as an app runs it: the document is zoomed in
/// past the canvas, and the app moves its view by the host's `scroll`. The view starts turned by `rotation` degrees.
/// Returns the fixture and the app's view.
fn scroll_canvas<T: CanvasTool + 'static>(tool: Rc<RefCell<T>>, rotation: f64) -> (Fixture, Rc<Cell<Option<CanvasView>>>) {
    scroll_canvas_observing(tool, rotation, |_| {})
}

fn scroll_canvas_observing<T: CanvasTool + 'static>(
    tool: Rc<RefCell<T>>,
    rotation: f64,
    mut observe: impl FnMut(&ToolHostResponse) + 'static,
) -> (Fixture, Rc<Cell<Option<CanvasView>>>) {
    let view = Rc::new(Cell::new(None::<CanvasView>));
    let shown_view = Rc::clone(&view);
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let current = shown_view.get().unwrap_or_else(|| {
            let mut start = CanvasView::new(room, Point::new(600.0, 450.0), 4.0);
            start.rotation = rotation;
            start
        });
        let mut reply = None;
        let shown = Canvas::new("Document").document(DOCUMENT).view(current).show_at(ui, room.shrink(40.0), |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                reply = Some(ToolHost::new().run(ui, &pass, &mut *tool.borrow_mut()));
            }
        });
        let reply = reply.unwrap_or_default();
        observe(&reply);
        let mut next = reply.view.or(shown.output.view).unwrap_or(current);
        if let Some(step) = reply.scroll
            && Autoscroll::scroll(&mut next, step, DOCUMENT).is_some()
        {
            ui.ctx().request_repaint();
        }
        shown_view.set(Some(next));
    });
    fixture.settle();
    (fixture, view)
}

/// The hover autoscroll rig: a `Band` tool. Returns the fixture, the tool and the app's view.
fn band_canvas(scrolls: bool) -> BandCanvas {
    let tool = Rc::new(RefCell::new(Band { scrolls, hovers: 0 }));
    let (fixture, view) = scroll_canvas(Rc::clone(&tool), 0.0);
    (fixture, tool, view)
}

#[trial]
fn a_tool_hovering_near_the_canvas_edge_scrolls_the_view_while_the_pointer_rests() {
    let (mut fixture, tool, view) = band_canvas(true);
    let canvas = fixture.by_role(Role::CANVAS)[0].rect;
    let centre = |view: &Rc<Cell<Option<CanvasView>>>| view.get().expect("the canvas ran").center;
    let edge = |dx: f32| Pos2::new(canvas.right() + dx, canvas.center().y);

    let before = centre(&view);
    fixture.frame(vec![pointer::moved(canvas.center())]).idle(3);
    assert_eq!(centre(&view), before, "a hover away from the edge scrolls nothing");

    fixture.frame(vec![pointer::moved(edge(-4.0))]);
    let (entered, hovers) = (centre(&view), tool.borrow().hovers);
    fixture.idle(3);
    let rested = centre(&view);
    assert!(rested.x > entered.x, "resting at the right edge scrolls the view right: {entered:?} -> {rested:?}");
    assert_eq!(rested.y, entered.y, "a scroll toward the right edge keeps the height");
    assert!(tool.borrow().hovers >= hovers + 3, "the tool follows the view as it scrolls under the resting pointer");
    let in_band = rested.x - entered.x;

    // A pointer outside the canvas still hovers with its position and scrolls at full speed.
    let (mut fixture, tool, view) = band_canvas(true);
    fixture.frame(vec![pointer::moved(edge(30.0))]);
    let (entered, hovers) = (centre(&view), tool.borrow().hovers);
    fixture.idle(3);
    let outside = centre(&view).x - entered.x;
    assert!(outside > 0.0 && outside >= in_band, "outside the canvas the view scrolls at least as fast as in the band: {outside} vs {in_band}");
    assert!(tool.borrow().hovers >= hovers + 3, "the tool hovers while the pointer rests outside the canvas");

    // A button down scrolls nothing from a hover.
    let (mut fixture, _, view) = band_canvas(true);
    fixture.frame(vec![pointer::press(edge(-4.0))]);
    let entered = centre(&view);
    fixture.idle(3);
    assert_eq!(centre(&view), entered, "a pointer with a button down is no hover");

    let (mut fixture, _, view) = band_canvas(false);
    fixture.frame(vec![pointer::moved(edge(-4.0))]);
    let entered = centre(&view);
    fixture.idle(3);
    assert_eq!(centre(&view), entered, "a tool that does not autoscroll on hover leaves the view");

    a_hover_past_the_edge_scrolls_nothing_under_a_momentary_tool_a_modal_or_another_canvas();
    an_open_polygon_keeps_its_vertices_while_the_view_scrolls_under_a_resting_pointer();
}

/// A tool that keeps the points it was clicked at, as a polygon tool keeps its vertices, and autoscrolls on hover.
#[derive(Default)]
struct Lasso {
    vertices: Vec<Pos2>,
}

impl CanvasTool for Lasso {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, pointer: &ToolPointer, _: &mut ToolContext<'_>) {
        self.vertices.push(pointer.pos);
    }

    fn hover(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn autoscrolls_on_hover(&self) -> bool {
        true
    }

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Freehand("the lasso only keeps its clicks")
    }
}

/// What stands between a resting pointer and the hover autoscroll.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Crowd {
    Nothing,
    MomentaryHand,
    SecondCanvas,
    Modal,
    /// A floating panel: window rank, taking keys only inside its own focus scope.
    FloatingPanel,
}

/// A `Band` canvas inset in the room with one `Crowd` around it. Returns the fixture, the app's view and the canvas's
/// rect.
fn crowded_canvas(crowd: Crowd) -> CanvasRig<Rect> {
    let view = Rc::new(Cell::new(None::<CanvasView>));
    let canvas = Rc::new(Cell::new(Rect::NOTHING));
    let (shown_view, shown_canvas) = (Rc::clone(&view), Rc::clone(&canvas));
    let mut tool = Band { scrolls: true, hovers: 0 };
    let mut momentary = Momentary::new(NavigationOptions::default());
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let current = shown_view.get().unwrap_or_else(|| CanvasView::new(room, Point::new(600.0, 450.0), 4.0));
        let area = room.shrink(40.0);
        let (first, second) = if crowd == Crowd::SecondCanvas {
            let middle = area.center().x;
            (
                Rect::from_min_max(area.min, Pos2::new(middle - 2.0, area.max.y)),
                Some(Rect::from_min_max(Pos2::new(middle + 2.0, area.min.y), area.max)),
            )
        } else {
            (area, None)
        };
        shown_canvas.set(first);
        let mut reply = None;
        let shown = Canvas::new("Document").document(DOCUMENT).view(current).show_at(ui, first, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                let mut host = ToolHost::new();
                if crowd == Crowd::MomentaryHand {
                    host = host.momentary(&mut momentary);
                }
                reply = Some(host.run(ui, &pass, &mut tool));
            }
        });
        if let Some(second) = second {
            Canvas::new("Other").document(DOCUMENT).view(CanvasView::new(second, Point::new(600.0, 450.0), 4.0)).show_at(ui, second, |_, _| {});
        }
        if crowd == Crowd::Modal {
            let mut open = true;
            Dialog::new("Over the canvas").opened(Bind::bound(&mut open)).show(ui, |ui, _| {
                Text::new("Modal").show(ui);
            });
        }
        if crowd == Crowd::FloatingPanel {
            let mut open = true;
            Dialog::new("Beside the canvas").modeless().opened(Bind::bound(&mut open)).show(ui, |ui, _| {
                Text::new("Panel").show(ui);
            });
        }
        let reply = reply.unwrap_or_default();
        let mut next = reply.view.or(shown.output.view).unwrap_or(current);
        if let Some(step) = reply.scroll
            && Autoscroll::scroll(&mut next, step, DOCUMENT).is_some()
        {
            ui.ctx().request_repaint();
        }
        shown_view.set(Some(next));
    });
    fixture.settle();
    (fixture, view, canvas)
}

fn a_hover_past_the_edge_scrolls_nothing_under_a_momentary_tool_a_modal_or_another_canvas() {
    for crowd in [Crowd::Nothing, Crowd::MomentaryHand, Crowd::SecondCanvas, Crowd::Modal, Crowd::FloatingPanel] {
        let (mut fixture, view, canvas) = crowded_canvas(crowd);
        let canvas = canvas.get();
        // Over the second canvas the pointer is past the first's edge and inside the other's background.
        let at = Pos2::new(canvas.right() + if crowd == Crowd::SecondCanvas { 10.0 } else { 30.0 }, canvas.center().y);
        let mut events = vec![pointer::moved(at)];
        if crowd == Crowd::MomentaryHand {
            events.push(key_press(Key::Space, Modifiers::NONE));
        }
        fixture.frame(events);
        let entered = view.get().expect("the canvas ran").center;
        fixture.idle(3);
        let rested = view.get().expect("the canvas ran").center;
        if matches!(crowd, Crowd::Nothing | Crowd::FloatingPanel) {
            assert!(rested.x > entered.x, "{crowd:?}: the rig scrolls when nothing that takes the keys is in the way: {entered:?} -> {rested:?}");
        } else {
            assert_eq!(rested, entered, "{crowd:?}: a pointer resting past the edge scrolls nothing");
        }
    }
}

fn an_open_polygon_keeps_its_vertices_while_the_view_scrolls_under_a_resting_pointer() {
    let tool = Rc::new(RefCell::new(Lasso::default()));
    let (mut fixture, view) = scroll_canvas(Rc::clone(&tool), 0.0);
    let canvas = fixture.by_role(Role::CANVAS)[0].rect;
    let inside = [canvas.center(), canvas.center() + Vec2::new(30.0, 10.0), canvas.center() + Vec2::new(10.0, 40.0)];
    for at in inside {
        fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::release(at)]);
    }
    let before = view.get().expect("the canvas ran").center;
    fixture.frame(vec![pointer::moved(Pos2::new(canvas.right() + 30.0, canvas.center().y))]).idle(4);
    let after = view.get().expect("the canvas ran").center;
    assert!(after.x > before.x, "the view scrolls while the polygon is open: {before:?} -> {after:?}");
    assert_eq!(tool.borrow().vertices, inside, "the vertices stay where they were clicked");
}

/// A fixture with the view the canvas reported and the last value the body saw.
type CanvasRig<Seen> = (Fixture, Rc<Cell<Option<CanvasView>>>, Rc<Cell<Seen>>);

/// `CanvasRig` with the context requests the canvas raised.
type MenuRig = (Fixture, Rc<RefCell<Vec<ContextRequest>>>, Rc<Cell<Option<CanvasView>>>, Rc<Cell<Rect>>);

type Log = Rc<RefCell<Vec<String>>>;

/// A tool that logs its calls under its name. It refuses a press while its `refuses` key is held, answers it `Ignored`
/// while its `ignores` key is held, and takes the secondary button when `secondary`.
struct Probe {
    name: &'static str,
    refuses: Option<StandInKey>,
    ignores: Option<StandInKey>,
    /// Lends the pointer to a stand-in while it takes the press (`CanvasTool::lends`).
    lends: bool,
    secondary: bool,
    /// The secondary press it takes only moves the view, as a 3D view's right-drag orbit (`CanvasTool::secondary_navigates`).
    orbits: bool,
    /// As a stand-in it takes over a plain drag of the selected tool when its key goes down mid-drag (`CanvasTool::takes_over`).
    takes_over: bool,
    every_move: bool,
    snaps: bool,
    /// Adds an equal gap's measure every pass.
    gaps: bool,
    /// The gaps' objects stand in a column instead of a row.
    gaps_column: bool,
    drags: Vec<(Pos2, f64)>,
    /// Whether Space was held at each drag.
    space_drags: Vec<bool>,
    pass_time: f64,
    movement: Vec<bool>,
    press_urls: Vec<String>,
    cancel_urls: Vec<String>,
    secondary_presses: usize,
    release_count: usize,
    /// The document x a point at x = 96 snaps to in the release call, when set.
    release_snap: Option<f64>,
    /// The same snap in each drag call, when `release_snap` is set.
    drag_snaps: Vec<f64>,
    log: Log,
}

impl Probe {
    fn new(name: &'static str, log: &Log) -> Self {
        Probe {
            name,
            refuses: None,
            ignores: None,
            lends: false,
            secondary: false,
            orbits: false,
            takes_over: false,
            every_move: false,
            snaps: false,
            gaps: false,
            gaps_column: false,
            drags: Vec::new(),
            space_drags: Vec::new(),
            pass_time: 0.0,
            movement: Vec::new(),
            press_urls: Vec::new(),
            cancel_urls: Vec::new(),
            secondary_presses: 0,
            release_count: 0,
            release_snap: None,
            drag_snaps: Vec::new(),
            log: Rc::clone(log),
        }
    }

    fn note(&self, call: &str) {
        self.log.borrow_mut().push(format!("{} {call}", self.name));
    }
}

fn holds(key: Option<StandInKey>, mods: Mods) -> bool {
    match key {
        Some(StandInKey::Command) => mods.cmd,
        Some(StandInKey::Alt) => mods.alt,
        _ => false,
    }
}

impl CanvasTool for Probe {
    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        self.pass_time = cx.time;
        self.movement.push(cx.pointer_moved());
        if self.snaps {
            let _ = cx.snap_rect(craft_behavior::kurbo::Rect::new(98.0, 40.0, 198.0, 90.0));
        }
        if self.gaps {
            let column = self.gaps_column;
            let rect = |(x0, y0, x1, y1): (f64, f64, f64, f64)| {
                if column { craft_behavior::kurbo::Rect::new(y0, x0, y1, x1) } else { craft_behavior::kurbo::Rect::new(x0, y0, x1, y1) }
            };
            let mut targets = SnapTargets::new();
            for r in [(10.0, 40.0, 30.0, 60.0), (50.0, 40.0, 70.0, 60.0)] {
                targets.add_rect(rect(r), SnapKind::LayerEdge, SnapKind::LayerCenter);
            }
            let gaps = targets.equal_gaps(rect((90.0, 40.0, 110.0, 60.0)));
            cx.add_measures(gaps.iter().map(|g| Measure::gap(g).labelled("20 px")));
        }
    }

    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        self.note("press");
        self.secondary_presses += usize::from(pointer.button == PointerButton::Secondary);
        for url in &self.press_urls {
            cx.open_url(url.clone());
        }
        if holds(self.ignores, pointer.mods) { ToolAction::Ignored } else { ToolAction::Claimed }
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.note("drag");
        self.drags.push((pointer.pos, pointer.time));
        self.space_drags.push(cx.held(craft_keymap::Key::Space));
        if self.release_snap.is_some() {
            self.drag_snaps.push(cx.snap_to(Point::new(96.0, 0.0), craft_behavior::geometry::SnapKinds::ALL).x);
        }
    }

    fn release(&mut self, _: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.note("release");
        self.release_count += 1;
        if self.release_snap.is_some() {
            self.release_snap = Some(cx.snap_to(Point::new(96.0, 0.0), craft_behavior::geometry::SnapKinds::ALL).x);
        }
    }

    fn hover(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {
        self.note("hover");
    }

    fn cancel(&mut self, _: CancelReason, cx: &mut ToolContext<'_>) {
        self.note("cancel");
        for url in &self.cancel_urls {
            cx.open_url(url.clone());
        }
    }

    fn takes(&self, button: PointerButton, mods: Mods) -> bool {
        (button == PointerButton::Primary || (self.secondary && button == PointerButton::Secondary)) && !holds(self.refuses, mods)
    }

    fn secondary_navigates(&self, _: Mods) -> bool {
        self.orbits
    }

    fn takes_over(&self, _: PointerButton, _: Mods) -> bool {
        self.takes_over
    }

    fn lends(&self, _: &ToolContext<'_>) -> bool {
        self.lends
    }

    fn takes_every_move(&self) -> bool {
        self.every_move
    }

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn cursor(&self, _: &ToolContext<'_>) -> Cursor {
        Cursor::System(match self.name {
            "command" => CursorIcon::Crosshair,
            "alt" => CursorIcon::Wait,
            _ => CursorIcon::Default,
        })
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Freehand("the probe only logs")
    }
}

/// What a `Rig` adds to the host: the momentary tools, a colour for smart guides.
#[derive(Default)]
struct Setup {
    momentary: Option<Momentary>,
    smart_color: Option<DataColor>,
    /// `Canvas::whole_pixel_smart_lines`.
    whole_pixel_lines: bool,
    /// Set by a trial: the next pass is discarded after the host ran, so egui runs it again in the same frame.
    rerun: Rc<Cell<bool>>,
    /// Requests explicit cancellation through the host on the next canvas body pass.
    cancel: Rc<Cell<bool>>,
    /// Set by a trial: the host is disabled while it holds `true`.
    disabled: Rc<Cell<bool>>,
}

/// A canvas at 100 % with a `Probe` as the selected tool and two stand-in probes, `command` and `alt`.
struct Rig {
    fixture: Fixture,
    main: Rc<RefCell<Probe>>,
    canvas: Rc<Cell<Id>>,
    log: Log,
    contexts: Rc<RefCell<Vec<ContextRequest>>>,
    snapped: Rc<RefCell<Vec<SnapLine>>>,
    cursor: Rc<RefCell<Option<Cursor>>>,
    command: Rc<RefCell<Probe>>,
    alt: Rc<RefCell<Probe>>,
}

impl Rig {
    fn new(main: Probe, log: &Log, snap: Option<Snap>) -> Self {
        Self::with(main, log, snap, Setup::default())
    }

    fn with(main: Probe, log: &Log, snap: Option<Snap>, mut setup: Setup) -> Self {
        let main = Rc::new(RefCell::new(main));
        let (canvas, contexts, snapped) = (Rc::new(Cell::new(Id::NULL)), Rc::new(RefCell::new(Vec::new())), Rc::new(RefCell::new(Vec::new())));
        let cursor = Rc::new(RefCell::new(None));
        let (shown_main, shown_canvas, shown_contexts, shown_snapped, shown_cursor) =
            (Rc::clone(&main), Rc::clone(&canvas), Rc::clone(&contexts), Rc::clone(&snapped), Rc::clone(&cursor));
        let (command, alt) = (Rc::new(RefCell::new(Probe::new("command", log))), Rc::new(RefCell::new(Probe::new("alt", log))));
        let (shown_command, shown_alt) = (Rc::clone(&command), Rc::clone(&alt));
        let mut fixture = Fixture::new(move |ui| {
            let room = ui.available_rect_before_wrap();
            let mut shown = Canvas::new("Document")
                .document(DOCUMENT)
                .view(CanvasView::new(room, Point::new(600.0, 450.0), 1.0))
                .whole_pixel_smart_lines(setup.whole_pixel_lines);
            if let Some(snap) = &snap {
                shown = shown.snap(snap.clone());
            }
            let mut reply = None;
            let shown = shown.show(ui, |ui, body| {
                if let Some(pass) = tool_pass(&body.env) {
                    let (mut command, mut alt) = (shown_command.borrow_mut(), shown_alt.borrow_mut());
                    let mut host = ToolHost::new()
                        .stand_in(StandInKey::Command, &mut *command)
                        .stand_in(StandInKey::Alt, &mut *alt)
                        .smart_guide_color(setup.smart_color)
                        .enabled(!setup.disabled.get());
                    if let Some(momentary) = setup.momentary.as_mut() {
                        host = host.momentary(momentary);
                    }
                    let response = if setup.cancel.replace(false) {
                        host.cancel(ui.ctx(), pass.id, &mut *shown_main.borrow_mut(), CancelReason::HostChanged)
                    } else {
                        host.run(ui, &pass, &mut *shown_main.borrow_mut())
                    };
                    for url in &response.urls {
                        body.open_url(url, true);
                    }
                    reply = Some(response);
                }
            });
            shown_canvas.set(shown.output.response.id);
            let reply = reply.unwrap_or_default();
            shown_contexts.borrow_mut().extend(reply.context);
            shown_snapped.borrow_mut().extend(reply.snapped.iter().copied());
            if setup.rerun.replace(false) && frame::discardable(ui.ctx()) {
                frame::discard_pass(ui.ctx(), "a trial reruns the pass");
            }
            if reply.cursor.is_some() {
                *shown_cursor.borrow_mut() = reply.cursor.clone();
            }
        });
        fixture.settle();
        Rig { fixture, main, command, alt, canvas, log: Rc::clone(log), contexts, snapped, cursor }
    }

    fn centre(&mut self) -> Pos2 {
        self.fixture.by_role(Role::CANVAS)[0].rect.center()
    }

    fn calls(&self) -> Vec<String> {
        self.log.borrow().clone()
    }
}

#[trial]
fn a_held_command_or_alt_runs_its_stand_in_for_one_gesture() {
    let log = Log::default();
    let mut main = Probe::new("main", &log);
    main.refuses = Some(StandInKey::Command);
    let mut rig = Rig::new(main, &log, None);
    let at = rig.centre();

    // Command at the press, up mid-drag: the stand-in keeps the gesture to the release.
    rig.fixture.hold(Modifiers::COMMAND).frame_held(vec![pointer::press(at)]).frame(vec![pointer::moved(at + BY)]);
    rig.fixture.hold(Modifiers::NONE).frame(vec![pointer::moved(at + BY * 2.0)]).frame(vec![pointer::release(at + BY * 2.0)]);
    let calls = rig.calls();
    assert_eq!(calls.first().map(String::as_str), Some("command press"), "{calls:?}");
    assert_eq!(calls.last().map(String::as_str), Some("command release"), "{calls:?}");
    assert!(calls.iter().all(|call| call.starts_with("command")), "the selected tool saw none of it: {calls:?}");

    // The next plain press is the selected tool's again.
    rig.log.borrow_mut().clear();
    rig.fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::release(at)]);
    assert_eq!(rig.calls().first().map(String::as_str), Some("main press"), "{:?}", rig.calls());

    // With the key held and no gesture, hover is the stand-in's.
    rig.log.borrow_mut().clear();
    rig.fixture.hold(Modifiers::COMMAND).frame(vec![pointer::moved(at + BY)]);
    assert!(rig.calls().iter().any(|call| call == "command hover"), "{:?}", rig.calls());
    rig.fixture.hold(Modifiers::NONE);

    // A press injected through the host is substituted from its own modifiers.
    rig.log.borrow_mut().clear();
    let (ctx, canvas) = (rig.fixture.ctx().clone(), rig.canvas.get());
    ToolHost::inject(&ctx, canvas, ToolInput::down(PointerButton::Primary, at).mods(Mods::CMD));
    ToolHost::inject(&ctx, canvas, ToolInput::up(at));
    rig.fixture.run_injected();
    // The press's move to `at` hovers first, with Command held.
    let calls: Vec<String> = rig.calls().into_iter().filter(|call| !call.ends_with("hover")).collect();
    assert_eq!(calls.first().map(String::as_str), Some("command press"), "{calls:?}");
    assert_eq!(calls.last().map(String::as_str), Some("command release"), "{calls:?}");

    // A selection tool's Ignored Command press reaches the stand-in.
    let log = Log::default();
    let mut main = Probe::new("main", &log);
    main.ignores = Some(StandInKey::Command);
    let mut rig = Rig::new(main, &log, None);
    let at = rig.centre();
    rig.fixture
        .hold(Modifiers::COMMAND)
        .frame_held(vec![pointer::press(at)])
        .frame(vec![pointer::moved(at + BY)])
        .frame(vec![pointer::release(at + BY)]);
    let calls = rig.calls();
    assert_eq!(&calls[..2], ["main press", "command press"], "{calls:?}");
    assert_eq!(calls.last().map(String::as_str), Some("command release"), "{calls:?}");

    // Alt runs the Alt stand-in.
    let log = Log::default();
    let mut main = Probe::new("main", &log);
    main.refuses = Some(StandInKey::Alt);
    let mut rig = Rig::new(main, &log, None);
    let at = rig.centre();
    rig.fixture.hold(Modifiers::ALT).frame_held(vec![pointer::press(at)]).frame(vec![pointer::release(at)]);
    assert_eq!(rig.calls().first().map(String::as_str), Some("alt press"), "{:?}", rig.calls());

    // The hover cursor is the stand-in's while its key is held, no gesture runs and the selected tool does not take
    // the press.
    let log = Log::default();
    let mut main = Probe::new("main", &log);
    main.refuses = Some(StandInKey::Command);
    let mut rig = Rig::new(main, &log, None);
    let at = rig.centre();
    rig.fixture.hold(Modifiers::COMMAND).frame(vec![pointer::moved(at + BY)]);
    assert_eq!(*rig.cursor.borrow(), Some(Cursor::System(CursorIcon::Crosshair)), "the Command stand-in's cursor");
    rig.fixture.hold(Modifiers::NONE).frame(vec![pointer::moved(at + BY * 2.0)]);
    assert_eq!(*rig.cursor.borrow(), Some(Cursor::System(CursorIcon::Default)), "the selected tool's cursor again");

    // Space's momentary Hand wins over both stand-ins: Command held with Space is the momentary tool's press.
    let log = Log::default();
    let mut main = Probe::new("main", &log);
    main.refuses = Some(StandInKey::Command);
    let mut rig = Rig::with(main, &log, None, Setup { momentary: Some(Momentary::new(NavigationOptions::default())), ..Setup::default() });
    let at = rig.centre();
    rig.fixture.hold(Modifiers::COMMAND).frame(vec![pointer::moved(at), key_press(Key::Space, Modifiers::COMMAND)]);
    rig.fixture.frame_held(vec![pointer::press(at)]).frame(vec![pointer::moved(at + BY)]).frame(vec![pointer::release(at + BY)]);
    assert!(rig.calls().is_empty(), "neither the selected tool nor a stand-in sees a press under a momentary tool: {:?}", rig.calls());

    // With the Hand selected, Cmd at a press is Zoom In, not the Command stand-in.
    let log = Log::default();
    let mut main = Probe::new("main", &log);
    main.refuses = Some(StandInKey::Command);
    let mut momentary = Momentary::new(NavigationOptions::default());
    momentary.hand_selected(true);
    let mut rig = Rig::with(main, &log, None, Setup { momentary: Some(momentary), ..Setup::default() });
    let at = rig.centre();
    rig.fixture.hold(Modifiers::COMMAND).frame(vec![pointer::moved(at)]).frame_held(vec![pointer::press(at)]).frame(vec![pointer::release(at)]);
    assert!(!rig.calls().iter().any(|call| call == "command press"), "Cmd over the selected Hand is Zoom In: {:?}", rig.calls());
}

/// A plain drag of the selected tool goes on to its release while the stand-in's key goes down mid-drag, unless the
/// canvas's stand-in takes over (TextureCraft's Ctrl+Alt camera pan during a stroke): then the selected tool's gesture
/// ends there as a release, the stand-in's begins with a press at the pointer, and it keeps the gesture to the
/// button's release though its keys come up first. A drag pressed with a modifier held is never handed over.
#[trial]
fn a_stand_in_that_takes_over_takes_a_plain_drag_when_its_key_goes_down() {
    for takes_over in [false, true] {
        let log = Log::default();
        let mut rig = Rig::new(Probe::new("main", &log), &log, None);
        rig.alt.borrow_mut().takes_over = takes_over;
        let at = rig.centre();
        rig.fixture.frame_held(vec![pointer::press(at)]).frame(vec![pointer::moved(at + BY)]);
        rig.fixture.hold(Modifiers::CTRL | Modifiers::ALT).frame(vec![pointer::moved(at + BY * 2.0)]);
        rig.fixture.hold(Modifiers::NONE).frame(vec![pointer::moved(at + BY * 3.0)]).frame(vec![pointer::release(at + BY * 3.0)]);
        let calls: Vec<String> = rig.calls().into_iter().filter(|call| !call.ends_with("hover")).collect();
        if !takes_over {
            assert!(calls.iter().all(|call| call.starts_with("main")), "without the opt-in the drag stays the selected tool's: {calls:?}");
            assert_eq!(calls.last().map(String::as_str), Some("main release"), "{calls:?}");
            continue;
        }
        let handed = calls.iter().position(|call| call == "alt press").expect("the stand-in took the drag over");
        assert_eq!(calls[..handed].last().map(String::as_str), Some("main release"), "the selected tool's gesture ends first: {calls:?}");
        assert!(calls[..handed].iter().all(|call| call.starts_with("main")), "{calls:?}");
        assert!(calls[handed..].iter().all(|call| call.starts_with("alt")), "the selected tool sees nothing after the hand-off: {calls:?}");
        assert!(calls[handed..].iter().any(|call| call == "alt drag"), "the stand-in drags on with its keys up: {calls:?}");
        assert_eq!(calls.last().map(String::as_str), Some("alt release"), "{calls:?}");
    }

    // A drag pressed with Shift held stays the selected tool's.
    let log = Log::default();
    let mut rig = Rig::new(Probe::new("main", &log), &log, None);
    rig.alt.borrow_mut().takes_over = true;
    let at = rig.centre();
    rig.fixture.hold(Modifiers::SHIFT).frame_held(vec![pointer::press(at)]).frame(vec![pointer::moved(at + BY)]);
    rig.fixture
        .hold(Modifiers::SHIFT | Modifiers::CTRL | Modifiers::ALT)
        .frame(vec![pointer::moved(at + BY * 2.0)])
        .frame(vec![pointer::release(at + BY * 2.0)]);
    rig.fixture.hold(Modifiers::NONE);
    assert!(!rig.calls().iter().any(|call| call.starts_with("alt") && !call.ends_with("hover")), "{:?}", rig.calls());
}

/// A selected tool that takes a Command press but lends the pointer where it would leave the press to the stand-in
/// (photocraft#11749: the Eyedropper off a colour sampler): hover and cursor follow the lending, and the press still
/// reaches the selected tool first.
#[trial]
fn a_tool_that_takes_the_press_lends_the_pointer_where_it_says() {
    for lends in [false, true] {
        let log = Log::default();
        let mut main = Probe::new("main", &log);
        main.ignores = Some(StandInKey::Command);
        main.lends = lends;
        let mut rig = Rig::new(main, &log, None);
        let at = rig.centre();
        rig.fixture.hold(Modifiers::COMMAND).frame(vec![pointer::moved(at + BY)]);
        let (want, owner) = if lends { (CursorIcon::Crosshair, "command") } else { (CursorIcon::Default, "main") };
        assert_eq!(*rig.cursor.borrow(), Some(Cursor::System(want)), "lends {lends}: the cursor is the {owner} tool's");
        assert!(rig.calls().iter().any(|call| *call == format!("{owner} hover")), "lends {lends}: {:?}", rig.calls());
        let (main_pass, command_pass) = (rig.main.borrow().pass_time, rig.command.borrow().pass_time);
        assert_eq!(command_pass == main_pass, lends, "lends {lends}: a lent stand-in is brought up to the pass first");
        rig.log.borrow_mut().clear();
        rig.fixture.frame_held(vec![pointer::press(at)]).frame(vec![pointer::moved(at + BY)]).frame(vec![pointer::release(at + BY)]);
        let calls: Vec<String> = rig.calls().into_iter().filter(|call| !call.ends_with("hover")).collect();
        assert_eq!(&calls[..2], ["main press", "command press"], "lends {lends}: the press asks the selected tool first: {calls:?}");
        rig.fixture.hold(Modifiers::NONE);
    }
}

/// The app's cancel ends a gesture a stand-in holds on that stand-in: the host built with the pass's stand-ins picks the
/// holder, so the selected tool is not cancelled for a gesture it never had.
#[trial]
fn a_gesture_a_stand_in_holds_is_cancelled_on_the_stand_in() {
    let log = Log::default();
    let mut main = Probe::new("main", &log);
    main.refuses = Some(StandInKey::Command);
    let mut rig = Rig::new(main, &log, None);
    let at = rig.centre();
    rig.fixture.hold(Modifiers::COMMAND).frame_held(vec![pointer::press(at)]).frame(vec![pointer::moved(at + BY)]);
    rig.log.borrow_mut().clear();
    let (ctx, canvas) = (rig.fixture.ctx().clone(), rig.canvas.get());
    let cancelled = {
        let (mut command, mut alt, mut main) = (rig.command.borrow_mut(), rig.alt.borrow_mut(), rig.main.borrow_mut());
        ToolHost::new().stand_in(StandInKey::Command, &mut *command).stand_in(StandInKey::Alt, &mut *alt).cancel(
            &ctx,
            canvas,
            &mut *main,
            CancelReason::HostChanged,
        )
    };
    assert!(cancelled.cancelled, "the Command stand-in's gesture was running");
    assert_eq!(rig.calls(), ["command cancel"], "the stand-in that holds the gesture is cancelled, the selected tool is not");
}

/// A key injected with the pointer events is down for exactly the events injected after it until it is let go.
#[trial]
fn a_queued_space_covers_the_moves_queued_after_it_and_not_those_after_its_release() {
    let log = Log::default();
    let mut rig = Rig::new(Probe::new("main", &log), &log, None);
    let at = rig.centre();
    let (ctx, canvas) = (rig.fixture.ctx().clone(), rig.canvas.get());
    let space = craft_keymap::Key::Space;
    // Short steps keep every move clear of the edge band, where a resting pointer gets a drag in each pass.
    let step = BY / 2.0;
    for input in [
        ToolInput::down(PointerButton::Primary, at),
        ToolInput::moved(at + step),
        ToolInput::hold(space),
        ToolInput::moved(at + step * 2.0),
        ToolInput::moved(at + step * 3.0),
        ToolInput::let_go(space),
        ToolInput::moved(at + step * 4.0),
        ToolInput::up(at + step * 4.0),
    ] {
        ToolHost::inject(&ctx, canvas, input);
    }
    rig.fixture.run_injected();
    assert_eq!(rig.main.borrow().space_drags, [false, true, true, false], "Space is held for the two moves queued while it is down");
}

/// A held key whose release never comes ends where the window host drops injected input: after a cancel, the drag of
/// a later gesture runs without it.
#[trial]
fn a_held_space_ends_when_the_injected_input_is_cancelled() {
    let log = Log::default();
    let mut rig = Rig::new(Probe::new("main", &log), &log, None);
    let at = rig.centre();
    let (ctx, canvas) = (rig.fixture.ctx().clone(), rig.canvas.get());
    for input in [ToolInput::hold(craft_keymap::Key::Space), ToolInput::down(PointerButton::Primary, at), ToolInput::moved(at + BY)] {
        ToolHost::inject(&ctx, canvas, input);
    }
    rig.fixture.run_injected();
    WindowHost::of(&ctx).cancel_injected();
    for input in [ToolInput::up(at + BY), ToolInput::down(PointerButton::Primary, at), ToolInput::moved(at + BY), ToolInput::up(at + BY)] {
        ToolHost::inject(&ctx, canvas, input);
    }
    rig.fixture.run_injected();
    assert_eq!(rig.main.borrow().space_drags, [true, false], "Space is held for the first drag and not after the cancel");
}

/// A tool that records the pen pressure of its press and drags, and the click count of each press.
#[derive(Default)]
struct PenProbe {
    pressures: Vec<f32>,
    kinds: Vec<PointerKind>,
    verified_kinds: Vec<Option<PointerKind>>,
    released_kind: Option<Option<PointerKind>>,
    clicks: Vec<u32>,
}

impl CanvasTool for PenProbe {
    fn press(&mut self, pointer: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        self.clicks.push(pointer.clicks);
        self.pressures.push(pointer.sample.pressure);
        self.kinds.push(pointer.kind);
        self.verified_kinds.push(pointer.verified_kind);
        ToolAction::Claimed
    }

    fn drag(&mut self, pointer: &ToolPointer, _: &mut ToolContext<'_>) {
        self.pressures.push(pointer.sample.pressure);
        self.kinds.push(pointer.kind);
        self.verified_kinds.push(pointer.verified_kind);
    }

    fn release(&mut self, pointer: &ToolPointer, _: &mut ToolContext<'_>) {
        self.released_kind = Some(pointer.verified_kind);
    }

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Freehand("the probe only records")
    }
}

/// A canvas showing `probe` as its tool; the canvas's id is in the returned cell after the first pass.
fn probe_fixture(probe: &Rc<RefCell<PenProbe>>) -> (Fixture, Rc<Cell<Id>>) {
    let (shown_probe, canvas) = (Rc::clone(probe), Rc::new(Cell::new(Id::NULL)));
    let shown_canvas = Rc::clone(&canvas);
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let shown = Canvas::new("Document").document(DOCUMENT).view(CanvasView::new(room, Point::new(600.0, 450.0), 1.0)).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                let _ = ToolHost::new().run(ui, &pass, &mut *shown_probe.borrow_mut());
            }
        });
        shown_canvas.set(shown.output.response.id);
    });
    fixture.settle();
    (fixture, canvas)
}

/// Injected clicks in a row reach the tool as one press each, counted as a double and then a triple click.
#[trial]
fn injected_clicks_reach_the_tool_as_a_multi_click() {
    let probe = Rc::new(RefCell::new(PenProbe::default()));
    let (mut fixture, canvas) = probe_fixture(&probe);
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    ToolHost::inject(&fixture.ctx().clone(), canvas.get(), ToolInput::clicks(PointerButton::Primary, at, 3));
    fixture.run_injected();
    let clicks = probe.borrow().clicks.clone();
    assert!(clicks.len() == 3 && clicks.windows(2).all(|pair| pair[1] > pair[0]), "each press counts one more: {clicks:?}");
    assert_eq!(clicks.last(), Some(&3), "the third press is a triple click");
}

/// Two clicks whose presses and releases all came in one frame (a stalled window delivers a double click at once)
/// reach the tool as two presses in the frames the runtime asks for (one press per pass), the second counted as a
/// double click.
#[trial]
fn two_clicks_in_one_frame_reach_the_tool_as_a_double_click() {
    let probe = Rc::new(RefCell::new(PenProbe::default()));
    let (mut fixture, _) = probe_fixture(&probe);
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::press(at), pointer::release(at), pointer::press(at), pointer::release(at)]).settle();
    let clicks = probe.borrow().clicks.clone();
    assert!(clicks.len() == 2 && clicks[1] > clicks[0], "each click reaches the tool, the second counted on: {clicks:?}");
}

/// An injected pen reading reaches the tool as a tablet's does: the press and the drag carry the pressure their steps
/// were injected with, and the pointer kind of a pen.
#[trial]
fn an_injected_pen_reading_reaches_the_tool() {
    let probe = Rc::new(RefCell::new(PenProbe::default()));
    let (mut fixture, canvas) = probe_fixture(&probe);
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    let ctx = fixture.ctx().clone();
    for input in [
        ToolInput::down(PointerButton::Primary, at).sample(PointerSample::new(0.3)),
        ToolInput::moved(at + BY).sample(PointerSample::new(0.7)),
        ToolInput::up(at + BY),
    ] {
        ToolHost::inject(&ctx, canvas.get(), input);
    }
    fixture.run_injected();
    let pressures = probe.borrow().pressures.clone();
    assert!(pressures.len() == 2 && (pressures[0] - 0.3).abs() < 1e-4 && (pressures[1] - 0.7).abs() < 1e-4, "{pressures:?}");
    let kinds = probe.borrow().kinds.clone();
    assert_eq!(kinds, [PointerKind::Pen, PointerKind::Pen], "the press and the drag of a pen reach the tool as a pen's");
    assert_eq!(probe.borrow().verified_kinds, [Some(PointerKind::Pen), Some(PointerKind::Pen)]);
}

#[trial]
fn an_unclassified_mouse_fallback_remains_unknown_at_the_tool() {
    let probe = Rc::new(RefCell::new(PenProbe::default()));
    let (mut fixture, _) = probe_fixture(&probe);
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    fixture.frame(vec![pointer::moved(at), pointer::press(at)]);
    fixture.frame(vec![pointer::moved(at + BY)]);
    fixture.frame(vec![pointer::release(at + BY)]).settle();
    let probe = probe.borrow();
    assert!(!probe.kinds.is_empty());
    assert!(probe.kinds.iter().all(|kind| *kind == PointerKind::Mouse));
    assert!(probe.verified_kinds.iter().all(Option::is_none));
    assert_eq!(probe.released_kind, Some(None));
}

#[trial]
fn a_platform_verified_mouse_reaches_the_tool_press_drag_and_release() {
    use craft_ui::runtime::pen::PenSource;
    use craft_ui::testing::{Frames, install_spec};
    let source = PenSource::default();
    let mut frames = Frames::uninstalled();
    craft_ui::install(&frames.ctx, install_spec().pen(source.clone())).expect("the runtime installs once");
    let probe = RefCell::new(PenProbe::default());
    let at = Cell::new(Pos2::ZERO);
    let mut show = |ui: &mut egui::Ui| {
        let room = ui.available_rect_before_wrap();
        let shown = Canvas::new("Document").document(DOCUMENT).view(CanvasView::new(room, Point::new(600.0, 450.0), 1.0)).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                let _ = ToolHost::new().run(ui, &pass, &mut *probe.borrow_mut());
            }
        });
        at.set(shown.output.response.rect.center());
    };
    frames.idle(3, &mut show);
    let at = at.get();
    for events in [vec![pointer::moved(at), pointer::press(at)], vec![pointer::moved(at + BY)], vec![pointer::release(at + BY)]] {
        source.set_with_verified_kind(None, Some(PointerKind::Mouse));
        frames.frame(events, &mut show);
    }
    let probe = probe.borrow();
    assert!(!probe.verified_kinds.is_empty());
    assert!(probe.verified_kinds.iter().all(|kind| *kind == Some(PointerKind::Mouse)));
    assert_eq!(probe.released_kind, Some(Some(PointerKind::Mouse)));
}

/// A pass whose only news is a key or a modifier change hovers a still pointer and drags a still press once, in the
/// frame's first pass; the rerun pass of the same frame, which has no input, does neither.
#[trial]
fn a_pass_with_only_a_key_or_modifier_change_re_hovers_a_still_pointer_and_re_drags_a_still_press_once() {
    let log = Log::default();
    let rerun = Rc::new(Cell::new(false));
    let mut rig = Rig::with(Probe::new("main", &log), &log, None, Setup { rerun: Rc::clone(&rerun), ..Setup::default() });
    let at = rig.centre();
    let count = |rig: &Rig, call: &str| rig.calls().iter().filter(|logged| logged.as_str() == call).count();

    rig.fixture.frame(vec![pointer::moved(at)]).idle(2);
    rig.log.borrow_mut().clear();
    rig.fixture.idle(1);
    assert_eq!(count(&rig, "main hover"), 0, "a still pointer is not hovered again by a pass with no news: {:?}", rig.calls());

    rerun.set(true);
    rig.fixture.frame(vec![key_press(Key::A, Modifiers::NONE)]);
    assert_eq!(count(&rig, "main hover"), 1, "a key press hovers the still pointer once, the rerun pass not again: {:?}", rig.calls());

    rig.log.borrow_mut().clear();
    rerun.set(true);
    rig.fixture.hold(Modifiers::SHIFT).frame(vec![Event::ModifiersChanged(Modifiers::SHIFT)]);
    assert_eq!(count(&rig, "main hover"), 1, "Shift going down hovers the still pointer once: {:?}", rig.calls());
    rig.fixture.hold(Modifiers::NONE).frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);

    rig.fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::moved(at + BY)]).idle(1);
    rig.log.borrow_mut().clear();
    rig.fixture.idle(1);
    assert_eq!(count(&rig, "main drag"), 0, "a still press is not dragged by a pass with no news: {:?}", rig.calls());
    rerun.set(true);
    rig.fixture.frame(vec![key_press(Key::B, Modifiers::NONE)]);
    assert_eq!(count(&rig, "main drag"), 1, "a key press drags the still press once, the rerun pass not again: {:?}", rig.calls());
    rig.fixture.frame(vec![pointer::release(at + BY)]);
}

/// Scrolling the view under a still held drag — by the wheel or by the app advancing its view (autoscroll) — delivers
/// one `drag` at the new document point, not again in a rerun pass or an idle pass; a tool that moves the view itself
/// gets no second `drag` when the next pass shows the view it set.
#[trial]
fn a_view_scroll_under_a_still_pointer_updates_a_held_drag_once() {
    #[derive(Default)]
    struct ViewDragProbe {
        doc_points: Vec<Point>,
        pans_own_view: bool,
    }

    impl CanvasTool for ViewDragProbe {
        fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
            ToolAction::Claimed
        }

        fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
            if let Some(space) = cx.space() {
                self.doc_points.push(space.view.to_doc(pointer.pos));
                if self.pans_own_view {
                    let mut next = space.target();
                    next.center.x += 25.0;
                    cx.pan_view(next, false);
                }
            }
        }

        fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

        fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

        fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

        fn command_form(&self) -> ToolPath {
            ToolPath::Command("the Select Area... command")
        }
    }

    let probe = Rc::new(RefCell::new(ViewDragProbe::default()));
    let view = Rc::new(Cell::new(None::<CanvasView>));
    let rerun = Rc::new(Cell::new(false));
    let (shown_probe, shown_view, shown_rerun) = (Rc::clone(&probe), Rc::clone(&view), Rc::clone(&rerun));
    let mut navigation = NavigationOptions::default();
    navigation.eased_wheel = false;
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let current = shown_view.get().unwrap_or_else(|| CanvasView::new(room, Point::new(600.0, 450.0), 4.0));
        let mut reply = None;
        let shown = Canvas::new("Document").document(DOCUMENT).navigation(navigation).view(current).show(ui, |ui, cx| {
            if let Some(pass) = tool_pass(&cx.env) {
                reply = Some(ToolHost::new().run(ui, &pass, &mut *shown_probe.borrow_mut()));
            }
        });
        let reply = reply.unwrap_or_default();
        shown_view.set(Some(reply.view.or(shown.output.view).unwrap_or(current)));
        if shown_rerun.replace(false) && frame::discardable(ui.ctx()) {
            frame::discard_pass(ui.ctx(), "a trial reruns the pass");
        }
    });
    fixture.settle();

    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    let held = at + Vec2::new(20.0, 12.0);
    fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]).frame(vec![pointer::moved(held)]);
    let start_doc = *probe.borrow().doc_points.last().expect("the initial drag ran");
    probe.borrow_mut().doc_points.clear();
    fixture.idle(1);
    assert!(probe.borrow().doc_points.is_empty(), "an idle pass with an unmoved view delivers no drag");

    rerun.set(true);
    fixture.frame(vec![
        pointer::moved(held),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(0.0, -80.0),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
            source: egui::MouseWheelSource::Wheel,
        },
    ]);
    let wheeled = probe.borrow().doc_points.clone();
    assert_eq!(wheeled.len(), 1, "a wheel scroll under a still pointer drags once, the rerun pass not again: {wheeled:?}");
    assert!(wheeled[0].y > start_doc.y, "scrolling down moves the document point under the still pointer down: {start_doc:?} -> {:?}", wheeled[0]);

    probe.borrow_mut().doc_points.clear();
    let mut scrolled = view.get().expect("the canvas ran");
    scrolled.center.y += 40.0;
    view.set(Some(scrolled));
    rerun.set(true);
    fixture.frame(Vec::new());
    let app_scrolled = probe.borrow().doc_points.clone();
    assert_eq!(app_scrolled.len(), 1, "an app-driven view scroll under a still pointer drags once: {app_scrolled:?}");
    assert!(
        app_scrolled[0].y > wheeled[0].y,
        "advancing the view center moves the dragged document point further: {:?} -> {:?}",
        wheeled[0],
        app_scrolled[0]
    );

    probe.borrow_mut().doc_points.clear();
    fixture.idle(1);
    assert!(probe.borrow().doc_points.is_empty(), "resting after the scroll delivers no more drags");
    fixture.frame(vec![pointer::release(held)]);

    // A tool that pans the view itself gets no extra drag when the next pass shows the view it asked for.
    probe.borrow_mut().pans_own_view = true;
    probe.borrow_mut().doc_points.clear();
    let before_pan = view.get().expect("the canvas ran").center;
    fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]).frame(vec![pointer::moved(held)]);
    assert_ne!(view.get().expect("the canvas ran").center, before_pan, "the tool panned the view");
    assert_eq!(probe.borrow().doc_points.len(), 1, "the pointer move dragged once");
    probe.borrow_mut().doc_points.clear();
    fixture.idle(2);
    assert!(probe.borrow().doc_points.is_empty(), "showing the tool's own panned view on resting passes delivers no extra drag");
    fixture.frame(vec![pointer::release(held)]);
}

/// A view-only tool (`HandTool`) does not receive a synthetic `drag` when the wheel scrolls the view under a still held
/// pointer, so the wheel's scroll is not overwritten from the Hand gesture's press snapshot.
#[trial]
fn a_wheel_scroll_during_a_still_hand_drag_keeps_the_scrolled_view() {
    let view = Rc::new(Cell::new(None::<CanvasView>));
    let shown_view = Rc::clone(&view);
    let mut navigation = NavigationOptions::default();
    navigation.eased_wheel = false;
    navigation.flick_panning = false;
    let mut hand = HandTool::new(navigation);
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let current = shown_view.get().unwrap_or_else(|| CanvasView::new(room, Point::new(600.0, 450.0), 4.0));
        let mut reply = None;
        let shown = Canvas::new("Document").document(DOCUMENT).navigation(navigation).view(current).show(ui, |ui, cx| {
            if let Some(pass) = tool_pass(&cx.env) {
                reply = Some(ToolHost::new().run(ui, &pass, &mut hand));
            }
        });
        let reply = reply.unwrap_or_default();
        shown_view.set(Some(reply.view.or(shown.output.view).unwrap_or(current)));
    });
    fixture.settle();

    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    let held = at + Vec2::new(24.0, 0.0);
    fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]).frame(vec![pointer::moved(held)]);
    let panned = view.get().expect("the canvas ran").center;

    fixture.frame(vec![
        pointer::moved(held),
        Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: Vec2::new(0.0, -80.0),
            phase: egui::TouchPhase::Move,
            modifiers: Modifiers::NONE,
            source: egui::MouseWheelSource::Wheel,
        },
    ]);
    let scrolled = view.get().expect("the canvas ran").center;
    assert!(scrolled.y > panned.y, "the wheel scrolls the view while the held Hand pointer is still: {panned:?} -> {scrolled:?}");
    fixture.idle(2);
    assert_eq!(view.get().expect("the canvas ran").center, scrolled, "resting passes keep the wheel-scrolled view");
    fixture.frame(vec![pointer::release(held)]);
}

/// When a released momentary Hand continues gliding while a content tool holds a still drag, each glide step updates
/// the held drag once with the glided view (clamped to the canvas's scroll bounds when the glide hits a limit), and
/// stopping the glide delivers no duplicate drag on resting passes.
#[trial]
fn a_gliding_momentary_hand_updates_a_held_drag_and_stops_without_a_duplicate_drag() {
    #[derive(Default)]
    struct GlideDragProbe {
        doc_points: Vec<Point>,
    }

    impl CanvasTool for GlideDragProbe {
        fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
            ToolAction::Claimed
        }

        fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
            if let Some(space) = cx.space() {
                self.doc_points.push(space.view.to_doc(pointer.pos));
            }
        }

        fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

        fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

        fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

        fn command_form(&self) -> ToolPath {
            ToolPath::Command("the Select Area... command")
        }
    }

    const DT: f64 = 1.0 / 60.0;
    for (start_x, hits_limit) in [(600.0, false), (150.0, true)] {
        let probe = Rc::new(RefCell::new(GlideDragProbe::default()));
        let view = Rc::new(Cell::new(None::<CanvasView>));
        let (shown_probe, shown_view) = (Rc::clone(&probe), Rc::clone(&view));
        let mut navigation = NavigationOptions::default();
        navigation.flick_panning = true;
        navigation.eased_wheel = false;
        navigation.overscroll = false;
        let mut momentary = Momentary::new(navigation);
        let mut fixture = Fixture::new(move |ui| {
            let room = ui.available_rect_before_wrap();
            let current = shown_view.get().unwrap_or_else(|| CanvasView::new(room, Point::new(start_x, 450.0), 4.0));
            let mut reply = None;
            let shown = Canvas::new("Document")
                .document(ViewTarget::new(DOCUMENT).scroll(ScrollBounds::Image))
                .navigation(navigation)
                .view(current)
                .show(ui, |ui, cx| {
                    if let Some(pass) = tool_pass(&cx.env) {
                        reply = Some(ToolHost::new().momentary(&mut momentary).run(ui, &pass, &mut *shown_probe.borrow_mut()));
                    }
                });
            let reply = reply.unwrap_or_default();
            shown_view.set(Some(reply.view.or(shown.output.view).unwrap_or(current)));
        });
        fixture.settle();

        let at = fixture.by_role(Role::CANVAS)[0].rect.center();
        fixture.frame(vec![pointer::moved(at), key_press(Key::Space, Modifiers::NONE)]);
        fixture.frame(vec![pointer::press(at)]);
        for step in 1..=8 {
            let pos = at + Vec2::new(20.0 * step as f32, 0.0);
            fixture.advance(DT).frame(vec![pointer::moved(pos)]);
        }
        let flick_end = at + Vec2::new(160.0, 0.0);
        fixture.advance(DT).frame(vec![pointer::release(flick_end), key_release(Key::Space, Modifiers::NONE)]);

        // Start a content-tool drag immediately while the released momentary Hand is still gliding.
        let held = at + Vec2::new(20.0, 12.0);
        fixture.advance(DT).frame(vec![pointer::moved(at), pointer::press(at)]);
        fixture.advance(DT).frame(vec![pointer::moved(held)]);
        let drag_start_center = view.get().expect("the canvas ran").center;
        probe.borrow_mut().doc_points.clear();

        if !hits_limit {
            // Advance on one pass with both an external view shift and the running glide.
            let mut shifted = view.get().expect("the canvas ran");
            shifted.center.y += 16.0;
            view.set(Some(shifted));
            fixture.advance(DT).frame(Vec::new());
            let returned = view.get().expect("the canvas ran");
            assert_eq!(probe.borrow().doc_points.len(), 1, "combined external scroll and glide step delivers one drag");
            let delivered = probe.borrow().doc_points[0];
            let expected = returned.to_doc(held);
            assert!((delivered - expected).hypot() < 1e-6, "delivered {delivered:?} matches returned view {expected:?}");
        }

        let mut moved_frames = usize::from(!hits_limit);
        for _ in 0..180 {
            let before = view.get().expect("the canvas ran").center;
            let count_before = probe.borrow().doc_points.len();
            fixture.advance(DT).frame(Vec::new());
            let after_view = view.get().expect("the canvas ran");
            let after = after_view.center;
            let count_after = probe.borrow().doc_points.len();
            if after != before {
                moved_frames += 1;
                assert_eq!(count_after, count_before + 1, "each glide step updates the still held drag once");
                let delivered = *probe.borrow().doc_points.last().expect("drag recorded");
                let expected = after_view.to_doc(held);
                assert!((delivered - expected).hypot() < 1e-6, "delivered {delivered:?} matches clamped returned view {expected:?}");
            } else {
                assert_eq!(count_after, count_before, "once the glide stops moving the view, resting passes deliver no duplicate drag");
            }
        }
        if !hits_limit {
            assert!(moved_frames >= 3, "the momentary Hand glide advanced across multiple still-drag passes ({moved_frames})");
            assert!(view.get().expect("the canvas ran").center.x < drag_start_center.x, "the flick glide panned the view further left");
        } else {
            assert!(moved_frames >= 1, "the boundary glide advanced into the scroll limit ({moved_frames})");
        }
        let settled_points = probe.borrow().doc_points.len();
        fixture.idle(3);
        assert_eq!(probe.borrow().doc_points.len(), settled_points, "idle passes after the glide finishes deliver no extra drag");
        fixture.frame(vec![pointer::release(held)]);
    }
}

/// A pointer move to the position of the last move does not hover the still pointer again, in any number of passes. A
/// move somewhere else hovers once, and so does a move back in after the pointer left the window.
#[trial]
fn a_move_to_the_same_position_does_not_re_hover_a_still_pointer() {
    let log = Log::default();
    let mut rig = Rig::with(Probe::new("main", &log), &log, None, Setup::default());
    let at = rig.centre();
    let count = |rig: &Rig| rig.calls().iter().filter(|logged| logged.as_str() == "main hover").count();

    rig.fixture.frame(vec![pointer::moved(at)]).idle(2);
    rig.log.borrow_mut().clear();
    for _ in 0..3 {
        rig.fixture.frame(vec![pointer::moved(at)]);
    }
    rig.fixture.frame(vec![pointer::moved(at), pointer::moved(at)]);
    assert_eq!(count(&rig), 0, "moves to the same position hover nothing: {:?}", rig.calls());

    rig.fixture.frame(vec![pointer::moved(at + BY)]);
    assert_eq!(count(&rig), 1, "a move somewhere else hovers once: {:?}", rig.calls());

    rig.log.borrow_mut().clear();
    rig.fixture.frame(vec![pointer::gone()]).frame(vec![pointer::moved(at + BY)]);
    assert_eq!(count(&rig), 1, "a move back in at the same position hovers once: {:?}", rig.calls());
}

/// What the drag session of `DropperTool` carries.
#[derive(Clone, Debug, PartialEq)]
struct Parcel(u32);

/// Takes every `Parcel` dropped on it.
struct TakesParcel;

impl DropTarget<Parcel> for TakesParcel {
    type Drop = u32;

    fn accept(&self, payload: &Parcel, _: Pos2, _: craft_behavior::DropOperation) -> Option<u32> {
        Some(payload.0)
    }

    fn mark(&self, _: &u32) -> DropMark {
        DropMark::region(TARGET)
    }
}

/// Where the drop target lies in the fixture's room: the room's top left corner.
const TARGET: Rect = Rect { min: Pos2::new(0.0, 0.0), max: Pos2::new(100.0, 50.0) };

/// A drop target for `Parcel`s that records what it took.
#[derive(Component)]
struct DropSlot<'a> {
    #[common]
    common: Common,
    taken: &'a RefCell<Vec<u32>>,
}

impl Component for DropSlot<'_> {
    const ROLE: Role = Role::GROUP;
    type Style = PlainStyle;
    type Output = Response;

    fn style(_: &StyleCx<'_>, _: DropSlotStyleKey) -> PlainStyle {
        PlainStyle::default()
    }

    fn measure(&mut self, _: &MeasureCx<'_, Self>) -> Vec2 {
        TARGET.size()
    }

    fn update(&mut self, cx: &mut Cx<'_, Self>) {
        if let Some(parcel) = cx.drop_target(&TakesParcel) {
            self.taken.borrow_mut().push(parcel);
        }
    }

    fn finish(self, cx: Cx<'_, Self>) -> Response {
        cx.response.clone()
    }
}

/// A tool that hands a `Parcel` to a drag session in every drag and notes whether a target would take it.
struct DropperTool {
    seen: Rc<RefCell<Vec<(&'static str, bool)>>>,
}

impl CanvasTool for DropperTool {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, cx: &mut ToolContext<'_>) {
        cx.start_drag(Parcel(7), DragPreview::None);
        self.seen.borrow_mut().push(("drag", cx.over_drop_target()));
    }

    fn release(&mut self, _: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.seen.borrow_mut().push(("release", cx.over_drop_target()));
    }

    fn cancel(&mut self, reason: CancelReason, cx: &mut ToolContext<'_>) {
        if reason == CancelReason::Removed {
            self.seen.borrow_mut().push(("removed", cx.over_drop_target()));
        }
    }

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Freehand("the probe only records")
    }
}

/// A tool's `start_drag` starts one session under the canvas, however many `drag` calls repeat it; a target takes the
/// drop, `over_drop_target` is true in `release` over the target and false off it, and the session ends with the
/// gesture.
#[trial]
fn a_tools_start_drag_session_reaches_a_target_and_the_tool_reads_over_drop_target_at_its_release() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let taken = Rc::new(RefCell::new(Vec::new()));
    let tool = Rc::new(RefCell::new(DropperTool { seen: Rc::clone(&seen) }));
    let (shown_tool, shown_taken) = (Rc::clone(&tool), Rc::clone(&taken));
    let canvas = Rc::new(Cell::new(Id::NULL));
    let shown_canvas = Rc::clone(&canvas);
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let shown = Canvas::new("Document").document(DOCUMENT).view(CanvasView::new(room, Point::new(600.0, 450.0), 1.0)).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                let _ = ToolHost::new().run(ui, &pass, &mut *shown_tool.borrow_mut());
            }
        });
        shown_canvas.set(shown.output.response.id);
        DropSlot { common: Common::new(), taken: &shown_taken }.id_salt("slot").show_at(ui, TARGET.translate(room.min.to_vec2()));
    });
    fixture.settle();
    let room = fixture.by_role(Role::CANVAS)[0].rect;
    let (at, slot) = (room.center(), TARGET.translate(room.min.to_vec2()).center());
    let ctx = fixture.ctx().clone();
    let before = drag::started(&ctx);

    fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]);
    for step in 1..=4 {
        fixture.frame(vec![pointer::moved(at.lerp(slot, step as f32 / 4.0))]);
    }
    fixture.idle(1);
    assert_eq!(drag::started(&ctx) - before, 1, "several drag calls start one session");
    assert_eq!(seen.borrow().first(), Some(&("drag", false)), "no target takes the drag before the session runs: {:?}", seen.borrow());
    fixture.frame(vec![pointer::release(slot)]).idle(1);
    assert_eq!(seen.borrow().last(), Some(&("release", true)), "the release over the target reads it: {:?}", seen.borrow());
    assert_eq!(taken.borrow().clone(), vec![7], "the target took the drop");
    assert!(!ToolHost::in_gesture(&ctx, canvas.get()) && drag::mark(&ctx).is_none(), "the session ends with the gesture");

    let away = at + BY;
    fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]).frame(vec![pointer::moved(away)]).idle(1);
    fixture.frame(vec![pointer::release(away)]).idle(1);
    assert_eq!(seen.borrow().last(), Some(&("release", false)), "a release off the target reads none: {:?}", seen.borrow());
    assert_eq!(taken.borrow().clone(), vec![7], "a release off the target drops nothing");
}

/// A canvas the app stops showing while its tool's drag session runs (another document shown in its place) ends the
/// tool's press with one `Removed` cancel when it shows again, and the session goes on: the button still holds it, so
/// the release over a target drops there.
#[trial]
fn a_session_started_by_a_tool_outlives_its_canvas_being_hidden_for_a_pass() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let taken = Rc::new(RefCell::new(Vec::new()));
    let tool = Rc::new(RefCell::new(DropperTool { seen: Rc::clone(&seen) }));
    let shown = Rc::new(Cell::new(true));
    let (shown_tool, shown_taken, shows) = (Rc::clone(&tool), Rc::clone(&taken), Rc::clone(&shown));
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        if shows.get() {
            Canvas::new("Document").document(DOCUMENT).view(CanvasView::new(room, Point::new(600.0, 450.0), 1.0)).show(ui, |ui, body| {
                if let Some(pass) = tool_pass(&body.env) {
                    let _ = ToolHost::new().run(ui, &pass, &mut *shown_tool.borrow_mut());
                }
            });
        }
        DropSlot { common: Common::new(), taken: &shown_taken }.id_salt("slot").show_at(ui, TARGET.translate(room.min.to_vec2()));
    });
    fixture.settle();
    let room = fixture.by_role(Role::CANVAS)[0].rect;
    let (at, slot) = (room.center(), TARGET.translate(room.min.to_vec2()).center());
    let ctx = fixture.ctx().clone();

    fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]);
    fixture.frame(vec![pointer::moved(at.lerp(slot, 0.5))]).idle(1);
    assert!(drag::active::<Parcel>(&ctx).is_some(), "the tool's drag starts a session");
    shown.set(false);
    fixture.frame(vec![pointer::moved(at.lerp(slot, 0.75))]).idle(1);
    shown.set(true);
    fixture.frame(vec![pointer::moved(slot)]).idle(1);
    assert_eq!(seen.borrow().iter().filter(|(call, _)| *call == "removed").count(), 1, "the press ends once: {:?}", seen.borrow());
    assert!(drag::active::<Parcel>(&ctx).is_some(), "the session runs on while the button holds it");
    fixture.frame(vec![pointer::release(slot)]).idle(1);
    assert_eq!(taken.borrow().clone(), vec![7], "the release over the target drops there");
    assert!(drag::active::<Parcel>(&ctx).is_none(), "the session ends at its release");
}

/// The session a hidden canvas left running ends when the app cancels the canvas's gesture before the release (a modal
/// opens, the tool changes): the release then drops nothing.
#[trial]
fn the_apps_cancel_ends_a_session_its_hidden_canvas_left_running() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let taken = Rc::new(RefCell::new(Vec::new()));
    let tool = Rc::new(RefCell::new(DropperTool { seen: Rc::clone(&seen) }));
    let shown = Rc::new(Cell::new(true));
    let canvas = Rc::new(Cell::new(Id::NULL));
    let (shown_tool, shown_taken, shows, canvas_id) = (Rc::clone(&tool), Rc::clone(&taken), Rc::clone(&shown), Rc::clone(&canvas));
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        if shows.get() {
            let output =
                Canvas::new("Document").document(DOCUMENT).view(CanvasView::new(room, Point::new(600.0, 450.0), 1.0)).show(ui, |ui, body| {
                    if let Some(pass) = tool_pass(&body.env) {
                        let _ = ToolHost::new().run(ui, &pass, &mut *shown_tool.borrow_mut());
                    }
                });
            canvas_id.set(output.output.response.id);
        }
        DropSlot { common: Common::new(), taken: &shown_taken }.id_salt("slot").show_at(ui, TARGET.translate(room.min.to_vec2()));
    });
    fixture.settle();
    let room = fixture.by_role(Role::CANVAS)[0].rect;
    let (at, slot) = (room.center(), TARGET.translate(room.min.to_vec2()).center());
    let ctx = fixture.ctx().clone();

    fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]);
    fixture.frame(vec![pointer::moved(at.lerp(slot, 0.5))]).idle(1);
    assert!(drag::active::<Parcel>(&ctx).is_some(), "the tool's drag starts a session");
    shown.set(false);
    fixture.frame(vec![pointer::moved(at.lerp(slot, 0.75))]).idle(1);
    shown.set(true);
    fixture.frame(vec![pointer::moved(slot)]).idle(1);
    assert!(drag::active::<Parcel>(&ctx).is_some(), "the session runs on after the canvas shows again");

    let _ = ToolHost::new().cancel(&ctx, canvas.get(), &mut *tool.borrow_mut(), CancelReason::Dismissed);
    assert!(drag::active::<Parcel>(&ctx).is_none(), "the app's cancel ends the session");
    fixture.frame(vec![pointer::release(slot)]).idle(1);
    assert!(taken.borrow().is_empty(), "the release after the cancel drops nothing: {:?}", taken.borrow());
}

/// A payload another source drags.
struct Foreign;

/// A tool whose drag asks for a session while another source's session runs gets none. Its canvas hidden for a pass and
/// the app's cancel after it leave that other session running.
#[trial]
fn the_apps_cancel_leaves_a_session_another_source_started_running() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let tool = Rc::new(RefCell::new(DropperTool { seen: Rc::clone(&seen) }));
    let shown = Rc::new(Cell::new(true));
    let foreign = Rc::new(Cell::new(false));
    let canvas = Rc::new(Cell::new(Id::NULL));
    let (shown_tool, shows, starts, canvas_id) = (Rc::clone(&tool), Rc::clone(&shown), Rc::clone(&foreign), Rc::clone(&canvas));
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        if shows.get() {
            let output =
                Canvas::new("Document").document(DOCUMENT).view(CanvasView::new(room, Point::new(600.0, 450.0), 1.0)).show(ui, |ui, body| {
                    if starts.replace(false) {
                        drag::start(ui.ctx(), Id::NULL.with("foreign source"), &body.env, Arc::new(Foreign), Vec::new(), DragPreview::None);
                    }
                    if let Some(pass) = tool_pass(&body.env) {
                        let _ = ToolHost::new().run(ui, &pass, &mut *shown_tool.borrow_mut());
                    }
                });
            canvas_id.set(output.output.response.id);
        }
    });
    fixture.settle();
    let room = fixture.by_role(Role::CANVAS)[0].rect;
    let at = room.center();
    let ctx = fixture.ctx().clone();

    fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]);
    foreign.set(true);
    fixture.frame(vec![pointer::moved(at + BY)]).idle(1);
    assert!(drag::active::<Foreign>(&ctx).is_some(), "the other source's session runs");
    assert!(drag::active::<Parcel>(&ctx).is_none(), "the tool's drag starts no session of its own");
    shown.set(false);
    fixture.frame(vec![pointer::moved(at + BY + BY)]).idle(1);
    shown.set(true);
    fixture.frame(vec![pointer::moved(at)]).idle(1);

    let _ = ToolHost::new().cancel(&ctx, canvas.get(), &mut *tool.borrow_mut(), CancelReason::Dismissed);
    assert!(drag::active::<Foreign>(&ctx).is_some(), "the app's cancel leaves the other source's session running");
}

/// A secondary press on the canvas while the primary button still holds the session a hidden canvas left running
/// keeps that session tied to the canvas: the app's cancel still ends it, and the primary release drops nothing.
#[trial]
fn a_secondary_press_leaves_the_apps_cancel_able_to_end_a_session_its_hidden_canvas_left_running() {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let taken = Rc::new(RefCell::new(Vec::new()));
    let tool = Rc::new(RefCell::new(DropperTool { seen: Rc::clone(&seen) }));
    let shown = Rc::new(Cell::new(true));
    let canvas = Rc::new(Cell::new(Id::NULL));
    let (shown_tool, shown_taken, shows, canvas_id) = (Rc::clone(&tool), Rc::clone(&taken), Rc::clone(&shown), Rc::clone(&canvas));
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        if shows.get() {
            let output =
                Canvas::new("Document").document(DOCUMENT).view(CanvasView::new(room, Point::new(600.0, 450.0), 1.0)).show(ui, |ui, body| {
                    if let Some(pass) = tool_pass(&body.env) {
                        let _ = ToolHost::new().run(ui, &pass, &mut *shown_tool.borrow_mut());
                    }
                });
            canvas_id.set(output.output.response.id);
        }
        DropSlot { common: Common::new(), taken: &shown_taken }.id_salt("slot").show_at(ui, TARGET.translate(room.min.to_vec2()));
    });
    fixture.settle();
    let room = fixture.by_role(Role::CANVAS)[0].rect;
    let (at, slot) = (room.center(), TARGET.translate(room.min.to_vec2()).center());
    let ctx = fixture.ctx().clone();

    fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]);
    fixture.frame(vec![pointer::moved(at.lerp(slot, 0.5))]).idle(1);
    assert!(drag::active::<Parcel>(&ctx).is_some(), "the tool's drag starts a session");
    shown.set(false);
    fixture.frame(vec![pointer::moved(at.lerp(slot, 0.75))]).idle(1);
    shown.set(true);
    fixture.frame(vec![pointer::moved(at)]).idle(1);
    fixture.frame(vec![pointer::secondary(at, true)]).idle(1);
    fixture.frame(vec![pointer::moved(slot)]).idle(1);
    assert!(drag::active::<Parcel>(&ctx).is_some(), "the session runs on while the primary button holds it");

    let _ = ToolHost::new().cancel(&ctx, canvas.get(), &mut *tool.borrow_mut(), CancelReason::Dismissed);
    assert!(drag::active::<Parcel>(&ctx).is_none(), "the app's cancel ends the session after the secondary press");
    fixture.frame(vec![pointer::release(slot)]).idle(1);
    assert!(taken.borrow().is_empty(), "the release after the cancel drops nothing: {:?}", taken.borrow());
}

/// A host disabled while the primary button still holds the session a hidden canvas left running ends that
/// session: the release over the drop target drops nothing.
#[trial]
fn disabling_the_host_ends_a_session_its_hidden_canvas_left_running() {
    disable_the_host_while_a_hidden_canvas_session_runs(false);
}

/// A secondary press the tool takes as a gesture of its own, before the host is disabled, leaves the disabled host
/// able to end the session.
#[trial]
fn disabling_the_host_after_a_secondary_gesture_ends_a_session_its_hidden_canvas_left_running() {
    disable_the_host_while_a_hidden_canvas_session_runs(true);
}

/// A [`DropperTool`] that takes a press of any button.
struct AnyButtonDropper(DropperTool);

impl CanvasTool for AnyButtonDropper {
    fn takes(&self, _: PointerButton, _: Mods) -> bool {
        true
    }

    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        self.0.seen.borrow_mut().push(("press", cx.over_drop_target()));
        self.0.press(pointer, cx)
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.0.drag(pointer, cx);
    }

    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.0.release(pointer, cx);
    }

    fn cancel(&mut self, reason: CancelReason, cx: &mut ToolContext<'_>) {
        self.0.cancel(reason, cx);
    }

    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        self.0.paint(draw, cx);
    }

    fn command_form(&self) -> ToolPath {
        self.0.command_form()
    }
}

fn disable_the_host_while_a_hidden_canvas_session_runs(secondary: bool) {
    let seen = Rc::new(RefCell::new(Vec::new()));
    let taken = Rc::new(RefCell::new(Vec::new()));
    let tool = Rc::new(RefCell::new(AnyButtonDropper(DropperTool { seen: Rc::clone(&seen) })));
    let shown = Rc::new(Cell::new(true));
    let enabled = Rc::new(Cell::new(true));
    let (shown_tool, shown_taken, shows, enables) = (Rc::clone(&tool), Rc::clone(&taken), Rc::clone(&shown), Rc::clone(&enabled));
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        if shows.get() {
            let _ = Canvas::new("Document").document(DOCUMENT).view(CanvasView::new(room, Point::new(600.0, 450.0), 1.0)).show(ui, |ui, body| {
                if let Some(pass) = tool_pass(&body.env) {
                    let _ = ToolHost::new().enabled(enables.get()).run(ui, &pass, &mut *shown_tool.borrow_mut());
                }
            });
        }
        DropSlot { common: Common::new(), taken: &shown_taken }.id_salt("slot").show_at(ui, TARGET.translate(room.min.to_vec2()));
    });
    fixture.settle();
    let room = fixture.by_role(Role::CANVAS)[0].rect;
    let (at, slot) = (room.center(), TARGET.translate(room.min.to_vec2()).center());
    let ctx = fixture.ctx().clone();

    fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]);
    fixture.frame(vec![pointer::moved(at.lerp(slot, 0.5))]).idle(1);
    assert!(drag::active::<Parcel>(&ctx).is_some(), "the tool's drag starts a session");
    shown.set(false);
    fixture.frame(vec![pointer::moved(at.lerp(slot, 0.75))]).idle(1);
    shown.set(true);
    fixture.frame(vec![pointer::moved(at)]).idle(1);
    assert!(drag::active::<Parcel>(&ctx).is_some(), "the session runs on while the primary button holds it");

    if secondary {
        fixture.frame(vec![pointer::secondary(at, true)]).idle(1);
        assert_eq!(seen.borrow().iter().filter(|(event, _)| *event == "press").count(), 2, "the tool takes the secondary press");
        assert!(drag::active::<Parcel>(&ctx).is_some(), "the session runs on through the secondary gesture");
    }
    enabled.set(false);
    fixture.frame(vec![pointer::moved(slot)]);
    assert!(drag::active::<Parcel>(&ctx).is_none(), "the first disabled pass ends the session");
    fixture.frame(vec![pointer::release(slot)]).idle(1);
    assert!(taken.borrow().is_empty(), "the release after the host was disabled drops nothing: {:?}", taken.borrow());
}

/// A tool that asks for a repaint in every drag, as a brush that previews its stroke does.
#[derive(Default)]
struct Painter {
    drags: usize,
}

impl CanvasTool for Painter {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.drags += 1;
        cx.request_repaint();
    }

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Freehand("the painter only asks for repaints")
    }
}

/// A panel beside the canvas, showing its name.
#[derive(MemoProps)]
struct SidePanel {
    name: &'static str,
}

fn side_panel(props: &mut SidePanel, ui: &mut egui::Ui) {
    Text::new(props.name).show(ui);
}

/// A stroke on the canvas, whose tool asks for a repaint in every drag, runs neither of the panels beside it (each a
/// memoized view), from its press to its release, and each of its move frames runs one pass.
#[trial]
fn a_stroke_runs_no_settled_panel_beside_the_canvas_and_one_pass_per_move() {
    let painter = Rc::new(RefCell::new(Painter::default()));
    let canvas = Rc::new(Cell::new(Id::NULL));
    let (shown_painter, shown_canvas) = (Rc::clone(&painter), Rc::clone(&canvas));
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let (side, document) = room.split_left_right_at_x(room.left() + 160.0);
        in_region(ui, side, |ui| {
            for name in ["Layers", "Navigator"] {
                MemoView::new(name, SidePanel { name }, side_panel).show(ui);
            }
        });
        in_region(ui, document, |ui| {
            let view = CanvasView::new(document, Point::new(600.0, 450.0), 1.0);
            let shown = Canvas::new("Document").document(DOCUMENT).view(view).show(ui, |ui, body| {
                if let Some(pass) = tool_pass(&body.env) {
                    let _ = ToolHost::new().run(ui, &pass, &mut *shown_painter.borrow_mut());
                }
            });
            shown_canvas.set(shown.output.response.id);
        });
    });
    fixture.settle();
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    let ctx = fixture.ctx().clone();
    ToolHost::inject(&ctx, canvas.get(), ToolInput::down(PointerButton::Primary, at));
    for step in 1..=6 {
        ToolHost::inject(&ctx, canvas.get(), ToolInput::moved(at + Vec2::new(8.0 * step as f32, 4.0 * step as f32)));
    }
    ToolHost::inject(&ctx, canvas.get(), ToolInput::up(at + Vec2::new(48.0, 24.0)));
    let host = WindowHost::of(&ctx);
    let mut frames = Vec::new();
    while !host.injected_idle() && frames.len() < 64 {
        fixture.frame(Vec::new());
        let runs = last_frame_memo_runs(fixture.ctx()).iter().filter(|(_, _, run)| *run == MemoRun::Ran).count();
        frames.push((fixture.passes(), runs));
    }
    assert!(painter.borrow().drags > 0, "the moves reach the tool, which asks for repaints");
    assert!(frames.iter().all(|(_, runs)| *runs == 0), "no panel runs during the stroke: {frames:?}");
    let moves = &frames[1..frames.len() - 1];
    assert!(moves.iter().all(|(passes, _)| *passes == 1), "each move frame runs one pass: {frames:?}");
}

/// A queued Space starts the momentary Hand as the real key does: the press it is held over pans the view, and the
/// press after its release runs the selected tool.
/// A canvas with the momentary set and `main` as the selected tool, zoomed in, so the document is larger than the
/// canvas and the Hand has room to pan: returns the fixture, the app's view and the canvas's id.
fn momentary_canvas(main: Probe) -> CanvasRig<Id> {
    momentary_canvas_with(main, |_, _| {})
}

/// `momentary_canvas` with `body` as the canvas's body.
fn momentary_canvas_with(main: Probe, body: impl FnMut(&mut egui::Ui, &mut craft_ui::contract::BodyCx<'_>) + 'static) -> CanvasRig<Id> {
    momentary_canvas_under(NavigationOptions::default(), Rc::default(), main, None, body)
}

/// `momentary_canvas_with` under the navigation choices `options`, its host told in each pass whether the pointer
/// `navigates`.
fn momentary_canvas_under(
    options: NavigationOptions,
    navigates: Rc<Cell<bool>>,
    main: Probe,
    editor: Option<craft_ui::primitives::EditorPurpose>,
    mut body: impl FnMut(&mut egui::Ui, &mut craft_ui::contract::BodyCx<'_>) + 'static,
) -> CanvasRig<Id> {
    let main = RefCell::new(main);
    let (view, canvas) = (Rc::new(Cell::new(None::<CanvasView>)), Rc::new(Cell::new(Id::NULL)));
    let (shown_view, shown_canvas) = (Rc::clone(&view), Rc::clone(&canvas));
    let mut set = Momentary::new(options);
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let current = shown_view.get().unwrap_or_else(|| CanvasView::new(room, Point::new(600.0, 450.0), 4.0));
        let mut reply = None;
        let mut component = Canvas::new("Document").document(DOCUMENT).view(current);
        if let Some(purpose) = editor {
            component = component.editor(purpose);
        }
        let shown = component.show(ui, |ui, cx| {
            body(ui, cx);
            if let Some(pass) = tool_pass(&cx.env) {
                reply = Some(ToolHost::new().momentary(&mut set).navigates(navigates.get()).run(ui, &pass, &mut *main.borrow_mut()));
            }
        });
        shown_canvas.set(shown.output.response.id);
        let reply = reply.unwrap_or_default();
        shown_view.set(Some(reply.view.or(shown.output.view).unwrap_or(current)));
    });
    fixture.settle();
    (fixture, view, canvas)
}

#[trial]
fn a_queued_space_leaves_a_focused_document_editors_tool_selected() {
    let log = Log::default();
    let (mut fixture, view, canvas) = momentary_canvas_under(
        NavigationOptions::default(),
        Rc::default(),
        Probe::new("main", &log),
        Some(craft_ui::primitives::EditorPurpose::Text),
        |_, _| {},
    );
    let document = fixture.by_role(Role::CANVAS)[0];
    fixture.click(&document).settle();
    assert!(craft_ui::runtime::focus::has(fixture.ctx(), canvas.get()), "the document editor has focus");
    log.borrow_mut().clear();
    let at = document.rect.center();
    let before = view.get().expect("the canvas ran").center;
    let space = craft_keymap::Key::Space;
    for input in [
        ToolInput::hold(space),
        ToolInput::down(PointerButton::Primary, at),
        ToolInput::moved(at + BY),
        ToolInput::up(at + BY),
        ToolInput::let_go(space),
    ] {
        ToolHost::inject(fixture.ctx(), canvas.get(), input);
    }
    fixture.run_injected();
    assert_eq!(view.get().expect("the canvas ran").center, before, "Space does not pan while the editor has focus");
    assert!(log.borrow().iter().any(|call| call == "main drag"), "the drag reaches the selected tool");
}

#[trial]
fn a_queued_space_held_over_a_press_pans_with_the_hand_and_the_press_after_its_release_runs_the_selected_tool() {
    let log = Log::default();
    let (mut fixture, view, canvas) = momentary_canvas(Probe::new("main", &log));
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    let before = view.get().expect("the canvas ran").center;
    let space = craft_keymap::Key::Space;
    for input in [
        ToolInput::hold(space),
        ToolInput::down(PointerButton::Primary, at),
        ToolInput::moved(at + BY),
        ToolInput::up(at + BY),
        ToolInput::let_go(space),
        ToolInput::down(PointerButton::Primary, at),
        ToolInput::up(at),
    ] {
        ToolHost::inject(fixture.ctx(), canvas.get(), input);
    }
    fixture.run_injected();
    assert_ne!(view.get().expect("the canvas ran").center, before, "the press under the queued Space pans with the Hand");
    let calls = log.borrow().clone();
    assert_eq!(calls.iter().filter(|call| *call == "main press").count(), 1, "only the press after the release is the selected tool's: {calls:?}");
    assert!(!calls.iter().any(|call| call == "main drag"), "the Hand's drag never reaches the selected tool: {calls:?}");
}

/// Palm rejection: a press the host says navigates (a finger once a pen has been seen) pans with the Hand to its
/// release, even once the host stops saying so mid-drag, and never reaches the selected tool; the next press that does
/// not navigate is the tool's.
#[trial]
fn a_press_the_host_says_navigates_pans_with_the_hand_to_its_release() {
    let log = Log::default();
    let navigates = Rc::new(Cell::new(true));
    let (mut fixture, view, _) =
        momentary_canvas_under(NavigationOptions::default(), Rc::clone(&navigates), Probe::new("main", &log), None, |_, _| {});
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    let before = view.get().expect("the canvas ran").center;
    fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]).frame(vec![pointer::moved(at + BY * 0.5)]);
    navigates.set(false);
    fixture.frame(vec![pointer::moved(at + BY)]).frame(vec![pointer::release(at + BY)]).settle();
    assert_ne!(view.get().expect("the canvas ran").center, before, "the navigating press pans the view");
    let calls = log.borrow().clone();
    let pressed = |call: &String| ["main press", "main drag", "main release"].contains(&call.as_str());
    assert!(!calls.iter().any(pressed), "the navigating press never reaches the selected tool: {calls:?}");
    fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::release(at)]).settle();
    let calls = log.borrow().clone();
    assert_eq!(calls.iter().filter(|call| *call == "main press").count(), 1, "the next press is the selected tool's: {calls:?}");
}

/// The zoom rectangle of a momentary Zoom that Cmd+Space started keeps being sized by the drag once Cmd is let go, and
/// moves with Space once Space is let go and pressed again, as a marquee does: the release zooms to the moved
/// rectangle. Space held since the press sizes it until let go.
#[trial]
fn space_pressed_again_moves_a_cmd_space_zoom_rectangle() {
    let log = Log::default();
    let mut options = NavigationOptions::default();
    options.scrubby_zoom = false;
    options.animated_zoom = false;
    let (mut fixture, view, _) = momentary_canvas_under(options, Rc::default(), Probe::new("main", &log), None, |_, _| {});
    let room = fixture.by_role(Role::CANVAS)[0].rect;
    let at = room.center() - Vec2::new(180.0, 90.0);
    let before = view.get().expect("the canvas ran").zoom;
    let (none, by) = (Modifiers::NONE, |x: f32| at + Vec2::new(x, x / 2.0));
    fixture.hold(Modifiers::COMMAND).frame(vec![pointer::moved(at), key_press(Key::Space, Modifiers::COMMAND)]);
    fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::moved(by(100.0))]);
    fixture.hold(none).frame(vec![pointer::moved(by(200.0))]);
    fixture.frame(vec![key_release(Key::Space, none)]);
    fixture.frame(vec![key_press(Key::Space, none), pointer::moved(by(240.0))]).frame(vec![pointer::moved(by(280.0))]);
    fixture.frame(vec![key_release(Key::Space, none), pointer::moved(by(360.0))]).frame(vec![pointer::release(by(360.0))]).settle();
    let zoomed = view.get().expect("the canvas ran").zoom / before;
    // Moved by Space, the rectangle spans 280 x 140 points; never moved, it would span 360 x 180.
    let fit = |w: f32, h: f32| f64::from((room.width() / w).min(room.height() / h));
    assert!((zoomed - fit(280.0, 140.0)).abs() < (zoomed - fit(360.0, 180.0)).abs(), "zoomed by {zoomed}: to the moved rectangle");
}

/// The momentary Zoom's direction comes from the keys that chose it: a click with Alt and Space held zooms out, and the
/// Alt that turned the Hand into Zoom Out does not flip it back to Zoom In.
#[trial]
fn a_click_under_alt_space_zooms_out() {
    let log = Log::default();
    let (mut fixture, view, canvas) = momentary_canvas(Probe::new("main", &log));
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    let before = view.get().expect("the canvas ran").zoom;
    let space = craft_keymap::Key::Space;
    for input in [
        ToolInput::hold(space),
        ToolInput::down(PointerButton::Primary, at).mods(Mods::ALT),
        ToolInput::up(at).mods(Mods::ALT),
        ToolInput::let_go(space),
    ] {
        ToolHost::inject(fixture.ctx(), canvas.get(), input);
    }
    fixture.run_injected();
    let after = view.get().expect("the canvas ran").zoom;
    assert!(after < before, "Alt+Space and a click zoom out: {before} -> {after}");
    assert!(log.borrow().is_empty(), "the selected tool sees nothing: {:?}", log.borrow());
}

/// A held Space pans over a session member on the canvas's body: a drag on a crop corner pans the view with the Hand
/// and leaves the crop as it was; without Space the same drag moves the corner and leaves the view.
#[trial]
fn a_held_space_pans_over_a_canvas_control_and_leaves_it_unchanged() {
    // Around the document's centre, which the zoomed-in view shows.
    let start = craft_behavior::geometry::CropBox::upright(craft_behavior::kurbo::Rect::new(580.0, 430.0, 620.0, 470.0));
    let crop = Rc::new(RefCell::new(start));
    let shown = Rc::clone(&crop);
    let log = Log::default();
    let (mut fixture, view, canvas) = momentary_canvas_with(Probe::new("main", &log), move |ui, body| {
        let _ = CropOverlay::new("Crop", Bind::bound(&mut *shown.borrow_mut())).show_at(ui, body.rect);
    });
    let corner = fixture.by_label("Crop corner, top left").expect("the crop shows its corners").rect.center();
    let before = view.get().expect("the canvas ran").center;
    let space = craft_keymap::Key::Space;
    for input in [
        ToolInput::hold(space),
        ToolInput::down(PointerButton::Primary, corner),
        ToolInput::moved(corner + BY),
        ToolInput::up(corner + BY),
        ToolInput::let_go(space),
    ] {
        ToolHost::inject(fixture.ctx(), canvas.get(), input);
    }
    fixture.run_injected();
    let panned = view.get().expect("the canvas ran").center;
    assert_ne!(panned, before, "the press under the held Space pans with the Hand");
    assert_eq!(*crop.borrow(), start, "the crop stays as it was under the Hand's drag");
    let calls = log.borrow().clone();
    assert!(!calls.iter().any(|call| call == "main press" || call == "main drag"), "the Hand's drag never reaches the selected tool: {calls:?}");

    let corner = fixture.by_label("Crop corner, top left").expect("the crop shows its corners").rect.center();
    for input in [ToolInput::down(PointerButton::Primary, corner), ToolInput::moved(corner + BY), ToolInput::up(corner + BY)] {
        ToolHost::inject(fixture.ctx(), canvas.get(), input);
    }
    fixture.run_injected();
    assert_ne!(*crop.borrow(), start, "without Space the drag moves the corner");
    assert_eq!(view.get().expect("the canvas ran").center, panned, "the corner's drag leaves the view");
}

/// A queued Space starts the Hand only where the real key would fire it: with the app's gate refusing the Hand, the
/// press it is held over runs the selected tool.
#[trial]
fn a_queued_space_whose_hand_the_gate_refuses_leaves_the_press_to_the_selected_tool() {
    let log = Log::default();
    let (mut fixture, view, canvas) = momentary_canvas(Probe::new("main", &log));
    fixture.gate(CommandGate::new((), |_: &(), command| !matches!(MomentaryCommands::from_ref(command), Some(MomentaryCommands::Hand)))).settle();
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    let before = view.get().expect("the canvas ran").center;
    let space = craft_keymap::Key::Space;
    for input in [
        ToolInput::hold(space),
        ToolInput::down(PointerButton::Primary, at),
        ToolInput::moved(at + BY),
        ToolInput::up(at + BY),
        ToolInput::let_go(space),
    ] {
        ToolHost::inject(fixture.ctx(), canvas.get(), input);
    }
    fixture.run_injected();
    assert_eq!(view.get().expect("the canvas ran").center, before, "the refused Hand pans nothing");
    let calls = log.borrow().clone();
    assert!(calls.iter().any(|call| call == "main drag"), "the press under the queued Space is the selected tool's: {calls:?}");
}

/// Under `MomentaryKeys::PassedOn` Space with the key focus in a canvas is the momentary Hand only where the canvas's
/// host runs the momentary set: at a canvas whose host runs none (a monitor's picture), the key reaches the app's own
/// binding of Space, also on a press that comes once the canvas's region has settled and its host no longer runs. By
/// default the canvas keeps Space either way.
#[trial]
fn space_in_a_canvas_without_the_momentary_set_reaches_the_window_binding() {
    const PLAY: &str = "spaceTrial.play";
    let space_runs_the_app_command = |momentary: bool, keys: MomentaryKeys| {
        let log = Log::default();
        let mut main = Probe::new("main", &log);
        let mut set = Momentary::new(NavigationOptions::default());
        let canvas = Rc::new(Cell::new(Id::NULL));
        let shown_canvas = Rc::clone(&canvas);
        let mut fixture = Fixture::new(move |ui| {
            let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(600.0, 450.0), 1.0);
            let shown = Canvas::new("Document").document(DOCUMENT).view(view).show(ui, |ui, cx| {
                if let Some(pass) = tool_pass(&cx.env) {
                    let host = if momentary { ToolHost::new().momentary(&mut set) } else { ToolHost::new() };
                    let _ = host.run(ui, &pass, &mut main);
                }
            });
            shown_canvas.set(shown.output.response.id);
        });
        let space = Binding::parse("Space").expect("the trial's chord parses");
        let catalog =
            AppCatalog::new(vec![CommandDef::new(PLAY, "Play", Scope::app()).with_default(space)], 1).expect("the trial's catalog is taken");
        fixture.root_value(keys).commands(CommandInput::new().catalog(catalog)).settle();
        fixture.key(Key::Tab, Modifiers::NONE).settle().idle(4);
        assert_eq!(fixture.focused(), Some(canvas.get()), "Tab focuses the canvas");
        frame::take_output(fixture.ctx());
        fixture.frame(vec![key_press(Key::Space, Modifiers::NONE)]).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
        frame::take_output(fixture.ctx()).fired.iter().any(|fired| fired.command.id.as_str() == PLAY)
    };
    assert!(!space_runs_the_app_command(true, MomentaryKeys::PassedOn), "with the momentary set Space is the canvas's Hand");
    assert!(space_runs_the_app_command(false, MomentaryKeys::PassedOn), "without the momentary set Space reaches the app's binding");
    assert!(!space_runs_the_app_command(true, MomentaryKeys::Taken), "by default, with the momentary set Space is the canvas's Hand");
    assert!(!space_runs_the_app_command(false, MomentaryKeys::Taken), "by default the canvas keeps Space without the momentary set too");
}

/// An app can pass Space through an individual `Canvas` (`Canvas::momentary_keys`) or subtree (`with_env`) that
/// runs no momentary tools — including a canvas with no `ToolHost` — while leaving other canvases at `Taken`.
#[trial]
fn momentary_keys_can_be_passed_on_per_canvas_or_subtree() {
    const PLAY: &str = "spacePerCanvasTrial.play";

    enum Target {
        PerCanvas(Option<MomentaryKeys>),
        Subtree(bool),
    }

    let space_reaches_app = |target: Target, with_host: bool, hover_while_elsewhere_focused: bool| {
        let log = Log::default();
        let main = Rc::new(RefCell::new(Probe::new("main", &log)));
        let canvas = Rc::new(Cell::new(Id::NULL));
        let shown_canvas = Rc::clone(&canvas);
        let mut fixture = Fixture::new(move |ui| {
            let _ = Button::new("Elsewhere").show(ui);
            let show_canvas = |ui: &mut egui::Ui, per_canvas: Option<MomentaryKeys>| {
                let mut builder = Canvas::new("Document").document(DOCUMENT);
                if let Some(keys) = per_canvas {
                    builder = builder.momentary_keys(keys);
                }
                let shown = builder.show(ui, |ui, cx| {
                    if with_host && let Some(pass) = tool_pass(&cx.env) {
                        let _ = ToolHost::new().run(ui, &pass, &mut *main.borrow_mut());
                    }
                });
                shown_canvas.set(shown.output.response.id);
            };
            match target {
                Target::PerCanvas(keys) => show_canvas(ui, keys),
                Target::Subtree(passed_on) => {
                    if passed_on {
                        with_env(
                            ui,
                            |o| {
                                o.values.set(MomentaryKeys::PassedOn);
                            },
                            |ui| show_canvas(ui, None),
                        );
                    } else {
                        show_canvas(ui, None);
                    }
                }
            }
        });
        let space = Binding::parse("Space").expect("the trial's chord parses");
        let catalog =
            AppCatalog::new(vec![CommandDef::new(PLAY, "Play", Scope::app()).with_default(space)], 1).expect("the trial's catalog is taken");
        fixture.commands(CommandInput::new().catalog(catalog)).settle();
        if hover_while_elsewhere_focused {
            fixture.key(Key::Tab, Modifiers::NONE).settle();
            assert_ne!(fixture.focused(), Some(canvas.get()), "first Tab focuses the button");
            let rect = fixture.by_role(Role::CANVAS)[0].rect;
            fixture.frame(vec![pointer::moved(rect.center())]).settle();
        } else {
            fixture.key(Key::Tab, Modifiers::NONE).key(Key::Tab, Modifiers::NONE).settle().idle(4);
            assert_eq!(fixture.focused(), Some(canvas.get()), "second Tab focuses the canvas");
        }
        frame::take_output(fixture.ctx());
        fixture.frame(vec![key_press(Key::Space, Modifiers::NONE)]).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
        frame::take_output(fixture.ctx()).fired.iter().any(|fired| fired.command.id.as_str() == PLAY)
    };

    assert!(!space_reaches_app(Target::PerCanvas(None), true, false), "default keeps Space with a non-momentary host");
    assert!(
        space_reaches_app(Target::PerCanvas(Some(MomentaryKeys::PassedOn)), true, false),
        "Canvas::momentary_keys(PassedOn) passes Space through a non-momentary host"
    );
    assert!(!space_reaches_app(Target::PerCanvas(None), false, false), "default keeps Space with no ToolHost");
    assert!(
        space_reaches_app(Target::PerCanvas(Some(MomentaryKeys::PassedOn)), false, false),
        "Canvas::momentary_keys(PassedOn) passes Space through a canvas without a ToolHost"
    );
    assert!(
        space_reaches_app(Target::PerCanvas(Some(MomentaryKeys::PassedOn)), false, true),
        "Canvas::momentary_keys(PassedOn) passes Space when hovered over a canvas without a ToolHost"
    );
    assert!(!space_reaches_app(Target::Subtree(false), true, false), "sibling outside with_env keeps Space");
    assert!(space_reaches_app(Target::Subtree(true), true, false), "with_env(PassedOn) passes Space through a non-momentary host");
    assert!(!space_reaches_app(Target::Subtree(false), false, false), "sibling without ToolHost outside with_env keeps Space");
    assert!(space_reaches_app(Target::Subtree(true), false, false), "with_env(PassedOn) passes Space through a canvas without a ToolHost");
}

/// `Canvas::momentary_keys` is the canvas's own: a canvas nested in the body of a canvas that passes Space on still
/// keeps Space, as `Taken` is its default.
#[trial]
fn momentary_keys_of_a_canvas_do_not_reach_a_canvas_nested_in_its_body() {
    const PLAY: &str = "spaceNestedTrial.play";
    let inner = Rc::new(Cell::new(Id::NULL));
    let shown_inner = Rc::clone(&inner);
    let mut fixture = Fixture::new(move |ui| {
        let _ = Canvas::new("Outer").document(DOCUMENT).momentary_keys(MomentaryKeys::PassedOn).show(ui, |ui, _| {
            let nested = Canvas::new("Inner").document(DOCUMENT).show(ui, |_, _| {});
            shown_inner.set(nested.output.response.id);
        });
    });
    let space = Binding::parse("Space").expect("the trial's chord parses");
    let catalog = AppCatalog::new(vec![CommandDef::new(PLAY, "Play", Scope::app()).with_default(space)], 1).expect("the trial's catalog is taken");
    fixture.commands(CommandInput::new().catalog(catalog)).settle();
    for _ in 0..4 {
        if fixture.focused() == Some(inner.get()) {
            break;
        }
        fixture.key(Key::Tab, Modifiers::NONE).settle().idle(4);
    }
    assert_eq!(fixture.focused(), Some(inner.get()), "Tab reaches the nested canvas");
    frame::take_output(fixture.ctx());
    fixture.frame(vec![key_press(Key::Space, Modifiers::NONE)]).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    let reached = frame::take_output(fixture.ctx()).fired.iter().any(|fired| fired.command.id.as_str() == PLAY);
    assert!(!reached, "the nested canvas keeps Space");
}

/// A canvas under a dialog that keeps the canvas: returns the fixture, the app's view and the canvas's rect.
fn kept_canvas<T: CanvasTool + 'static>(tool: Rc<RefCell<T>>) -> CanvasRig<Rect> {
    let view = Rc::new(Cell::new(None::<CanvasView>));
    let rect = Rc::new(Cell::new(Rect::NOTHING));
    let (shown_view, shown_rect) = (Rc::clone(&view), Rc::clone(&rect));
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let current = shown_view.get().unwrap_or_else(|| CanvasView::new(room, Point::new(600.0, 450.0), 1.0));
        let mut reply = None;
        let shown = Canvas::new("Document").document(DOCUMENT).view(current).show_at(ui, room, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                reply = Some(ToolHost::new().run(ui, &pass, &mut *tool.borrow_mut()));
            }
        });
        shown_rect.set(room);
        let id = shown.output.response.id;
        let mut open = true;
        Dialog::new("Keeps the canvas").opened(Bind::bound(&mut open)).show(ui, |ui, cx| {
            cx.keep_view_open(id);
            Text::new("Pick").show(ui);
        });
        let reply = reply.unwrap_or_default();
        shown_view.set(Some(reply.view.or(shown.output.view).unwrap_or(current)));
    });
    fixture.settle();
    (fixture, view, rect)
}

#[trial]
fn a_view_only_tool_drags_under_a_modal_that_keeps_the_canvas() {
    let hand = Rc::new(RefCell::new(HandTool::new(NavigationOptions::default())));
    let (mut fixture, view, rect) = kept_canvas(hand);
    let at = rect.get().center();
    let before = view.get().expect("the canvas ran").center;
    fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::moved(at + BY)]).frame(vec![pointer::moved(at + BY * 2.0)]);
    fixture.frame(vec![pointer::release(at + BY * 2.0)]);
    assert_ne!(view.get().expect("the canvas ran").center, before, "a Hand drag pans under the modal");

    let tool = Rc::new(RefCell::new(Recorder::default()));
    let (mut fixture, _, rect) = kept_canvas(Rc::clone(&tool));
    let at = rect.get().center();
    fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::moved(at + BY)]).frame(vec![pointer::release(at + BY)]);
    assert_eq!(tool.borrow().count(Call::Press), 0, "a drawing tool's press stays blocked: {:?}", tool.borrow().calls);
}

/// Space over the canvas a dialog keeps open is the canvas's while a field in the dialog has focus (production pans
/// under a dialog whatever has focus): its momentary Hand pans the press held over it, and the selected tool sees none.
#[trial]
fn space_over_a_kept_canvas_pans_while_a_field_in_the_dialog_has_focus() {
    let log = Log::default();
    let main = RefCell::new(Probe::new("main", &log));
    let (view, rect) = (Rc::new(Cell::new(None::<CanvasView>)), Rc::new(Cell::new(Rect::NOTHING)));
    let (shown_view, shown_rect) = (Rc::clone(&view), Rc::clone(&rect));
    let mut set = Momentary::new(NavigationOptions::default());
    let mut amount = Some(5.0);
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let current = shown_view.get().unwrap_or_else(|| CanvasView::new(room, Point::new(600.0, 450.0), 4.0));
        let mut reply = None;
        let shown = Canvas::new("Document").document(DOCUMENT).view(current).show_at(ui, room, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                reply = Some(ToolHost::new().momentary(&mut set).run(ui, &pass, &mut *main.borrow_mut()));
            }
        });
        shown_rect.set(room);
        let id = shown.output.response.id;
        let mut open = true;
        Dialog::new("Keeps the canvas").opened(Bind::bound(&mut open)).show(ui, |ui, cx| {
            cx.keep_view_open(id);
            NumberField::new("Amount", Bind::bound(&mut amount)).show(ui);
        });
        let reply = reply.unwrap_or_default();
        shown_view.set(Some(reply.view.or(shown.output.view).unwrap_or(current)));
    });
    fixture.settle();
    assert!(fixture.focused().is_some(), "the dialog's field has focus");
    // Near the canvas's corner, clear of the centred dialog.
    let at = rect.get().min + Vec2::splat(40.0);
    let before = view.get().expect("the canvas ran").center;
    fixture.frame(vec![pointer::moved(at)]).frame(vec![key_press(Key::Space, Modifiers::NONE)]);
    fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::moved(at + BY)]).frame(vec![pointer::moved(at + BY * 2.0)]);
    fixture.frame(vec![pointer::release(at + BY * 2.0)]);
    assert_ne!(view.get().expect("the canvas ran").center, before, "Space's Hand pans under the dialog");
    assert!(!log.borrow().iter().any(|call| call == "main press"), "the selected tool sees no press: {:?}", log.borrow());
}

/// The fixture, the app's view and the momentary set of [`hideable_momentary_canvas`].
type HideableRig = (Fixture, Rc<Cell<Option<CanvasView>>>, Rc<RefCell<Momentary>>);

/// A canvas with the momentary set kept outside it, shown only while `shown` is set, so a frame can pass without it:
/// returns the fixture, the app's view and the set.
fn hideable_momentary_canvas(main: Probe, shown: Rc<Cell<bool>>) -> HideableRig {
    hideable_momentary_canvas_with(main, shown, NavigationOptions::default(), |_, _| {})
}

/// [`hideable_momentary_canvas`] with the momentary set's navigation `options`.
/// `beside` shows what stands above the canvas, or in its place: it is told whether the canvas shows.
fn hideable_momentary_canvas_with(main: Probe, shown: Rc<Cell<bool>>, options: NavigationOptions, beside: fn(&mut egui::Ui, bool)) -> HideableRig {
    let main = RefCell::new(main);
    let view = Rc::new(Cell::new(None::<CanvasView>));
    let set = Rc::new(RefCell::new(Momentary::new(options)));
    let (shown_view, shown_set) = (Rc::clone(&view), Rc::clone(&set));
    let mut fixture = Fixture::new(move |ui| {
        beside(ui, shown.get());
        if !shown.get() {
            return;
        }
        let room = ui.available_rect_before_wrap();
        let current = shown_view.get().unwrap_or_else(|| CanvasView::new(room, Point::new(600.0, 450.0), 4.0));
        let mut reply = None;
        let output = Canvas::new("Document").document(DOCUMENT).view(current).show(ui, |ui, cx| {
            if let Some(pass) = tool_pass(&cx.env) {
                reply = Some(ToolHost::new().momentary(&mut shown_set.borrow_mut()).run(ui, &pass, &mut *main.borrow_mut()));
            }
        });
        let reply = reply.unwrap_or_default();
        shown_view.set(Some(reply.view.or(output.output.view).unwrap_or(current)));
    });
    fixture.settle();
    (fixture, view, set)
}

/// Space let go while the canvas does not run (a dialog or another tab in front) never reaches its momentary set, yet
/// the Hand ends with the key: the next press is the selected tool's and pans nothing.
#[trial]
fn space_let_go_while_the_canvas_is_away_ends_the_momentary_hand() {
    let log = Log::default();
    let shown = Rc::new(Cell::new(true));
    let (mut fixture, view, set) = hideable_momentary_canvas(Probe::new("main", &log), Rc::clone(&shown));
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    fixture.frame(vec![pointer::moved(at)]).frame(vec![key_press(Key::Space, Modifiers::NONE)]).settle();
    assert_eq!(set.borrow().held(), Some(MomentaryCommands::Hand), "Space holds the Hand");
    shown.set(false);
    fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    shown.set(true);
    fixture.frame(vec![pointer::moved(at)]).settle();
    assert_eq!(set.borrow().held(), None, "the Hand ends once its key is up");
    let before = view.get().expect("the canvas ran").center;
    fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::moved(at + BY)]).frame(vec![pointer::release(at + BY)]).settle();
    assert_eq!(view.get().expect("the canvas ran").center, before, "the press after the key is up pans nothing");
    assert!(log.borrow().iter().any(|call| call == "main press"), "the selected tool takes the press: {:?}", log.borrow());
}

/// Space still down keeps the Hand however many passes run without a press or a release of it.
#[trial]
fn space_held_keeps_the_momentary_hand_across_quiet_passes() {
    let log = Log::default();
    let shown = Rc::new(Cell::new(true));
    let (mut fixture, view, set) = hideable_momentary_canvas(Probe::new("main", &log), shown);
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    fixture.frame(vec![pointer::moved(at)]).frame(vec![key_press(Key::Space, Modifiers::NONE)]).settle();
    fixture.frame(vec![pointer::moved(at + BY * 0.25)]).frame(vec![pointer::moved(at)]).settle();
    assert_eq!(set.borrow().held(), Some(MomentaryCommands::Hand), "Space still down keeps the Hand");
    let before = view.get().expect("the canvas ran").center;
    fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::moved(at + BY)]).frame(vec![pointer::release(at + BY)]).settle();
    assert_ne!(view.get().expect("the canvas ran").center, before, "the press with Space down pans");
    assert!(!log.borrow().iter().any(|call| call == "main press"), "the selected tool sees no press: {:?}", log.borrow());
}

/// Holds Space over a momentary canvas, pans with a drag during which the key auto-repeats, and lets Space go after the
/// drag ends (`up_after_drag`) or during it. The host claims plain Space while its gesture runs, so the repeat is a
/// claimed press; the release still belongs to the first press and ends the Hand, and the next drag is the selected
/// tool's. Flick Panning is off, so the pan stops at its release and a later view change is the next drag's.
fn space_repeat_mid_pan_then_release(up_after_drag: bool) {
    let log = Log::default();
    let shown = Rc::new(Cell::new(true));
    let mut options = NavigationOptions::default();
    options.flick_panning = false;
    let (mut fixture, view, set) = hideable_momentary_canvas_with(Probe::new("main", &log), shown, options, |_, _| {});
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    let repeat = || craft_ui::testing::input::key_repeat(Key::Space, Modifiers::NONE);
    fixture.frame(vec![pointer::moved(at)]).frame(vec![key_press(Key::Space, Modifiers::NONE)]).settle();
    assert_eq!(set.borrow().held(), Some(MomentaryCommands::Hand), "Space holds the Hand");
    fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::moved(at + BY * 0.5)]).settle();
    fixture.frame(vec![repeat(), craft_ui::testing::input::text(" ")]).frame(vec![pointer::moved(at + BY)]).settle();
    if up_after_drag {
        fixture.frame(vec![pointer::release(at + BY)]).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    } else {
        fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).frame(vec![pointer::release(at + BY)]).settle();
    }
    fixture.frame(vec![pointer::moved(at)]).settle();
    assert_eq!(set.borrow().held(), None, "the Hand ends with the key");
    let before = view.get().expect("the canvas ran").center;
    fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::moved(at + BY)]).frame(vec![pointer::release(at + BY)]).settle();
    assert_eq!(view.get().expect("the canvas ran").center, before, "the press after the key is up pans nothing");
    assert!(log.borrow().iter().any(|call| call == "main press"), "the selected tool takes the press: {:?}", log.borrow());
}

/// A Space repeat during a pan, with the key let go after the drag ends, still ends the momentary Hand.
#[trial]
fn space_repeat_mid_pan_then_release_after_the_drag_ends_the_momentary_hand() {
    space_repeat_mid_pan_then_release(true);
}

/// A Space repeat during a pan, with the key let go before the drag ends, still ends the momentary Hand.
#[trial]
fn space_repeat_mid_pan_then_release_during_the_drag_ends_the_momentary_hand() {
    space_repeat_mid_pan_then_release(false);
}

/// Space held while the canvas is hidden keeps the Hand when the canvas returns.
#[trial]
fn space_held_while_the_canvas_is_away_keeps_the_momentary_hand() {
    let log = Log::default();
    let shown = Rc::new(Cell::new(true));
    let (mut fixture, view, set) = hideable_momentary_canvas(Probe::new("main", &log), Rc::clone(&shown));
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    fixture.frame(vec![pointer::moved(at)]).frame(vec![key_press(Key::Space, Modifiers::NONE)]).settle();
    assert_eq!(set.borrow().held(), Some(MomentaryCommands::Hand), "Space holds the Hand");
    shown.set(false);
    fixture.frame(vec![]).frame(vec![]).settle();
    shown.set(true);
    fixture.frame(vec![pointer::moved(at)]).settle();
    assert_eq!(set.borrow().held(), Some(MomentaryCommands::Hand), "Space still down keeps the Hand after the canvas returns");
    let before = view.get().expect("the canvas ran").center;
    fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::moved(at + BY)]).frame(vec![pointer::release(at + BY)]).settle();
    assert_ne!(view.get().expect("the canvas ran").center, before, "the press with Space down pans");
    assert!(!log.borrow().iter().any(|call| call == "main press"), "the selected tool sees no press: {:?}", log.borrow());
}

/// The app's keymap with `hand` for the Hand and `rotate` for Rotate View, in place of their default keys.
fn momentary_keys(hand: &str, rotate: &str, revision: u64) -> CommandInput {
    let parse = |binding: &str| vec![Binding::parse(binding).expect("the trial's binding parses")];
    let catalog = AppCatalog::new(Vec::new(), revision)
        .expect("the catalog is valid")
        .replace_defaults(MomentaryCommands::Hand.id(), parse(hand))
        .replace_defaults(MomentaryCommands::RotateView.id(), parse(rotate));
    CommandInput::new().catalog(catalog)
}

/// Space let go and pressed again while the canvas is hidden is another press: the Hand it held before does not come back
/// with the canvas, also where Space runs another command by then.
#[trial]
fn space_pressed_again_while_the_canvas_is_away_does_not_revive_the_hand() {
    for rebound in [false, true] {
        let log = Log::default();
        let shown = Rc::new(Cell::new(true));
        let (mut fixture, _, set) = hideable_momentary_canvas(Probe::new("main", &log), Rc::clone(&shown));
        let at = fixture.by_role(Role::CANVAS)[0].rect.center();
        fixture.frame(vec![pointer::moved(at)]).frame(vec![key_press(Key::Space, Modifiers::NONE)]).settle();
        assert_eq!(set.borrow().held(), Some(MomentaryCommands::Hand), "Space holds the Hand");
        shown.set(false);
        fixture.settle();
        if rebound {
            fixture.commands(momentary_keys("H", "Space", 1)).settle();
        }
        fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).frame(vec![key_press(Key::Space, Modifiers::NONE)]).settle();
        shown.set(true);
        fixture.frame(vec![pointer::moved(at)]).settle();
        assert_eq!(set.borrow().held(), None, "the press the Hand began with is over (rebound: {rebound})");
        fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::release(at)]).settle();
        assert!(log.borrow().iter().any(|call| call == "main press"), "the selected tool takes the press (rebound: {rebound})");
        fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    }
}

thread_local! {
    /// Where [`recorder`] shows.
    static RECORDER_AT: Cell<Rect> = const { Cell::new(Rect::NOTHING) };
}

/// A shortcut recorder, which keeps every key it hears once a click has focused it ([`focus_recorder`]).
fn recorder(ui: &mut egui::Ui) {
    use craft_ui::testing::focus::{Stop, named_id, press_shape, register_stop, widget};
    let id = named_id("shortcut_recorder");
    let bounds = widget(ui, id);
    register_stop(ui.ctx(), Stop::new(id, craft_ui::runtime::focus::KeyUse::RECORDER));
    press_shape(ui, bounds, craft_behavior::Sense::CLICK | craft_behavior::Sense::TAKE_FOCUS, id);
    RECORDER_AT.with(|at| at.set(bounds));
}

/// Gives [`recorder`] the keys with a click.
fn focus_recorder(fixture: &mut Fixture) {
    use craft_ui::testing::focus::{is_focused, named_id};
    let field = RECORDER_AT.with(Cell::get).center();
    fixture.frame(vec![pointer::moved(field)]).frame(vec![pointer::press(field)]).frame(vec![pointer::release(field)]).settle();
    assert!(is_focused(fixture.ctx(), named_id("shortcut_recorder")), "the recorder has the keys");
}

/// A shortcut recorder that stays in front keeps the release of the held Space. The Hand ends with the key all the same
/// where its canvas shows by then: one that was hidden for a while, and one that always showed.
#[trial]
fn space_let_go_in_a_shortcut_recorder_beside_the_canvas_ends_the_hand() {
    for hidden in [true, false] {
        let log = Log::default();
        let shown = Rc::new(Cell::new(true));
        let options = NavigationOptions::default();
        let (mut fixture, _, set) = hideable_momentary_canvas_with(Probe::new("main", &log), Rc::clone(&shown), options, |ui, _| recorder(ui));
        let at = fixture.by_role(Role::CANVAS)[0].rect.center();
        fixture.frame(vec![pointer::moved(at)]).frame(vec![key_press(Key::Space, Modifiers::NONE)]).settle();
        assert_eq!(set.borrow().held(), Some(MomentaryCommands::Hand), "Space holds the Hand (hidden: {hidden})");
        shown.set(!hidden);
        fixture.settle();
        focus_recorder(&mut fixture);
        shown.set(true);
        fixture.settle();
        assert_eq!(set.borrow().held(), Some(MomentaryCommands::Hand), "Space is still down (hidden: {hidden})");
        fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
        assert_eq!(set.borrow().held(), None, "the Hand ends once its key is up (hidden: {hidden})");
    }
}

/// A shortcut recorder shown in the hidden canvas's place keeps every key it hears, the release of the held Space too:
/// the Hand has ended all the same when the canvas is back.
#[trial]
fn space_let_go_in_a_shortcut_recorder_while_the_canvas_is_away_ends_the_hand() {
    let log = Log::default();
    let shown = Rc::new(Cell::new(true));
    let options = NavigationOptions::default();
    let in_its_place = |ui: &mut egui::Ui, shown: bool| {
        if !shown {
            recorder(ui);
        }
    };
    let (mut fixture, _, set) = hideable_momentary_canvas_with(Probe::new("main", &log), Rc::clone(&shown), options, in_its_place);
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    fixture.frame(vec![pointer::moved(at)]).frame(vec![key_press(Key::Space, Modifiers::NONE)]).settle();
    assert_eq!(set.borrow().held(), Some(MomentaryCommands::Hand), "Space holds the Hand");
    shown.set(false);
    fixture.settle();
    focus_recorder(&mut fixture);
    fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    shown.set(true);
    fixture.frame(vec![pointer::moved(at)]).settle();
    assert_eq!(set.borrow().held(), None, "the Hand ends once its key is up");
}

/// With repeats on, a Space held since before the canvas was hidden keeps the Hand when the canvas is back, though the
/// keymap gave Space to Rotate View meanwhile: the repeats run what the press did.
#[trial]
fn repeats_after_the_canvas_returns_keep_the_hand_that_its_press_held() {
    let log = Log::default();
    let shown = Rc::new(Cell::new(true));
    let (mut fixture, _, set) = hideable_momentary_canvas(Probe::new("main", &log), Rc::clone(&shown));
    let mut root = craft_ui::runtime::env::RootEnv::new();
    root.shortcuts_repeat = true;
    fixture.root(root);
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    let repeat = || craft_ui::testing::input::key_repeat(Key::Space, Modifiers::NONE);
    fixture.frame(vec![pointer::moved(at)]).frame(vec![key_press(Key::Space, Modifiers::NONE)]).settle();
    assert_eq!(set.borrow().held(), Some(MomentaryCommands::Hand), "Space holds the Hand");
    shown.set(false);
    fixture.commands(momentary_keys("H", "Space", 1)).settle();
    fixture.frame(vec![repeat()]).settle();
    shown.set(true);
    fixture.frame(vec![pointer::moved(at)]).settle();
    fixture.frame(vec![repeat()]).settle();
    assert_eq!(set.borrow().held(), Some(MomentaryCommands::Hand), "the repeat leaves the Hand held");
    fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    assert_eq!(set.borrow().held(), None, "letting go of Space ends the Hand");
    fixture.frame(vec![key_press(Key::Space, Modifiers::NONE)]).settle();
    assert_eq!(set.borrow().held(), Some(MomentaryCommands::RotateView), "a new press runs the new binding");
    fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// With repeats on, a key pressed while the canvas is hidden holds the Hand from its first repeat over the canvas until it
/// goes up, also on a layout that types the bound A at the US Q position.
#[trial]
fn a_repeat_holds_the_hand_on_a_layout_that_moves_its_key() {
    for physical in [Key::A, Key::Q] {
        let log = Log::default();
        let shown = Rc::new(Cell::new(false));
        let (mut fixture, _, set) = hideable_momentary_canvas(Probe::new("main", &log), Rc::clone(&shown));
        let mut root = craft_ui::runtime::env::RootEnv::new();
        root.shortcuts_repeat = true;
        fixture.root(root);
        fixture.commands(momentary_keys("A", "Space", 1)).settle();
        let key = |pressed, repeat| Event::Key { key: Key::A, physical_key: Some(physical), pressed, repeat, modifiers: Modifiers::NONE };
        fixture.frame(vec![key(true, false)]).settle();
        shown.set(true);
        fixture.settle();
        let at = fixture.by_role(Role::CANVAS)[0].rect.center();
        fixture.frame(vec![pointer::moved(at)]).settle();
        assert_eq!(set.borrow().held(), None, "a press the canvas never saw holds nothing (at {physical:?})");
        fixture.frame(vec![key(true, true)]).settle();
        assert_eq!(set.borrow().held(), Some(MomentaryCommands::Hand), "the repeat holds the Hand (at {physical:?})");
        fixture.frame(vec![key(false, false)]).settle();
        assert_eq!(set.borrow().held(), None, "letting go of the key ends the Hand (at {physical:?})");
    }
}

/// The fixture, the app's view, the momentary set and the button's clicks of [`canvas_beside_a_button`].
type ButtonRig = (Fixture, Rc<Cell<Option<CanvasView>>>, Rc<RefCell<Momentary>>, Rc<Cell<u32>>);

/// A button above a canvas whose momentary set is kept outside it, with the button focused by Tab.
fn canvas_beside_a_button(main: Probe) -> ButtonRig {
    let main = RefCell::new(main);
    let view = Rc::new(Cell::new(None::<CanvasView>));
    let set = Rc::new(RefCell::new(Momentary::new(NavigationOptions::default())));
    let clicks = Rc::new(Cell::new(0));
    let (shown_view, shown_set, counted) = (Rc::clone(&view), Rc::clone(&set), Rc::clone(&clicks));
    let mut fixture = Fixture::new(move |ui| {
        if Button::new("Elsewhere").show(ui).clicked() {
            counted.set(counted.get() + 1);
        }
        let room = ui.available_rect_before_wrap();
        let current = shown_view.get().unwrap_or_else(|| CanvasView::new(room, Point::new(600.0, 450.0), 4.0));
        let mut reply = None;
        let output = Canvas::new("Document").document(DOCUMENT).view(current).show_at(ui, room, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                reply = Some(ToolHost::new().momentary(&mut shown_set.borrow_mut()).run(ui, &pass, &mut *main.borrow_mut()));
            }
        });
        let reply = reply.unwrap_or_default();
        shown_view.set(Some(reply.view.or(output.output.view).unwrap_or(current)));
    });
    fixture.settle();
    fixture.frame(vec![key_press(Key::Tab, Modifiers::NONE)]).settle();
    assert!(fixture.focused().is_some(), "Tab gives the button the focus");
    assert_eq!(clicks.get(), 0, "focusing runs nothing");
    (fixture, view, set, clicks)
}

/// Space with the pointer over the canvas is the canvas's momentary Hand while a control outside it has the focus (a
/// panel's row clicked last): the control does not activate, and a drag pans with the selected tool untouched.
#[trial]
fn space_over_the_canvas_holds_the_hand_while_a_control_elsewhere_has_the_focus() {
    let log = Log::default();
    let (mut fixture, view, set, clicks) = canvas_beside_a_button(Probe::new("main", &log));
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    // The platform sends the typed space with the press.
    fixture.frame(vec![pointer::moved(at)]).frame(vec![key_press(Key::Space, Modifiers::NONE), craft_ui::testing::input::text(" ")]).settle();
    assert_eq!(set.borrow().held(), Some(MomentaryCommands::Hand), "Space over the canvas holds the Hand");
    assert_eq!(clicks.get(), 0, "the focused button does not take the Space");
    let before = view.get().expect("the canvas ran").center;
    fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::moved(at + BY)]).frame(vec![pointer::release(at + BY)]).settle();
    assert_ne!(view.get().expect("the canvas ran").center, before, "the drag pans");
    assert!(!log.borrow().iter().any(|call| call == "main press"), "the selected tool sees no press: {:?}", log.borrow());
    fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    assert_eq!(set.borrow().held(), None, "the Hand ends with the key");
}

/// The repeats of a Space that holds the Hand activate no control, wherever the pointer goes (a menu opened while Space
/// is held keeps its rows); with the key up, a fresh Space off the canvas is the focused control's again.
#[trial]
fn repeats_of_the_space_holding_the_hand_activate_no_control() {
    let log = Log::default();
    let (mut fixture, _, set, clicks) = canvas_beside_a_button(Probe::new("main", &log));
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    let button = fixture.by_label("Elsewhere").expect("the button shows").center();
    fixture.frame(vec![pointer::moved(at)]).frame(vec![key_press(Key::Space, Modifiers::NONE)]).settle();
    assert_eq!(set.borrow().held(), Some(MomentaryCommands::Hand), "Space over the canvas holds the Hand");
    fixture.frame(vec![pointer::moved(button)]).settle();
    for _ in 0..4 {
        fixture.frame(vec![craft_ui::testing::input::key_repeat(Key::Space, Modifiers::NONE), craft_ui::testing::input::text(" ")]).settle();
    }
    assert_eq!(clicks.get(), 0, "the held key's repeats do not activate the focused button");
    assert_eq!(set.borrow().held(), Some(MomentaryCommands::Hand), "and the Hand stays held");
    fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    assert_eq!(set.borrow().held(), None, "the Hand ends with the key");
    fixture.frame(vec![key_press(Key::Space, Modifiers::NONE)]).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    assert!(clicks.get() > 0, "a fresh Space off the canvas activates the focused button");
}

/// A fresh Space over the canvas and its first repeat in one frame (a slow frame): the repeat follows the press to the
/// Hand and does not activate the focused control.
#[trial]
fn a_space_and_its_repeat_in_one_frame_both_go_to_the_hand() {
    let log = Log::default();
    let (mut fixture, _, set, clicks) = canvas_beside_a_button(Probe::new("main", &log));
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    let text = || craft_ui::testing::input::text(" ");
    fixture.frame(vec![pointer::moved(at)]).settle();
    fixture
        .frame(vec![key_press(Key::Space, Modifiers::NONE), text(), craft_ui::testing::input::key_repeat(Key::Space, Modifiers::NONE), text()])
        .settle();
    assert_eq!(set.borrow().held(), Some(MomentaryCommands::Hand), "the press holds the Hand");
    assert_eq!(clicks.get(), 0, "the repeat in the same frame does not activate the focused button");
    fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// Repeats of a Space begun on the focused control, its release and a fresh Space over the canvas in one frame: the
/// repeats still reach the control, and only the fresh press holds the Hand.
#[trial]
fn repeats_before_a_fresh_canvas_space_in_one_frame_stay_with_the_focused_control() {
    let log = Log::default();
    let (mut fixture, _, set, clicks) = canvas_beside_a_button(Probe::new("main", &log));
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    let button = fixture.by_label("Elsewhere").expect("the button shows").center();
    let text = || craft_ui::testing::input::text(" ");
    let repeat = || craft_ui::testing::input::key_repeat(Key::Space, Modifiers::NONE);
    fixture.frame(vec![pointer::moved(button)]).frame(vec![key_press(Key::Space, Modifiers::NONE), text()]).settle();
    fixture.frame(vec![pointer::moved(at)]).settle();
    let before = clicks.get();
    fixture
        .frame(vec![
            repeat(),
            text(),
            repeat(),
            text(),
            repeat(),
            text(),
            key_release(Key::Space, Modifiers::NONE),
            key_press(Key::Space, Modifiers::NONE),
            text(),
        ])
        .settle();
    // A button reports one click a frame, however many activations the frame brings.
    assert!(clicks.get() > before, "the repeats reach the button");
    assert_eq!(set.borrow().held(), Some(MomentaryCommands::Hand), "the fresh press over the canvas holds the Hand");
    fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// With the Hand held from an earlier frame, its release, a fresh Space on the focused control and that press's repeat in
/// one frame: the old hold ends at its release, so the repeat belongs to the new press, the control's, and starts no
/// Hand even where an app runs commands on repeats.
#[trial]
fn a_repeat_after_the_hands_release_in_one_frame_belongs_to_the_new_press() {
    let log = Log::default();
    let (mut fixture, _, set, clicks) = canvas_beside_a_button(Probe::new("main", &log));
    let mut root = craft_ui::runtime::env::RootEnv::new();
    root.shortcuts_repeat = true;
    fixture.root(root);
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    let button = fixture.by_label("Elsewhere").expect("the button shows").center();
    let text = || craft_ui::testing::input::text(" ");
    fixture.frame(vec![pointer::moved(at)]).frame(vec![key_press(Key::Space, Modifiers::NONE), text()]).settle();
    assert_eq!(set.borrow().held(), Some(MomentaryCommands::Hand), "Space over the canvas holds the Hand");
    fixture.frame(vec![pointer::moved(button)]).settle();
    fixture
        .frame(vec![
            key_release(Key::Space, Modifiers::NONE),
            key_press(Key::Space, Modifiers::NONE),
            text(),
            craft_ui::testing::input::key_repeat(Key::Space, Modifiers::NONE),
            text(),
        ])
        .settle();
    assert!(clicks.get() > 0, "the fresh Space off the canvas activates the focused button");
    assert_eq!(set.borrow().held(), None, "its repeat does not start the Hand again");
    fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// A Space pressed off the canvas stays the focused control's for as long as it is held: its repeats reach the control
/// with the pointer moved over the canvas just as they do with the pointer off it, and start no Hand.
#[trial]
fn a_space_begun_on_the_focused_control_keeps_its_repeats_over_the_canvas() {
    let log = Log::default();
    let (mut fixture, _, set, clicks) = canvas_beside_a_button(Probe::new("main", &log));
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    let button = fixture.by_label("Elsewhere").expect("the button shows").center();
    let repeats = |fixture: &mut Fixture| {
        for _ in 0..4 {
            fixture.frame(vec![craft_ui::testing::input::key_repeat(Key::Space, Modifiers::NONE), craft_ui::testing::input::text(" ")]).settle();
        }
    };
    let mut taken = Vec::new();
    for over in [false, true] {
        fixture.frame(vec![pointer::moved(button)]).frame(vec![key_press(Key::Space, Modifiers::NONE), craft_ui::testing::input::text(" ")]).settle();
        if over {
            fixture.frame(vec![pointer::moved(at)]).settle();
        }
        let before = clicks.get();
        repeats(&mut fixture);
        taken.push(clicks.get() - before);
        assert_eq!(set.borrow().held(), None, "over the canvas {over}: the repeats start no Hand");
        fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    }
    assert_eq!(taken[1], taken[0], "the repeats reach the button over the canvas as they do off it: {taken:?}");
}

/// A menu opened from the keyboard on a control above the canvas keeps its Space with the pointer resting over the
/// canvas: the highlighted row runs, and the canvas's Hand does not start.
#[trial]
fn space_in_a_keyboard_opened_menu_activates_its_row_with_the_pointer_over_the_canvas() {
    let (rows, set) = (Rc::new(Cell::new(0)), Rc::new(RefCell::new(Momentary::new(NavigationOptions::default()))));
    let (counted, shown_set) = (Rc::clone(&rows), Rc::clone(&set));
    let view = Cell::new(None::<CanvasView>);
    let log = Log::default();
    let main = RefCell::new(Probe::new("main", &log));
    let mut fixture = Fixture::new(move |ui| {
        let opener = Button::new("Layers").show(ui);
        Menu::context("Layers menu", &opener).show(ui, |ui, _| {
            if MenuItem::new("Duplicate layer").show(ui).response.clicked() {
                counted.set(counted.get() + 1);
            }
        });
        let room = ui.available_rect_before_wrap();
        let current = view.get().unwrap_or_else(|| CanvasView::new(room, Point::new(600.0, 450.0), 4.0));
        let mut reply = None;
        let output = Canvas::new("Document").document(DOCUMENT).view(current).show_at(ui, room, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                reply = Some(ToolHost::new().momentary(&mut shown_set.borrow_mut()).run(ui, &pass, &mut *main.borrow_mut()));
            }
        });
        let reply = reply.unwrap_or_default();
        view.set(Some(reply.view.or(output.output.view).unwrap_or(current)));
    });
    fixture.settle();
    fixture.frame(vec![key_press(Key::Tab, Modifiers::NONE)]).settle();
    fixture.key(Key::F10, Modifiers::SHIFT).settle();
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    fixture.frame(vec![pointer::moved(at)]).settle();
    fixture.frame(vec![key_press(Key::Space, Modifiers::NONE), craft_ui::testing::input::text(" ")]).settle();
    fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    assert_eq!(set.borrow().held(), None, "the Hand does not start under the menu's Space");
    assert!(rows.get() > 0, "Space runs the menu's highlighted row");
}

/// A control in a floating panel is no popup row: Space over the canvas holds the Hand while it has the focus.
#[trial]
fn space_over_the_canvas_holds_the_hand_while_a_floating_panels_control_has_the_focus() {
    use craft_ui::contract::{ContainerProps, Mount, Overlay};
    let (clicks, set) = (Rc::new(Cell::new(0)), Rc::new(RefCell::new(Momentary::new(NavigationOptions::default()))));
    let (counted, shown_set) = (Rc::clone(&clicks), Rc::clone(&set));
    let view = Cell::new(None::<CanvasView>);
    let log = Log::default();
    let main = RefCell::new(Probe::new("main", &log));
    let mut fixture = Fixture::new(move |ui| {
        let props = ContainerProps::new().mount(Mount::Layer(Overlay::floating()));
        craft_ui_test_kit::body::Slab::new(props).label("Panel").id_salt("panel").show(ui, |ui, _| {
            if Button::new("In the panel").show(ui).clicked() {
                counted.set(counted.get() + 1);
            }
        });
        let room = ui.max_rect();
        let current = view.get().unwrap_or_else(|| CanvasView::new(room, Point::new(600.0, 450.0), 4.0));
        let mut reply = None;
        let output = Canvas::new("Document").document(DOCUMENT).view(current).show_at(ui, room, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                reply = Some(ToolHost::new().momentary(&mut shown_set.borrow_mut()).run(ui, &pass, &mut *main.borrow_mut()));
            }
        });
        let reply = reply.unwrap_or_default();
        view.set(Some(reply.view.or(output.output.view).unwrap_or(current)));
    });
    fixture.settle();
    fixture.frame(vec![key_press(Key::Tab, Modifiers::NONE)]).settle();
    assert!(fixture.focused().is_some(), "Tab gives the panel's button the focus");
    // The canvas fills the window under the panel: the pointer rests on it clear of the panel.
    let at = fixture.by_role(Role::CANVAS)[0].rect.right_bottom() - Vec2::splat(20.0);
    fixture.frame(vec![pointer::moved(at)]).frame(vec![key_press(Key::Space, Modifiers::NONE), craft_ui::testing::input::text(" ")]).settle();
    assert_eq!(set.borrow().held(), Some(MomentaryCommands::Hand), "Space over the canvas holds the Hand");
    assert_eq!(clicks.get(), 0, "the panel's button does not take the Space");
    fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// A Space that began over the canvas fires no command that holds the key (the app's gate refuses the Hand): its repeats
/// in later frames activate the focused control no more than a repeat in the press's own frame does.
#[trial]
fn repeats_of_a_canvas_space_that_fired_no_held_command_activate_no_control() {
    let log = Log::default();
    let (mut fixture, _, set, clicks) = canvas_beside_a_button(Probe::new("main", &log));
    fixture.gate(CommandGate::new((), |_: &(), command| !matches!(MomentaryCommands::from_ref(command), Some(MomentaryCommands::Hand)))).settle();
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    fixture.frame(vec![pointer::moved(at)]).frame(vec![key_press(Key::Space, Modifiers::NONE), craft_ui::testing::input::text(" ")]).settle();
    for _ in 0..4 {
        fixture.frame(vec![craft_ui::testing::input::key_repeat(Key::Space, Modifiers::NONE), craft_ui::testing::input::text(" ")]).settle();
    }
    assert_eq!(set.borrow().held(), None, "the refused Hand does not start");
    assert_eq!(clicks.get(), 0, "the repeats of a Space the canvas took activate no control");
    fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    fixture.frame(vec![key_press(Key::Space, Modifiers::NONE)]).frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
}

/// An app's own document canvas (`host_canvas`) binds nothing to Space that the framework knows of: with the pointer
/// resting on it, Space still activates the control that has the focus instead of running nothing.
#[trial]
fn space_over_an_apps_own_canvas_activates_the_focused_control() {
    use craft_ui::runtime::focus::{KeyUse, host_canvas};
    let canvas = craft_ui::testing::focus::named_id("app canvas");
    let clicks = Rc::new(Cell::new(0));
    let counted = Rc::clone(&clicks);
    let mut fixture = Fixture::new(move |ui| {
        if Button::new("Elsewhere").show(ui).clicked() {
            counted.set(counted.get() + 1);
        }
        let room = ui.available_rect_before_wrap();
        let _ = ui.interact(room, canvas, egui::Sense::click());
        craft_ui::testing::focus::press_shape(ui, room, craft_behavior::Sense::CLICK, canvas);
        host_canvas(ui.ctx(), canvas, KeyUse::CANVAS);
    });
    fixture.settle();
    fixture.frame(vec![key_press(Key::Tab, Modifiers::NONE)]).settle();
    assert!(fixture.focused().is_some_and(|id| id != canvas), "Tab gives the button the focus");
    let at = fixture.by_label("Elsewhere").expect("the button shows").rect.center() + Vec2::new(0.0, 200.0);
    fixture.frame(vec![pointer::moved(at)]).settle();
    fixture.frame(vec![key_press(Key::Space, Modifiers::NONE), craft_ui::testing::input::text(" ")]).settle();
    fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    assert!(clicks.get() > 0, "Space over the app's canvas activates the focused button");
}

/// The fixture's command input with the Hand bound to H alone.
fn hand_on_h() -> CommandInput {
    let mut overrides = Overrides::default();
    overrides.insert(MomentaryCommands::Hand.id(), vec![Chord::new(Mods::NONE, ChordKey::H).to_string()]);
    CommandInput::new().overrides(Arc::new(overrides))
}

/// The Hand rebound to another key while Space stays down keeps the Hand: the hold ends with the key that started it,
/// not with the command's current bindings.
#[trial]
fn rebinding_the_hand_while_space_is_down_keeps_the_momentary_hand() {
    let log = Log::default();
    let shown = Rc::new(Cell::new(true));
    let (mut fixture, view, set) = hideable_momentary_canvas(Probe::new("main", &log), Rc::clone(&shown));
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    fixture.frame(vec![pointer::moved(at)]).frame(vec![key_press(Key::Space, Modifiers::NONE)]).settle();
    assert_eq!(set.borrow().held(), Some(MomentaryCommands::Hand), "Space holds the Hand");
    shown.set(false);
    fixture.commands(hand_on_h());
    fixture.frame(vec![]).frame(vec![]).settle();
    shown.set(true);
    fixture.frame(vec![pointer::moved(at)]).settle();
    assert_eq!(set.borrow().held(), Some(MomentaryCommands::Hand), "Space still down keeps the Hand after the rebind");
    let before = view.get().expect("the canvas ran").center;
    fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::moved(at + BY)]).frame(vec![pointer::release(at + BY)]).settle();
    assert_ne!(view.get().expect("the canvas ran").center, before, "the press with Space down pans");
    assert!(!log.borrow().iter().any(|call| call == "main press"), "the selected tool sees no press: {:?}", log.borrow());
}

/// After a rebind, the Hand still ends once the key that started it is up, even while the Hand's new key is down.
#[trial]
fn rebinding_the_hand_then_letting_go_of_space_ends_the_momentary_hand() {
    let log = Log::default();
    let shown = Rc::new(Cell::new(true));
    let (mut fixture, view, set) = hideable_momentary_canvas(Probe::new("main", &log), Rc::clone(&shown));
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    fixture.frame(vec![pointer::moved(at)]).frame(vec![key_press(Key::Space, Modifiers::NONE)]).settle();
    assert_eq!(set.borrow().held(), Some(MomentaryCommands::Hand), "Space holds the Hand");
    shown.set(false);
    fixture.frame(vec![key_press(Key::H, Modifiers::NONE)]).settle();
    fixture.commands(hand_on_h());
    fixture.frame(vec![key_release(Key::Space, Modifiers::NONE)]).settle();
    shown.set(true);
    fixture.frame(vec![pointer::moved(at)]).settle();
    assert_eq!(set.borrow().held(), None, "the Hand ends once Space is up");
    let before = view.get().expect("the canvas ran").center;
    fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::moved(at + BY)]).frame(vec![pointer::release(at + BY)]).settle();
    assert_eq!(view.get().expect("the canvas ran").center, before, "the press after Space is up pans nothing");
    assert!(log.borrow().iter().any(|call| call == "main press"), "the selected tool takes the press: {:?}", log.borrow());
}

/// An automation press keeps the Hand across passes until an explicit release.
#[trial]
fn a_keyless_momentary_hand_lasts_until_its_release() {
    let log = Log::default();
    let (mut fixture, view, set) = hideable_momentary_canvas(Probe::new("main", &log), Rc::new(Cell::new(true)));
    let at = fixture.by_role(Role::CANVAS)[0].rect.center();
    fixture.frame(vec![pointer::moved(at)]);
    assert!(commands::fire(fixture.ctx(), MomentaryCommands::Hand, FireSource::Automation), "automation queues the Hand");
    fixture.frame(vec![]).settle();
    assert_eq!(set.borrow().held(), Some(MomentaryCommands::Hand), "the keyless press keeps the Hand");
    let before = view.get().expect("the canvas ran").center;
    fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::moved(at + BY)]).frame(vec![pointer::release(at + BY)]).settle();
    assert_ne!(view.get().expect("the canvas ran").center, before, "the keyless Hand pans");
    assert!(!log.borrow().iter().any(|call| call == "main press"), "the selected tool sees no press: {:?}", log.borrow());
    set.borrow_mut().fired(MomentaryCommands::Hand, FirePhase::Release);
    fixture.frame(vec![]).settle();
    assert_eq!(set.borrow().held(), None, "an explicit release ends the Hand");
    fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::release(at)]).settle();
    assert!(log.borrow().iter().any(|call| call == "main press"), "the selected tool takes the next press: {:?}", log.borrow());
}

#[trial]
fn matched_smart_lines_are_drawn_and_reported() {
    let shapes = |smart: bool, color: Option<DataColor>, whole: bool| {
        let log = Log::default();
        let mut targets = SnapTargets::new();
        targets.add(SnapTarget::new(Axis::Y, 100.0, SnapKind::LayerEdge));
        let mut options = SnapOptions::default();
        options.smart_guides = smart;
        let mut main = Probe::new("main", &log);
        main.snaps = true;
        let setup = Setup { smart_color: color, whole_pixel_lines: whole, ..Setup::default() };
        let mut rig = Rig::with(main, &log, Some(Snap::new(Arc::new(targets), options)), setup);
        rig.fixture.idle(2);
        let reported = rig.snapped.borrow().len();
        (rig.fixture.frame_shapes(), reported)
    };
    let (on, reported_on) = shapes(true, None, false);
    let (off, reported_off) = shapes(false, None, false);
    let (on, off) = (on.len(), off.len());
    assert!(reported_on > 0 && reported_off > 0, "the lines reach the response whatever the option: {reported_on}, {reported_off}");
    assert!(on > off, "smart kinds are painted only with Smart Guides on: {on} shapes vs {off}");

    let color = Color32::from_rgb(12, 200, 34);
    let (coloured, _) = shapes(true, Some(DataColor(color)), false);
    // A line on a pixel boundary is drawn at half strength on the pixel on each side of it.
    let drawn = color.gamma_multiply(0.5);
    assert!(coloured.iter().any(|shape| strokes_in(shape, drawn)), "a smart line is drawn in `smart_guide_color` when it is set");
    let (plain, _) = shapes(true, None, false);
    assert!(!plain.iter().any(|shape| strokes_in(shape, drawn)), "and not otherwise");

    let (whole, _) = shapes(true, Some(DataColor(color)), true);
    assert!(whole.iter().any(|shape| strokes_in(shape, color)), "a canvas of whole pixel lines draws it opaque");
    assert!(!whole.iter().any(|shape| strokes_in(shape, drawn)), "with no half of it beside the edge");
    assert!(!coloured.iter().any(|shape| strokes_in(shape, color)), "and only such a canvas");
}

/// The shapes a frame paints with the probe's equal gaps in a row or a `column`, Smart Guides on or off, in `color`.
fn gap_shapes(color: Color32, smart: bool, column: bool) -> Vec<Shape> {
    let log = Log::default();
    let mut options = SnapOptions::default();
    options.smart_guides = smart;
    let mut main = Probe::new("main", &log);
    main.gaps = true;
    main.gaps_column = column;
    let mut rig = Rig::with(
        main,
        &log,
        Some(Snap::new(Arc::new(SnapTargets::new()), options)),
        Setup { smart_color: Some(DataColor(color)), ..Setup::default() },
    );
    rig.fixture.idle(2);
    rig.fixture.frame_shapes()
}

/// The gap lines, the arrowhead legs and the pills in `color` among `shapes`. A pill is painted as a few rects that touch
/// (one band across it and a shorter one above and below, so each corner is notched); they are joined into one.
fn gap_parts(shapes: &[Shape], color: Color32) -> (Vec<[Pos2; 2]>, Vec<[Pos2; 2]>, Vec<Rect>) {
    let (mut segments, mut bands) = (Vec::new(), Vec::new());
    for shape in shapes {
        collect_in(shape, color, &mut segments, &mut bands);
    }
    let mut pills: Vec<Rect> = Vec::new();
    for band in bands {
        match pills.iter_mut().find(|pill| pill.expand(0.01).intersects(band)) {
            Some(pill) => *pill = pill.union(band),
            None => pills.push(band),
        }
    }
    let slanted = |s: &[Pos2; 2]| (s[1].x - s[0].x).abs() > 0.5 && (s[1].y - s[0].y).abs() > 0.5;
    let (legs, lines) = segments.into_iter().partition(slanted);
    (lines, legs, pills)
}

/// Checks that each of `lines` has an open head at both ends among `legs`: two legs from the end, at 45 degrees to
/// the line, reaching back along it towards the other end, one on each side.
fn assert_arrowheads(lines: &[[Pos2; 2]], legs: &[[Pos2; 2]]) {
    assert_eq!(legs.len(), lines.len() * 4, "two legs at each end of each line: {lines:?} {legs:?}");
    for line in lines {
        for (tip, other) in [(line[0], line[1]), (line[1], line[0])] {
            let inward = (other - tip).normalized();
            let at_tip: Vec<Vec2> = legs
                .iter()
                .filter_map(|leg| [(leg[0], leg[1]), (leg[1], leg[0])].into_iter().find(|(a, _)| a.distance(tip) <= 1.0).map(|(a, b)| b - a))
                .collect();
            assert_eq!(at_tip.len(), 2, "two legs meet at {tip:?}: {legs:?}");
            for leg in &at_tip {
                let cos = leg.normalized().dot(inward);
                assert!((cos - std::f32::consts::FRAC_1_SQRT_2).abs() < 0.05, "a leg runs back along the line at 45 degrees: {leg:?} {line:?}");
            }
            let across = Vec2::new(-inward.y, inward.x);
            assert!(at_tip[0].dot(across) * at_tip[1].dot(across) < 0.0, "one leg on each side of the line: {at_tip:?}");
        }
    }
}

#[trial]
fn a_gap_measure_is_painted_with_its_label_below_the_line_only_with_smart_guides() {
    let color = Color32::from_rgb(12, 200, 34);
    let (lines, legs, pills) = gap_parts(&gap_shapes(color, true, false), color);
    assert_eq!((lines.len(), pills.len()), (2, 2), "a line and a pill per gap: {lines:?} {pills:?}");
    for (line, pill) in lines.iter().zip(&pills) {
        let line = Rect::from_two_pos(line[0], line[1]);
        assert!(pill.min.y > line.max.y, "the pill is below its line: {pill:?} {line:?}");
        assert!((pill.center().x - line.center().x).abs() <= 1.0, "and centred on the gap: {pill:?} {line:?}");
    }
    assert_arrowheads(&lines, &legs);
    let (lines, legs, pills) = gap_parts(&gap_shapes(color, false, false), color);
    assert!(lines.is_empty() && legs.is_empty() && pills.is_empty(), "nothing with Smart Guides off: {lines:?} {legs:?} {pills:?}");
}

#[trial]
fn a_gap_measure_in_a_column_has_its_label_left_of_the_line() {
    let color = Color32::from_rgb(12, 200, 34);
    let (lines, legs, pills) = gap_parts(&gap_shapes(color, true, true), color);
    assert_eq!((lines.len(), pills.len()), (2, 2), "a line and a pill per gap: {lines:?} {pills:?}");
    for (line, pill) in lines.iter().zip(&pills) {
        let line = Rect::from_two_pos(line[0], line[1]);
        assert!(line.height() > line.width(), "the line runs down the gap: {line:?}");
        assert!(pill.max.x < line.min.x, "the pill is left of its line: {pill:?} {line:?}");
        assert!((pill.center().y - line.center().y).abs() <= 1.0, "and centred on the gap: {pill:?} {line:?}");
    }
    assert_arrowheads(&lines, &legs);
}

/// The line segments and filled rectangles in `color` among `shape` and the shapes inside it.
fn collect_in(shape: &Shape, color: Color32, lines: &mut Vec<[Pos2; 2]>, rects: &mut Vec<Rect>) {
    match shape {
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect_in(shape, color, lines, rects)),
        Shape::LineSegment { points, stroke } if stroke.color == color => lines.push(*points),
        Shape::Rect(r) if r.fill == color => rects.push(r.rect),
        _ => {}
    }
}

/// Whether `shape` or a shape inside it is a line or path stroked in `color`.
fn strokes_in(shape: &Shape, color: Color32) -> bool {
    match shape {
        Shape::Vec(shapes) => shapes.iter().any(|shape| strokes_in(shape, color)),
        Shape::LineSegment { stroke, .. } => stroke.color == color,
        Shape::Path(path) => path.stroke.color == egui::epaint::ColorMode::Solid(color),
        _ => false,
    }
}

#[trial]
fn a_tool_that_takes_every_move_gets_each_move_of_a_pass_in_order() {
    for every in [true, false] {
        let log = Log::default();
        let mut main = Probe::new("main", &log);
        main.every_move = every;
        let rerun = Rc::new(Cell::new(false));
        let mut rig = Rig::with(main, &log, None, Setup { rerun: Rc::clone(&rerun), ..Setup::default() });
        let at = rig.centre();
        let path = [at + Vec2::new(20.0, 0.0), at + Vec2::new(40.0, 5.0), at + Vec2::new(60.0, 10.0)];
        rig.fixture.frame(vec![pointer::press(at)]);
        // The frame's pass runs twice: the moves reach the tool once.
        rerun.set(true);
        rig.fixture.frame(path.iter().map(|to| pointer::moved(*to)).collect());
        let main = rig.main.borrow();
        if every {
            let seen: Vec<Pos2> = main.drags.iter().map(|(pos, _)| *pos).collect();
            assert_eq!(seen, path, "each move of the pass reaches the tool, in order");
            assert!(main.drags.windows(2).all(|pair| pair[0].1 <= pair[1].1), "times rise: {:?}", main.drags);
            assert_eq!(main.drags.last().map(|(_, time)| *time), Some(main.pass_time), "the last move is at the pass time");
        } else {
            assert_eq!(main.drags.len(), 1, "a tool that does not ask gets one call: {:?}", main.drags);
            assert_eq!(main.drags[0].0, path[2], "at the last position");
        }
    }
}

/// A tool that takes every move gets the moves of the press inside the click distance, one pass each; any other tool
/// gets none of them and its press stays a click.
#[trial]
fn moves_inside_the_click_distance_reach_a_tool_that_takes_every_move() {
    for every in [true, false] {
        let log = Log::default();
        let mut main = Probe::new("main", &log);
        main.every_move = every;
        let mut rig = Rig::with(main, &log, None, Setup::default());
        let at = rig.centre();
        let path = [at + Vec2::new(1.0, 0.0), at + Vec2::new(2.0, 0.0), at + Vec2::new(3.0, 0.0)];
        rig.fixture.frame(vec![pointer::press(at)]);
        for to in path {
            rig.fixture.frame(vec![pointer::moved(to)]);
        }
        rig.fixture.frame(vec![pointer::release(path[2])]);
        let seen: Vec<Pos2> = rig.main.borrow().drags.iter().map(|(pos, _)| *pos).collect();
        let calls = log.borrow().clone();
        if every {
            assert_eq!(seen, path, "each move from the press reaches the tool, in order");
        } else {
            assert!(seen.is_empty(), "a tool that does not take every move gets no drag inside the click distance: {seen:?}");
        }
        assert!(calls.iter().any(|call| call == "main release"), "the gesture ends with the release: {calls:?}");
    }
}

/// During a drag past the click distance, a move to the position of the last move still reaches a tool that takes every
/// move, one drag call per move. Any other tool gets no drag for it.
#[trial]
fn a_move_to_the_same_position_reaches_a_tool_that_takes_every_move() {
    for every in [true, false] {
        let log = Log::default();
        let mut main = Probe::new("main", &log);
        main.every_move = every;
        let mut rig = Rig::with(main, &log, None, Setup::default());
        let at = rig.centre();
        let to = at + Vec2::new(40.0, 0.0);
        rig.fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::moved(to)]);
        let before = rig.main.borrow().drags.len();
        rig.fixture.frame(vec![pointer::moved(to), pointer::moved(to)]);
        let seen: Vec<Pos2> = rig.main.borrow().drags[before..].iter().map(|(pos, _)| *pos).collect();
        if every {
            assert_eq!(seen, [to, to], "each move to the same position reaches the tool");
        } else {
            assert!(seen.is_empty(), "a tool that does not take every move gets no drag for a still pointer: {seen:?}");
        }
        rig.fixture.frame(vec![pointer::release(to)]);
    }
}

/// A right-click during a drag asks for the menu where it came up and leaves the drag to the tool: no release and no
/// cancel until the primary button comes up (a dragged comment keeps moving while its page menu opens).
#[trial]
fn a_secondary_click_during_a_drag_asks_for_the_menu_and_the_drag_goes_on() {
    let log = Log::default();
    let mut rig = Rig::new(Probe::new("main", &log), &log, None);
    let at = rig.centre();
    let menu = at + BY;
    rig.fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::moved(menu)]);
    rig.fixture.frame(vec![pointer::secondary(menu, true)]).frame(vec![pointer::secondary(menu, false)]);
    let asked = rig.contexts.borrow().clone();
    assert_eq!(asked.iter().map(|request| request.at).collect::<Vec<_>>(), [menu], "the secondary release asks once, where it came up");
    let calls = rig.calls();
    assert!(!calls.iter().any(|call| call.ends_with("release") || call.ends_with("cancel")), "the drag goes on: {calls:?}");
    rig.fixture.frame(vec![pointer::moved(menu + BY)]).frame(vec![pointer::release(menu + BY)]);
    let calls = rig.calls();
    assert_eq!(calls.iter().filter(|call| call.ends_with("press")).count(), 1, "one gesture: {calls:?}");
    assert_eq!(calls.last().map(String::as_str), Some("main release"), "it ends on the primary release: {calls:?}");
    assert_eq!(rig.contexts.borrow().len(), 1, "and asks no more");
}

/// The menu a right-click during a drag asks for carries the modifiers of its own press, as one outside a drag does.
#[trial]
fn a_secondary_click_during_a_drag_carries_the_modifiers_of_its_press() {
    let log = Log::default();
    let mut rig = Rig::new(Probe::new("main", &log), &log, None);
    let at = rig.centre();
    rig.fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::moved(at + BY)]);
    rig.fixture.hold(Modifiers::SHIFT).frame_held(vec![pointer::secondary(at + BY, true)]);
    rig.fixture.hold(Modifiers::NONE).frame(vec![pointer::secondary(at + BY, false)]);
    let mods: Vec<Mods> = rig.contexts.borrow().iter().map(|request| request.mods).collect();
    assert_eq!(mods, [Mods::SHIFT], "Shift was held at the press and not at the release");
    rig.fixture.frame_held(vec![pointer::secondary(at + BY, true)]);
    rig.fixture.hold(Modifiers::SHIFT).frame_held(vec![pointer::secondary(at + BY, false)]);
    let last = rig.contexts.borrow().last().map(|request| request.mods);
    assert_eq!(last, Some(Mods::NONE), "the next right-click has its own press");
}

/// A right-click during a drag asks with its own press's modifiers when its release shares a pass with the next secondary
/// press: one that comes up in the frame where the next goes down, and one that goes down and comes up in one frame,
/// whose release arrives with the next frame.
#[trial]
fn a_secondary_click_during_a_drag_keeps_its_press_modifiers_within_one_pass() {
    let log = Log::default();
    let mut rig = Rig::new(Probe::new("main", &log), &log, None);
    let at = rig.centre();
    let menu = at + BY;
    let secondary = |pressed, modifiers| Event::PointerButton { pos: menu, button: egui::PointerButton::Secondary, pressed, modifiers };
    rig.fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::moved(menu)]);
    rig.fixture.frame(vec![secondary(true, Modifiers::SHIFT), secondary(false, Modifiers::NONE)]);
    rig.fixture.frame(vec![secondary(true, Modifiers::ALT)]);
    rig.fixture.frame(vec![secondary(false, Modifiers::NONE), secondary(true, Modifiers::NONE)]);
    rig.fixture.frame(vec![secondary(false, Modifiers::SHIFT)]);
    rig.fixture.frame(vec![secondary(true, Modifiers::ALT), secondary(false, Modifiers::NONE)]);
    rig.fixture.frame(vec![secondary(true, Modifiers::SHIFT), secondary(false, Modifiers::NONE)]).idle(2);
    let mods: Vec<Mods> = rig.contexts.borrow().iter().map(|request| request.mods).collect();
    assert_eq!(mods, [Mods::SHIFT, Mods::ALT, Mods::NONE, Mods::ALT, Mods::SHIFT], "each right-click asks with the modifiers of its own press");
}

/// A right-click during a drag that goes down while the host is disabled and comes up after it is enabled again asks
/// with its own press's modifiers, not those of an earlier right-click.
#[trial]
fn a_secondary_press_while_the_host_is_disabled_keeps_its_modifiers() {
    let log = Log::default();
    let disabled = Rc::new(Cell::new(false));
    let mut rig = Rig::with(Probe::new("main", &log), &log, None, Setup { disabled: Rc::clone(&disabled), ..Setup::default() });
    let at = rig.centre();
    let menu = at + BY;
    let secondary = |pressed, modifiers| Event::PointerButton { pos: menu, button: egui::PointerButton::Secondary, pressed, modifiers };
    rig.fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::moved(menu)]);
    rig.fixture.frame(vec![secondary(true, Modifiers::ALT)]).frame(vec![secondary(false, Modifiers::NONE)]);
    disabled.set(true);
    rig.fixture.frame(vec![secondary(true, Modifiers::SHIFT)]);
    disabled.set(false);
    rig.fixture.frame(vec![secondary(false, Modifiers::NONE)]).idle(1);
    let mods: Vec<Mods> = rig.contexts.borrow().iter().map(|request| request.mods).collect();
    assert_eq!(mods, [Mods::ALT, Mods::SHIFT], "the second right-click asks with the Shift of its press");
}

#[trial]
fn a_secondary_click_the_tool_did_not_take_asks_for_the_menu() {
    let log = Log::default();
    let mut rig = Rig::new(Probe::new("main", &log), &log, None);
    let at = rig.centre();
    rig.fixture.hold(Modifiers::SHIFT).frame_held(vec![pointer::secondary(at, true)]);
    rig.fixture.hold(Modifiers::NONE).frame(vec![pointer::secondary(at, false)]);
    let asked = rig.contexts.borrow().clone();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(asked[0].at, at);
    assert!(asked[0].mods.shift, "the modifiers are those held at the press: {:?}", asked[0]);
    assert_eq!(asked[0].momentary, None);

    // L-164d: a refused secondary press that drags past slop asks for nothing; only a right click opens the menu.
    rig.contexts.borrow_mut().clear();
    rig.fixture.frame(vec![pointer::secondary(at, true)]).frame(vec![pointer::moved(at + BY)]).frame(vec![pointer::moved(at + BY * 2.0)]);
    rig.fixture.frame(vec![pointer::secondary(at + BY * 2.0, false)]);
    assert!(rig.contexts.borrow().is_empty(), "a refused secondary drag asks for no menu: {:?}", rig.contexts.borrow());

    // The Menu key asks at the view's centre.
    rig.contexts.borrow_mut().clear();
    rig.fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::release(at)]);
    rig.fixture.key(Key::F10, Modifiers::SHIFT).settle();
    let asked = rig.contexts.borrow().clone();
    assert_eq!(asked.first().map(|request| request.at), Some(at), "{asked:?}");

    // A press the tool took asks for nothing.
    let log = Log::default();
    let mut taker = Probe::new("main", &log);
    taker.secondary = true;
    let mut rig = Rig::new(taker, &log, None);
    let at = rig.centre();
    rig.fixture.frame(vec![pointer::secondary(at, true)]).frame(vec![pointer::secondary(at, false)]);
    assert!(rig.contexts.borrow().is_empty(), "{:?}", rig.contexts.borrow());

    // L-160b: a press the tool took only to move the view (a right-drag orbit) asks as a click, and its drag asks for
    // nothing.
    let log = Log::default();
    let mut orbit = Probe::new("main", &log);
    (orbit.secondary, orbit.orbits) = (true, true);
    let mut rig = Rig::new(orbit, &log, None);
    let at = rig.centre();
    rig.fixture.frame(vec![pointer::secondary(at, true)]).frame(vec![pointer::secondary(at, false)]);
    assert_eq!(rig.main.borrow().secondary_presses, 1, "the tool took the press");
    assert_eq!(rig.contexts.borrow().iter().map(|request| request.at).collect::<Vec<_>>(), [at], "its click asks where it came up");
    rig.fixture.frame(vec![pointer::secondary(at, true)]).frame(vec![pointer::moved(at + BY)]).frame(vec![pointer::moved(at + BY * 2.0)]);
    rig.fixture.frame(vec![pointer::secondary(at + BY * 2.0, false)]);
    assert!(!rig.main.borrow().drags.is_empty(), "the drag is the tool's");
    assert_eq!(rig.contexts.borrow().len(), 1, "the drag asks for nothing: {:?}", rig.contexts.borrow());

    // A press on the scroll bars reports none.
    let (mut fixture, contexts, _, rect) = menu_canvas(false, true);
    let on_bar = Pos2::new(rect.get().center().x, rect.get().bottom() - 3.0);
    fixture.frame(vec![pointer::secondary(on_bar, true)]).frame(vec![pointer::secondary(on_bar, false)]);
    assert!(contexts.borrow().is_empty(), "{:?}", contexts.borrow());

    // With Space held a secondary drag pans with the momentary Hand and reports none.
    let (mut fixture, contexts, view, rect) = menu_canvas(true, false);
    let at = rect.get().center();
    let before = view.get().expect("the canvas ran").center;
    fixture.frame(vec![pointer::moved(at), key_press(Key::Space, Modifiers::NONE)]);
    fixture.frame(vec![pointer::secondary(at, true)]).frame(vec![pointer::moved(at + BY)]).frame(vec![pointer::moved(at + BY * 2.0)]);
    fixture.frame(vec![pointer::secondary(at + BY * 2.0, false)]);
    assert_ne!(view.get().expect("the canvas ran").center, before, "the secondary drag pans");
    assert!(contexts.borrow().is_empty(), "{:?}", contexts.borrow());

    // The selected Hand does not take the secondary button: its click asks for the menu.
    let (mut fixture, contexts, _, rect) = menu_canvas(false, false);
    let at = rect.get().center();
    fixture.frame(vec![pointer::secondary(at, true)]).frame(vec![pointer::secondary(at, false)]);
    assert_eq!(contexts.borrow().len(), 1, "{:?}", contexts.borrow());
}

#[trial]
fn an_ignored_secondary_press_selects_before_its_release_requests_context() {
    let log = Log::default();
    let mut main = Probe::new("main", &log);
    main.secondary = true;
    main.ignores = Some(StandInKey::Alt);
    let mut rig = Rig::new(main, &log, None);
    // The Alt stand-in takes primary presses only, so the secondary press remains with the selected tool.
    let at = rig.centre();
    rig.log.borrow_mut().clear();
    rig.fixture.hold(Modifiers::ALT).frame_held(vec![pointer::secondary(at, true)]);
    assert!(rig.main.borrow().secondary_presses > 0, "selection receives the secondary press");
    assert!(rig.contexts.borrow().is_empty(), "the menu waits for release");
    rig.fixture.hold(Modifiers::NONE).frame(vec![pointer::secondary(at, false)]);
    let contexts = rig.contexts.borrow();
    assert!(contexts.first().is_some_and(|request| request.at == at && request.mods.alt));
    assert!(rig.main.borrow().drags.is_empty() && rig.main.borrow().release_count == 0, "an ignored press starts no gesture");
}

/// The addresses the fixture's frames asked to open, in order; a request that is not an address reads as itself, so it
/// never matches one.
fn opened_urls(fixture: &Fixture) -> Vec<String> {
    use craft_ui::runtime::open::OpenRequest;
    fixture.opened().iter().map(|request| if let OpenRequest::Url { url, .. } = request { url.clone() } else { format!("{request:?}") }).collect()
}

#[trial]
fn tool_urls_keep_call_order_and_are_delivered_once_across_a_rerun() {
    let log = Log::default();
    let urls = vec![String::from("https://example.invalid/first"), String::from("https://example.invalid/second")];
    let mut main = Probe::new("main", &log);
    main.press_urls = urls.clone();
    let rerun = Rc::new(Cell::new(false));
    let mut rig = Rig::with(main, &log, None, Setup { rerun: Rc::clone(&rerun), ..Setup::default() });
    let at = rig.centre();
    rerun.set(true);
    rig.fixture.frame(vec![pointer::press(at)]);
    let opened = opened_urls(&rig.fixture);
    assert_eq!(opened, urls, "the input pass delivers ordered requests once");
    rig.fixture.frame(vec![pointer::release(at)]).settle();
    assert_eq!(rig.fixture.opened().len(), opened.len(), "release and idle passes replay no URL requests");
}

#[trial]
fn tool_cancellation_urls_keep_call_order_and_are_delivered_once_across_a_rerun() {
    for explicit in [false, true] {
        let log = Log::default();
        let urls = vec![String::from("https://example.invalid/cancel-first"), String::from("https://example.invalid/cancel-second")];
        let mut main = Probe::new("main", &log);
        main.cancel_urls = urls.clone();
        let rerun = Rc::new(Cell::new(false));
        let cancel = Rc::new(Cell::new(false));
        let mut rig = Rig::with(main, &log, None, Setup { rerun: Rc::clone(&rerun), cancel: Rc::clone(&cancel), ..Setup::default() });
        let at = rig.centre();
        rig.fixture.frame(vec![pointer::press(at)]);
        rerun.set(true);
        if explicit {
            cancel.set(true);
            rig.fixture.frame(Vec::new());
        } else {
            rig.fixture.frame(vec![key_press(Key::Escape, Modifiers::NONE)]);
        }
        let opened = opened_urls(&rig.fixture);
        assert_eq!(opened, urls, "cancellation delivers its ordered requests once, including across a rerun");
        rig.fixture.frame(vec![pointer::release(at)]).settle();
        let after = opened_urls(&rig.fixture);
        assert_eq!(after, opened, "release and idle passes do not replay cancellation requests");
        assert_eq!(rig.calls().iter().filter(|call| call.as_str() == "main cancel").count(), 1, "the gesture is cancelled once");
    }
}

#[trial]
fn tool_movement_reads_only_move_events_and_never_the_rerun_or_rehover() {
    let log = Log::default();
    let rerun = Rc::new(Cell::new(false));
    let mut rig = Rig::with(Probe::new("main", &log), &log, None, Setup { rerun: Rc::clone(&rerun), ..Setup::default() });
    let at = rig.centre();
    rig.main.borrow_mut().movement.clear();
    rerun.set(true);
    rig.fixture.frame(vec![pointer::moved(at)]);
    {
        let main = rig.main.borrow();
        assert!(main.movement.first().copied().unwrap_or(false), "entry is a move even without a previous position");
        assert!(main.movement.iter().skip(1).all(|moved| !moved), "reruns have no move event");
    }
    rig.main.borrow_mut().movement.clear();
    rig.fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::release(at)]);
    rig.fixture.key(Key::A, Modifiers::SHIFT).settle();
    assert!(rig.main.borrow().movement.iter().all(|moved| !moved), "presses, keys, modifiers and rehover do not move the pointer");
    rig.main.borrow_mut().movement.clear();
    rig.fixture.frame(vec![pointer::moved(at + BY)]);
    assert!(rig.main.borrow().movement.iter().any(|moved| *moved), "real motion reaches the tool");
}

/// With Space held a secondary click asks for the menu with the momentary Hand, whose secondary drag pans.
#[trial]
fn a_secondary_click_with_the_momentary_hand_asks_for_its_menu() {
    let (mut fixture, contexts, _, rect) = menu_canvas(true, false);
    let at = rect.get().center();
    fixture.frame(vec![pointer::moved(at), key_press(Key::Space, Modifiers::NONE)]);
    fixture.frame(vec![pointer::secondary(at, true)]).frame(vec![pointer::secondary(at, false)]);
    let asked = contexts.borrow().clone();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!(asked[0].at, at);
    assert_eq!(asked[0].momentary, Some(MomentaryTool::Hand), "the request names the momentary Hand: {asked:?}");
}

/// A canvas with the Hand selected, with the momentary set when `momentary` and scroll bars in its body when `bars`.
/// Returns the fixture, the menu requests, the app's view and the canvas's rect.
fn menu_canvas(momentary: bool, bars: bool) -> MenuRig {
    let (contexts, view, rect) = (Rc::new(RefCell::new(Vec::new())), Rc::new(Cell::new(None::<CanvasView>)), Rc::new(Cell::new(Rect::NOTHING)));
    let (shown_contexts, shown_view, shown_rect) = (Rc::clone(&contexts), Rc::clone(&view), Rc::clone(&rect));
    let mut hand = HandTool::new(NavigationOptions::default());
    let mut set = Momentary::new(NavigationOptions::default());
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let current = shown_view.get().unwrap_or_else(|| CanvasView::new(room, Point::new(600.0, 450.0), 4.0));
        shown_rect.set(room);
        let mut reply = None;
        let shown = Canvas::new("Document").document(DOCUMENT).view(current).show_at(ui, room, |ui, body| {
            if bars {
                let mut bar_view = current;
                CanvasScrollbars::new(
                    "Scroll bars",
                    Bind::bound(&mut bar_view),
                    craft_behavior::kurbo::Rect::from_origin_size(Point::ZERO, DOCUMENT),
                )
                .show_at(ui, body.rect);
            }
            if let Some(pass) = tool_pass(&body.env) {
                let mut host = ToolHost::new();
                if momentary {
                    host = host.momentary(&mut set);
                }
                reply = Some(host.run(ui, &pass, &mut hand));
            }
        });
        let reply = reply.unwrap_or_default();
        shown_contexts.borrow_mut().extend(reply.context);
        shown_view.set(Some(reply.view.or(shown.output.view).unwrap_or(current)));
    });
    fixture.settle();
    (fixture, contexts, view, rect)
}

/// A right-click on the canvas while another control's context menu is open closes that menu and reaches the canvas,
/// which asks for its own menu where the button came up, as a second right-click does in a native app: only a primary
/// press outside a menu goes no further.
#[trial]
fn a_right_click_on_the_canvas_closes_another_context_menu_and_asks_for_the_canvas_menu() {
    const OPENER: Rect = Rect { min: Pos2::new(8.0, 8.0), max: Pos2::new(120.0, 32.0) };
    let (contexts, rect) = (Rc::new(RefCell::new(Vec::new())), Rc::new(Cell::new(Rect::NOTHING)));
    let (shown_contexts, shown_rect, shown_view) = (Rc::clone(&contexts), Rc::clone(&rect), Cell::new(None::<CanvasView>));
    let mut hand = HandTool::new(NavigationOptions::default());
    let mut fixture = Fixture::new(move |ui| {
        let layers = Button::new("Layers").show_at(ui, OPENER);
        Menu::context("Layers menu", &layers).show(ui, |ui, _| {
            MenuItem::new("Duplicate layer").show(ui);
        });
        // The canvas fills the right half of the window, clear of the opener and of the menu it opens.
        let room = ui.max_rect();
        let room = Rect::from_min_max(Pos2::new(room.center().x, room.min.y), room.max);
        let current = shown_view.get().unwrap_or_else(|| CanvasView::new(room, Point::new(600.0, 450.0), 4.0));
        shown_rect.set(room);
        let mut reply = None;
        let shown = Canvas::new("Document").document(DOCUMENT).view(current).show_at(ui, room, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                reply = Some(ToolHost::new().run(ui, &pass, &mut hand));
            }
        });
        let reply = reply.unwrap_or_default();
        shown_contexts.borrow_mut().extend(reply.context);
        shown_view.set(Some(reply.view.or(shown.output.view).unwrap_or(current)));
    });
    fixture.settle();
    let right_click = |fixture: &mut Fixture, at: Pos2| {
        fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::secondary(at, true)]).frame(vec![pointer::secondary(at, false)]);
        fixture.settle();
    };
    let opener = fixture.by_label("Layers").expect("the opener has a node").center();
    right_click(&mut fixture, opener);
    let menu = fixture.by_role(Role::MENU).first().map(|menu| menu.rect).expect("the right-click on Layers opens its menu");
    let at = rect.get().center();
    assert!(!menu.contains(at), "the canvas point lies outside the menu: {menu:?} {at:?}");
    assert!(contexts.borrow().is_empty(), "the canvas was not asked yet: {:?}", contexts.borrow());
    right_click(&mut fixture, at);
    assert!(fixture.by_label("Duplicate layer").is_none(), "the right-click on the canvas closed the Layers menu");
    let asked = contexts.borrow().iter().map(|request| request.at).collect::<Vec<_>>();
    assert_eq!(asked, [at], "the secondary press reached the canvas, which asks for its menu where it came up");
}

#[trial]
fn a_drag_past_the_canvas_edge_scrolls_the_view_and_a_turned_view_scrolls_on_the_clipped_axis() {
    for (rotation, upright) in [(0.0, true), (90.0, false)] {
        let tool = Rc::new(RefCell::new(Recorder::default()));
        let (mut fixture, view) = scroll_canvas(Rc::clone(&tool), rotation);
        let canvas = fixture.by_role(Role::CANVAS)[0].rect;
        let start = canvas.center();
        let before = view.get().expect("the canvas ran").center;
        fixture.frame(vec![pointer::press(start)]);
        fixture.frame(vec![pointer::moved(Pos2::new(canvas.right() + 25.0, start.y))]).idle(3);
        let after = view.get().expect("the canvas ran").center;
        if upright {
            assert!(after.x > before.x && (after.y - before.y).abs() < 1e-6, "scrolls along x: {before:?} -> {after:?}");
        } else {
            assert!(after.y != before.y && (after.x - before.x).abs() < 1e-6, "a view turned 90 degrees scrolls along y: {before:?} -> {after:?}");
        }
        fixture.frame(vec![pointer::release(Pos2::new(canvas.right() + 25.0, start.y))]);
        assert_eq!(tool.borrow().count(Call::Press), 1, "{:?}", tool.borrow().calls);
    }
}

/// A drag held still in the band inside the canvas edge scrolls the view: a canvas that fills the screen leaves the
/// pointer no room past its edge. A drag held away from the edge leaves the view.
#[trial]
fn a_drag_held_in_the_band_inside_the_canvas_edge_scrolls_the_view() {
    let (mut fixture, view) = scroll_canvas(Rc::new(RefCell::new(Recorder::default())), 0.0);
    let canvas = fixture.by_role(Role::CANVAS)[0].rect;
    let centre = || view.get().expect("the canvas ran").center;
    let start = canvas.center();
    fixture.frame(vec![pointer::press(start)]);
    fixture.frame(vec![pointer::moved(start + Vec2::new(30.0, 0.0))]);
    let held = centre();
    fixture.idle(3);
    assert_eq!(centre(), held, "a drag held away from the edge leaves the view");

    let band = Pos2::new(canvas.right() - 4.0, start.y);
    fixture.frame(vec![pointer::moved(band)]);
    let entered = centre();
    fixture.idle(3);
    let rested = centre();
    assert!(rested.x > entered.x && rested.y == entered.y, "resting in the band scrolls toward the edge: {entered:?} -> {rested:?}");
    fixture.frame(vec![pointer::release(band)]);
}

/// A canvas whose app reads the window's intents after the tool host, last in its UI: returns the fixture and how many
/// of `intent` the window took.
fn window_reading_canvas(tool: impl CanvasTool + 'static, intent: craft_behavior::Intent) -> (Fixture, Rc<Cell<u32>>) {
    let tool = RefCell::new(tool);
    let cancels = Rc::new(Cell::new(0));
    let seen = Rc::clone(&cancels);
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let _ = Canvas::new("Document").document(DOCUMENT).view(CanvasView::new(room, Point::new(600.0, 450.0), 1.0)).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                let _ = ToolHost::new().run(ui, &pass, &mut *tool.borrow_mut());
            }
        });
        craft_ui::runtime::keys::with_window_intents(ui.ctx(), false, |window| {
            let took = window.take(intent.clone());
            seen.set(seen.get() + u32::from(took));
            took
        });
    });
    fixture.settle();
    (fixture, cancels)
}

/// On a canvas focused by a click, an Escape the tool does not take reaches the window's intents, and one the tool
/// takes does not.
#[trial]
fn a_focused_canvas_leaves_the_cancel_no_tool_took_to_the_window() {
    for takes in [false, true] {
        let cancel = craft_behavior::Intent::Cancel;
        let (mut fixture, cancels) = if takes {
            window_reading_canvas(Recorder::default(), cancel)
        } else {
            window_reading_canvas(Probe::new("main", &Log::default()), cancel)
        };
        let canvas = fixture.by_role(Role::CANVAS).remove(0);
        fixture.click(&canvas).settle();
        cancels.set(0);
        fixture.frame(vec![key_press(Key::Escape, Modifiers::NONE)]).settle();
        let want = if takes { 0 } else { 1 };
        assert_eq!(cancels.get(), want, "the window sees the Escape only when the tool leaves it (tool takes it: {takes})");
    }
}

/// On a canvas focused by a click, a plain Enter the tool does not take reaches the window's intents once, as its
/// Escape does, and one the tool takes does not: the page around the canvas acts on the Enter its tool leaves.
#[trial]
fn a_focused_canvas_leaves_the_submit_no_tool_took_to_the_window() {
    for takes in [false, true] {
        let submit = craft_behavior::Intent::Submit;
        let (mut fixture, submits) = if takes {
            window_reading_canvas(Recorder::default(), submit)
        } else {
            window_reading_canvas(Probe::new("main", &Log::default()), submit)
        };
        let canvas = fixture.by_role(Role::CANVAS).remove(0);
        fixture.click(&canvas).settle();
        submits.set(0);
        fixture.frame(vec![key_press(Key::Enter, Modifiers::NONE)]).settle();
        let want = if takes { 0 } else { 1 };
        assert_eq!(submits.get(), want, "the window sees the Enter only when the tool leaves it (tool takes it: {takes})");
    }
}

/// A tool that records whether its context shows the precise cursor, in each pass.
struct PreciseProbe(Rc<Cell<Option<bool>>>);

impl CanvasTool for PreciseProbe {
    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        self.0.set(Some(cx.precise()));
    }

    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Ignored
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("no command")
    }
}

/// The precise cursor has one source, the canvas: its Precise preference, toggled by Caps Lock, reaches the tool and the
/// body's controls alike.
#[trial]
fn the_tool_and_the_canvas_controls_read_one_precise_cursor_from_the_canvas() {
    for preference in [false, true] {
        let (tool, body) = (Rc::new(Cell::new(None)), Rc::new(Cell::new(None)));
        let (tool_seen, body_seen) = (Rc::clone(&tool), Rc::clone(&body));
        let mut fixture = Fixture::new(move |ui| {
            let view = CanvasView::new(ui.available_rect_before_wrap(), Point::new(600.0, 450.0), 1.0);
            let _ = Canvas::new("Document").document(DOCUMENT).view(view).precise_cursors(preference).show(ui, |ui, cx| {
                body_seen.set(canvas_space(&cx.env).map(|space| space.precise()));
                if let Some(pass) = tool_pass(&cx.env) {
                    let _ = ToolHost::new().run(ui, &pass, &mut PreciseProbe(Rc::clone(&tool_seen)));
                }
            });
        });
        let ctx = fixture.ctx().clone();
        for caps_lock in [false, true] {
            WindowHost::of(&ctx).set_caps_lock(Some(caps_lock));
            fixture.frame(Vec::new());
            let precise = preference != caps_lock;
            assert_eq!(tool.get(), Some(precise), "the tool: Precise {preference}, Caps Lock {caps_lock}");
            assert_eq!(body.get(), Some(precise), "the controls: Precise {preference}, Caps Lock {caps_lock}");
        }
    }
}

/// A tool that asks for a readout, or a hud, on every drag step.
struct Measuring {
    hud: bool,
}

impl CanvasTool for Measuring {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, cx: &mut ToolContext<'_>) {
        let rows = vec![(craft_ui::runtime::env::Label::from("W"), "123 px".to_owned())];
        if self.hud { cx.hud(rows) } else { cx.readout(rows) }
    }

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Measure command")
    }
}

/// Holds a drag of a `Measuring` tool under Show Transformation Values `shown`: whether the value painted and whether
/// the host reported the rows.
fn readout_during_a_drag(hud: bool, shown: Option<bool>) -> (bool, bool) {
    let reported = Rc::new(Cell::new(false));
    let seen = Rc::clone(&reported);
    let tool = RefCell::new(Measuring { hud });
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let mut reply = None;
        let _ = Canvas::new("Document").document(DOCUMENT).view(CanvasView::new(room, Point::new(600.0, 450.0), 0.5)).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                reply = Some(ToolHost::new().run(ui, &pass, &mut *tool.borrow_mut()));
            }
        });
        let reply = reply.unwrap_or_default();
        seen.set(reply.readout.is_some_and(|readout| readout.rows.iter().any(|(_, value)| value == "123 px")));
    });
    if let Some(shown) = shown {
        fixture.root_value(craft_ui::canvas::ShowReadouts(shown));
    }
    fixture.settle();
    let centre = fixture.by_role(Role::CANVAS).into_iter().next().expect("a canvas").center();
    // The last frame is a move, so the tool's drag asks for its rows in the frame the texts are read from.
    fixture.frame(vec![pointer::moved(centre)]);
    fixture.frame(vec![pointer::press(centre)]);
    for step in 1..=4 {
        fixture.frame(vec![pointer::moved(centre + BY * (step as f32 / 4.0))]);
    }
    let painted = fixture.texts().iter().any(|run| run.text.contains("123 px"));
    (painted, reported.get())
}

#[trial]
fn a_drags_readout_is_not_reported_in_the_pass_its_release_ends_the_gesture() {
    let reported = Rc::new(Cell::new(false));
    let seen = Rc::clone(&reported);
    let tool = RefCell::new(Measuring { hud: false });
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let mut reply = None;
        let _ = Canvas::new("Document").document(DOCUMENT).view(CanvasView::new(room, Point::new(600.0, 450.0), 0.5)).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                reply = Some(ToolHost::new().run(ui, &pass, &mut *tool.borrow_mut()));
            }
        });
        seen.set(reply.unwrap_or_default().readout.is_some());
    });
    fixture.settle();
    let centre = fixture.by_role(Role::CANVAS).into_iter().next().expect("a canvas").center();
    fixture.frame(vec![pointer::moved(centre)]);
    fixture.frame(vec![pointer::press(centre)]);
    for step in 1..=4 {
        fixture.frame(vec![pointer::moved(centre + BY * (step as f32 / 4.0))]);
    }
    assert!(reported.get(), "the drag reports its readout");
    fixture.frame(vec![pointer::release(centre + BY)]);
    assert!(!reported.get(), "the release pass reports none");
}

/// A tool whose drag asks for a readout while `asks` holds and for none once it is cleared.
struct Pausing {
    asks: Rc<Cell<bool>>,
}

impl CanvasTool for Pausing {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, cx: &mut ToolContext<'_>) {
        if self.asks.get() {
            cx.readout(vec![(craft_ui::runtime::env::Label::from("W"), "123 px".to_owned())]);
        }
    }

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Pause command")
    }
}

#[trial]
fn a_drags_readout_stands_in_the_passes_between_its_moves() {
    let reported = Rc::new(Cell::new(false));
    let seen = Rc::clone(&reported);
    let asks = Rc::new(Cell::new(true));
    let tool = RefCell::new(Pausing { asks: Rc::clone(&asks) });
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let mut reply = None;
        let _ = Canvas::new("Document").document(DOCUMENT).view(CanvasView::new(room, Point::new(600.0, 450.0), 0.5)).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                reply = Some(ToolHost::new().run(ui, &pass, &mut *tool.borrow_mut()));
            }
        });
        seen.set(reply.unwrap_or_default().readout.is_some());
    });
    fixture.settle();
    let centre = fixture.by_role(Role::CANVAS).into_iter().next().expect("a canvas").center();
    fixture.frame(vec![pointer::moved(centre)]);
    fixture.frame(vec![pointer::press(centre)]);
    for step in 1..=4 {
        fixture.frame(vec![pointer::moved(centre + BY * (step as f32 / 4.0))]);
    }
    // A pass with no move (the pointer rests, the ants or anything else repaint) gives the tool no drag call.
    for _ in 0..3 {
        fixture.frame(Vec::new());
        assert!(reported.get(), "the readout stays while the pointer rests mid-drag");
        assert!(fixture.texts().iter().any(|run| run.text.contains("123 px")), "and it still paints");
    }
    asks.set(false);
    fixture.frame(vec![pointer::moved(centre + BY * 1.25)]);
    assert!(!reported.get(), "a drag that asks for none drops it");
    fixture.frame(Vec::new());
    assert!(!reported.get(), "and it does not come back while the pointer rests");
    asks.set(true);
    fixture.frame(vec![pointer::moved(centre + BY * 1.5)]);
    fixture.frame(vec![pointer::release(centre + BY * 1.5)]);
    fixture.frame(Vec::new());
    assert!(!reported.get(), "the readout ends with its gesture");
}

/// A tool that takes every move and, on each drag left of `limit`, marks equal gaps and a snapped line.
struct Gapping {
    limit: Rc<Cell<f32>>,
}

impl CanvasTool for Gapping {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Claimed
    }

    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        if pointer.pos.x >= self.limit.get() {
            return;
        }
        let mut targets = SnapTargets::new();
        for r in [(10.0, 40.0, 30.0, 60.0), (50.0, 40.0, 70.0, 60.0)] {
            targets.add_rect(craft_behavior::kurbo::Rect::new(r.0, r.1, r.2, r.3), SnapKind::LayerEdge, SnapKind::LayerCenter);
        }
        let gaps = targets.equal_gaps(craft_behavior::kurbo::Rect::new(90.0, 40.0, 110.0, 60.0));
        cx.add_measures(gaps.iter().map(|g| Measure::gap(g).labelled("20 px")));
        let (_, lines) = targets.snap_rect(craft_behavior::kurbo::Rect::new(11.0, 40.0, 31.0, 60.0), 2.0);
        cx.add_snapped(lines);
    }

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn takes_every_move(&self) -> bool {
        true
    }

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Gap command")
    }
}

#[trial]
fn a_drags_lines_and_measures_are_its_latest_samples_and_stand_while_it_rests() {
    let shown = Rc::new(Cell::new((0, 0)));
    let seen = Rc::clone(&shown);
    let limit = Rc::new(Cell::new(f32::INFINITY));
    let tool = RefCell::new(Gapping { limit: Rc::clone(&limit) });
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let mut reply = None;
        let _ = Canvas::new("Document").document(DOCUMENT).view(CanvasView::new(room, Point::new(600.0, 450.0), 0.5)).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                reply = Some(ToolHost::new().run(ui, &pass, &mut *tool.borrow_mut()));
            }
        });
        let reply = reply.unwrap_or_default();
        seen.set((reply.snapped.len(), reply.measures.len()));
    });
    fixture.settle();
    let centre = fixture.by_role(Role::CANVAS).into_iter().next().expect("a canvas").center();
    limit.set(centre.x + BY.x * 0.75);
    fixture.frame(vec![pointer::moved(centre)]);
    fixture.frame(vec![pointer::press(centre)]);
    fixture.frame(vec![pointer::moved(centre + BY * 0.5)]);
    let one = shown.get();
    assert!(one.0 > 0 && one.1 > 0, "a drag left of the limit marks lines and measures: {one:?}");
    // A pass with no move gives the tool no drag call: the marks of its last sample stand.
    for _ in 0..2 {
        fixture.frame(Vec::new());
        assert_eq!(shown.get(), one, "the marks stand while the pointer rests mid-drag");
    }
    fixture.frame(vec![pointer::moved(centre + BY * 0.55), pointer::moved(centre + BY * 0.6)]);
    assert_eq!(shown.get(), one, "two samples in one pass show the last one's marks, not both");
    fixture.frame(vec![pointer::moved(centre + BY * 0.65), pointer::moved(centre + BY)]);
    assert_eq!(shown.get(), (0, 0), "a pass whose last sample marks nothing shows none of an earlier sample's");
    fixture.frame(Vec::new());
    assert_eq!(shown.get(), (0, 0), "and none come back while the pointer rests");
    fixture.frame(vec![pointer::moved(centre + BY * 0.5)]);
    fixture.frame(vec![pointer::release(centre + BY * 0.5)]);
    fixture.frame(Vec::new());
    assert_eq!(shown.get(), (0, 0), "the marks end with their gesture");
}

#[trial]
fn show_transformation_values_gates_the_readouts_paint_and_never_the_hud() {
    assert_eq!(readout_during_a_drag(false, None), (true, true), "by default a tool's readout paints and is reported");
    assert_eq!(
        readout_during_a_drag(false, Some(false)),
        (false, true),
        "Show Transformation Values off: nothing paints, the rows are still reported"
    );
    assert_eq!(readout_during_a_drag(true, Some(false)), (true, true), "a hud paints with Show Transformation Values off");
}

/// Where a drag of a `Measuring` tool paints its "123 px" under the root env's readout corner `corner`, and where the
/// pointer is then.
fn readout_rect_during_a_drag(hud: bool, corner: ReadoutCorner) -> (Rect, Pos2) {
    let tool = RefCell::new(Measuring { hud });
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let _ = Canvas::new("Document").document(DOCUMENT).view(CanvasView::new(room, Point::new(600.0, 450.0), 0.5)).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                let _ = ToolHost::new().run(ui, &pass, &mut *tool.borrow_mut());
            }
        });
    });
    fixture.root_value(corner);
    fixture.settle();
    let centre = fixture.by_role(Role::CANVAS).into_iter().next().expect("a canvas").center();
    fixture.frame(vec![pointer::moved(centre)]);
    fixture.frame(vec![pointer::press(centre)]);
    for step in 1..=4 {
        fixture.frame(vec![pointer::moved(centre + BY * (step as f32 / 4.0))]);
    }
    let rect = fixture.texts().iter().find(|run| run.text.contains("123 px")).map(|run| run.rect).expect("the readout painted");
    (rect, centre + BY)
}

#[trial]
fn show_transformation_values_puts_the_readout_at_the_chosen_corner_and_leaves_the_hud_beside() {
    let (rect, at) = readout_rect_during_a_drag(false, ReadoutCorner::Beside);
    assert!(rect.min.x > at.x && rect.min.y > at.y, "by default the readout sits below right of the pointer: {rect:?} from {at:?}");
    let (rect, at) = readout_rect_during_a_drag(false, ReadoutCorner::TopRight);
    assert!(rect.min.x > at.x && rect.max.y < at.y, "Top Right: above, to the right: {rect:?} from {at:?}");
    let (rect, at) = readout_rect_during_a_drag(false, ReadoutCorner::TopLeft);
    assert!(rect.max.x < at.x && rect.max.y < at.y, "Top Left: above, to the left: {rect:?} from {at:?}");
    let (rect, at) = readout_rect_during_a_drag(false, ReadoutCorner::BottomLeft);
    assert!(rect.max.x < at.x && rect.min.y > at.y, "Bottom Left: below, to the left: {rect:?} from {at:?}");
    let (rect, at) = readout_rect_during_a_drag(false, ReadoutCorner::BottomRight);
    assert!(rect.min.x > at.x && rect.min.y > at.y, "Bottom Right: below, to the right: {rect:?} from {at:?}");
    let (rect, at) = readout_rect_during_a_drag(true, ReadoutCorner::TopLeft);
    assert!(rect.min.x > at.x && rect.min.y > at.y, "a hud keeps its place beside the pointer: {rect:?} from {at:?}");
}

/// The tip [`Tipping`] asks for.
const TIP: &str = "Follow the link";

/// A tool that asks for a tip on every hover and claims every press.
struct Tipping;

impl CanvasTool for Tipping {
    fn hover(&mut self, _: &ToolPointer, cx: &mut ToolContext<'_>) {
        cx.tip(TIP);
    }

    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Follow command")
    }
}

/// Guards the host's tip rule: the tool answers only when the pointer moves, so the host must keep its tip while the
/// pointer rests through the tooltip delay, and drop it at a press.
#[trial]
fn a_hovering_tools_tip_shows_at_the_pointer_and_a_press_hides_it() {
    let reported = Rc::new(Cell::new(false));
    let seen = Rc::clone(&reported);
    let tool = RefCell::new(Tipping);
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let mut reply = None;
        let _ = Canvas::new("Document").document(DOCUMENT).view(CanvasView::new(room, Point::new(600.0, 450.0), 0.5)).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                reply = Some(ToolHost::new().run(ui, &pass, &mut *tool.borrow_mut()));
            }
        });
        seen.set(reply.unwrap_or_default().tip.is_some());
    });
    fixture.settle();
    let centre = fixture.by_role(Role::CANVAS).into_iter().next().expect("a canvas").center();
    fixture.frame(vec![pointer::moved(centre)]);
    fixture.advance(DELAY);
    fixture.settle();
    let tip = fixture.texts().iter().find(|run| run.text == TIP).map(|run| run.rect);
    let tip = tip.expect("the tip shows once the pointer rested for the tooltip delay");
    assert!(tip.min.y >= centre.y, "the tip hangs below the pointer: {tip:?} for {centre:?}");
    assert!(reported.get(), "the host reports the standing tip");
    fixture.frame(vec![pointer::press(centre)]);
    fixture.settle();
    assert!(!fixture.texts().iter().any(|run| run.text == TIP), "a press hides the tip");
    assert!(!reported.get(), "a press drops the tip");
}

/// After a handled press comes up, a pointer that rests where it was gets the tool's tip again, as the WordCraft
/// canvas showed a link's tip again after a Ctrl+click on it. The press drops the tip and the tool answers only on a
/// hover, so the host hovers once at the resting pointer when a press ends. Before that, a still pointer never got
/// the tip back.
#[trial]
fn a_pointer_resting_after_a_handled_press_gets_the_tip_again() {
    let reported = Rc::new(Cell::new(false));
    let seen = Rc::clone(&reported);
    let tool = RefCell::new(Tipping);
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let mut reply = None;
        let _ = Canvas::new("Document").document(DOCUMENT).view(CanvasView::new(room, Point::new(600.0, 450.0), 0.5)).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                reply = Some(ToolHost::new().run(ui, &pass, &mut *tool.borrow_mut()));
            }
        });
        seen.set(reply.unwrap_or_default().tip.is_some());
    });
    fixture.settle();
    let centre = fixture.by_role(Role::CANVAS).into_iter().next().expect("a canvas").center();
    fixture.frame(vec![pointer::moved(centre)]);
    fixture.advance(DELAY);
    fixture.settle();
    assert!(reported.get(), "the hover asks for the tip");
    fixture.frame(vec![pointer::press(centre)]);
    fixture.settle();
    assert!(!reported.get(), "the press drops the tip");
    fixture.frame(vec![pointer::release(centre)]);
    fixture.settle();
    fixture.advance(DELAY);
    fixture.settle();
    assert!(reported.get(), "the host reports the tip again with the pointer resting where the press was");
    assert!(fixture.texts().iter().any(|run| run.text == TIP), "the tip shows again once the pointer rested for the tooltip delay");
}

/// A tool that asks for a hud beside a fixed screen point on every drag step.
struct Pinned {
    at: Pos2,
}

impl CanvasTool for Pinned {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, cx: &mut ToolContext<'_>) {
        cx.hud_at(self.at, vec![(craft_ui::runtime::env::Label::from("W"), "123 px".to_owned())]);
    }

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Pinned command")
    }
}

#[trial]
fn a_hud_at_a_point_stays_there_while_the_pointer_drags() {
    let reported = Rc::new(Cell::new(None));
    let seen = Rc::clone(&reported);
    let pinned = Rc::new(Cell::new(Pos2::ZERO));
    let pin = Rc::clone(&pinned);
    let tool = RefCell::new(Pinned { at: Pos2::ZERO });
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let mut reply = None;
        tool.borrow_mut().at = pin.get();
        let _ = Canvas::new("Document").document(DOCUMENT).view(CanvasView::new(room, Point::new(600.0, 450.0), 0.5)).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                reply = Some(ToolHost::new().run(ui, &pass, &mut *tool.borrow_mut()));
            }
        });
        seen.set(reply.unwrap_or_default().readout.map(|readout| readout.at));
    });
    fixture.settle();
    let centre = fixture.by_role(Role::CANVAS).into_iter().next().expect("a canvas").center();
    pinned.set(centre);
    fixture.frame(vec![pointer::moved(centre)]);
    fixture.frame(vec![pointer::press(centre)]);
    let mut places = Vec::new();
    for step in 1..=4 {
        fixture.frame(vec![pointer::moved(centre + BY * (step as f32 / 4.0))]);
        let painted = fixture.texts().iter().find(|run| run.text.contains("123 px")).map(|run| run.rect.min);
        places.push((reported.get(), painted));
    }
    assert!(places.iter().all(|(at, _)| *at == Some(centre)), "the host reports the hud at the pinned point: {places:?}");
    assert!(places[0].1.is_some() && places.iter().all(|(_, painted)| *painted == places[0].1), "and paints it in one place: {places:?}");
}

/// A tool that asks on every pass for a hud, beside `at` when given and beside the pointer otherwise.
struct Steady {
    at: Option<Pos2>,
}

impl CanvasTool for Steady {
    fn each_pass(&mut self, cx: &mut ToolContext<'_>) {
        let rows = vec![(craft_ui::runtime::env::Label::from("W"), "123 px".to_owned())];
        match self.at {
            Some(at) => cx.hud_at(at, rows),
            None => cx.hud(rows),
        }
    }

    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the Steady command")
    }
}

/// The place the host reports a [`Steady`] tool's hud at, with no pointer ever over the canvas, and whether its box
/// is painted.
fn hud_with_no_pointer(at: Option<Pos2>) -> (Option<Pos2>, bool) {
    let reported = Rc::new(Cell::new(None));
    let seen = Rc::clone(&reported);
    let tool = RefCell::new(Steady { at });
    let mut fixture = Fixture::new(move |ui| {
        let room = ui.available_rect_before_wrap();
        let mut reply = None;
        let _ = Canvas::new("Document").document(DOCUMENT).view(CanvasView::new(room, Point::new(600.0, 450.0), 0.5)).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                reply = Some(ToolHost::new().run(ui, &pass, &mut *tool.borrow_mut()));
            }
        });
        seen.set(reply.unwrap_or_default().readout.map(|readout| readout.at));
    });
    fixture.settle();
    (reported.get(), fixture.texts().iter().any(|run| run.text.contains("123 px")))
}

/// A hud at a named place needs no pointer to stand beside, so it shows with none over the canvas; a hud beside the
/// pointer has nowhere to go then.
#[trial]
fn a_hud_at_a_point_shows_without_a_pointer() {
    let at = Pos2::new(120.0, 80.0);
    assert_eq!(hud_with_no_pointer(Some(at)), (Some(at), true), "the hud stands at its point, painted");
    assert_eq!(hud_with_no_pointer(None), (None, false), "a hud beside the pointer waits for one");
}

/// A tool that keeps the points of its gesture: the press and every drag.
#[derive(Default)]
struct Trail {
    points: Vec<Pos2>,
}

impl CanvasTool for Trail {
    fn press(&mut self, pointer: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        self.points.push(pointer.pos);
        ToolAction::Claimed
    }

    fn drag(&mut self, pointer: &ToolPointer, _: &mut ToolContext<'_>) {
        self.points.push(pointer.pos);
    }

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Freehand("a test tool")
    }
}

/// Input, tool, picture: the host runs in the canvas's body before the picture, so with one pass a frame the picture
/// of each frame already holds that frame's press and moves.
#[trial]
fn the_picture_of_a_pass_shows_that_passes_press_and_moves() {
    let tool = Rc::new(RefCell::new(Trail::default()));
    // How many of the tool's points the picture of the last pass drew.
    let drawn = Rc::new(Cell::new(0_usize));
    let (held, picture) = (Rc::clone(&tool), Rc::clone(&drawn));
    let mut fixture = Fixture::new(move |ui| {
        let _ = Canvas::new("Document").document(DOCUMENT).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                let _ = ToolHost::new().run(ui, &pass, &mut *held.borrow_mut());
            }
            picture.set(held.borrow().points.len());
        });
    });
    fixture.settle();
    fixture.ctx().options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
    let centre = fixture.by_role(Role::CANVAS).into_iter().next().expect("a canvas").center();
    fixture.frame(vec![pointer::moved(centre)]);
    let mut frames = vec![vec![pointer::press(centre)]];
    frames.extend((1..=4).map(|step| vec![pointer::moved(centre + BY * (step as f32 / 4.0))]));
    for events in frames {
        let before = tool.borrow().points.len();
        fixture.frame(events);
        assert_eq!(fixture.passes(), 1, "one pass a frame");
        let points = tool.borrow().points.len();
        assert!(points > before, "the frame's press or move reached the tool ({before} -> {points})");
        assert_eq!(drawn.get(), points, "the picture of the frame holds every point the tool took in it");
    }
}

/// A tool that takes the primary and the middle button and every wheel share, as a 3D view's orbit does, and records
/// them.
#[derive(Default)]
struct Orbit {
    /// The vertical travel of each wheel share it was given.
    wheels: Vec<f32>,
    raw_wheels: Vec<f32>,
    /// The button of each press.
    presses: Vec<PointerButton>,
    drags: usize,
    releases: usize,
}

impl CanvasTool for Orbit {
    fn press(&mut self, pointer: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        self.presses.push(pointer.button);
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {
        self.drags += 1;
    }

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {
        self.releases += 1;
    }

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn takes(&self, button: PointerButton, _: Mods) -> bool {
        matches!(button, PointerButton::Primary | PointerButton::Middle)
    }

    fn wheel(&mut self, wheel: &craft_behavior::Wheel, _: Pos2, cx: &mut ToolContext<'_>) -> bool {
        let travel = wheel.scroll.y + wheel.lines.y;
        self.raw_wheels.push(travel);
        self.wheels.push(if cx.invert_wheel_zoom { -travel } else { travel });
        true
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Freehand("the orbit only follows the pointer")
    }
}

type OrbitRig = (Fixture, Rc<RefCell<Orbit>>, Rc<Cell<CanvasView>>, Rc<Cell<bool>>);

/// A canvas running an [`Orbit`], given a view over a document when `with_view`, whose wheel zooms (the Zoom scheme)
/// with Invert Wheel Zoom set to `inverted` and the middle button `middle`'s: the fixture, the tool, the view and
/// whether the next frame runs twice.
fn orbit_rig(with_view: bool, inverted: bool, middle: MiddlePress) -> OrbitRig {
    let mut options = NavigationOptions::default();
    options.wheel = craft_ui::canvas::WheelScheme::Zoom;
    options.invert_wheel_zoom = inverted;
    options.middle_press = middle;
    let tool = Rc::new(RefCell::new(Orbit::default()));
    let view = Rc::new(Cell::new(CanvasView::new(Rect::ZERO, Point::new(600.0, 450.0), 1.0)));
    let rerun = Rc::new(Cell::new(false));
    let (shown_tool, shown, again) = (Rc::clone(&tool), Rc::clone(&view), Rc::clone(&rerun));
    let mut fixture = Fixture::new(move |ui| {
        let mut given = shown.get();
        given.rect = ui.available_rect_before_wrap();
        let canvas = Canvas::new("Surface").navigation(options);
        let canvas = if with_view { canvas.document(DOCUMENT).view(given) } else { canvas };
        let canvas = canvas.show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                let _ = ToolHost::new().run(ui, &pass, &mut *shown_tool.borrow_mut());
            }
        });
        shown.set(canvas.output.view.unwrap_or(given));
        if again.get() && ui.ctx().current_pass_index() == 0 {
            ui.ctx().request_discard("the trial runs the frame twice");
        }
    });
    fixture.settle();
    (fixture, tool, view, rerun)
}

/// A middle drag of `by` from `at`: hover, press, four moves, release.
fn middle_drag(fixture: &mut Fixture, at: Pos2, by: Vec2) {
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::middle(at, true)]);
    for step in 1..=4 {
        fixture.frame(vec![pointer::moved(at + by * (step as f32 / 4.0))]);
    }
    fixture.frame(vec![pointer::middle(at + by, false)]);
    fixture.frame(Vec::new());
}

#[trial]
fn a_canvas_without_a_view_gives_its_tool_the_wheel_and_the_middle_button() {
    let mut travel = Vec::new();
    let mut raw_travel = Vec::new();
    for inverted in [false, true] {
        let (mut fixture, tool, _, rerun) = orbit_rig(false, inverted, MiddlePress::Canvas);
        let at = fixture.by_role(Role::CANVAS)[0].center();
        fixture.frame(vec![pointer::moved(at)]);
        // The notch arrives in the first pass of a frame of two; the second has no wheel of its own.
        rerun.set(true);
        fixture.frame(vec![pointer::wheel_lines(1.0)]);
        rerun.set(false);
        assert_eq!(fixture.passes(), 2, "the frame ran twice");
        let wheels = tool.borrow().wheels.clone();
        assert_eq!(wheels.len(), 1, "one notch reaches the tool once: {wheels:?}");
        assert_ne!(wheels[0], 0.0, "the share carries the notch");
        travel.push(wheels[0]);
        raw_travel.push(tool.borrow().raw_wheels[0]);

        middle_drag(&mut fixture, at, BY);
        let tool = tool.borrow();
        assert_eq!(tool.presses, [PointerButton::Middle], "a middle press is the tool's");
        assert!(tool.drags >= 1, "its moves reach the tool");
        assert_eq!(tool.releases, 1, "and its release");
    }
    assert_eq!(raw_travel[0], raw_travel[1], "raw wheel shares must not invert pan");
    assert!(travel[0] * travel[1] < 0.0, "Invert Wheel Zoom turns the tool's share the other way: {travel:?}");

    // With a view the wheel zooms the view and the middle button pans it; neither reaches the tool.
    let (mut fixture, tool, view, _) = orbit_rig(true, false, MiddlePress::Canvas);
    let before = view.get();
    let at = before.rect.center();
    fixture.frame(vec![pointer::moved(at)]);
    fixture.frame(vec![pointer::wheel_lines(1.0)]);
    let zoomed = view.get();
    assert!(zoomed.zoom != before.zoom, "the wheel zooms the view: {before:?} -> {zoomed:?}");
    middle_drag(&mut fixture, at, BY);
    assert!(view.get().center != zoomed.center, "the middle drag pans the view");
    let tool = tool.borrow();
    assert!(tool.wheels.is_empty() && tool.presses.is_empty(), "the tool got neither: {:?} {:?}", tool.wheels, tool.presses);
}

/// A canvas with a view whose navigation leaves the middle button to its tool (`MiddlePress::Tool`: TextureCraft's 2D
/// view on macOS, where a middle drag zooms): the press, its moves and its release reach the tool and the view does not
/// pan; the wheel is still the view's.
#[trial]
fn a_canvas_that_leaves_the_middle_button_to_its_tool_does_not_pan_on_it() {
    let (mut fixture, tool, view, _) = orbit_rig(true, false, MiddlePress::Tool);
    let before = view.get();
    let at = before.rect.center();
    middle_drag(&mut fixture, at, BY);
    {
        let tool = tool.borrow();
        assert_eq!(tool.presses, [PointerButton::Middle], "the middle press is the tool's");
        assert!(tool.drags >= 1, "its moves reach the tool");
        assert_eq!(tool.releases, 1, "and its release");
    }
    assert_eq!(view.get().center, before.center, "the middle drag did not pan the view");
    fixture.frame(vec![pointer::wheel_lines(1.0)]);
    assert!(view.get().zoom != before.zoom, "the wheel still zooms the view");
    assert!(tool.borrow().wheels.is_empty(), "and never reaches the tool");
}

/// A tool that claims the modified wheel, as a brush resizes with Shift or Ctrl + wheel, and counts the shares it gets.
#[derive(Default)]
struct Sizer {
    wheels: usize,
}

impl CanvasTool for Sizer {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn claims(&self) -> ToolClaims {
        ToolClaims::NONE.modified_wheel()
    }

    fn wheel(&mut self, _: &craft_behavior::Wheel, _: Pos2, _: &mut ToolContext<'_>) -> bool {
        self.wheels += 1;
        true
    }

    fn command_form(&self) -> ToolPath {
        ToolPath::Freehand("the sizer only reads the wheel")
    }
}

/// On a canvas with a view whose wheel zooms, a wheel turned with Shift or Ctrl/Cmd held goes to a tool that claims
/// the modified wheel and leaves the view where it was; an unmodified wheel still zooms the view and never reaches
/// the tool.
#[trial]
fn a_canvas_with_a_view_gives_a_claimed_modified_wheel_to_its_tool() {
    let mut options = NavigationOptions::default();
    options.wheel = craft_ui::canvas::WheelScheme::Zoom;
    let tool = Rc::new(RefCell::new(Sizer::default()));
    let view = Rc::new(Cell::new(CanvasView::new(Rect::ZERO, Point::new(600.0, 450.0), 1.0)));
    let (shown_tool, shown) = (Rc::clone(&tool), Rc::clone(&view));
    let mut fixture = Fixture::new(move |ui| {
        let mut given = shown.get();
        given.rect = ui.available_rect_before_wrap();
        let canvas = Canvas::new("Surface").navigation(options).document(DOCUMENT).view(given).show(ui, |ui, body| {
            if let Some(pass) = tool_pass(&body.env) {
                let _ = ToolHost::new().run(ui, &pass, &mut *shown_tool.borrow_mut());
            }
        });
        shown.set(canvas.output.view.unwrap_or(given));
    });
    fixture.settle();
    let at = view.get().rect.center();
    let turn = |fixture: &mut Fixture, modifiers: Modifiers| {
        fixture.frame(vec![pointer::moved(at)]);
        fixture.frame(vec![Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: Vec2::new(0.0, 1.0),
            phase: egui::TouchPhase::Move,
            modifiers,
            source: egui::MouseWheelSource::Wheel,
        }]);
        fixture.settle();
    };
    let before = view.get();
    for modifiers in [Modifiers::SHIFT, Modifiers::COMMAND] {
        let given = tool.borrow().wheels;
        turn(&mut fixture, modifiers);
        assert!(tool.borrow().wheels > given, "a wheel with {modifiers:?} held reaches the tool that claims it");
        let after = view.get();
        assert!(after.zoom == before.zoom && after.center == before.center, "and leaves the view: {before:?} -> {after:?}");
    }
    let given = tool.borrow().wheels;
    turn(&mut fixture, Modifiers::NONE);
    assert_eq!(tool.borrow().wheels, given, "an unmodified wheel is not the tool's");
    assert!(view.get().zoom != before.zoom, "an unmodified wheel still zooms the view");
}

/// The real Zoom tool behind a host: keep its returned view and every discrete step receipt across frames.
struct ZoomReceiptRig {
    fixture: Fixture,
    view: Rc<Cell<Option<CanvasView>>>,
    steps: Rc<RefCell<Vec<bool>>>,
    temporary: Rc<Cell<bool>>,
}

impl ZoomReceiptRig {
    fn new(out: bool, options: NavigationOptions, zoom: f64, stand_in: bool) -> Self {
        Self::with_document(out, options, zoom, stand_in, Some(DOCUMENT))
    }

    fn with_document(out: bool, options: NavigationOptions, zoom: f64, stand_in: bool, document: Option<Size>) -> Self {
        let mut zoom_tool = craft_ui::canvas::ZoomTool::new(options);
        zoom_tool.out = out;
        let mut selected: Box<dyn CanvasTool> = if stand_in {
            let mut probe = Probe::new("main", &Log::default());
            probe.refuses = Some(StandInKey::Command);
            Box::new(probe)
        } else {
            Box::new(zoom_tool)
        };
        let mut substitute = craft_ui::canvas::ZoomTool::new(options);
        substitute.out = out;
        let mut momentary = Momentary::new(options);
        let (view, steps, temporary) = (Rc::new(Cell::new(None::<CanvasView>)), Rc::new(RefCell::new(Vec::new())), Rc::new(Cell::new(false)));
        let (shown_view, shown_steps, shown_temporary) = (Rc::clone(&view), Rc::clone(&steps), Rc::clone(&temporary));
        let mut fixture = Fixture::new(move |ui| {
            let room = ui.available_rect_before_wrap();
            let current = shown_view.get().unwrap_or_else(|| CanvasView::new(room, Point::new(600.0, 450.0), zoom));
            let mut reply = None;
            let mut canvas = Canvas::new("Document").navigation(options).view(current);
            if let Some(document) = document {
                canvas = canvas.document(document);
            }
            let shown = canvas.show(ui, |ui, body| {
                if let Some(pass) = tool_pass(&body.env) {
                    let mut host = ToolHost::new().temporary_tool(shown_temporary.get()).momentary(&mut momentary);
                    if stand_in {
                        host = host.stand_in(StandInKey::Command, &mut substitute);
                    }
                    reply = Some(host.run(ui, &pass, &mut *selected));
                }
            });
            let reply = reply.unwrap_or_default();
            if let Some(step) = reply.zoom_step {
                shown_steps.borrow_mut().push(step.out);
            }
            shown_view.set(Some(reply.view.or(shown.output.view).unwrap_or(current)));
        });
        fixture.settle();
        fixture.ctx().options_mut(|options| options.max_passes = std::num::NonZeroUsize::MIN);
        Self { fixture, view, steps, temporary }
    }

    fn zoom(&self) -> f64 {
        self.view.get().expect("the canvas ran").zoom
    }

    fn centre(&self) -> Pos2 {
        self.view.get().expect("the canvas ran").rect.center()
    }

    fn press(&mut self) -> Pos2 {
        let at = self.centre();
        self.fixture.frame(vec![pointer::moved(at)]).frame(vec![pointer::press(at)]);
        at
    }
}

fn zoom_receipt_options(set: impl FnOnce(&mut NavigationOptions)) -> NavigationOptions {
    let mut options = NavigationOptions::default();
    set(&mut options);
    options
}

fn zoom_receipt_scheme(set: impl FnOnce(&mut craft_behavior::ZoomScheme)) -> craft_behavior::ZoomScheme {
    let mut scheme = craft_behavior::ZoomScheme::PHOTOSHOP;
    set(&mut scheme);
    scheme
}

#[trial]
fn a_selected_zoom_click_reports_its_resolved_direction_once() {
    for animated in [false, true] {
        for out in [false, true] {
            for (alt, shift) in [(false, false), (true, false), (false, true)] {
                let options = zoom_receipt_options(|options| options.animated_zoom = animated);
                let mut rig = ZoomReceiptRig::new(out, options, 4.0, false);
                let before = rig.zoom();
                rig.fixture.hold(Modifiers { alt, shift, ..Modifiers::NONE });
                let at = rig.press();
                assert!(rig.steps.borrow().is_empty(), "a press alone is no discrete step");
                rig.fixture.frame(vec![pointer::release(at)]).idle(30);
                let resolved_out = out != alt;
                assert_eq!(
                    &*rig.steps.borrow(),
                    &[resolved_out],
                    "one receipt, with the tool's actual Alt-resolved direction; Shift leaves it unchanged"
                );
                assert_ne!(rig.zoom(), before, "the source really zoomed");
                assert_eq!(rig.zoom() < before, resolved_out, "the receipt agrees with the changed source view");
            }
        }
    }
}

/// The bound case is not measured; the accepted contract lets each peer step independently.
#[trial]
fn a_selected_zoom_click_at_either_limit_reports_one_step_for_independent_peers() {
    for scheme in [craft_behavior::ZoomScheme::PHOTOSHOP, craft_behavior::ZoomScheme::ILLUSTRATOR.with_hundred(2.0)] {
        for animated in [false, true] {
            for (out, alt) in [(false, false), (false, true), (true, false), (true, true)] {
                let resolved_out = out != alt;
                let bound = if resolved_out { scheme.min(DOCUMENT) } else { scheme.max_device() };
                // A retained view may outlive a scheme's range. The blocked direction stays put;
                // a click back toward the range must still zoom in its actual direction.
                let beyond = if resolved_out { bound * 0.5 } else { bound * 2.0 };
                let recovering = if resolved_out { scheme.max_device() * 2.0 } else { scheme.min(DOCUMENT) * 0.5 };
                for (device_zoom, stays) in [(bound, true), (beyond, true), (recovering, false)] {
                    let options = zoom_receipt_options(|options| options.animated_zoom = animated);
                    let mut rig = ZoomReceiptRig::new(out, options, 1.0, false);
                    rig.fixture.root_value(scheme);
                    let mut view = rig.view.get().expect("the canvas ran");
                    view.zoom = CanvasView::points_per_unit(device_zoom, rig.fixture.ctx().pixels_per_point());
                    rig.view.set(Some(view));
                    rig.fixture.hold(Modifiers { alt, ..Modifiers::NONE }).settle();
                    let before = rig.view.get();
                    let before_zoom = rig.zoom();
                    let at = rig.press();
                    rig.fixture.frame(vec![pointer::release(at)]).idle(if stays { 3 } else { 30 });
                    if stays {
                        assert_eq!(rig.view.get(), before, "the bounded clicked view stays exactly where it was");
                    } else {
                        assert_ne!(rig.view.get(), before, "the opposite direction can return a retained view toward its range");
                        assert_eq!(rig.zoom() < before_zoom, resolved_out, "recovery never reverses the resolved click direction");
                    }
                    assert_eq!(&*rig.steps.borrow(), &[resolved_out], "the selected click still supplies exactly one resolved peer-step intent");
                    let peer_zoom = scheme.device(50.0);
                    let peer_step = scheme.step(peer_zoom, if rig.steps.borrow()[0] { -1 } else { 1 }, DOCUMENT);
                    assert_ne!(peer_step, peer_zoom, "an unbounded peer can take its own rung independently of the source bound");
                }
            }
        }
    }
}

#[trial]
fn a_zoom_steps_temporary_origin_is_latched_at_the_press() {
    for out in [false, true] {
        for (pressed_temporary, released_temporary) in [(false, true), (true, false)] {
            let options = zoom_receipt_options(|options| options.animated_zoom = false);
            let mut rig = ZoomReceiptRig::new(out, options, 4.0, false);
            let before = rig.zoom();
            rig.temporary.set(pressed_temporary);
            let at = rig.press();
            rig.temporary.set(released_temporary);
            rig.fixture.frame(vec![pointer::release(at)]).idle(3);
            assert_ne!(rig.zoom(), before, "temporary provenance never prevents the source's own zoom");
            let expected = if pressed_temporary { vec![] } else { vec![out] };
            assert_eq!(*rig.steps.borrow(), expected, "the press owns provenance even if the app's semantic state changes before release");
        }
    }
}

#[trial]
fn momentary_and_stand_in_zoom_clicks_change_the_source_without_reporting_a_selected_step() {
    let options = zoom_receipt_options(|options| options.animated_zoom = false);
    for (mods, out) in [(Modifiers::ALT, true), (Modifiers::COMMAND, false)] {
        let mut momentary = ZoomReceiptRig::new(false, options, 4.0, false);
        let before = momentary.zoom();
        let at = momentary.centre();
        momentary.fixture.hold(mods).frame(vec![pointer::moved(at), key_press(Key::Space, mods)]);
        momentary.fixture.frame(vec![pointer::press(at)]).frame(vec![pointer::release(at)]).idle(3);
        assert_ne!(momentary.zoom(), before, "the actual Space chord zooms the source");
        assert_eq!(momentary.zoom() < before, out, "Alt+Space zooms out; Command+Space zooms in");
        assert!(momentary.steps.borrow().is_empty(), "the momentary tool is not the selected Zoom");
    }

    let mut stand_in = ZoomReceiptRig::new(false, options, 4.0, true);
    let before = stand_in.zoom();
    stand_in.fixture.hold(Modifiers::COMMAND);
    let at = stand_in.press();
    stand_in.fixture.hold(Modifiers::NONE).frame(vec![pointer::release(at)]).idle(3);
    assert!(stand_in.zoom() > before, "the Command stand-in retains its gesture after the modifier is released");
    assert!(stand_in.steps.borrow().is_empty(), "a Zoom stand-in is not the selected tool");
}

#[trial]
fn held_scrubby_and_rectangle_zoom_change_the_view_without_discrete_step_receipts() {
    let mut options = NavigationOptions::default();
    let mut held = ZoomReceiptRig::new(false, options, 4.0, false);
    let before = held.zoom();
    let at = held.press();
    held.fixture.advance(0.8).frame(vec![]);
    assert!(held.zoom() > before, "the real animated hold has started zooming before release");
    held.fixture.frame(vec![pointer::release(at)]).idle(3);
    assert!(held.steps.borrow().is_empty(), "the release of an active hold is no click step");

    options.animated_zoom = false;
    for scrubby in [false, true] {
        options.scrubby_zoom = scrubby;
        let mut rig = ZoomReceiptRig::new(false, options, 1.0, false);
        let before = rig.zoom();
        let at = rig.press();
        let to = at + Vec2::new(100.0, 70.0);
        rig.fixture.frame(vec![pointer::moved(at + Vec2::new(50.0, 35.0))]).frame(vec![pointer::moved(to)]);
        rig.fixture.frame(vec![pointer::release(to)]).idle(3);
        assert_ne!(rig.zoom(), before, "the real scrub or rectangle changed zoom (Scrubby Zoom: {scrubby})");
        assert!(rig.steps.borrow().is_empty(), "neither kind of drag is a click step");
    }
}

#[trial]
fn wheel_and_fit_commands_change_the_view_without_selected_zoom_step_receipts() {
    let options = zoom_receipt_options(|options| {
        options.animated_zoom = false;
        options.wheel = craft_ui::canvas::WheelScheme::Zoom;
    });
    let mut rig = ZoomReceiptRig::new(false, options, 4.0, false);
    let at = rig.press();
    rig.fixture.frame(vec![pointer::release(at)]);
    assert_eq!(&*rig.steps.borrow(), &[false], "the focus click is a real selected-tool step");
    rig.steps.borrow_mut().clear();
    let before = rig.zoom();
    rig.fixture.frame(vec![pointer::wheel(-120.0)]).idle(3);
    assert_ne!(rig.zoom(), before, "the real canvas wheel route zoomed");
    assert!(rig.steps.borrow().is_empty(), "wheel zoom is no selected-tool click");
    let before = rig.zoom();
    assert!(craft_ui::runtime::commands::fire(
        rig.fixture.ctx(),
        craft_ui::canvas::ViewCommands::FitOnScreen,
        craft_ui::runtime::commands::FireSource::Menu
    ));
    rig.fixture.frame(vec![]).idle(3);
    assert_ne!(rig.zoom(), before, "the real canvas Fit on Screen command ran");
    assert!(rig.steps.borrow().is_empty(), "a canvas command is no selected-tool click");
}

#[trial]
fn a_zoom_release_without_a_valid_press_or_document_reports_no_step() {
    let options = zoom_receipt_options(|options| options.animated_zoom = false);
    let mut no_press = ZoomReceiptRig::new(false, options, 4.0, false);
    let at = no_press.centre();
    no_press.fixture.frame(vec![pointer::moved(at), pointer::release(at)]).idle(3);
    assert!(no_press.steps.borrow().is_empty(), "an unmatched release is not a bounded click");

    let mut no_document = ZoomReceiptRig::with_document(false, options, 4.0, false, None);
    let at = no_document.press();
    no_document.fixture.frame(vec![pointer::release(at)]).idle(3);
    assert!(no_document.steps.borrow().is_empty(), "a press with no document cannot request peer steps");
}

#[trial]
fn a_selected_zoom_click_without_an_applicable_scheme_rung_is_not_a_bound() {
    let options = zoom_receipt_options(|options| options.animated_zoom = false);
    let mut rig = ZoomReceiptRig::new(true, options, 4.0, false);
    let scheme = zoom_receipt_scheme(|scheme| {
        scheme.rungs = &[];
        scheme.floor = craft_behavior::ZoomFloor::Fixed(0.25);
    });
    rig.fixture.root_value(scheme).settle();
    let before = rig.view.get();
    let at = rig.press();
    rig.fixture.frame(vec![pointer::release(at)]).idle(3);
    assert_eq!(rig.view.get(), before, "there is no lower rung, although the source is above the floor");
    assert!(rig.steps.borrow().is_empty(), "not every no-step result is a valid directional bound");
}

#[trial]
fn invalid_or_nonfinite_zoom_schemes_do_not_report_selected_clicks() {
    let options = zoom_receipt_options(|options| options.animated_zoom = false);
    for scheme in [
        zoom_receipt_scheme(|scheme| scheme.rungs = &[f64::NAN]),
        zoom_receipt_scheme(|scheme| scheme.rungs = &[0.0]),
        zoom_receipt_scheme(|scheme| scheme.max = f64::NAN),
        zoom_receipt_scheme(|scheme| scheme.max = f64::INFINITY),
        zoom_receipt_scheme(|scheme| scheme.floor = craft_behavior::ZoomFloor::Fixed(f64::NAN)),
        zoom_receipt_scheme(|scheme| scheme.floor = craft_behavior::ZoomFloor::ShorterSide(f64::NAN)),
    ] {
        let mut rig = ZoomReceiptRig::new(false, options, 4.0, false);
        rig.fixture.root_value(scheme).settle();
        let at = rig.press();
        rig.fixture.frame(vec![pointer::release(at)]).idle(3);
        assert!(rig.steps.borrow().is_empty(), "malformed scheme data cannot masquerade as a bounded selected click");
    }
}

/// What a tool whose result arrives after its press says.
const REFUSED: &str = "The layer is locked";

/// A tool that announces on its press and keeps the waker the host lends, never the context.
#[derive(Default)]
struct Announcer {
    waker: Option<craft_ui::runtime::egui::repaint::Waker>,
}

impl CanvasTool for Announcer {
    fn press(&mut self, _: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        cx.announce(REFUSED, craft_ui::contract::Politeness::Polite);
        self.waker = cx.waker();
        ToolAction::Done
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, _: &mut ToolContext<'_>) {}

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the announcer's form")
    }
}

/// Guards a tool keeping the first frame's context to wake the UI and announce: the host lends a waker of the
/// canvas's window and says what the tool announces through the window's status.
#[trial]
fn a_tool_announces_through_the_host_and_keeps_a_waker() {
    let mut fixture = ToolFixture::new("Document", Announcer::default());
    let at = fixture.canvas().rect.center();
    fixture.press_at(at).release_at(at);
    assert!(fixture.tool().waker.is_some(), "the host lends the tool a waker");
    let tree = fixture.fixture().tree();
    let said = tree.with_role(Role::STATUS).into_iter().filter_map(|status| tree.name_of(status)).any(|name| name.starts_with(REFUSED));
    assert!(said, "the tool's announcement reaches the window's status");
}

/// What a tool says when the app cancels its gesture.
const DROPPED: &str = "The stroke was dropped";

/// A tool that holds a gesture from its press and, cancelled, announces and keeps the waker the host lends.
#[derive(Default)]
struct CancelAnnouncer {
    waker: Option<craft_ui::runtime::egui::repaint::Waker>,
}

impl CanvasTool for CancelAnnouncer {
    fn press(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) -> ToolAction {
        ToolAction::Claimed
    }

    fn drag(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn release(&mut self, _: &ToolPointer, _: &mut ToolContext<'_>) {}

    fn cancel(&mut self, _: CancelReason, cx: &mut ToolContext<'_>) {
        cx.announce(DROPPED, craft_ui::contract::Politeness::Polite);
        self.waker = cx.waker();
    }

    fn paint(&self, _: &Draw<'_>, _: &ToolContext<'_>) {}

    fn command_form(&self) -> ToolPath {
        ToolPath::Command("the cancel announcer's form")
    }
}

/// Guards the app's cancel of a gesture dropping what the tool says and the waker it keeps: the cancel lends a waker
/// and says the tool's announcement through the window's status, as the canvas's own run does.
#[trial]
fn a_tool_cancelled_by_the_app_announces_and_keeps_a_waker() {
    let mut fixture = ToolFixture::new("Document", CancelAnnouncer::default());
    let from = fixture.canvas().center();
    fixture.press_at(from);
    let (ctx, id) = (fixture.fixture().ctx().clone(), fixture.canvas_id());
    assert!(ToolHost::new().cancel(&ctx, id, &mut *fixture.tool_mut(), CancelReason::Dismissed).cancelled, "a gesture was running");
    fixture.release_at(from);
    assert!(fixture.tool().waker.is_some(), "the cancel lends the tool a waker");
    let tree = fixture.fixture().tree();
    let said = tree.with_role(Role::STATUS).into_iter().filter_map(|status| tree.name_of(status)).any(|name| name.contains(DROPPED));
    assert!(said, "the tool's announcement in its cancel reaches the window's status");
}

/// A stable, modifier-qualified region is recorded before either the key or the pointer arrives.
fn primary_alt_region_fixture() -> (ToolFixture<RegionRecorder>, Rc<RefCell<craft_behavior::geometry::CropBox>>, Rc<Cell<bool>>) {
    let crop = Rc::new(RefCell::new(craft_behavior::geometry::CropBox::upright(craft_behavior::kurbo::Rect::new(100.0, 80.0, 300.0, 220.0))));
    let value = Rc::clone(&crop);
    let hovered = Rc::new(Cell::new(false));
    let seen = Rc::clone(&hovered);
    let region = ToolRegion::polygon(vec![Point::new(85.0, 65.0), Point::new(115.0, 65.0), Point::new(115.0, 95.0), Point::new(85.0, 95.0)])
        .primary_modifiers(Mods::ALT);
    let tool = RegionRecorder { region, recorder: Recorder::default() };
    let fixture = ToolFixture::with_view(
        "Qualified document",
        tool,
        |rect| CanvasView::new(rect, Point::new(200.0, 150.0), 1.0),
        move |ui, body| {
            let out = CropOverlay::new("Qualified crop", Bind::bound(&mut *value.borrow_mut())).show_at(ui, body.rect);
            seen.set(out.hovered.is_some());
        },
    );
    (fixture, crop, hovered)
}

struct RegionRecorder {
    region: ToolRegion,
    recorder: Recorder,
}

impl CanvasTool for RegionRecorder {
    fn regions(&self) -> Vec<ToolRegion> {
        vec![self.region.clone()]
    }
    fn press(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) -> ToolAction {
        self.recorder.press(pointer, cx)
    }
    fn drag(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.recorder.drag(pointer, cx);
    }
    fn release(&mut self, pointer: &ToolPointer, cx: &mut ToolContext<'_>) {
        self.recorder.release(pointer, cx);
    }
    fn cancel(&mut self, reason: CancelReason, cx: &mut ToolContext<'_>) {
        self.recorder.cancel(reason, cx);
    }
    fn paint(&self, draw: &Draw<'_>, cx: &ToolContext<'_>) {
        self.recorder.paint(draw, cx);
    }
    fn command_form(&self) -> ToolPath {
        self.recorder.command_form()
    }
}

fn raw_button(at: Pos2, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers }
}

#[trial]
fn a_qualified_region_takes_a_same_batch_alt_click_without_an_earlier_modifier_pass() {
    for alt_released_before_button in [false, true] {
        let (mut fixture, crop, _) = primary_alt_region_fixture();
        let before = *crop.borrow();
        let at = fixture.fixture().by_label("Crop corner, top left").expect("the corner is shown").rect.center();
        let mut events = vec![Event::ModifiersChanged(Modifiers::ALT), pointer::moved(at), raw_button(at, true, Modifiers::ALT)];
        if alt_released_before_button {
            events.push(Event::ModifiersChanged(Modifiers::NONE));
        }
        events.push(raw_button(at, false, if alt_released_before_button { Modifiers::NONE } else { Modifiers::ALT }));
        events.push(Event::ModifiersChanged(Modifiers::NONE));
        fixture.fixture().frame(events).settle();
        let tool = fixture.tool();
        assert_eq!(tool.recorder.count(Call::Press), 1, "released Alt first: {alt_released_before_button}");
        assert_eq!(tool.recorder.count(Call::Release), 1);
        assert_eq!(*crop.borrow(), before, "the covered control receives no edit");
    }
}

#[trial]
fn a_qualified_region_keeps_ordinary_and_other_modified_presses_on_the_control() {
    for mods in [Modifiers::NONE, Modifiers::ALT | Modifiers::SHIFT, Modifiers::ALT | Modifiers::CTRL] {
        let (mut fixture, crop, _) = primary_alt_region_fixture();
        let before = *crop.borrow();
        let at = fixture.fixture().by_label("Crop corner, top left").expect("the corner is shown").rect.center();
        fixture.fixture().hold(mods).frame(vec![Event::ModifiersChanged(mods), pointer::moved(at), raw_button(at, true, mods)]);
        fixture.move_to(at + Vec2::new(30.0, 20.0)).release_at(at + Vec2::new(30.0, 20.0));
        assert_eq!(fixture.tool().recorder.count(Call::Press), 0, "{mods:?}: the exact qualifier refuses other chords");
        if mods == Modifiers::NONE {
            assert_ne!(*crop.borrow(), before, "an ordinary drag still edits the covered control");
        }
    }
}

#[trial]
fn a_qualified_regions_hover_follows_held_modifiers_and_returns_to_the_control() {
    let (mut fixture, _, hovered) = primary_alt_region_fixture();
    let at = fixture.fixture().by_label("Crop corner, top left").expect("the corner is shown").rect.center();
    fixture.fixture().hold(Modifiers::NONE).frame(vec![pointer::moved(at)]).settle();
    assert!(hovered.get(), "the stable region does not hide ordinary control hover");
    fixture.fixture().hold(Modifiers::ALT).frame(vec![Event::ModifiersChanged(Modifiers::ALT)]).settle();
    assert!(!hovered.get(), "the matching region owns Alt hover");
    fixture.fixture().hold(Modifiers::NONE).frame(vec![Event::ModifiersChanged(Modifiers::NONE)]).settle();
    assert!(hovered.get(), "releasing Alt restores ordinary hover without a press");
    assert_eq!(fixture.tool().recorder.count(Call::Press), 0);
}

#[trial]
fn a_qualified_regions_started_drag_keeps_its_owner_after_alt_is_released() {
    let (mut fixture, crop, _) = primary_alt_region_fixture();
    let before = *crop.borrow();
    let at = fixture.fixture().by_label("Crop corner, top left").expect("the corner is shown").rect.center();
    fixture.fixture().hold(Modifiers::ALT).frame(vec![
        Event::ModifiersChanged(Modifiers::ALT),
        pointer::moved(at),
        raw_button(at, true, Modifiers::ALT),
    ]);
    fixture.fixture().hold(Modifiers::NONE).frame(vec![Event::ModifiersChanged(Modifiers::NONE)]);
    fixture.move_to(at + Vec2::new(90.0, 60.0)).release_at(at + Vec2::new(90.0, 60.0));
    let tool = fixture.tool();
    assert_eq!(tool.recorder.count(Call::Press), 1);
    assert!(tool.recorder.count(Call::Drag) > 0);
    assert_eq!(tool.recorder.count(Call::Release), 1);
    assert_eq!(*crop.borrow(), before);
}

#[trial]
fn a_qualified_region_does_not_steal_a_controls_drag_when_alt_is_pressed_later() {
    let (mut fixture, crop, _) = primary_alt_region_fixture();
    let before = *crop.borrow();
    let at = fixture.fixture().by_label("Crop corner, top left").expect("the corner is shown").rect.center();
    fixture.fixture().hold(Modifiers::NONE).frame(vec![pointer::moved(at), raw_button(at, true, Modifiers::NONE)]);
    fixture.fixture().hold(Modifiers::ALT).frame(vec![Event::ModifiersChanged(Modifiers::ALT)]);
    fixture.move_to(at + Vec2::new(30.0, 20.0)).release_at(at + Vec2::new(30.0, 20.0));
    assert_eq!(fixture.tool().recorder.count(Call::Press), 0);
    assert_ne!(*crop.borrow(), before, "the control that received the ordinary press finishes its drag");
}

/// Where a point at x = 96 lands in the release call, with a guide at x = 100: a press with no modifiers, then a
/// button-up carrying `at_release` while `held` is what the window holds in that frame. A button event that names
/// no modifiers carries the held ones, so a differing button-up names its own.
fn release_snap_with(held: Modifiers, at_release: Modifiers) -> Option<f64> {
    let log = Log::default();
    let mut targets = SnapTargets::new();
    targets.add(SnapTarget::new(Axis::Y, 100.0, SnapKind::Guide));
    let mut main = Probe::new("main", &log);
    main.release_snap = Some(0.0);
    let mut rig = Rig::new(main, &log, Some(Snap::new(Arc::new(targets), SnapOptions::default())));
    let at = rig.centre();
    rig.fixture.frame(vec![pointer::moved(at), pointer::press(at)]);
    rig.fixture.hold(held).frame(vec![Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed: false, modifiers: at_release }]);
    rig.main.borrow().release_snap
}

// Control is the suspend key on every OS: Ctrl elsewhere, the Control key on macOS.
#[trial]
fn a_release_snaps_with_the_modifiers_of_the_button_up() {
    assert_eq!(release_snap_with(Modifiers::CTRL, Modifiers::SHIFT), Some(100.0), "Control is held but the button-up did not carry it");
    assert_eq!(release_snap_with(Modifiers::NONE, Modifiers::CTRL), Some(96.0), "Control down at the release suspends snapping");
}

#[trial]
fn a_move_delivered_with_the_button_up_snaps_with_its_modifiers() {
    assert_eq!(move_snaps_with_button_up(false), [100.0], "Control is held but the button-up did not carry it");
}

#[trial]
fn a_later_button_up_in_the_pass_keeps_the_move_on_the_gesture_modifiers() {
    assert_eq!(move_snaps_with_button_up(true), [100.0], "the secondary button came up after the gesture's button");
}

/// The stand-in's key goes down and the button comes up with Control in the pass that starts the drag: the stand-in is
/// chosen by the held key, and the selected tool's release at the hand-off snaps with the button-up's modifiers.
#[trial]
fn a_hand_off_in_the_pass_of_the_button_up_releases_with_its_modifiers() {
    let log = Log::default();
    let mut targets = SnapTargets::new();
    targets.add(SnapTarget::new(Axis::Y, 100.0, SnapKind::Guide));
    let mut main = Probe::new("main", &log);
    main.release_snap = Some(0.0);
    let mut rig = Rig::new(main, &log, Some(Snap::new(Arc::new(targets), SnapOptions::default())));
    rig.alt.borrow_mut().takes_over = true;
    let at = rig.centre();
    let to = at + Vec2::new(20.0, 0.0);
    rig.fixture.frame(vec![pointer::moved(at), pointer::press(at)]);
    let up = Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::CTRL };
    rig.fixture.hold(Modifiers::ALT).frame(vec![pointer::moved(to), up]);
    assert!(rig.calls().iter().any(|call| call == "alt press"), "the held Alt hands the drag over: {:?}", rig.calls());
    assert_eq!(rig.main.borrow().release_snap, Some(96.0), "the button-up carried Control, which suspends snapping");
}

/// Where the drag calls of a tool that takes every move snap x = 96, with a guide at x = 100, when a move and a
/// button-up without Control arrive in one pass with Control held. With `secondary`, the secondary button is down during
/// the gesture and comes up last in that pass.
fn move_snaps_with_button_up(secondary: bool) -> Vec<f64> {
    let log = Log::default();
    let mut targets = SnapTargets::new();
    targets.add(SnapTarget::new(Axis::Y, 100.0, SnapKind::Guide));
    let mut main = Probe::new("main", &log);
    main.every_move = true;
    main.release_snap = Some(0.0);
    let mut rig = Rig::new(main, &log, Some(Snap::new(Arc::new(targets), SnapOptions::default())));
    let at = rig.centre();
    let to = at + Vec2::new(20.0, 0.0);
    rig.fixture.frame(vec![pointer::moved(at), pointer::press(at)]);
    let up = Event::PointerButton { pos: to, button: egui::PointerButton::Primary, pressed: false, modifiers: Modifiers::SHIFT };
    let mut events = vec![pointer::moved(to), up];
    if secondary {
        rig.fixture.frame(vec![pointer::secondary(at, true)]);
        events.push(pointer::secondary(to, false));
    }
    rig.main.borrow_mut().drag_snaps.clear();
    rig.fixture.hold(Modifiers::CTRL).frame(events);
    rig.main.borrow().drag_snaps.clone()
}
