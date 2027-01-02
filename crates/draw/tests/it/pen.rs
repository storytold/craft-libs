//! The Pen and the Curvature Pen: anchors, handles, keys, Auto Add/Delete, the close cue and the tool's access
//! node, driven through `ToolFixture`.

use craft_behavior::geometry::{SnapKind, SnapOptions, SnapTarget, SnapTargets};
use craft_behavior::kurbo::{CubicBez, Line, ParamCurveNearest as _, Point, Vec2 as DocVec};
use craft_behavior::{Axis, CanvasView, EditEvent};
use craft_draw::ui::pen::{EditSubpath, Knot, MAX_ANCHORS, PathOptionsSettings, PenDraft, PenEnd, PenEvent, PenMode, PenShape, PenTool};
use craft_ui::canvas::Snap;
use craft_ui::testing::{ToolFixture, trial};
use egui::{Event, Modifiers, PointerButton, Pos2, Rect, vec2};

/// The document point drawn at the middle of the canvas: the canvas shows (0, 0) to (400, 300) at zoom 1.
const MIDDLE: Point = Point::new(200.0, 150.0);

fn view_of(room: Rect) -> CanvasView {
    CanvasView::new(room, MIDDLE, 1.0)
}

/// A pen on a canvas, with the events it reported so far.
struct Pen {
    fixture: ToolFixture<PenTool>,
    view: fn(Rect) -> CanvasView,
    log: Vec<PenEvent>,
}

fn pen() -> Pen {
    pen_with(PenTool::new(), view_of)
}

fn pen_with(tool: PenTool, view: fn(Rect) -> CanvasView) -> Pen {
    Pen { fixture: ToolFixture::with_view("Pen", tool, view, |_, _| {}), view, log: Vec::new() }
}

fn button(at: Pos2, pressed: bool, modifiers: Modifiers) -> Event {
    Event::PointerButton { pos: at, button: PointerButton::Primary, pressed, modifiers }
}

fn doc(x: f64, y: f64) -> Point {
    Point::new(x, y)
}

impl Pen {
    fn sync(&mut self) {
        let events = self.fixture.tool_mut().take_events();
        self.log.extend(events);
    }

    /// The screen point of the document point `(x, y)`.
    fn at(&self, x: f64, y: f64) -> Pos2 {
        (self.view)(self.fixture.canvas().rect).to_screen(doc(x, y))
    }

    fn press(&mut self, at: Pos2, modifiers: Modifiers) {
        self.fixture.fixture().hold(modifiers);
        self.fixture.fixture().frame(vec![Event::PointerMoved(at)]);
        self.fixture.fixture().frame(vec![button(at, true, modifiers)]);
        self.sync();
    }

    fn move_to(&mut self, at: Pos2, modifiers: Modifiers) {
        self.fixture.fixture().hold(modifiers);
        self.fixture.fixture().frame(vec![Event::PointerMoved(at)]);
        self.sync();
    }

    fn release(&mut self, at: Pos2, modifiers: Modifiers) {
        self.fixture.fixture().frame(vec![button(at, false, modifiers)]);
        self.fixture.fixture().hold(Modifiers::NONE);
        self.fixture.fixture().frame(Vec::new());
        self.sync();
    }

    /// Space goes down or up.
    fn space(&mut self, down: bool) {
        let key = Event::Key { key: egui::Key::Space, physical_key: None, pressed: down, repeat: false, modifiers: Modifiers::NONE };
        self.fixture.fixture().frame(vec![key]);
        self.sync();
    }

    fn click(&mut self, at: Pos2, modifiers: Modifiers) {
        self.press(at, modifiers);
        self.release(at, modifiers);
    }

    fn click_doc(&mut self, x: f64, y: f64) {
        let at = self.at(x, y);
        self.click(at, Modifiers::NONE);
    }

    /// A drag over several frames: press, two moves, release.
    fn drag(&mut self, from: Pos2, to: Pos2, modifiers: Modifiers) {
        self.press(from, modifiers);
        self.move_to(from.lerp(to, 0.5), modifiers);
        self.move_to(to, modifiers);
        self.release(to, modifiers);
    }

    /// The draft as the host holds it: the last value the pen reported, empty once it finished.
    fn draft(&self) -> EditSubpath {
        let mut now = EditSubpath::default();
        for event in &self.log {
            match event {
                PenEvent::Edit(EditEvent::Update { value, .. }) => now = value.clone(),
                PenEvent::Edit(EditEvent::Commit { after, .. }) => now = after.clone(),
                PenEvent::Finished(_) => now = EditSubpath::default(),
                _ => {}
            }
        }
        now
    }

    /// The path the last `Commit` filed.
    fn filed(&self) -> Option<EditSubpath> {
        self.log.iter().rev().find_map(|event| match event {
            PenEvent::Edit(EditEvent::Commit { after, .. }) => Some(after.clone()),
            _ => None,
        })
    }

    fn kinds(&self) -> Vec<&'static str> {
        self.log
            .iter()
            .map(|event| match event {
                PenEvent::Edit(EditEvent::Begin { .. }) => "begin",
                PenEvent::Edit(EditEvent::Update { .. }) => "update",
                PenEvent::Edit(EditEvent::Commit { .. }) => "commit",
                PenEvent::Edit(EditEvent::Cancel { .. }) => "cancel",
                PenEvent::Edit(_) => "other",
                PenEvent::Finished(_) => "finished",
                PenEvent::Resumed(..) => "resumed",
            })
            .collect()
    }

    /// A draft of three corner anchors at (60, 60), (160, 60), (160, 160).
    fn three() -> Pen {
        let mut pen = pen();
        for (x, y) in [(60.0, 60.0), (160.0, 60.0), (160.0, 160.0)] {
            pen.click_doc(x, y);
        }
        pen
    }
}

#[trial]
fn pen_arrows_nudge_the_last_anchor_and_handles_inside_the_drawing_gesture() {
    let mut p = pen_with(PenTool::new(), |room| CanvasView::new(room, MIDDLE, 2.0));
    p.click_doc(100.0, 100.0);
    p.click_doc(140.0, 100.0);
    let (from, to) = (p.at(180.0, 140.0), p.at(205.0, 145.0));
    p.drag(from, to, Modifiers::NONE);
    let before = p.draft();
    let knot = before.knots[2];
    assert_ne!(knot.anchor, knot.out_ctrl, "the last anchor has a handle");
    let events = p.log.len();
    p.fixture.fixture().key(egui::Key::ArrowRight, Modifiers::NONE);
    p.fixture.fixture().key(egui::Key::ArrowUp, Modifiers::SHIFT);
    p.sync();
    let moved = p.draft();
    let last = moved.knots[2];
    assert_eq!(&moved.knots[..2], &before.knots[..2]);
    assert_eq!(last.anchor - knot.anchor, DocVec::new(1.0, -10.0));
    assert_eq!(last.in_ctrl - last.anchor, knot.in_ctrl - knot.anchor);
    assert_eq!(last.out_ctrl - last.anchor, knot.out_ctrl - knot.anchor);
    assert_eq!(last.smooth, knot.smooth);
    assert!(!moved.closed);
    assert!(matches!(p.kinds()[events..], ["update", "update"]));

    p.fixture.fixture().key(egui::Key::Enter, Modifiers::NONE);
    p.sync();
    assert_eq!(p.filed().as_ref(), Some(&moved));
    assert_eq!(p.kinds().into_iter().filter(|kind| *kind == "commit").count(), 1);
}

/// The Curvature Pen's arrow keys move the anchor pressed last with its handles, and nothing is solved again; after
/// Backspace the last anchor is theirs, and an anchor of the path the draft carries on is never moved.
#[trial]
fn curvature_arrows_nudge_the_pressed_anchor_without_solving_the_curve_again() {
    let mut p = pen();
    p.fixture.tool_mut().mode(PenMode::Curvature);
    for (x, y) in [(60.0, 160.0), (120.0, 60.0), (200.0, 160.0), (280.0, 60.0), (120.0, 60.0)] {
        p.click_doc(x, y);
    }
    let mut want = p.draft();
    assert_eq!(want.knots.len(), 4, "the last click took an anchor");
    p.fixture.fixture().key(egui::Key::ArrowDown, Modifiers::NONE);
    p.fixture.fixture().key(egui::Key::ArrowDown, Modifiers::SHIFT);
    p.sync();
    let by = DocVec::new(0.0, 11.0);
    let nudge = |knot: &mut Knot, by: DocVec| {
        knot.anchor += by;
        knot.in_ctrl += by;
        knot.out_ctrl += by;
    };
    nudge(&mut want.knots[1], by);
    assert_eq!(p.draft(), want);
    p.click_doc(120.0, 71.0);
    assert_eq!(p.draft(), want, "a click on an anchor solves nothing either");

    p.fixture.fixture().key(egui::Key::Backspace, Modifiers::NONE);
    p.sync();
    let mut want = p.draft();
    assert_eq!(want.knots.len(), 3);
    p.fixture.fixture().key(egui::Key::ArrowRight, Modifiers::NONE);
    p.sync();
    nudge(&mut want.knots[2], DocVec::new(1.0, 0.0));
    assert_eq!(p.draft(), want, "the last anchor after Backspace");

    p.fixture.tool_mut().kept(3);
    p.fixture.fixture().key(egui::Key::ArrowRight, Modifiers::NONE);
    p.sync();
    assert_eq!(p.draft(), want, "a carried anchor stays");
}

#[trial]
fn pen_arrows_leave_empty_foreign_and_pressed_drafts_alone() {
    let mut p = pen();
    p.fixture.fixture().key(egui::Key::ArrowLeft, Modifiers::NONE);
    p.sync();
    assert!(p.log.is_empty());

    let from = p.at(100.0, 100.0);
    p.press(from, Modifiers::NONE);
    let held = p.draft();
    p.fixture.fixture().key(egui::Key::ArrowLeft, Modifiers::NONE);
    p.sync();
    assert_eq!(p.draft(), held);
    p.release(from, Modifiers::NONE);

    let draft = p.draft();
    p.fixture.tool_mut().draft(Some(PenDraft::Foreign(&draft)));
    p.fixture.fixture().key(egui::Key::ArrowLeft, Modifiers::NONE);
    p.sync();
    assert_eq!(p.draft(), draft);
}

#[trial]
fn a_press_on_the_first_anchor_closes_the_path_on_release_with_or_without_a_drag() {
    let mut pen = Pen::three();
    let first = pen.at(60.0, 60.0);
    pen.press(first, Modifiers::NONE);
    assert!(!pen.draft().closed, "closes on release");
    pen.release(first, Modifiers::NONE);
    let done = pen.filed().expect("commit");
    assert!(pen.kinds().ends_with(&["commit", "finished"]), "{:?}", pen.kinds());
    assert!(done.closed && done.knots.len() == 3 && done.knots[0] == Knot::corner(doc(60.0, 60.0)));

    let mut pen = Pen::three();
    let first = pen.at(60.0, 60.0);
    pen.drag(first, first + vec2(-30.0, 20.0), Modifiers::NONE);
    let done = pen.filed().expect("commit");
    assert!(done.closed);
    // The in handle goes opposite the pointer; the corner's out handle stays retracted, so the first segment is
    // still straight.
    assert_eq!(done.knots[0], Knot::new(doc(60.0, 60.0), doc(90.0, 40.0), doc(60.0, 60.0), false));
    assert!(done.is_straight(0), "the first segment keeps its shape");
    assert_eq!(done.knots.len(), 3, "no anchor added");
}

/// A pen holding the open draft `knots`, handed in by the host.
fn handed(knots: Vec<Knot>) -> Pen {
    let mut pen = pen();
    let draft = EditSubpath::new(knots, false);
    pen.fixture.tool_mut().draft(Some(PenDraft::Own(&draft)));
    pen.fixture.fixture().settle();
    pen.sync();
    pen
}

/// Three anchors whose first, at (60, 60), is `first`.
fn handed_from(first: Knot) -> Pen {
    handed(vec![first, Knot::corner(doc(160.0, 60.0)), Knot::corner(doc(160.0, 160.0))])
}

/// A corner first anchor with its out handle pulled out: a close drag shapes the closing segment only.
#[trial]
fn a_close_drag_on_a_corner_first_anchor_keeps_the_first_segment() {
    let start = Knot::new(doc(60.0, 60.0), doc(60.0, 60.0), doc(100.0, 40.0), false);
    let mut pen = handed_from(start);
    let before = EditSubpath::new(vec![start, Knot::corner(doc(160.0, 60.0))], false);
    let first = pen.at(60.0, 60.0);
    pen.drag(first, first + vec2(-30.0, 20.0), Modifiers::NONE);
    let done = pen.filed().expect("commit");
    assert!(done.closed);
    assert_eq!(done.knots[0], Knot::new(doc(60.0, 60.0), doc(90.0, 40.0), doc(100.0, 40.0), false));
    assert_eq!(done.segment(0), before.segment(0), "the first segment keeps its shape");
}

/// A smooth first anchor: the out handle turns to stay in line with the in handle and keeps its length.
#[trial]
fn a_close_drag_on_a_smooth_first_anchor_turns_its_out_handle_at_its_length() {
    let mut pen = handed_from(Knot::smooth(doc(60.0, 60.0), doc(100.0, 60.0)));
    let first = pen.at(60.0, 60.0);
    pen.drag(first, first + vec2(0.0, 30.0), Modifiers::NONE);
    let knot = pen.filed().expect("commit").knots[0];
    assert_eq!(knot, Knot::new(doc(60.0, 60.0), doc(60.0, 30.0), doc(60.0, 100.0), true));
}

/// A close drag that comes back onto a smooth first anchor retracts the closing handle and leaves the out handle as
/// it was.
#[trial]
fn a_close_drag_back_onto_a_smooth_first_anchor_leaves_its_out_handle() {
    let mut pen = handed_from(Knot::smooth(doc(60.0, 60.0), doc(100.0, 60.0)));
    let first = pen.at(60.0, 60.0);
    pen.press(first, Modifiers::NONE);
    pen.move_to(first + vec2(0.0, 30.0), Modifiers::NONE);
    pen.move_to(first, Modifiers::NONE);
    pen.release(first, Modifiers::NONE);
    let knot = pen.filed().expect("commit").knots[0];
    assert_eq!(knot, Knot::new(doc(60.0, 60.0), doc(60.0, 60.0), doc(100.0, 60.0), true));
}

/// ⌥ during a close drag makes the first anchor a corner: the in handle still follows, the out handle stays where the
/// drag left it.
#[trial]
fn alt_during_a_close_drag_stops_the_out_handle() {
    let mut pen = handed_from(Knot::smooth(doc(60.0, 60.0), doc(100.0, 60.0)));
    let first = pen.at(60.0, 60.0);
    pen.press(first, Modifiers::NONE);
    pen.move_to(first + vec2(0.0, 30.0), Modifiers::NONE);
    assert_eq!(pen.draft().knots[0].out_ctrl, doc(60.0, 100.0));
    pen.move_to(first + vec2(30.0, 0.0), Modifiers::ALT);
    pen.release(first + vec2(30.0, 0.0), Modifiers::ALT);
    let knot = pen.filed().expect("commit").knots[0];
    assert_eq!(knot, Knot::new(doc(60.0, 60.0), doc(30.0, 60.0), doc(60.0, 100.0), false));
}

/// A click on a smooth first anchor closes with the closing segment's handle retracted and the anchor a corner.
#[trial]
fn a_closing_click_on_a_smooth_first_anchor_retracts_the_closing_handle() {
    let mut pen = handed_from(Knot::smooth(doc(60.0, 60.0), doc(100.0, 60.0)));
    let first = pen.at(60.0, 60.0);
    pen.click(first, Modifiers::NONE);
    let done = pen.filed().expect("commit");
    assert!(done.closed);
    assert_eq!(done.knots[0], Knot::new(doc(60.0, 60.0), doc(60.0, 60.0), doc(100.0, 60.0), false));
    assert!(done.is_straight(2), "the closing segment arrives straight");
}

/// Space during a close drag on a corner first anchor moves it with both handles; the drag that follows, with or
/// without ⌥, keeps the out handle where Space moved it.
#[trial]
fn space_during_a_close_drag_moves_the_out_handle_with_the_anchor() {
    for mods in [Modifiers::NONE, Modifiers::ALT] {
        let mut pen = handed_from(Knot::new(doc(60.0, 60.0), doc(60.0, 60.0), doc(100.0, 40.0), false));
        let first = pen.at(60.0, 60.0);
        pen.press(first, Modifiers::NONE);
        pen.move_to(first + vec2(-30.0, 20.0), Modifiers::NONE);
        pen.space(true);
        pen.move_to(first + vec2(-20.0, 20.0), mods);
        let moved = Knot::new(doc(70.0, 60.0), doc(100.0, 40.0), doc(110.0, 40.0), false);
        assert_eq!(pen.draft().knots[0], moved, "everything took the 10 points of travel");
        pen.space(false);
        pen.move_to(first + vec2(-20.0, 30.0), mods);
        pen.release(first + vec2(-20.0, 30.0), mods);
        let knot = pen.filed().expect("commit").knots[0];
        assert_eq!(knot, Knot::new(doc(70.0, 60.0), doc(100.0, 30.0), doc(110.0, 40.0), false), "{mods:?}");
    }
}

#[trial]
fn space_during_a_close_drag_uses_the_current_alt_state_on_release() {
    for smooth in [false, true] {
        for start_mods in [Modifiers::NONE, Modifiers::ALT] {
            for end_mods in [Modifiers::NONE, Modifiers::ALT] {
                let mut pen = handed_from(Knot::new(doc(60.0, 60.0), doc(20.0, 60.0), doc(100.0, 60.0), smooth));
                let first = pen.at(60.0, 60.0);
                pen.press(first, Modifiers::NONE);
                pen.move_to(first + vec2(0.0, 30.0), start_mods);
                let before = pen.draft().knots[0];
                pen.space(true);
                let end = first + vec2(10.0, 30.0);
                pen.move_to(end, end_mods);
                pen.release(end, end_mods);
                let done = pen.filed().expect("close drag commits while Space is held");
                assert!(done.closed);
                let expected = Knot::new(
                    before.anchor + craft_behavior::kurbo::Vec2::new(10.0, 0.0),
                    before.in_ctrl + craft_behavior::kurbo::Vec2::new(10.0, 0.0),
                    before.out_ctrl + craft_behavior::kurbo::Vec2::new(10.0, 0.0),
                    smooth && !end_mods.alt,
                );
                assert_eq!(done.knots[0], expected, "{smooth} {start_mods:?} {end_mods:?}");
                pen.space(false);
                pen.click_doc(220.0, 200.0);
                assert_eq!(pen.draft().knots.len(), 1);
                assert!(!pen.draft().knots[0].smooth);
            }
        }
    }
}

/// ⇧ during a close drag turns the closing segment's handle to the nearest 45° ray.
#[trial]
fn shift_during_a_close_drag_turns_the_closing_handle_to_45_degrees() {
    let mut pen = handed_from(Knot::new(doc(60.0, 60.0), doc(60.0, 60.0), doc(100.0, 40.0), false));
    let first = pen.at(60.0, 60.0);
    pen.drag(first, first + vec2(-30.0, 4.0), Modifiers::SHIFT);
    let knot = pen.filed().expect("commit").knots[0];
    let v = knot.in_ctrl - knot.anchor;
    assert!(v.x > 0.0 && v.y.abs() < 1e-9, "opposite the pointer, on the horizontal ray: {v:?}");
    assert_eq!(knot.out_ctrl, doc(100.0, 40.0), "the corner's out handle stays");
}

/// In Corners mode a close press leaves a handed-in first anchor's handles as they were.
#[trial]
fn a_corners_pen_close_leaves_the_first_anchors_handles() {
    let start = Knot::smooth(doc(60.0, 60.0), doc(100.0, 60.0));
    let mut pen = handed_from(start);
    pen.fixture.tool_mut().mode(PenMode::Corners);
    let first = pen.at(60.0, 60.0);
    pen.click(first, Modifiers::NONE);
    let done = pen.filed().expect("commit");
    assert!(done.closed);
    assert_eq!(done.knots[0], start);
}

/// A closing click interrupted before its release (a tool switch) leaves the path open and its first anchor's handles
/// as they were.
#[trial]
fn an_interrupted_closing_click_leaves_the_first_anchor() {
    let start = Knot::smooth(doc(60.0, 60.0), doc(100.0, 60.0));
    let mut pen = handed_from(start);
    let first = pen.at(60.0, 60.0);
    pen.press(first, Modifiers::NONE);
    assert_eq!(pen.draft().knots[0].in_ctrl, doc(60.0, 60.0), "the press retracts the closing handle");
    let (ctx, id) = (pen.fixture.fixture().ctx().clone(), pen.fixture.canvas_id());
    assert!(craft_ui::canvas::ToolHost::new().switch_from(&ctx, id, &mut *pen.fixture.tool_mut()), "the canvas has run");
    pen.sync();
    let filed = pen.filed().expect("the switch files the draft");
    assert!(!filed.closed);
    assert_eq!(filed.knots[0], start);
}

#[trial]
fn a_closed_shape_pen_closes_and_submits_only_with_its_minimum_anchors() {
    let make = || {
        let mut tool = PenTool::new();
        tool.shape(PenShape::closed(3));
        pen_with(tool, view_of)
    };
    let mut p = make();
    p.click_doc(60.0, 60.0);
    p.click_doc(160.0, 60.0);
    p.fixture.fixture().key(egui::Key::Enter, Modifiers::NONE);
    p.sync();
    assert_eq!(p.draft().knots.len(), 2);
    p.click_doc(60.0, 60.0);
    assert_eq!(p.draft().knots.len(), 3);
    for close_by_key in [false, true] {
        let mut p = make();
        for (x, y) in [(60.0, 60.0), (160.0, 60.0), (160.0, 160.0)] {
            p.click_doc(x, y);
        }
        if close_by_key {
            p.fixture.fixture().key(egui::Key::Enter, Modifiers::NONE);
            p.sync();
        } else {
            p.click_doc(60.0, 60.0);
        }
        assert!(p.filed().expect("closed commit").closed);
        assert!(matches!(p.log.last(), Some(PenEvent::Finished(PenEnd::Closed))));
    }
    for count in [2, 3] {
        let mut p = make();
        for (x, y) in [(60.0, 60.0), (160.0, 60.0), (160.0, 160.0)].into_iter().take(count) {
            p.click_doc(x, y);
        }
        p.fixture.fixture().key(egui::Key::Escape, Modifiers::NONE);
        p.sync();
        if count == 3 {
            assert!(p.filed().expect("closed commit").closed);
        } else {
            assert!(p.log.iter().any(|e| matches!(e, PenEvent::Edit(EditEvent::Cancel { .. }))));
        }
    }
}

/// A tool switch through the host ends the pen's open draft as the pen documents for a host change: a closed-shape
/// draft with its minimum anchors is filed closed, and one short of them is dropped.
#[trial]
fn a_tool_switch_commits_a_closed_shape_draft_with_its_minimum_anchors() {
    for count in [3, 2] {
        let mut tool = PenTool::new();
        tool.shape(PenShape::closed(3));
        let mut p = pen_with(tool, view_of);
        for (x, y) in [(60.0, 60.0), (160.0, 60.0), (160.0, 160.0)].into_iter().take(count) {
            p.click_doc(x, y);
        }
        assert!(p.filed().is_none(), "the draft is still open before the switch");
        let (ctx, id) = (p.fixture.fixture().ctx().clone(), p.fixture.canvas_id());
        assert!(craft_ui::canvas::ToolHost::new().switch_from(&ctx, id, &mut *p.fixture.tool_mut()), "the canvas has run");
        p.sync();
        if count == 3 {
            let filed = p.filed().expect("the switch files the draft");
            assert!(filed.closed && filed.knots.len() == 3, "{filed:?}");
        } else {
            assert!(p.filed().is_none(), "a draft short of its anchors is not filed");
        }
        assert!(p.log.iter().any(|event| matches!(event, PenEvent::Finished(_))), "the draft is over: {:?}", p.kinds());
    }
}

#[trial]
fn a_corners_pen_drag_leaves_no_handles() {
    let mut tool = PenTool::new();
    tool.mode(PenMode::Corners);
    let mut p = pen_with(tool, view_of);
    let from = p.at(60.0, 60.0);
    p.drag(from, from + vec2(30.0, 20.0), Modifiers::NONE);
    let knot = p.draft().knots[0];
    assert_eq!((knot.in_ctrl, knot.out_ctrl), (knot.anchor, knot.anchor));
    p.click_doc(160.0, 60.0);
    p.click_doc(60.0, 60.0);
    assert!(p.filed().expect("closed commit").closed);
}

/// A Corners pen pulls no handle on any drag: not on the last anchor (which retracts its out handle) and not on the
/// first, which closes the path.
#[trial]
fn a_corners_pen_drag_on_an_end_anchor_pulls_no_handle() {
    let corners = || {
        let mut tool = PenTool::new();
        tool.mode(PenMode::Corners);
        let mut p = pen_with(tool, view_of);
        for (x, y) in [(60.0, 60.0), (160.0, 60.0), (160.0, 160.0)] {
            p.click_doc(x, y);
        }
        p
    };
    let mut p = corners();
    let last = p.at(160.0, 160.0);
    p.drag(last, last + vec2(30.0, 20.0), Modifiers::NONE);
    let knot = p.draft().knots[2];
    assert_eq!((knot.in_ctrl, knot.out_ctrl), (knot.anchor, knot.anchor), "a drag on the last anchor pulls no handle");

    let mut p = corners();
    let first = p.at(60.0, 60.0);
    p.drag(first, first + vec2(-30.0, 20.0), Modifiers::NONE);
    let done = p.filed().expect("closed commit");
    assert!(done.closed);
    let knot = done.knots[0];
    assert_eq!((knot.in_ctrl, knot.out_ctrl), (knot.anchor, knot.anchor), "a closing drag pulls no handle");
}

// Over the first anchor of an open draft the Pen's cursor carries the close badge (#4596); over the last anchor and
// over empty canvas it does not.
#[trial]
fn the_cursor_has_the_close_badge_only_over_the_first_anchor() {
    use craft_behavior::{Cursor, CursorBadge, PaintedCursor};
    let mut pen = Pen::three();
    let mut badge_at = |x: f64, y: f64, modifiers: Modifiers| {
        let at = pen.at(x, y);
        pen.move_to(at, modifiers);
        pen.fixture.fixture().frame(Vec::new());
        match craft_ui::runtime::cursor::current(pen.fixture.fixture().ctx()) {
            Some(Cursor::Painted(PaintedCursor::Tool { badge, .. })) => badge,
            other => panic!("the Pen shows its own cursor: {other:?}"),
        }
    };
    assert_eq!(badge_at(60.0, 60.0, Modifiers::NONE), Some(CursorBadge::Close), "over the first anchor");
    assert_eq!(badge_at(60.0, 60.0, Modifiers::ALT), Some(CursorBadge::Close), "Alt does not change the Pen's close action");
    assert_eq!(badge_at(300.0, 250.0, Modifiers::NONE), None, "over empty canvas");
    assert_eq!(badge_at(160.0, 160.0, Modifiers::NONE), None, "the last anchor does not close");
    assert_eq!(badge_at(60.0, 60.0, Modifiers::NONE), Some(CursorBadge::Close), "back on the first anchor");
}

#[trial]
fn remove_last_waits_for_a_press_that_is_still_down() {
    let mut pen = Pen::three();
    let at = pen.at(260.0, 160.0);
    pen.press(at, Modifiers::NONE);
    assert!(!pen.fixture.tool_mut().remove_last(), "the press is held");
    pen.release(at, Modifiers::NONE);
    assert_eq!(pen.draft().knots.len(), 4);
    assert!(pen.fixture.tool_mut().remove_last());
    pen.sync();
    assert_eq!(pen.draft().knots.len(), 3, "one request removes one anchor");
}

// Delete and the host's Undo agree: both take back the last anchor of the selected tool's draft, and both leave a
// draft kept for another tool (`PenDraft::Foreign`) to the app, whether it was handed in kept or became another
// tool's while open.
#[trial]
fn delete_and_undo_agree_on_whose_anchors_they_take_back() {
    let mut drawn = Pen::three();
    drawn.fixture.fixture().key(egui::Key::Delete, Modifiers::NONE);
    drawn.sync();
    assert_eq!(drawn.draft().knots.len(), 2);
    let open = drawn.draft();
    drawn.fixture.tool_mut().draft(Some(PenDraft::Foreign(&open)));
    drawn.fixture.fixture().key(egui::Key::Delete, Modifiers::NONE);
    assert!(!drawn.fixture.tool_mut().remove_last(), "Undo is the app's");
    drawn.sync();
    assert_eq!(drawn.draft().knots.len(), 2, "the key is the app's");

    let mut pen = pen();
    let kept = EditSubpath::new(vec![Knot::corner(doc(60.0, 60.0)), Knot::corner(doc(160.0, 60.0)), Knot::corner(doc(160.0, 160.0))], false);
    pen.fixture.tool_mut().draft(Some(PenDraft::Foreign(&kept)));
    pen.fixture.fixture().settle();
    pen.fixture.fixture().key(egui::Key::Delete, Modifiers::NONE);
    assert!(!pen.fixture.tool_mut().remove_last());
    pen.sync();
    assert_eq!(pen.kinds(), ["begin"], "a kept draft loses no anchor to either");
    pen.fixture.tool_mut().draft(Some(PenDraft::Own(&kept)));
    pen.click_doc(260.0, 160.0);
    pen.fixture.fixture().key(egui::Key::Delete, Modifiers::NONE);
    pen.sync();
    assert_eq!(pen.draft(), kept, "back with its tool, Delete takes back the added anchor");
    pen.click_doc(260.0, 160.0);
    assert!(pen.fixture.tool_mut().remove_last());
    pen.sync();
    assert_eq!(pen.draft(), kept, "and so does Undo");
}

#[trial]
fn a_quick_drag_in_one_frame_pulls_the_handles() {
    let mut pen = pen();
    pen.click_doc(60.0, 60.0);
    let (from, to) = (pen.at(160.0, 60.0), pen.at(160.0, 60.0) + vec2(40.0, 30.0));
    pen.fixture.fixture().frame_through(vec![
        Event::PointerMoved(from),
        button(from, true, Modifiers::NONE),
        Event::PointerMoved(to),
        button(to, false, Modifiers::NONE),
    ]);
    pen.sync();
    assert_eq!(pen.draft().knots[1], Knot::smooth(doc(160.0, 60.0), doc(200.0, 90.0)));
}

/// The two direction lines of the anchor being placed are drawn in the path's colour, the colour of its outline, with
/// the theme's line and with a Path Options colour (#22368 in storytold/photocraft: they were white).
#[trial]
fn the_direction_lines_are_drawn_in_the_path_colour() {
    for color in [None, Some([230, 110, 20])] {
        let options: PathOptionsSettings = serde_json::from_value(serde_json::json!({ "color": color })).expect("the Path Options read");
        let mut tool = PenTool::new();
        tool.path_options(options);
        let mut pen = pen_with(tool, view_of);
        pen.click_doc(60.0, 60.0);
        let (anchor, out, back) = (pen.at(160.0, 100.0), pen.at(200.0, 140.0), pen.at(120.0, 60.0));
        pen.drag(anchor, out, Modifiers::NONE);
        pen.move_to(pen.at(380.0, 20.0), Modifiers::NONE);
        let shapes = pen.fixture.fixture().frame_shapes();
        let lines: Vec<&egui::epaint::PathShape> =
            shapes.iter().filter_map(|shape| if let egui::Shape::Path(p) = shape { Some(p) } else { None }).collect();
        let colour = |p: &egui::epaint::PathShape| match p.stroke.color {
            egui::epaint::ColorMode::Solid(c) => Some(c),
            _ => None,
        };
        let near = |a: Pos2, b: Pos2| a.distance(b) < 0.5;
        let start = pen.at(60.0, 60.0);
        let outline = lines.iter().find(|p| p.points.len() > 2 && p.points.first().is_some_and(|&p0| near(p0, start))).expect("the path's outline");
        for end in [out, back] {
            let line = lines
                .iter()
                .find(|p| p.points.len() == 2 && near(p.points[0], anchor) && near(p.points[1], end))
                .unwrap_or_else(|| panic!("{color:?}: a direction line to {end:?}"));
            assert_eq!(colour(line), colour(outline), "{color:?}: the direction line to {end:?} takes the outline's colour");
        }
    }
}

/// The colours painted in the shapes centred on `at` (fills and strokes of rects and circles).
fn colours_at(shapes: &[egui::Shape], at: Pos2) -> Vec<egui::Color32> {
    let mut out = Vec::new();
    for shape in shapes {
        let (centre, fill, stroke) = match shape {
            egui::Shape::Rect(r) => (r.rect.center(), r.fill, r.stroke.color),
            egui::Shape::Circle(c) => (c.center, c.fill, c.stroke.color),
            _ => continue,
        };
        if centre.distance(at) < 0.5 {
            out.extend([fill, stroke].into_iter().filter(|c| c.a() > 0));
        }
    }
    out
}

/// The contrast of the (premultiplied) colour `c` laid over the opaque `backdrop`, against that backdrop.
fn contrast_over(c: egui::Color32, backdrop: u8) -> f64 {
    let over = |v: u8| v.saturating_add(((255 - u16::from(c.a())) * u16::from(backdrop) / 255) as u8);
    let shown = craft_theme::Rgba::rgb(over(c.r()), over(c.g()), over(c.b()));
    craft_theme::contrast_ratio(shown, craft_theme::Rgba::rgb(backdrop, backdrop, backdrop))
}

/// The anchors and the direction handles' ends being drawn show on a white canvas, in every built-in theme light and
/// dark: each has a colour that stands out 3:1 from white (storytold/photocraft#22332: white marks with a thin accent
/// rim vanished on a white canvas under a light accent). The white ones (all but the last anchor, filled in the accent)
/// still stand out 3:1 from a black canvas.
#[trial]
fn the_anchors_and_handle_ends_show_on_a_white_canvas() {
    for theme in craft_theme::builtins() {
        for mode in [craft_theme::Mode::Light, craft_theme::Mode::Dark] {
            let mut pen = pen();
            pen.fixture.fixture().theme_id(theme.id.clone()).theme(mode, craft_theme::Contrast::Standard).settle();
            pen.click_doc(60.0, 60.0);
            let (anchor, out, back) = (pen.at(160.0, 100.0), pen.at(200.0, 140.0), pen.at(120.0, 60.0));
            pen.drag(anchor, out, Modifiers::NONE);
            pen.move_to(pen.at(380.0, 20.0), Modifiers::NONE);
            let shapes = pen.fixture.fixture().frame_shapes();
            for at in [pen.at(60.0, 60.0), anchor, out, back] {
                let colours = colours_at(&shapes, at);
                assert!(!colours.is_empty(), "{} {mode:?}: a mark at {at:?}", theme.id.as_str());
                let backdrops: &[u8] = if at == anchor { &[255] } else { &[255, 0] };
                for &backdrop in backdrops {
                    let best = colours.iter().map(|&c| contrast_over(c, backdrop)).fold(0.0, f64::max);
                    assert!(
                        best >= 3.0,
                        "{} {mode:?}: the mark at {at:?} stands out from a canvas of {backdrop} only {best:.2}:1 ({colours:?})",
                        theme.id.as_str()
                    );
                }
            }
        }
    }
}

/// The radii and fills of the circles centred on `at`.
fn circles_at(shapes: &[egui::Shape], at: Pos2) -> Vec<(f32, egui::Color32)> {
    shapes
        .iter()
        .filter_map(|shape| if let egui::Shape::Circle(c) = shape { Some(c) } else { None })
        .filter(|c| c.center.distance(at) < 0.5)
        .map(|c| (c.radius, c.fill))
        .collect()
}

/// The out handle end of the anchor before the last, which the Pen shows while drawing so ⌥ can take it, shows on a
/// white canvas as the last anchor's handle ends do: some colour of it stands out 3:1 from white, and the filled
/// handle circle is still drawn inside that ring, in every built-in theme light and dark (storytold/photocraft#22332).
#[trial]
fn the_out_handle_end_of_the_anchor_before_the_last_shows_on_a_white_canvas() {
    for theme in craft_theme::builtins() {
        for mode in [craft_theme::Mode::Light, craft_theme::Mode::Dark] {
            let mut pen = pen();
            pen.fixture.fixture().theme_id(theme.id.clone()).theme(mode, craft_theme::Contrast::Standard).settle();
            pen.click_doc(60.0, 60.0);
            let (anchor, out) = (pen.at(160.0, 100.0), pen.at(200.0, 140.0));
            pen.drag(anchor, out, Modifiers::NONE);
            pen.click_doc(300.0, 60.0);
            pen.move_to(pen.at(380.0, 20.0), Modifiers::NONE);
            let shapes = pen.fixture.fixture().frame_shapes();
            let colours = colours_at(&shapes, out);
            assert!(!colours.is_empty(), "{} {mode:?}: the handle end of the anchor before the last is drawn", theme.id.as_str());
            let best = colours.iter().map(|&c| contrast_over(c, 255)).fold(0.0, f64::max);
            assert!(best >= 3.0, "{} {mode:?}: the handle end stands out from a white canvas only {best:.2}:1 ({colours:?})", theme.id.as_str());
            let circles = circles_at(&shapes, out);
            let outer = circles.iter().map(|&(r, _)| r).fold(0.0, f32::max);
            assert!(
                circles.iter().any(|&(r, fill)| r < outer - 0.5 && fill.a() > 0),
                "{} {mode:?}: a filled handle circle is drawn inside the handle end's ring ({circles:?})",
                theme.id.as_str()
            );
        }
    }
}

/// The painted runs of `shapes` with more than two points (outlines, not direction lines) whose last point is `end`.
fn runs_ending_at(shapes: &[egui::Shape], end: Pos2) -> Vec<Vec<Pos2>> {
    shapes
        .iter()
        .filter_map(|shape| if let egui::Shape::Path(p) = shape { Some(p) } else { None })
        .filter(|p| p.points.len() > 2 && p.points.last().is_some_and(|last| last.distance(end) < 0.5))
        .map(|p| p.points.clone())
        .collect()
}

/// While a press on the first anchor is dragged to shape the closing curve, the closing segment into the first anchor
/// is drawn, shaped by the drag, before the release closes the path (storytold/photocraft#22332).
#[trial]
fn a_drag_on_the_first_anchor_previews_the_closing_segment() {
    let mut pen = Pen::three();
    let first = pen.at(60.0, 60.0);
    pen.press(first, Modifiers::NONE);
    pen.move_to(first + vec2(-30.0, 20.0), Modifiers::NONE);
    let shapes = pen.fixture.fixture().frame_shapes();
    let one = runs_ending_at(&shapes, first);
    assert!(!one.is_empty(), "an outline runs back into the first anchor while the drag is held");
    pen.move_to(first + vec2(20.0, -40.0), Modifiers::NONE);
    let shapes = pen.fixture.fixture().frame_shapes();
    let two = runs_ending_at(&shapes, first);
    assert!(!two.is_empty(), "and still does as the drag moves");
    assert_ne!(one, two, "the closing segment follows the drag");
    assert!(!pen.draft().closed, "the path itself closes on release");
}

// ---- the rubber band: the segment the next click adds ----

/// A pen with Path Options' Rubber Band on.
fn banded() -> PenTool {
    let options: PathOptionsSettings = serde_json::from_value(serde_json::json!({ "rubberBand": true })).expect("the Path Options read");
    let mut tool = PenTool::new();
    tool.path_options(options);
    tool
}

/// The rubber band painted in the next frame: the end points of its dashes, as document points.
fn band(pen: &mut Pen) -> Vec<Point> {
    let shapes = pen.fixture.fixture().frame_shapes();
    let view = (pen.view)(pen.fixture.canvas().rect);
    shapes
        .iter()
        .filter_map(|shape| if let egui::Shape::LineSegment { points, .. } = shape { Some(*points) } else { None })
        .flatten()
        .map(|p| view.to_doc(p))
        .collect()
}

/// `band` lies on the segment `segment` (within 0.6 units), starts at its start and reaches its end to within a dash
/// and a gap.
fn assert_band_is(band: &[Point], segment: CubicBez, what: &str) {
    assert!(!band.is_empty(), "{what}: a rubber band is drawn");
    for &p in band {
        let off = segment.nearest(p, 1e-6).distance_sq.sqrt();
        assert!(off < 0.6, "{what}: the dash point ({:.2}, {:.2}) is {off:.2} off the segment {segment:?}", p.x, p.y);
    }
    let near = |end: Point| band.iter().map(|p| p.distance(end)).fold(f64::INFINITY, f64::min);
    assert!(near(segment.p0) < 0.6, "{what}: the band starts on the last anchor");
    assert!(near(segment.p3) < 12.0, "{what}: the band reaches the end, within a dash and a gap ({:.2})", near(segment.p3));
}

/// The largest distance of a point of `band` from the straight line between the ends of `segment`.
fn bend(band: &[Point], segment: CubicBez) -> f64 {
    let chord = Line::new(segment.p0, segment.p3);
    band.iter().map(|&p| chord.nearest(p, 1e-6).distance_sq.sqrt()).fold(0.0, f64::max)
}

/// After a dragged anchor the next click makes a curve that leaves along its out handle: the rubber band is that curve,
/// not a straight line to the pointer, and the click adds exactly the segment it showed.
#[trial]
fn the_rubber_band_is_the_curve_the_next_click_makes() {
    let mut pen = pen_with(banded(), view_of);
    pen.click_doc(60.0, 60.0);
    pen.drag(pen.at(160.0, 100.0), pen.at(200.0, 140.0), Modifiers::NONE);
    pen.move_to(pen.at(300.0, 100.0), Modifiers::NONE);
    let segment = CubicBez::new(doc(160.0, 100.0), doc(200.0, 140.0), doc(300.0, 100.0), doc(300.0, 100.0));
    let shown = band(&mut pen);
    assert_band_is(&shown, segment, "after a smooth anchor");
    assert!(bend(&shown, segment) > 10.0, "the band bends away from the straight line ({:.2})", bend(&shown, segment));

    pen.click_doc(300.0, 100.0);
    let knots = pen.draft().knots;
    assert_eq!((knots[1].out_ctrl, knots[2].in_ctrl, knots[2].anchor), (segment.p1, segment.p2, segment.p3), "the click adds that segment");
}

/// Guard test, passing before and after this change: with the last anchor a corner the rubber band stays the straight
/// line to the pointer; with Rubber Band off there is none.
#[trial]
fn after_a_corner_the_rubber_band_is_straight_and_off_draws_nothing() {
    let mut on = pen_with(banded(), view_of);
    on.click_doc(60.0, 60.0);
    on.move_to(on.at(260.0, 200.0), Modifiers::NONE);
    let segment = CubicBez::new(doc(60.0, 60.0), doc(60.0, 60.0), doc(260.0, 200.0), doc(260.0, 200.0));
    let shown = band(&mut on);
    assert_band_is(&shown, segment, "after a corner");
    assert!(bend(&shown, segment) < 0.6, "straight");

    let mut off = pen();
    off.click_doc(60.0, 60.0);
    off.move_to(off.at(260.0, 200.0), Modifiers::NONE);
    assert!(band(&mut off).is_empty(), "Rubber Band off: no band");
}

/// Over the first anchor the click closes the path, and with the Pen the closing segment arrives with the first
/// anchor's in handle retracted: the rubber band is that segment, leaving the last anchor along its out handle, and the
/// close files the segment it showed.
#[trial]
fn over_the_first_anchor_the_rubber_band_is_the_closing_segment() {
    let mut pen = pen_with(banded(), view_of);
    pen.drag(pen.at(60.0, 60.0), pen.at(100.0, 60.0), Modifiers::NONE);
    pen.click_doc(160.0, 60.0);
    pen.drag(pen.at(160.0, 160.0), pen.at(200.0, 160.0), Modifiers::NONE);
    let first = pen.at(60.0, 60.0);
    pen.move_to(first, Modifiers::NONE);
    let segment = CubicBez::new(doc(160.0, 160.0), doc(200.0, 160.0), doc(60.0, 60.0), doc(60.0, 60.0));
    let shown = band(&mut pen);
    assert_band_is(&shown, segment, "over the first anchor");
    assert!(bend(&shown, segment) > 10.0, "the band leaves along the last out handle ({:.2})", bend(&shown, segment));

    pen.click(first, Modifiers::NONE);
    let closed = pen.filed().expect("the close commits");
    assert!(closed.closed);
    assert_eq!((closed.knots[2].out_ctrl, closed.knots[0].in_ctrl), (segment.p1, segment.p2), "the close files that segment");
}

/// In Corners mode a close keeps the first anchor's in handle (a resumed path's smooth first anchor), so the band
/// over the first anchor arrives along it.
#[trial]
fn in_corners_mode_the_closing_band_arrives_along_the_first_anchors_in_handle() {
    let mut tool = banded();
    tool.mode(PenMode::Corners);
    let mut pen = pen_with(tool, view_of);
    let kept = EditSubpath::new(
        vec![Knot::smooth(doc(60.0, 60.0), doc(100.0, 60.0)), Knot::corner(doc(160.0, 60.0)), Knot::corner(doc(160.0, 160.0))],
        false,
    );
    pen.fixture.tool_mut().draft(Some(PenDraft::Own(&kept)));
    pen.fixture.fixture().settle();
    let first = pen.at(60.0, 60.0);
    pen.move_to(first, Modifiers::NONE);
    let segment = CubicBez::new(doc(160.0, 160.0), doc(160.0, 160.0), doc(20.0, 60.0), doc(60.0, 60.0));
    let shown = band(&mut pen);
    assert_band_is(&shown, segment, "Corners over the first anchor");
    assert!(bend(&shown, segment) > 3.0, "the band arrives along the in handle ({:.2})", bend(&shown, segment));

    pen.click(first, Modifiers::NONE);
    let closed = pen.filed().expect("the close commits");
    assert!(closed.closed);
    assert_eq!(closed.knots[0].in_ctrl, segment.p2, "the close keeps that handle");
}

/// ⇧ puts the band's end where a ⇧-click puts the anchor (#12893's rule: the shorter offset on a diagonal), not on
/// the 45° ray at the pointer's distance, which reached (197.9, 397.9) here.
#[trial]
fn under_shift_the_rubber_band_ends_where_the_click_puts_the_anchor() {
    let mut pen = pen_with(banded(), measured_view);
    pen.click_doc(100.0, 300.0);
    pen.move_to(pen.at(220.0, 369.0), Modifiers::SHIFT);
    let segment = CubicBez::new(doc(100.0, 300.0), doc(100.0, 300.0), doc(169.0, 369.0), doc(169.0, 369.0));
    assert_band_is(&band(&mut pen), segment, "⇧ on a 30 degree pointer");

    pen.click(pen.at(220.0, 369.0), Modifiers::SHIFT);
    assert_eq!(pen.draft().knots[1].anchor, segment.p3, "the ⇧-click puts the anchor at the band's end");
}

/// The band ends on the point the canvas snaps the pointer to, where the click puts the anchor.
#[trial]
fn the_rubber_band_ends_on_the_snapped_point() {
    let mut targets = SnapTargets::new();
    targets.add(SnapTarget::new(Axis::X, 60.0, SnapKind::Guide));
    let snap = Snap::new(std::sync::Arc::new(targets), SnapOptions::default());
    let mut pen = Pen { fixture: ToolFixture::with_snap("Pen", banded(), view_of, snap, |_, _| {}), view: view_of, log: Vec::new() };
    pen.click_doc(100.0, 60.0);
    pen.move_to(pen.at(300.0, 64.0), Modifiers::NONE);
    let segment = CubicBez::new(doc(100.0, 60.0), doc(100.0, 60.0), doc(300.0, 60.0), doc(300.0, 60.0));
    assert_band_is(&band(&mut pen), segment, "the pointer 4 units off a guide");

    pen.click(pen.at(300.0, 64.0), Modifiers::NONE);
    assert_eq!(pen.draft().knots[1].anchor, segment.p3, "the click puts the anchor on the guide");
}

/// No band where a click adds no segment: on the last anchor (the click retracts its out handle), with ⌥ on one of
/// its handles (the press grabs it) and under ⌘ (the Pen takes no press). Elsewhere under ⌥ the band shows.
#[trial]
fn no_rubber_band_where_a_click_adds_no_segment() {
    let mut pen = pen_with(banded(), view_of);
    pen.click_doc(60.0, 60.0);
    pen.drag(pen.at(160.0, 100.0), pen.at(200.0, 140.0), Modifiers::NONE);
    pen.move_to(pen.at(162.0, 101.0), Modifiers::NONE);
    assert!(band(&mut pen).is_empty(), "over the last anchor");
    pen.move_to(pen.at(200.0, 140.0), Modifiers::ALT);
    assert!(band(&mut pen).is_empty(), "⌥ over its out handle");
    pen.move_to(pen.at(300.0, 100.0), Modifiers::COMMAND);
    assert!(band(&mut pen).is_empty(), "⌘ away from the draft");
    pen.move_to(pen.at(300.0, 100.0), Modifiers::ALT);
    assert!(!band(&mut pen).is_empty(), "⌥ away from its handles");
}

/// With Auto Add/Delete on, a press on a segment of the draft inserts an anchor and adds no segment: no band there,
/// the band again away from the draft.
#[trial]
fn no_rubber_band_where_auto_add_delete_takes_the_press() {
    let mut tool = banded();
    tool.auto_add_delete(true);
    let mut pen = pen_with(tool, view_of);
    pen.click_doc(60.0, 60.0);
    pen.drag(pen.at(160.0, 100.0), pen.at(200.0, 140.0), Modifiers::NONE);
    // The middle of the first segment, (60, 60) to (160, 100) with the second anchor's in handle at (120, 60).
    pen.move_to(pen.at(95.0, 65.0), Modifiers::NONE);
    assert!(band(&mut pen).is_empty(), "over a segment Auto Add/Delete inserts into");
    pen.move_to(pen.at(300.0, 100.0), Modifiers::NONE);
    assert!(!band(&mut pen).is_empty(), "away from the draft");
}

#[trial]
fn the_pen_is_a_tool_every_canvas_accepts() {
    let mut fixture = ToolFixture::with_view("Pen", PenTool::new(), view_of, |_, _| {});
    fixture.check();
}

// With Space held mid-drag the anchor and both handles move by the pointer's travel; released, the handle follows
// the pointer again. A pass that repeats the pointer moves nothing.
#[trial]
fn space_moves_the_anchor_with_its_handles() {
    let mut pen = pen();
    pen.click_doc(60.0, 60.0);
    let from = pen.at(160.0, 60.0);
    pen.press(from, Modifiers::NONE);
    pen.move_to(from + vec2(40.0, 30.0), Modifiers::NONE);
    assert_eq!(pen.draft().knots[1], Knot::smooth(doc(160.0, 60.0), doc(200.0, 90.0)));

    pen.space(true);
    pen.move_to(from + vec2(60.0, 30.0), Modifiers::NONE);
    assert_eq!(pen.draft().knots[1], Knot::smooth(doc(180.0, 60.0), doc(220.0, 90.0)), "the anchor took the 20 points of travel");
    pen.move_to(from + vec2(60.0, 30.0), Modifiers::NONE);
    assert_eq!(pen.draft().knots[1].anchor, doc(180.0, 60.0), "a repeated pointer moves nothing");

    pen.space(false);
    pen.move_to(from + vec2(60.0, 50.0), Modifiers::NONE);
    let knot = pen.draft().knots[1];
    assert_eq!(knot.anchor, doc(180.0, 60.0));
    assert_eq!(knot.out_ctrl, doc(220.0, 110.0), "the handle follows the pointer again");
    pen.release(from + vec2(60.0, 50.0), Modifiers::NONE);
}

/// ⌥ held as the button goes up with Space down leaves a new anchor a corner, as it does without Space; its handles stay
/// where Space moved them. One let go before the button leaves the pair smooth, and a pair that ⌥ broke before Space
/// stays broken.
#[trial]
fn space_during_a_pull_uses_the_current_alt_state_on_release() {
    let (none, alt) = (Modifiers::NONE, Modifiers::ALT);
    for (before_space, during, smooth) in [
        (none, [none, none], true),
        (none, [none, alt], false),
        (none, [alt, alt], false),
        (none, [alt, none], true),
        (alt, [alt, none], false),
        (alt, [alt, alt], false),
    ] {
        let mut pen = pen();
        pen.click_doc(60.0, 60.0);
        let from = pen.at(160.0, 60.0);
        pen.press(from, none);
        pen.move_to(from + vec2(40.0, 30.0), none);
        pen.move_to(from + vec2(40.0, 50.0), before_space);
        let pulled = pen.draft().knots[1];
        pen.space(true);
        let end = from + vec2(50.0, 50.0);
        pen.move_to(end, during[0]);
        // ⌥ goes down or up in a frame of its own: a release that names no modifier carries the ones held.
        pen.move_to(end, during[1]);
        pen.release(end, during[1]);
        let by = DocVec::new(10.0, 0.0);
        let moved = Knot::new(pulled.anchor + by, pulled.in_ctrl + by, pulled.out_ctrl + by, smooth);
        assert_eq!(pen.draft().knots[1], moved, "{before_space:?} before Space, {during:?} with it");
    }
}

// A draft the host hands in as a resumed path (`kept` its anchors) gains one anchor; the first removal updates the
// draft, the next goes back to the handed-in path and ends the draft as discarded, never as an empty commit. A draft
// handed in with nothing kept (the path Undo gave back) loses its anchors one by one.
#[trial]
fn removing_a_resumed_drafts_own_anchor_restores_the_path_and_ends_the_draft() {
    let mut pen = pen();
    let own = EditSubpath::new(vec![Knot::corner(doc(60.0, 60.0)), Knot::corner(doc(160.0, 60.0))], false);
    pen.fixture.tool_mut().draft(Some(PenDraft::Own(&own))).kept(2);
    pen.fixture.fixture().settle();
    pen.sync();
    assert_eq!(pen.kinds(), ["begin"], "the handed-in draft begins its gesture at once");

    pen.click_doc(260.0, 160.0);
    assert_eq!(pen.draft().knots.len(), 3);
    assert!(pen.fixture.tool_mut().remove_last());
    pen.sync();
    assert_eq!(pen.draft(), own, "the added anchor is gone");
    assert!(pen.fixture.tool_mut().remove_last());
    pen.sync();
    assert_eq!(pen.log.last(), Some(&PenEvent::Finished(PenEnd::Discarded)));
    assert!(pen.kinds().ends_with(&["cancel", "finished"]), "{:?}", pen.kinds());
    assert!(!pen.kinds().contains(&"commit"), "no empty commit removes the path: {:?}", pen.kinds());
    assert_eq!(pen.draft(), EditSubpath::default());
}

#[trial]
fn a_handed_in_draft_with_nothing_kept_loses_its_anchors_to_undo() {
    let mut pen = pen();
    let given_back = EditSubpath::new(vec![Knot::corner(doc(60.0, 60.0)), Knot::corner(doc(160.0, 60.0)), Knot::corner(doc(160.0, 160.0))], false);
    pen.fixture.tool_mut().draft(Some(PenDraft::Own(&given_back)));
    pen.fixture.fixture().settle();
    assert!(pen.fixture.tool_mut().remove_last());
    pen.sync();
    assert_eq!(pen.draft().knots.len(), 2, "the handed-in anchors are the selected tool's to take back");
    assert!(pen.log.iter().all(|e| !matches!(e, PenEvent::Finished(_))), "the draft stays open");
}

// ---- Curvature mode ----

// Curvature mode with `kept(2)`: a handed-in draft resumes, a new click keeps knots 0 and 1's handles but bends knot
// 1's out handle, and `replace` is one `Update`, refused while a press is down.
#[trial]
fn a_curvature_resume_keeps_the_carried_knots_and_replace_updates_the_draft() {
    let mut pen = pen();
    let carried = EditSubpath::new(vec![Knot::smooth(doc(60.0, 60.0), doc(80.0, 70.0)), Knot::smooth(doc(160.0, 60.0), doc(180.0, 40.0))], false);
    {
        let mut tool = pen.fixture.tool_mut();
        tool.mode(PenMode::Curvature);
        tool.kept(2);
        tool.draft(Some(PenDraft::Own(&carried)));
    }
    pen.fixture.fixture().settle();
    pen.sync();
    assert_eq!(pen.kinds(), ["begin"]);

    pen.click_doc(260.0, 160.0);
    let draft = pen.draft();
    assert_eq!(draft.knots.len(), 3);
    assert_eq!(draft.knots[0], carried.knots[0], "the first knot keeps its handles");
    assert_eq!(draft.knots[1].anchor, carried.knots[1].anchor);
    assert_eq!(draft.knots[1].in_ctrl, carried.knots[1].in_ctrl, "the last kept knot keeps its in handle");
    assert_eq!(draft.knots[1].out_ctrl, carried.knots[1].anchor, "the last kept knot's out handle starts the new run");

    let before = pen.log.len();
    assert!(pen.fixture.tool_mut().replace(&carried));
    pen.sync();
    assert_eq!(pen.log.len(), before + 1, "one event");
    assert!(matches!(pen.log.last(), Some(PenEvent::Edit(EditEvent::Update { value, .. })) if *value == carried));

    let at = pen.at(300.0, 100.0);
    pen.press(at, Modifiers::NONE);
    let during = pen.log.len();
    assert!(!pen.fixture.tool_mut().replace(&carried), "refused while the press is down");
    pen.sync();
    assert_eq!(pen.log.len(), during);
    pen.release(at, Modifiers::NONE);
}

// The carried anchors of a resumed path keep their handles: a double click on one that is not the carried end changes
// nothing, and a press on one adds an anchor instead of moving it.
#[trial]
fn carried_anchors_are_neither_toggled_nor_grabbed() {
    let mut pen = pen();
    let carried = EditSubpath::new(
        vec![Knot::corner(doc(60.0, 60.0)), Knot::smooth(doc(160.0, 60.0), doc(180.0, 40.0)), Knot::corner(doc(160.0, 160.0))],
        false,
    );
    {
        let mut tool = pen.fixture.tool_mut();
        tool.mode(PenMode::Curvature);
        tool.kept(3);
        tool.draft(Some(PenDraft::Own(&carried)));
    }
    pen.fixture.fixture().settle();
    // The second anchor: a press on the first of a draft of three or more closes it instead.
    pen.click_doc(160.0, 60.0);
    pen.click_doc(160.0, 60.0);
    let draft = pen.draft();
    assert_eq!(draft.knots[..3], carried.knots[..], "the carried anchors keep their handles and places");
    assert!(draft.knots.len() > 3, "a press on a carried anchor adds an anchor");
}

// With a subpath to carry on, a Curvature press away from every end point reports the resume and adds its anchor to
// the carried subpath, whose anchors keep their handles.
#[trial]
fn a_curvature_press_carries_on_the_given_subpath() {
    let mut pen = pen();
    pen.fixture.tool_mut().mode(PenMode::Curvature);
    let carried = EditSubpath::new(vec![Knot::corner(doc(60.0, 60.0)), Knot::corner(doc(160.0, 60.0))], false);
    pen.fixture.tool_mut().carry_on(Some((7, craft_draw::ui::pen::KnotRef::new(0, 1), &carried)));
    pen.click_doc(300.0, 200.0);
    assert_eq!(pen.kinds().first(), Some(&"resumed"), "{:?}", pen.kinds());
    let draft = pen.draft();
    assert_eq!(draft.knots.len(), 3, "the carried anchors and the new one");
    assert_eq!((draft.knots[0], draft.knots[1].anchor), (carried.knots[0], carried.knots[1].anchor), "the carried anchors keep their places");
    assert_eq!(draft.knots[2].anchor, doc(300.0, 200.0));
}

/// Three clicks of the Curvature Pen far apart give three anchors, each click an `Update`: on its own, and with the
/// host handing the draft it holds back in before every frame, as an app's per-pass configuration does.
#[trial]
fn three_curvature_clicks_give_three_anchors() {
    for round_trip in [false, true] {
        let mut pen = pen();
        pen.fixture.tool_mut().mode(PenMode::Curvature);
        let points = [(60.0, 160.0), (160.0, 60.0), (260.0, 160.0)];
        for (n, (x, y)) in points.into_iter().enumerate() {
            let at = pen.at(x, y);
            let updates = pen.kinds().iter().filter(|kind| **kind == "update").count();
            for event in [Event::PointerMoved(at), button(at, true, Modifiers::NONE), button(at, false, Modifiers::NONE)] {
                if round_trip {
                    let held = pen.draft();
                    let mut tool = pen.fixture.tool_mut();
                    tool.mode(PenMode::Curvature).draft((!held.knots.is_empty()).then_some(PenDraft::Own(&held))).kept(0);
                }
                pen.fixture.fixture().frame(vec![event]);
                pen.sync();
            }
            let what = format!("round trip {round_trip}, click {}", n + 1);
            assert_eq!(pen.draft().knots.len(), n + 1, "{what}: {:?}", pen.kinds());
            assert!(pen.kinds().iter().filter(|kind| **kind == "update").count() > updates, "{what}: an Update");
        }
    }
}

// ---- Curvature Pen: Delete on the selected anchor (storytold/photocraft#12696) ----

/// Five anchors of a wave: A, B, C, D, E.
const WAVE: [(f64, f64); 5] = [(50.0, 140.0), (125.0, 65.0), (200.0, 140.0), (275.0, 65.0), (350.0, 140.0)];

/// A Curvature Pen with the anchors of `points` clicked in drawing order.
fn curvature_drawn(points: &[(f64, f64)]) -> Pen {
    let mut pen = pen();
    pen.fixture.tool_mut().mode(PenMode::Curvature);
    for &(x, y) in points {
        pen.click_doc(x, y);
    }
    pen
}

impl Pen {
    fn delete_key(&mut self, key: egui::Key) {
        self.fixture.fixture().key(key, Modifiers::NONE);
        self.sync();
    }
}

/// A click on an anchor of the draft shows it filled in place of the last one, and Delete and Backspace remove it: the
/// curve is the one drawn through the anchors left, in the same open gesture. The next key takes the last anchor.
#[trial]
fn delete_removes_the_clicked_curvature_anchor_and_solves_the_curve_again() {
    for key in [egui::Key::Delete, egui::Key::Backspace] {
        let mut pen = curvature_drawn(&WAVE);
        let five = pen.draft();
        let marks = |pen: &mut Pen| {
            let at = [WAVE[2], WAVE[4]].map(|(x, y)| pen.at(x, y));
            let shapes = pen.fixture.fixture().frame_shapes();
            at.map(|at| colours_at(&shapes, at))
        };
        let [open, filled] = marks(&mut pen);
        assert_ne!(open, filled, "the last anchor is the selected one");
        pen.click_doc(WAVE[2].0, WAVE[2].1);
        assert_eq!(pen.draft(), five, "a click on an anchor only selects it");
        assert_eq!(marks(&mut pen), [filled, open], "the clicked anchor shows as the selected one");

        pen.delete_key(key);
        assert_eq!(pen.draft(), curvature_drawn(&[WAVE[0], WAVE[1], WAVE[3], WAVE[4]]).draft(), "{key:?}: C is gone");
        assert!(pen.kinds().ends_with(&["update"]), "{key:?}: the draft stays open: {:?}", pen.kinds());
        pen.delete_key(key);
        assert_eq!(pen.draft(), curvature_drawn(&[WAVE[0], WAVE[1], WAVE[3]]).draft(), "{key:?}: then the last anchor");
    }
}

/// The host's Undo takes back the last anchor whichever is selected.
#[trial]
fn remove_last_takes_back_the_last_anchor_with_another_one_selected() {
    let mut pen = curvature_drawn(&WAVE);
    pen.click_doc(WAVE[2].0, WAVE[2].1);
    assert!(pen.fixture.tool_mut().remove_last());
    pen.sync();
    assert_eq!(pen.draft(), curvature_drawn(&WAVE[..4]).draft());
}

// ---- The Rubber Band preview of the Curvature mode (storytold/photocraft#12756) ----

/// What the pass painted: `Draw::dashed` breaks a dashed line into line segments, so a dash is an
/// [`egui::Shape::LineSegment`] and the draft line an [`egui::Shape::Path`].
fn painted(pen: &mut Pen) -> Vec<egui::Shape> {
    pen.fixture.fixture().frame_shapes()
}

/// The dashes among `shapes`.
fn dashes_of(shapes: &[egui::Shape]) -> Vec<[Pos2; 2]> {
    shapes
        .iter()
        .filter_map(|shape| match shape {
            egui::Shape::LineSegment { points, .. } => Some(*points),
            _ => None,
        })
        .collect()
}

/// The pen's Path Options with Rubber Band as `rubber_band`: `PathOptionsSettings` is `#[non_exhaustive]`, so an
/// outside test builds it with a functional update.
fn options_with(rubber_band: bool) -> PathOptionsSettings {
    PathOptionsSettings { rubber_band, ..PathOptionsSettings::default() }
}

/// The screen points of the cubic from `a`'s anchor over its out handle and `b`'s in handle to `b`'s anchor.
fn cubic(pen: &Pen, a: &Knot, b: &Knot) -> Vec<Pos2> {
    (0..=24)
        .map(|i| {
            let t = f64::from(i) / 24.0;
            let u = 1.0 - t;
            let (w0, w1, w2, w3) = (u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t);
            pen.at(
                a.anchor.x * w0 + a.out_ctrl.x * w1 + b.in_ctrl.x * w2 + b.anchor.x * w3,
                a.anchor.y * w0 + a.out_ctrl.y * w1 + b.in_ctrl.y * w2 + b.anchor.y * w3,
            )
        })
        .collect()
}

/// The greatest distance from a point of `curve` to the nearest of `dashes`: small when the dashes run along the
/// whole curve, a whole segment long when they leave a stretch of it out.
fn gap_along(curve: &[Pos2], dashes: &[[Pos2; 2]]) -> f32 {
    curve
        .iter()
        .map(|&p| {
            dashes
                .iter()
                .map(|[a, b]| {
                    let v = *b - *a;
                    if v.length_sq() == 0.0 { p.distance(*a) } else { p.distance(*a + v * ((p - *a).dot(v) / v.length_sq()).clamp(0.0, 1.0)) }
                })
                .fold(f32::MAX, f32::min)
        })
        .fold(0.0, f32::max)
}

/// With Rubber Band on, the preview is the whole curve the next click would make: the draft with the pointer as a
/// smooth anchor and every handle reflowed, not only the segment to the pointer.
#[trial]
fn the_curvature_rubber_band_previews_every_segment_the_next_click_re_solves() {
    let mut pen = pen();
    pen.fixture.tool_mut().mode(PenMode::Curvature).path_options(options_with(true));
    pen.click_doc(60.0, 160.0);
    pen.click_doc(160.0, 60.0);
    pen.move_to(pen.at(260.0, 160.0), Modifiers::NONE);
    let shown = dashes_of(&painted(&mut pen));
    assert!(!shown.is_empty(), "a preview runs to the pointer");
    // The click the preview promises, so the test measures the preview against the curve it shows.
    pen.click_doc(260.0, 160.0);
    let solved = pen.draft();
    assert_eq!(solved.knots.len(), 3, "the click adds the pointer as an anchor");
    let to_pointer = cubic(&pen, &solved.knots[1], &solved.knots[2]);
    let first = cubic(&pen, &solved.knots[0], &solved.knots[1]);
    assert!(gap_along(&to_pointer, &shown) < 6.0, "the segment to the pointer is previewed: {shown:?}");
    assert!(gap_along(&first, &shown) < 6.0, "the re-solved segment before it is previewed too");
}

/// Rubber Band off, the default: no preview at all from the last anchor to the pointer. The draft line and its
/// anchors still paint.
#[trial]
fn no_rubber_band_draws_no_curvature_preview() {
    let mut pen = pen();
    pen.fixture.tool_mut().mode(PenMode::Curvature);
    pen.click_doc(60.0, 160.0);
    pen.click_doc(160.0, 60.0);
    pen.move_to(pen.at(260.0, 160.0), Modifiers::NONE);
    let shapes = painted(&mut pen);
    assert!(shapes.iter().any(|shape| matches!(shape, egui::Shape::Path(_))), "the draft line still paints");
    assert!(shapes.iter().any(|shape| matches!(shape, egui::Shape::Rect(_))), "the anchors still paint");
    assert!(dashes_of(&shapes).is_empty(), "no preview while drawing: {:?}", dashes_of(&shapes));
}

/// The carried anchors of a resumed draft keep their handles, so the segments before them do not change and stay out
/// of the preview: it starts at the last carried anchor.
#[trial]
fn the_preview_of_a_carried_draft_covers_only_the_segments_that_change() {
    let mut pen = pen();
    let carried = EditSubpath::new(vec![Knot::smooth(doc(60.0, 60.0), doc(80.0, 70.0)), Knot::smooth(doc(160.0, 60.0), doc(180.0, 40.0))], false);
    {
        let mut tool = pen.fixture.tool_mut();
        tool.mode(PenMode::Curvature).path_options(options_with(true)).kept(2).draft(Some(PenDraft::Own(&carried)));
    }
    pen.fixture.fixture().settle();
    pen.sync();
    pen.move_to(pen.at(260.0, 160.0), Modifiers::NONE);
    let shown = dashes_of(&painted(&mut pen));
    assert!(!shown.is_empty(), "a preview runs to the pointer");
    pen.click_doc(260.0, 160.0);
    let solved = pen.draft();
    assert_eq!(solved.knots.len(), 3, "the carried anchors and the new one");
    assert!(gap_along(&cubic(&pen, &solved.knots[1], &solved.knots[2]), &shown) < 6.0, "the new segment is previewed");
    assert!(gap_along(&cubic(&pen, &solved.knots[0], &solved.knots[1]), &shown) > 20.0, "the carried segment keeps its shape");
}

/// Not measured with only one anchor placed: today's straight line from that anchor to the pointer, which the
/// shared setting now switches.
#[trial]
fn one_anchor_previews_the_line_to_the_pointer() {
    for rubber_band in [true, false] {
        let mut pen = pen();
        pen.fixture.tool_mut().mode(PenMode::Curvature).path_options(options_with(rubber_band));
        pen.click_doc(60.0, 160.0);
        pen.move_to(pen.at(160.0, 60.0), Modifiers::NONE);
        let shown = dashes_of(&painted(&mut pen));
        assert_eq!(!shown.is_empty(), rubber_band, "one anchor, Rubber Band {rubber_band}");
        if rubber_band {
            let line = [pen.at(60.0, 160.0), pen.at(160.0, 60.0)];
            assert!(gap_along(&line, &shown) < 6.0, "the line from the anchor to the pointer: {shown:?}");
        }
    }
}

/// The preview ends on the point the canvas snaps the pointer to, where the click puts the anchor, and every
/// re-solved segment is computed through it.
#[trial]
fn the_curvature_preview_is_computed_through_the_snapped_point() {
    let mut targets = SnapTargets::new();
    targets.add(SnapTarget::new(Axis::Y, 260.0, SnapKind::Guide));
    let snap = Snap::new(std::sync::Arc::new(targets), SnapOptions::default());
    let mut tool = PenTool::new();
    tool.mode(PenMode::Curvature).path_options(options_with(true));
    let mut pen = Pen { fixture: ToolFixture::with_snap("Pen", tool, view_of, snap, |_, _| {}), view: view_of, log: Vec::new() };
    pen.click_doc(60.0, 160.0);
    pen.click_doc(160.0, 60.0);
    pen.move_to(pen.at(255.0, 160.0), Modifiers::NONE);
    let shown = dashes_of(&painted(&mut pen));
    assert!(!shown.is_empty(), "a preview runs to the pointer");
    pen.click_doc(255.0, 160.0);
    let solved = pen.draft();
    assert_eq!(solved.knots.len(), 3, "the click adds the pointer as an anchor");
    assert_eq!(solved.knots[2].anchor, doc(260.0, 160.0), "the click puts the anchor on the guide");
    assert!(gap_along(&cubic(&pen, &solved.knots[1], &solved.knots[2]), &shown) < 3.0, "the segment to the snapped anchor is previewed");
    assert!(gap_along(&cubic(&pen, &solved.knots[0], &solved.knots[1]), &shown) < 3.0, "the re-solved segment before it is previewed");
}

/// Over an anchor of the draft a press only grabs it and a click changes nothing, so no preview shows there; away from
/// it the preview is back, and over the first anchor, where the click closes the path, it stays.
#[trial]
fn no_curvature_preview_over_an_anchor_a_press_grabs() {
    let mut pen = curvature_drawing();
    pen.fixture.tool_mut().path_options(options_with(true));
    pen.move_to(pen.at(190.0, 220.0), Modifiers::NONE);
    assert!(dashes_of(&painted(&mut pen)).is_empty(), "over the third anchor");
    pen.move_to(pen.at(191.0, 221.0), Modifiers::NONE);
    assert!(dashes_of(&painted(&mut pen)).is_empty(), "within reach of the third anchor");
    pen.move_to(pen.at(190.0, 150.0), Modifiers::NONE);
    assert!(!dashes_of(&painted(&mut pen)).is_empty(), "away from every anchor");
    pen.move_to(pen.at(40.0, 220.0), Modifiers::NONE);
    assert!(!dashes_of(&painted(&mut pen)).is_empty(), "over the first anchor, where the click closes the path");
}

/// The Pen mode keeps its own rubber band on the same option: the band from the last anchor to the pointer with
/// Rubber Band on, nothing with it off. Guard test, unchanged by this work.
#[trial]
fn the_pen_rubber_band_follows_the_same_option() {
    for rubber_band in [true, false] {
        let mut pen = pen();
        pen.fixture.tool_mut().path_options(options_with(rubber_band));
        pen.click_doc(60.0, 160.0);
        pen.click_doc(160.0, 60.0);
        pen.move_to(pen.at(260.0, 160.0), Modifiers::NONE);
        let shown = dashes_of(&painted(&mut pen));
        assert_eq!(!shown.is_empty(), rubber_band, "the Pen's band, Rubber Band {rubber_band}");
    }
}

// ---- Curvature mode: a press on a segment of the draft (photocraft#12749) ----

/// The five clicks of the ticket's drawing: A, B, C, D and E, far apart on the canvas.
const CURVE: [(f64, f64); 5] = [(40.0, 220.0), (110.0, 80.0), (190.0, 220.0), (270.0, 80.0), (350.0, 220.0)];

/// The Curvature Pen mid-drawing: the five clicks of [`CURVE`], nothing committed yet.
fn curvature_drawing() -> Pen {
    let mut pen = pen();
    pen.fixture.tool_mut().mode(PenMode::Curvature);
    for (x, y) in CURVE {
        pen.click_doc(x, y);
    }
    assert_eq!(pen.draft().knots.len(), CURVE.len(), "the five clicks drew five anchors");
    pen
}

/// Only a fresh Curvature draft's exact Alt-only first-anchor action replaces close with a corner toggle.
#[trial]
fn alt_corner_suppresses_the_curvature_close_badge_only_when_it_toggles() {
    use craft_behavior::{Cursor, CursorBadge, PaintedCursor};

    let mut fresh = curvature_drawing();
    let mut badge_at = |modifiers: Modifiers| {
        let at = fresh.at(CURVE[0].0, CURVE[0].1);
        fresh.move_to(at, modifiers);
        fresh.fixture.fixture().frame(Vec::new());
        match craft_ui::runtime::cursor::current(fresh.fixture.fixture().ctx()) {
            Some(Cursor::Painted(PaintedCursor::Tool { badge, .. })) => badge,
            other => panic!("the Curvature Pen shows its own cursor: {other:?}"),
        }
    };
    assert_eq!(badge_at(Modifiers::ALT), None, "Alt toggles this fresh draft's first anchor");
    assert_eq!(badge_at(Modifiers::NONE), Some(CursorBadge::Close), "without Alt the first anchor closes");
    assert_eq!(badge_at(Modifiers::ALT | Modifiers::SHIFT), Some(CursorBadge::Close), "Alt+Shift is not the corner-toggle action");

    let mut carried = curvature_drawing();
    carried.fixture.tool_mut().kept(CURVE.len());
    carried.fixture.fixture().settle();
    let first = carried.at(CURVE[0].0, CURVE[0].1);
    carried.move_to(first, Modifiers::ALT);
    carried.fixture.fixture().frame(Vec::new());
    assert!(
        matches!(
            craft_ui::runtime::cursor::current(carried.fixture.fixture().ctx()),
            Some(Cursor::Painted(PaintedCursor::Tool { badge: Some(CursorBadge::Close), .. }))
        ),
        "Alt on the first carried anchor still closes"
    );
}

/// At the first anchor, changing Alt changes both the preview and the action; releasing Alt restores ordinary closure.
#[trial]
fn curvature_first_anchor_alt_preview_and_dispatch_follow_modifier_changes() {
    use craft_behavior::{Cursor, CursorBadge, PaintedCursor};

    let mut pen = curvature_drawing();
    pen.fixture.tool_mut().path_options(options_with(true));
    let first = pen.at(CURVE[0].0, CURVE[0].1);

    pen.move_to(first, Modifiers::NONE);
    pen.fixture.fixture().frame(Vec::new());
    let close_mark = colours_at(&pen.fixture.fixture().frame_shapes(), first);
    assert!(
        matches!(
            craft_ui::runtime::cursor::current(pen.fixture.fixture().ctx()),
            Some(Cursor::Painted(PaintedCursor::Tool { badge: Some(CursorBadge::Close), .. }))
        ),
        "without Alt, the first anchor previews closure"
    );

    pen.move_to(first, Modifiers::ALT);
    let preview = band(&mut pen);
    assert!(!preview.is_empty(), "Alt shows the corner-edit rubber band at the first anchor");
    let edit_mark = colours_at(&pen.fixture.fixture().frame_shapes(), first);
    assert!(edit_mark.len() < close_mark.len(), "Alt removes the painted close cue while its edit preview is shown");
    pen.click(first, Modifiers::ALT);
    let toggled = pen.draft();
    assert!(!toggled.closed, "Alt dispatches the corner edit instead of closing");
    assert!(!toggled.knots[0].smooth, "the first anchor becomes a corner");
    assert_band_follows_draft(&preview, &toggled, "first-anchor Alt preview matches its dispatched edit");

    pen.move_to(first, Modifiers::NONE);
    pen.fixture.fixture().frame(Vec::new());
    assert!(
        matches!(
            craft_ui::runtime::cursor::current(pen.fixture.fixture().ctx()),
            Some(Cursor::Painted(PaintedCursor::Tool { badge: Some(CursorBadge::Close), .. }))
        ),
        "releasing Alt restores the close badge"
    );
    pen.click(first, Modifiers::NONE);
    assert_eq!(pen.log.last(), Some(&PenEvent::Finished(PenEnd::Closed)), "a plain first-anchor press still closes");
}

/// The point of the segment leaving knot `i` of `draft` at its parameter `t`: the curve the drawing shows there.
fn point_on(draft: &EditSubpath, i: usize, t: f64) -> Point {
    let (a, b) = (draft.knots[i], draft.knots[i + 1]);
    let lerp = |p: Point, q: Point| p + (q - p) * t;
    let (p01, p12, p23) = (lerp(a.anchor, a.out_ctrl), lerp(a.out_ctrl, b.in_ctrl), lerp(b.in_ctrl, b.anchor));
    lerp(lerp(p01, p12), lerp(p12, p23))
}

/// Whether two document points lie within `within` units of each other.
fn near(p: Point, q: Point, within: f64) -> bool {
    p.distance(q) <= within
}

/// The same anchor with the same handles, within a thousandth of a unit.
fn same(got: &Knot, want: &Knot) -> bool {
    got.smooth == want.smooth
        && near(got.anchor, want.anchor, 1e-3)
        && near(got.in_ctrl, want.in_ctrl, 1e-3)
        && near(got.out_ctrl, want.out_ctrl, 1e-3)
}

/// The draft the Curvature Pen leaves behind for `anchors`: every one smooth, its handles the re-solve of the run.
fn re_solved(anchors: &[Point]) -> EditSubpath {
    let mut want = EditSubpath::new(anchors.iter().map(|&a| Knot::smooth(a, a)).collect(), false);
    want.reflow_kept(0);
    want
}

/// The anchors of `draft`, in order.
fn anchors_of(draft: &EditSubpath) -> Vec<Point> {
    draft.knots.iter().map(|k| k.anchor).collect()
}

/// Asserts `draft` is one gesture with no step filed yet, and that its handles are the re-solve of its own anchors.
fn check_resolved(pen: &Pen, draft: &EditSubpath) {
    let anchors = anchors_of(draft);
    let want = re_solved(&anchors);
    for (i, (got, expected)) in draft.knots.iter().zip(&want.knots).enumerate() {
        assert!(same(got, expected), "the curve is re-solved through every anchor, knot {i}: {got:?} against {expected:?}");
    }
    assert_eq!(pen.kinds().iter().filter(|kind| **kind == "begin").count(), 1, "one gesture for the whole drawing: {:?}", pen.kinds());
    assert!(!pen.kinds().iter().any(|kind| *kind == "commit" || *kind == "finished"), "the draft stays open: {:?}", pen.kinds());
}

// The ticket's click: mid-segment on the curve being drawn inserts an anchor there, in order, and re-solves the curve.
#[trial]
fn a_curvature_press_on_a_segment_of_the_draft_inserts_an_anchor_there() {
    let mut pen = curvature_drawing();
    let before = pen.draft();
    // Half-way along the curve from B to C: the ticket's click at (328, 228) on the segment B-C.
    let on = point_on(&before, 1, 0.5);
    let at = pen.at(on.x, on.y);
    pen.click(at, Modifiers::NONE);
    let draft = pen.draft();
    let anchors = anchors_of(&draft);
    assert_eq!(anchors.len(), 6, "the press added one anchor: {anchors:?}");
    for (i, &(x, y)) in CURVE.iter().enumerate() {
        let at_knot = if i < 2 { i } else { i + 1 };
        assert!(near(doc(x, y), anchors[at_knot], 1e-6), "the {}th anchor of the drawing keeps its place at index {at_knot}: {anchors:?}", i + 1);
    }
    assert!(near(on, anchors[2], 1.0), "the new anchor sits within a pixel of the press, between B and C: {anchors:?}");
    assert!(draft.knots[2].smooth, "the inserted anchor is smooth: {:?}", draft.knots[2]);
    assert!(!near(draft.knots[1].out_ctrl, before.knots[1].out_ctrl, 1e-3), "the handles of the segment move with the re-solve");
    check_resolved(&pen, &draft);
}

// A drag that starts on a segment inserts at the press and drags the new anchor, in one gesture.
#[trial]
fn a_curvature_drag_from_a_segment_inserts_at_the_press_and_moves_the_anchor() {
    let mut pen = curvature_drawing();
    let before = pen.draft();
    let on = point_on(&before, 1, 0.5);
    let from = pen.at(on.x, on.y);
    let to = pen.at(210.0, 30.0);
    pen.drag(from, to, Modifiers::NONE);
    let draft = pen.draft();
    let anchors = anchors_of(&draft);
    assert_eq!(anchors.len(), 6, "the drag added one anchor: {anchors:?}");
    assert!(near(doc(210.0, 30.0), anchors[2], 1e-6), "the new anchor went to the release point, between B and C: {anchors:?}");
    for (i, &(x, y)) in CURVE.iter().enumerate() {
        let at_knot = if i < 2 { i } else { i + 1 };
        assert!(near(doc(x, y), anchors[at_knot], 1e-6), "the {}th anchor of the drawing keeps its place at index {at_knot}: {anchors:?}", i + 1);
    }
    check_resolved(&pen, &draft);
}

// The next click on empty canvas after the insert carries on from the last anchor of the drawing, not from the insert.
#[trial]
fn a_curvature_click_on_empty_canvas_after_a_segment_insert_carries_on_from_the_last_anchor() {
    let mut pen = curvature_drawing();
    let on = point_on(&pen.draft(), 1, 0.5);
    let at = pen.at(on.x, on.y);
    pen.click(at, Modifiers::NONE);
    let far = pen.at(300.0, 280.0);
    pen.click(far, Modifiers::NONE);
    let draft = pen.draft();
    let anchors = anchors_of(&draft);
    assert_eq!(anchors.len(), 7, "the click on empty canvas added one anchor: {anchors:?}");
    assert!(near(doc(350.0, 220.0), anchors[5], 1e-6), "E stayed the last anchor of the drawing: {anchors:?}");
    assert!(near(doc(300.0, 280.0), anchors[6], 1e-6), "the click on empty canvas appended after E: {anchors:?}");
}

// The double click keeps its meaning over a segment: the anchor lands where the press was and becomes a corner.
#[trial]
fn a_curvature_double_click_on_a_segment_places_a_corner_anchor_there_in_order() {
    let mut pen = curvature_drawing();
    let on = point_on(&pen.draft(), 1, 0.5);
    let at = pen.at(on.x, on.y);
    // Two press and release pairs in successive frames, as `ToolFixture::double_press_at` does: the second press reads
    // as a click count of 2.
    pen.fixture.fixture().frame(vec![Event::PointerMoved(at)]);
    for _ in 0..2 {
        pen.fixture.fixture().frame(vec![button(at, true, Modifiers::NONE)]);
        pen.fixture.fixture().frame(vec![button(at, false, Modifiers::NONE)]);
    }
    pen.fixture.fixture().frame(Vec::new());
    pen.sync();
    let draft = pen.draft();
    let anchors = anchors_of(&draft);
    assert_eq!(anchors.len(), 6, "the double click added one anchor: {anchors:?}");
    assert!(near(on, anchors[2], 1.0), "it sits where the press was, between B and C: {anchors:?}");
    assert!(near(doc(350.0, 220.0), anchors[5], 1e-6), "E is still the last anchor of the drawing: {anchors:?}");
    assert!(!draft.knots[2].smooth, "the second click made the inserted anchor a corner: {:?}", draft.knots[2]);
}

// A press on an anchor of the draft still grabs that anchor: the segment hit test never steals it.
#[trial]
fn a_curvature_press_on_an_anchor_of_the_draft_moves_it_and_inserts_nothing() {
    let mut pen = curvature_drawing();
    let from = pen.at(190.0, 220.0);
    let to = pen.at(210.0, 250.0);
    pen.drag(from, to, Modifiers::NONE);
    let draft = pen.draft();
    let anchors = anchors_of(&draft);
    assert_eq!(anchors.len(), 5, "a press on an anchor moves it, it inserts nothing: {anchors:?}");
    assert!(near(doc(210.0, 250.0), anchors[2], 1e-6), "the anchor under the press followed the pointer: {anchors:?}");
    assert!(near(doc(110.0, 80.0), anchors[1], 1e-6) && near(doc(270.0, 80.0), anchors[3], 1e-6), "its neighbours stayed: {anchors:?}");
}

#[trial]
fn a_fresh_curvature_path_offers_to_close_and_closes_with_two_anchors() {
    use craft_behavior::{Cursor, CursorBadge, PaintedCursor};

    fn has_close_badge(pen: &mut Pen, at: Pos2) -> bool {
        pen.move_to(at, Modifiers::NONE);
        pen.fixture.fixture().frame(Vec::new());
        matches!(
            craft_ui::runtime::cursor::current(pen.fixture.fixture().ctx()),
            Some(Cursor::Painted(PaintedCursor::Tool { badge: Some(CursorBadge::Close), .. }))
        )
    }

    let mut pen = pen();
    pen.fixture.tool_mut().mode(PenMode::Curvature);
    let first = pen.at(100.0, 270.0);
    pen.click(first, Modifiers::NONE);
    assert!(!has_close_badge(&mut pen, first));
    pen.click(first, Modifiers::NONE);
    assert!(pen.filed().is_none());
    assert_eq!(pen.draft().knots.len(), 1);

    let slop = craft_ui::testing::input::slop(pen.fixture.fixture().ctx());
    let second_x = 100.0 + f64::from(1.5 * slop);
    pen.click_doc(second_x, 270.0);
    let near_second = first + vec2(0.9 * slop, 0.0);
    assert!(!has_close_badge(&mut pen, near_second), "the closer second anchor takes the pointer in the overlap");
    pen.click(near_second, Modifiers::NONE);
    assert!(pen.filed().is_none(), "the press on the closer second anchor keeps the draft open");
    assert!(has_close_badge(&mut pen, first));
    pen.click(first, Modifiers::NONE);
    let closed = pen.filed().expect("the commit that closed the two-anchor path");
    assert!(closed.closed);
    let anchors = anchors_of(&closed);
    assert_eq!(anchors.len(), 2);
    assert!(near(anchors[0], doc(100.0, 270.0), 1e-6));
    assert!(near(anchors[1], doc(second_x, 270.0), 1e-5));
    assert_eq!(pen.log.last(), Some(&PenEvent::Finished(PenEnd::Closed)));
}

#[trial]
fn a_two_anchor_curvature_path_continued_from_an_existing_path_stays_open() {
    let mut pen = pen();
    let carried = EditSubpath::new(vec![Knot::corner(doc(60.0, 220.0)), Knot::corner(doc(190.0, 220.0))], false);
    pen.fixture.tool_mut().mode(PenMode::Curvature).draft(Some(PenDraft::Own(&carried))).kept(2);
    pen.fixture.fixture().settle();

    pen.click_doc(60.0, 220.0);
    assert!(pen.filed().is_none());
    assert!(!pen.draft().closed);
    assert_eq!(&pen.draft().knots[..2], &carried.knots[..]);
}

// A press on the first anchor of the draft closes it at once, as it did before the segment hit test.
#[trial]
fn a_curvature_press_on_the_first_anchor_of_the_draft_still_closes_it() {
    let mut pen = curvature_drawing();
    let first = pen.at(40.0, 220.0);
    pen.press(first, Modifiers::NONE);
    pen.release(first, Modifiers::NONE);
    assert!(pen.kinds().ends_with(&["commit", "finished"]), "{:?}", pen.kinds());
    let done = pen.filed().expect("the commit that closed the path");
    assert!(done.closed && done.knots.len() == 5, "{:?}", anchors_of(&done));
}

// Not measured by the ticket, so today's behaviour: a draft carried on from a selected end point (#10726) gains its
// anchor at the press, after the anchors it carried, never inside the segments it carried.
#[trial]
fn a_curvature_press_on_a_segment_of_a_carried_on_draft_appends_as_today() {
    let mut pen = pen();
    let carried = EditSubpath::new(vec![Knot::corner(doc(60.0, 220.0)), Knot::corner(doc(110.0, 80.0)), Knot::corner(doc(190.0, 220.0))], false);
    {
        let mut tool = pen.fixture.tool_mut();
        tool.mode(PenMode::Curvature);
        tool.draft(Some(PenDraft::Own(&carried))).kept(3);
    }
    pen.fixture.fixture().settle();
    let mid = pen.at(85.0, 150.0);
    pen.click(mid, Modifiers::NONE);
    let draft = pen.draft();
    let anchors = anchors_of(&draft);
    assert_eq!(anchors.len(), 4, "one anchor added: {anchors:?}");
    assert!(near(doc(85.0, 150.0), anchors[3], 1e-6), "it went last, after the carried anchors: {anchors:?}");
    assert_eq!(&draft.knots[..3], carried.knots[..].as_ref(), "the carried anchors keep their places and handles");
}

// A closed draft, a plain press on a short draft, and Shift or Alt+Shift presses still append: at the press, or with
// Shift alone where a Shift-click puts the anchor from the last one (photocraft#12751).
#[trial]
fn a_curvature_press_on_a_closed_or_short_draft_or_with_a_modifier_appends_as_today() {
    let mut kept_closed = pen();
    let closed = EditSubpath::new(
        vec![Knot::corner(doc(60.0, 60.0)), Knot::corner(doc(160.0, 60.0)), Knot::corner(doc(160.0, 160.0)), Knot::corner(doc(60.0, 160.0))],
        true,
    );
    {
        let mut tool = kept_closed.fixture.tool_mut();
        tool.mode(PenMode::Curvature);
        tool.draft(Some(PenDraft::Own(&closed)));
    }
    kept_closed.fixture.fixture().settle();
    let mid = kept_closed.at(160.0, 110.0);
    kept_closed.click(mid, Modifiers::NONE);
    let draft = kept_closed.draft();
    assert!(draft.closed, "the handed-in draft stays closed");
    assert_eq!(draft.knots.len(), 5, "one anchor added: {:?}", anchors_of(&draft));
    assert!(near(doc(160.0, 110.0), draft.knots[4].anchor, 1e-6), "it went last, as today: {:?}", anchors_of(&draft));

    let mut short = pen();
    short.fixture.tool_mut().mode(PenMode::Curvature);
    short.click_doc(60.0, 220.0);
    short.click_doc(110.0, 80.0);
    let mid = short.at(85.0, 150.0);
    short.click(mid, Modifiers::NONE);
    let anchors = anchors_of(&short.draft());
    assert_eq!(anchors.len(), 3, "a draft of two anchors has one straight segment: {anchors:?}");
    assert!(near(doc(85.0, 150.0), anchors[2], 1e-6), "the press appended, as today: {anchors:?}");

    for mods in [Modifiers::SHIFT, Modifiers::ALT | Modifiers::SHIFT] {
        let mut pen = curvature_drawing();
        let on = point_on(&pen.draft(), 1, 0.5);
        let at = pen.at(on.x, on.y);
        pen.click(at, mods);
        let draft = pen.draft();
        let anchors = anchors_of(&draft);
        assert_eq!(anchors.len(), 6, "one anchor added with {mods:?}: {anchors:?}");
        assert!(near(doc(350.0, 220.0), anchors[4], 1e-6), "E stays the fifth anchor with {mods:?}: {anchors:?}");
        if mods == Modifiers::SHIFT {
            let (dx, dy) = (anchors[5].x - anchors[4].x, anchors[5].y - anchors[4].y);
            let on_a_ray = dx.abs() < 1e-6 || dy.abs() < 1e-6 || (dx.abs() - dy.abs()).abs() < 1e-6;
            assert!(on_a_ray, "the new anchor is last, on a 0, 45 or 90 degree ray from E: {anchors:?}");
        } else {
            assert!(near(on, anchors[5], 1.0), "the new anchor is the press point, last, with {mods:?}: {anchors:?}");
        }
    }
}

#[trial]
fn curvature_alt_click_places_a_corner_and_toggles_an_existing_anchor() {
    let mut pen = curvature_drawing();
    let first = pen.at(CURVE[0].0, CURVE[0].1);
    pen.click(first, Modifiers::ALT);
    let toggled = pen.draft();
    assert!(!toggled.closed, "Alt on the first anchor toggles it instead of closing the path");
    assert_eq!(toggled.knots.len(), CURVE.len());
    assert!(!toggled.knots[0].smooth);

    let at = pen.at(365.0, 55.0);
    pen.click(at, Modifiers::ALT);
    let draft = pen.draft();
    assert_eq!(draft.knots.len(), CURVE.len() + 1);
    assert_eq!(draft.knots.last().copied(), Some(Knot::corner(doc(365.0, 55.0))));
}

#[trial]
fn curvature_alt_drag_moves_an_anchor_and_leaves_a_corner() {
    for already_corner in [false, true] {
        let mut pen = curvature_drawing();
        let from = pen.at(CURVE[2].0, CURVE[2].1);
        if already_corner {
            pen.click(from, Modifiers::ALT);
            assert!(!pen.draft().knots[2].smooth);
        }
        let to = pen.at(210.0, 170.0);
        pen.drag(from, to, Modifiers::ALT);
        let draft = pen.draft();
        assert_eq!(draft.knots.len(), CURVE.len());
        assert!(near(draft.knots[2].anchor, doc(210.0, 170.0), 1e-6));
        assert!(!draft.knots[2].smooth);
    }
}

#[trial]
fn curvature_alt_click_inserts_a_corner_on_the_hit_segment() {
    let mut pen = curvature_drawing();
    let on = point_on(&pen.draft(), 1, 0.5);
    let at = pen.at(on.x, on.y);
    pen.click(at, Modifiers::ALT);
    let draft = pen.draft();
    let anchors = anchors_of(&draft);
    assert_eq!(anchors.len(), CURVE.len() + 1);
    let prior: Vec<_> = CURVE.iter().map(|&(x, y)| doc(x, y)).collect();
    assert_eq!(&anchors[..2], &prior[..2]);
    assert_eq!(&anchors[3..], &prior[2..]);
    assert!(near(anchors[2], on, 1.0));
    assert!(!draft.knots[2].smooth);
}

/// An Alt hover over an insertable segment or anchor previews the exact draft a press produces; plain empty-canvas
/// hover keeps the ordinary next-segment preview.
#[trial]
fn curvature_alt_hover_previews_the_click_edit_and_keeps_plain_append_preview() {
    let mut segment_hover = curvature_drawing();
    segment_hover.fixture.tool_mut().path_options(options_with(true));
    let before = segment_hover.draft();
    let on = point_on(&before, 1, 0.5);
    let at = segment_hover.at(on.x, on.y);
    segment_hover.move_to(at, Modifiers::ALT);
    let preview = band(&mut segment_hover);

    let mut segment_click = curvature_drawing();
    segment_click.fixture.tool_mut().path_options(options_with(true));
    segment_click.click(at, Modifiers::ALT);
    let inserted = segment_click.draft();
    assert_eq!(inserted.knots.len(), CURVE.len() + 1, "the click inserts one corner");
    assert!(!inserted.knots[2].smooth, "the inserted anchor is a corner");
    assert_band_follows_draft(&preview, &inserted, "Alt over a segment previews its insertion");

    let mut anchor_hover = curvature_drawing();
    anchor_hover.fixture.tool_mut().path_options(options_with(true));
    let end = anchor_hover.at(CURVE[4].0, CURVE[4].1);
    anchor_hover.move_to(end, Modifiers::ALT);
    let preview = band(&mut anchor_hover);

    let mut anchor_click = curvature_drawing();
    anchor_click.fixture.tool_mut().path_options(options_with(true));
    anchor_click.click(end, Modifiers::ALT);
    let toggled = anchor_click.draft();
    assert_eq!(toggled.knots.len(), CURVE.len(), "the click toggles the endpoint, it does not append");
    assert!(!toggled.knots[4].smooth, "the endpoint becomes a corner");
    assert_band_follows_draft(&preview, &toggled, "Alt over an endpoint previews its toggle");

    let mut append_hover = curvature_drawing();
    append_hover.fixture.tool_mut().path_options(options_with(true));
    let before_append = append_hover.draft();
    let append_to = append_hover.at(300.0, 280.0);
    append_hover.move_to(append_to, Modifiers::NONE);
    let shapes = painted(&mut append_hover);
    let dashes = dashes_of(&shapes);
    let view = (append_hover.view)(append_hover.fixture.canvas().rect);
    let preview: Vec<_> = dashes.iter().flatten().map(|point| view.to_doc(*point)).collect();

    let mut append_click = curvature_drawing();
    append_click.fixture.tool_mut().path_options(options_with(true));
    append_click.click(append_to, Modifiers::NONE);
    let appended = append_click.draft();
    assert_eq!(appended.knots.len(), CURVE.len() + 1, "plain empty-canvas click still appends");
    let [a, b] = &appended.knots[CURVE.len() - 1..] else { unreachable!("the append adds one final segment") };
    assert_band_follows_draft(&preview, &appended, "plain empty-canvas hover previews the reflowed draft");
    assert!(!dashes.is_empty(), "the reflowed preview is visible");
    let origin = append_hover.at(appended.knots[0].anchor.x, appended.knots[0].anchor.y);
    assert!(dashes[0][0].distance(origin) < 0.8, "the continuous preview begins at its first changed anchor");

    let appended_curve = cubic(&append_hover, a, b);
    let append_gap = gap_along(&appended_curve, &dashes);
    assert!(append_gap < 6.0, "the dashes cover a distinct part of the appended arc and reach its endpoint: {append_gap:.2}");

    let mut old_only = Vec::new();
    for pair in before_append.knots.windows(2) {
        let old_curve = cubic(&append_hover, &pair[0], &pair[1]);
        old_only.extend(old_curve.windows(2).map(|pair| [pair[0], pair[1]]));
    }
    let old_only_gap = gap_along(&appended_curve, &old_only);
    assert!(old_only_gap > 20.0, "dashes restricted to the pre-click draft miss the appended arc by {old_only_gap:.2}");
}

/// Every dashed point is on the exact reflowed draft that the corresponding click produced.
fn assert_band_follows_draft(band: &[Point], draft: &EditSubpath, what: &str) {
    assert!(!band.is_empty(), "{what}: the draft preview is visible");
    for &point in band {
        let nearest = draft
            .knots
            .windows(2)
            .map(|pair| CubicBez::new(pair[0].anchor, pair[0].out_ctrl, pair[1].in_ctrl, pair[1].anchor).nearest(point, 1e-6).distance_sq.sqrt())
            .fold(f64::INFINITY, f64::min);
        assert!(nearest < 0.8, "{what}: preview point {point:?} misses the clicked draft by {nearest:.2}");
    }
}

/// A closed-shape Curvature draft closed by Enter or Escape reflows over its closing segment as one closed by a press
/// on its first anchor does.
#[trial]
fn a_curvature_draft_closed_by_a_key_reflows_as_one_closed_by_a_press() {
    let closed = |close: Option<egui::Key>| {
        let mut tool = PenTool::new();
        tool.mode(PenMode::Curvature).shape(PenShape::closed(3));
        let mut p = pen_with(tool, view_of);
        for (x, y) in [(60.0, 160.0), (160.0, 60.0), (260.0, 160.0)] {
            p.click_doc(x, y);
        }
        match close {
            Some(key) => {
                p.fixture.fixture().key(key, Modifiers::NONE);
                p.sync();
            }
            None => p.click_doc(60.0, 160.0),
        }
        p.filed().expect("closed commit")
    };
    let pressed = closed(None);
    assert!(pressed.closed);
    for key in [egui::Key::Enter, egui::Key::Escape] {
        assert_eq!(closed(Some(key)), pressed, "{key:?} closes as a press on the first anchor does");
    }
}

// ---- Path modes and Path Options ----

/// A host that ended the draft itself hands in no draft: the pen drops its run without an event, and the next press
/// starts a new draft rather than carrying on the ended one.
#[trial]
fn a_draft_the_host_ended_is_not_carried_on() {
    let mut pen = pen();
    pen.click_doc(100.0, 100.0);
    pen.click_doc(200.0, 100.0);
    assert_eq!(pen.draft().knots.len(), 2);
    pen.fixture.tool_mut().draft(None);
    assert!(pen.fixture.tool_mut().take_events().is_empty(), "the host ended it: the pen reports nothing");
    pen.log.clear();
    pen.click_doc(100.0, 200.0);
    assert_eq!(pen.draft().knots.len(), 1, "a new draft");
}

// ---- a Shift-click: where the new anchor goes ----

/// The document point the canvas shows at its centre for the numbers measured in #12893: the room of a trial is 400
/// by 300 points, so at zoom 1 this shows the document from (50, 250) to (450, 550) and every measured point of the
/// issue lands on the canvas.
const MEASURED_MIDDLE: Point = Point::new(250.0, 400.0);

fn measured_view(room: Rect) -> CanvasView {
    CanvasView::new(room, MEASURED_MIDDLE, 1.0)
}

fn measured_pen() -> Pen {
    pen_with(PenTool::new(), measured_view)
}

/// A click at the document point `(x, y)` with ⇧ held.
fn shift_click(pen: &mut Pen, x: f64, y: f64) {
    let at = pen.at(x, y);
    pen.click(at, Modifiers::SHIFT);
}

/// A point within `within` document units of `want`.
fn assert_near(at: Point, want: Point, within: f64, what: &str) {
    assert!(at.distance(want) < within, "{what}: got ({}, {}), expected about ({}, {})", at.x, at.y, want.x, want.y);
}

// The three 45 degree rows measured in #12893. The rule before this change turned the click about the previous
// anchor onto the nearest 45° ray and kept its distance, which gave (421.7, 421.7), (182.5, 382.5) and (275.0, 475.0):
// the anchor left the click's shorter axis.
#[trial]
fn a_shift_click_on_a_diagonal_takes_the_shorter_offset_on_both_axes() {
    let mut pen = measured_pen();
    pen.click_doc(300.0, 300.0);
    shift_click(&mut pen, 400.0, 440.0);
    assert_eq!(pen.draft().knots[1].anchor, doc(400.0, 400.0), "from (300, 300), a click at (400, 440)");

    let mut pen = measured_pen();
    pen.click_doc(100.0, 300.0);
    shift_click(&mut pen, 200.0, 360.0);
    assert_eq!(pen.draft().knots[1].anchor, doc(160.0, 360.0), "from (100, 300), a click at (200, 360)");
    shift_click(&mut pen, 240.0, 500.0);
    assert_eq!(pen.draft().knots[2].anchor, doc(240.0, 440.0), "from (160, 360), a click at (240, 500)");
    assert_eq!(pen.draft().knots[0].anchor, doc(100.0, 300.0), "the anchors already placed stay put");
}

// The 0 degree row measured in #12893: the anchor goes onto the axis through the previous one and keeps the click's
// offset along it. Turning onto the ray kept the whole distance and gave (304.0, 300.0).
#[trial]
fn a_shift_click_nearest_an_axis_moves_the_anchor_onto_that_axis() {
    let mut pen = measured_pen();
    pen.click_doc(100.0, 300.0);
    shift_click(&mut pen, 300.0, 340.0);
    assert_eq!(pen.draft().knots[1].anchor, doc(300.0, 300.0), "from (100, 300), a click at (300, 340)");
    assert_eq!(pen.draft().knots[0].anchor, doc(100.0, 300.0), "the first anchor stays put");
}

// Which ray is nearest decides the rule, at half a step (22.5 degrees): a 30 degree click takes the diagonal, and so
// does one just past the half way line, where an axis band of 30 degrees would still have flattened it.
#[trial]
fn a_shift_click_past_the_half_way_line_between_axis_and_diagonal_takes_the_diagonal() {
    let mut pen = measured_pen();
    pen.click_doc(100.0, 300.0);
    shift_click(&mut pen, 220.0, 369.0);
    assert_eq!(pen.draft().knots[1].anchor, doc(169.0, 369.0), "a 30 degree click: the shorter offset (69) on both axes");

    let mut pen = measured_pen();
    pen.click_doc(100.0, 300.0);
    shift_click(&mut pen, 220.0, 351.0);
    assert_eq!(pen.draft().knots[1].anchor, doc(151.0, 351.0), "a 23 degree click is nearer the diagonal than the axis");
}

// The signs of the pointer's offset are kept in all four quadrants.
#[trial]
fn a_shift_click_keeps_the_signs_of_the_pointer_in_every_quadrant() {
    for (sx, sy) in [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)] {
        let mut pen = measured_pen();
        pen.click_doc(250.0, 400.0);
        shift_click(&mut pen, 250.0 + 60.0 * sx, 400.0 + 90.0 * sy);
        assert_eq!(pen.draft().knots[1].anchor, doc(250.0 + 60.0 * sx, 400.0 + 60.0 * sy), "pointer offset ({} 60, {} 90)", sx, sy);
    }
}

// Guard tests, passing before and after this change: a click already on a ray keeps its whole offset, and the first
// anchor of a run has no previous anchor to snap from.
#[trial]
fn a_shift_click_exactly_on_a_ray_or_with_no_previous_anchor_places_the_pointer() {
    let mut pen = measured_pen();
    pen.click_doc(100.0, 300.0);
    shift_click(&mut pen, 160.0, 360.0);
    assert_eq!(pen.draft().knots[1].anchor, doc(160.0, 360.0), "exactly 45 degrees");

    let mut pen = measured_pen();
    pen.click_doc(100.0, 300.0);
    shift_click(&mut pen, 200.0, 300.0);
    assert_eq!(pen.draft().knots[1].anchor, doc(200.0, 300.0), "exactly on the horizontal");

    let mut pen = measured_pen();
    shift_click(&mut pen, 200.0, 360.0);
    assert_eq!(pen.draft().knots[0].anchor, doc(200.0, 360.0), "no previous anchor: the click places itself");
}

// Guard test: ⇧ in a drag still turns the pulled handle onto the nearest 45 degree ray, keeping the pointer's
// distance. #12893 lists the handle drag as not measured, so it keeps the rotation.
#[trial]
fn shift_in_a_drag_still_turns_the_handle_onto_the_nearest_45_degree_ray() {
    let mut pen = measured_pen();
    pen.click_doc(200.0, 300.0);
    let start = pen.at(300.0, 300.0);
    pen.press(start, Modifiers::NONE);
    let to = pen.at(360.0, 380.0);
    pen.move_to(to, Modifiers::SHIFT);
    let knot = pen.draft().knots[1];
    assert_eq!(knot.anchor, doc(300.0, 300.0), "the anchor was placed without ⇧");
    // The pointer's offset (60, 80) has length 100: turned to the 45 degree ray it reaches (370.7, 370.7), further
    // out than the shorter offset (60, 60) a Shift-click now takes.
    let turned = doc(300.0 + 100.0 * 45.0f64.to_radians().cos(), 300.0 + 100.0 * 45.0f64.to_radians().sin());
    assert_near(knot.out_ctrl, turned, 0.01, "the out handle keeps the pointer's distance");
    assert_near(knot.in_ctrl, doc(600.0 - turned.x, 600.0 - turned.y), 0.01, "the in handle stays opposite it");
    pen.release(to, Modifiers::SHIFT);
    assert_eq!(pen.draft().knots.len(), 2, "releasing after a shift move adds no anchor");
}

// Guard test: the ⇧ snap applies only to the anchor a press adds. A Shift press on the first anchor of a draft of
// two or more still closes the path and adds nothing.
#[trial]
fn a_shift_press_on_the_first_anchor_still_closes_the_path() {
    let mut pen = measured_pen();
    for (x, y) in [(100.0, 300.0), (220.0, 300.0), (220.0, 420.0)] {
        pen.click_doc(x, y);
    }
    let first = pen.at(100.0, 300.0);
    pen.click(first, Modifiers::SHIFT);
    let done = pen.filed().expect("the close commits");
    assert!(done.closed, "⇧ on the first anchor closes");
    assert_eq!(done.knots.len(), 3, "no snapped anchor is added: {:?}", done.knots);
    assert_eq!(done.knots[0].anchor, doc(100.0, 300.0), "the first anchor keeps its place");
}

// ---- a Curvature Pen Shift-click: where the new anchor goes (photocraft#12751) ----

fn measured_curvature_pen() -> Pen {
    let pen = measured_pen();
    pen.fixture.tool_mut().mode(PenMode::Curvature);
    pen
}

// The two clicks measured in photocraft#12751: ⇧ puts the Curvature Pen's anchor where the Pen's ⇧-click does, onto
// the axis at 0 degrees and at the shorter offset on both axes at 45 degrees.
#[trial]
fn a_curvature_shift_click_constrains_the_new_anchor_as_a_pen_shift_click_does() {
    let mut pen = measured_curvature_pen();
    pen.click_doc(100.0, 300.0);
    shift_click(&mut pen, 300.0, 340.0);
    assert_eq!(pen.draft().knots[1].anchor, doc(300.0, 300.0), "from (100, 300), a click at (300, 340)");
    shift_click(&mut pen, 400.0, 440.0);
    let draft = pen.draft();
    assert_eq!(draft.knots.len(), 3, "each click adds one anchor: {:?}", anchors_of(&draft));
    assert_eq!(draft.knots[2].anchor, doc(400.0, 400.0), "from (300, 300), a click at (400, 440)");
    assert_eq!(draft.knots[0].anchor, doc(100.0, 300.0), "the first anchor stays put");
    assert_eq!(draft.knots[1].anchor, doc(300.0, 300.0), "the second anchor stays put");
}

// ⇧ with ⌥ is not measured in photocraft#12751, so the Curvature Pen keeps today's anchor at the press point.
#[trial]
fn a_curvature_shift_alt_click_places_the_anchor_at_the_pointer() {
    let mut pen = measured_curvature_pen();
    pen.click_doc(100.0, 300.0);
    let at = pen.at(300.0, 340.0);
    pen.click(at, Modifiers::SHIFT | Modifiers::ALT);
    let draft = pen.draft();
    assert_eq!(draft.knots.len(), 2, "one anchor added: {:?}", anchors_of(&draft));
    assert_near(draft.knots[1].anchor, doc(300.0, 340.0), 1e-6, "the ⇧⌥-click's anchor");
}

// The ⇧ preview takes the snapped pointer, as the press does: 2 units off a guide at y = 384, the snap turns the ray
// from (100, 300) diagonal, so the preview ends at (184, 384), where the click puts the anchor, not at (300, 300).
#[trial]
fn a_curvature_shift_preview_ends_where_the_snapped_click_puts_the_anchor() {
    let mut targets = SnapTargets::new();
    targets.add(SnapTarget::new(Axis::X, 384.0, SnapKind::Guide));
    let snap = Snap::new(std::sync::Arc::new(targets), SnapOptions::default());
    let mut pen =
        Pen { fixture: ToolFixture::with_snap("Pen", PenTool::new(), measured_view, snap, |_, _| {}), view: measured_view, log: Vec::new() };
    pen.fixture.tool_mut().mode(PenMode::Curvature).path_options(options_with(true));
    pen.click_doc(100.0, 300.0);
    pen.move_to(pen.at(300.0, 382.0), Modifiers::SHIFT);
    let segment = CubicBez::new(doc(100.0, 300.0), doc(100.0, 300.0), doc(184.0, 384.0), doc(184.0, 384.0));
    assert_band_is(&band(&mut pen), segment, "⇧ 2 units off the guide");

    pen.click(pen.at(300.0, 382.0), Modifiers::SHIFT);
    assert_eq!(pen.draft().knots[1].anchor, segment.p3, "the ⇧-click puts the anchor at the preview's end");
}

// A drag from a ⇧ press moves the anchor ⇧ placed by the pointer's travel, rather than jumping it to the pointer.
#[trial]
fn a_curvature_shift_press_drag_moves_the_placed_anchor_without_a_jump() {
    let mut pen = measured_curvature_pen();
    pen.click_doc(100.0, 300.0);
    let (from, to) = (pen.at(300.0, 340.0), pen.at(320.0, 340.0));
    pen.drag(from, to, Modifiers::SHIFT);
    let draft = pen.draft();
    assert_eq!(draft.knots.len(), 2, "one anchor added: {:?}", anchors_of(&draft));
    assert_near(draft.knots[1].anchor, doc(320.0, 300.0), 1e-6, "the ⇧ anchor moved by the drag's travel");
}

// A ⇧ double click still places one corner anchor: the second press finds the anchor ⇧ moved off the pointer,
// and so does a third press.
#[trial]
fn a_curvature_shift_double_click_places_one_corner_anchor() {
    let mut pen = measured_curvature_pen();
    pen.click_doc(100.0, 300.0);
    let at = pen.at(300.0, 340.0);
    pen.fixture.fixture().frame(vec![Event::PointerMoved(at)]);
    for _ in 0..3 {
        pen.fixture.fixture().frame(vec![button(at, true, Modifiers::SHIFT)]);
        pen.fixture.fixture().frame(vec![button(at, false, Modifiers::SHIFT)]);
    }
    pen.fixture.fixture().frame(Vec::new());
    pen.sync();
    let draft = pen.draft();
    assert_eq!(draft.knots.len(), 2, "the double click added one anchor: {:?}", anchors_of(&draft));
    assert_eq!(draft.knots[1].anchor, doc(300.0, 300.0), "on the ray from (100, 300), as a ⇧-click puts it");
    assert!(!draft.knots[1].smooth, "the second click made it a corner: {:?}", draft.knots[1]);
}

// A drag from the second press of a ⇧ double click moves the anchor ⇧ placed by the pointer's travel, rather than
// jumping it to the pointer.
#[trial]
fn a_curvature_shift_double_click_drag_moves_the_placed_anchor_without_a_jump() {
    let mut pen = measured_curvature_pen();
    pen.click_doc(100.0, 300.0);
    let (from, to) = (pen.at(300.0, 340.0), pen.at(320.0, 340.0));
    pen.click(from, Modifiers::SHIFT);
    pen.drag(from, to, Modifiers::SHIFT);
    let draft = pen.draft();
    assert_eq!(draft.knots.len(), 2, "one anchor added: {:?}", anchors_of(&draft));
    assert_near(draft.knots[1].anchor, doc(320.0, 300.0), 1e-6, "the ⇧ anchor moved by the drag's travel");
    assert!(!draft.knots[1].smooth, "the second press made it a corner: {:?}", draft.knots[1]);
}

// A ⇧ double click whose second press, two points on, crosses the 22.5 degree boundary still makes the anchor its first
// press placed a corner, rather than adding another.
#[trial]
fn a_curvature_shift_double_click_across_a_ray_boundary_places_one_corner_anchor() {
    let mut pen = measured_curvature_pen();
    pen.click_doc(100.0, 300.0);
    for y in [382.0, 384.0] {
        let at = pen.at(300.0, y);
        pen.fixture.fixture().frame(vec![Event::PointerMoved(at)]);
        pen.fixture.fixture().frame(vec![button(at, true, Modifiers::SHIFT)]);
        pen.fixture.fixture().frame(vec![button(at, false, Modifiers::SHIFT)]);
    }
    pen.fixture.fixture().frame(Vec::new());
    pen.sync();
    let draft = pen.draft();
    assert_eq!(draft.knots.len(), 2, "the double click added one anchor: {:?}", anchors_of(&draft));
    assert_eq!(draft.knots[1].anchor, doc(300.0, 300.0), "on the axis from (100, 300), where the first press put it");
    assert!(!draft.knots[1].smooth, "the second click made it a corner: {:?}", draft.knots[1]);
}

// A ⇧ double click whose first press took an anchor appended nothing, so its second press, off that anchor, leaves
// the last anchor alone, even where a ⇧-click from the anchor before would land on it.
#[trial]
fn a_curvature_shift_double_click_off_a_taken_anchor_leaves_the_last_anchor_smooth() {
    let mut pen = measured_curvature_pen();
    for (x, y) in [(160.0, 380.0), (300.0, 335.0), (100.0, 300.0), (300.0, 300.0)] {
        pen.click_doc(x, y);
    }
    let before = pen.draft();
    assert_eq!(anchors_of(&before), vec![doc(160.0, 380.0), doc(300.0, 335.0), doc(100.0, 300.0), doc(300.0, 300.0)]);
    assert!(before.knots[3].smooth, "the last anchor starts smooth");
    // The first press is within the 3-point slop of (300, 335); the second, 2 points on, is past it.
    for y in [337.0, 339.0] {
        let at = pen.at(300.0, y);
        pen.fixture.fixture().frame(vec![Event::PointerMoved(at)]);
        pen.fixture.fixture().frame(vec![button(at, true, Modifiers::SHIFT)]);
        pen.fixture.fixture().frame(vec![button(at, false, Modifiers::SHIFT)]);
    }
    pen.fixture.fixture().frame(Vec::new());
    pen.sync();
    let after = pen.draft();
    assert_eq!(after.knots.len(), 5, "the second press appended an anchor: {:?}", anchors_of(&after));
    assert_eq!(after.knots[..4].iter().map(|k| k.anchor).collect::<Vec<_>>(), anchors_of(&before), "the first four anchors stay put");
    assert!(after.knots[3].smooth, "the last anchor the first press did not place stays smooth: {:?}", after.knots[3]);
}

// A draft the host replaces between the two presses of a ⇧ double click is not the draft the first press appended to,
// so the second press, off every anchor, leaves the new draft's last anchor smooth.
#[trial]
fn a_curvature_shift_double_click_around_a_replaced_draft_leaves_its_last_anchor_smooth() {
    let mut pen = measured_curvature_pen();
    pen.click_doc(100.0, 300.0);
    let at = pen.at(300.0, 340.0);
    pen.fixture.fixture().frame(vec![Event::PointerMoved(at)]);
    pen.fixture.fixture().frame(vec![button(at, true, Modifiers::SHIFT)]);
    pen.fixture.fixture().frame(vec![button(at, false, Modifiers::SHIFT)]);
    let replaced = EditSubpath::new(vec![Knot::corner(doc(100.0, 100.0)), Knot::smooth(doc(200.0, 100.0), doc(220.0, 100.0))], false);
    assert!(pen.fixture.tool_mut().replace(&replaced));
    pen.fixture.fixture().frame(vec![button(at, true, Modifiers::SHIFT)]);
    pen.fixture.fixture().frame(vec![button(at, false, Modifiers::SHIFT)]);
    pen.fixture.fixture().frame(Vec::new());
    pen.sync();
    let after = pen.draft();
    assert_eq!(after.knots[1].anchor, replaced.knots[1].anchor, "the replaced draft's last anchor stays put");
    assert!(after.knots[1].smooth, "the replaced draft's last anchor stays smooth: {:?}", after.knots[1]);
}

// Guard test: without ⇧ the Curvature Pen's anchors land where clicked.
#[trial]
fn a_curvature_click_without_shift_places_the_anchor_at_the_pointer() {
    let mut pen = measured_curvature_pen();
    pen.click_doc(100.0, 300.0);
    pen.click_doc(300.0, 340.0);
    pen.click_doc(400.0, 440.0);
    assert_eq!(anchors_of(&pen.draft()), vec![doc(100.0, 300.0), doc(300.0, 340.0), doc(400.0, 440.0)]);
}

/// A draft whose last anchor is smooth: a click at (60, 150), then a drag from (200, 150) to (260, 150), so the out
/// handle ends at (260, 150) and the in handle at (140, 150).
fn smooth_last() -> Pen {
    let mut pen = pen();
    pen.click_doc(60.0, 150.0);
    let (from, to) = (pen.at(200.0, 150.0), pen.at(260.0, 150.0));
    pen.drag(from, to, Modifiers::NONE);
    pen
}

// The Pen takes a handle end as the path overlay takes its parts: within the theme's hit target, not only within the
// click slop, so an ⌥ press beside the drawn dot still grabs the handle.
#[trial]
fn an_alt_press_beside_a_handle_end_grabs_that_handle() {
    let mut pen = smooth_last();
    let before = pen.draft();
    assert_eq!(before.knots.len(), 2);
    // Six points off the out handle's end: outside the 3-point slop, inside the 8-point hit target.
    let (from, to) = (pen.at(260.0, 156.0), pen.at(260.0, 106.0));
    pen.drag(from, to, Modifiers::ALT);
    let after = pen.draft();
    assert_eq!(after.knots.len(), 2, "no anchor is added");
    let (was, now) = (&before.knots[1], &after.knots[1]);
    assert_eq!(now.anchor, was.anchor, "the anchor stays");
    assert_eq!(now.in_ctrl, was.in_ctrl, "the other handle stays");
    // The handle moves by the pointer's travel, (0, -50), without first jumping onto the press point.
    assert!(near(now.out_ctrl, was.out_ctrl + (doc(260.0, 106.0) - doc(260.0, 156.0)), 0.01), "the out handle: {:?}", now.out_ctrl);
}

// While drawing, the out handle of the anchor before the last shapes the last segment: it shows and an ⌥ drag moves it
// alone, the drawing going on from the last anchor.
#[trial]
fn an_alt_drag_moves_the_out_handle_of_the_anchor_before_the_last() {
    let mut pen = smooth_last();
    let (from, to) = (pen.at(300.0, 100.0), pen.at(340.0, 60.0));
    pen.drag(from, to, Modifiers::NONE);
    let before = pen.draft();
    assert_eq!(before.knots.len(), 3);
    let (from, to) = (pen.at(260.0, 150.0), pen.at(260.0, 200.0));
    pen.drag(from, to, Modifiers::ALT);
    let after = pen.draft();
    assert_eq!(after.knots.len(), 3, "no anchor is added");
    assert_eq!(after.knots[2], before.knots[2], "the last anchor keeps its handles");
    assert_eq!(after.knots[1].in_ctrl, before.knots[1].in_ctrl, "the other handle stays");
    assert!(near(after.knots[1].out_ctrl, doc(260.0, 200.0), 0.01), "the out handle follows: {:?}", after.knots[1].out_ctrl);
    pen.click_doc(380.0, 250.0);
    assert_eq!(pen.draft().knots.len(), 4, "the next click goes on from the last anchor");
}

// A grabbed handle keeps the press's offset from its end, and its end, not the pointer, snaps: an ⌥ press 2 points left
// of the out handle's end at (260, 150), dragged to 1 point right of a guide at x = 300, puts the end on the guide.
#[trial]
fn an_alt_dragged_handle_end_snaps_to_a_guide() {
    let mut targets = SnapTargets::new();
    targets.add(SnapTarget::new(Axis::Y, 300.0, SnapKind::Guide));
    let snap = Snap::new(std::sync::Arc::new(targets), SnapOptions::default());
    let fixture = ToolFixture::with_snap("Pen", PenTool::new(), view_of, snap, |_, _| {});
    let mut pen = Pen { fixture, view: view_of, log: Vec::new() };
    pen.click_doc(60.0, 150.0);
    let (from, to) = (pen.at(200.0, 150.0), pen.at(260.0, 150.0));
    pen.drag(from, to, Modifiers::NONE);
    let (from, to) = (pen.at(258.0, 150.0), pen.at(301.0, 150.0));
    pen.drag(from, to, Modifiers::ALT);
    let out = pen.draft().knots[1].out_ctrl;
    assert!(near(out, doc(300.0, 150.0), 0.01), "the out handle's end is on the guide: {out:?}");
}

#[trial]
fn alt_over_a_handle_end_shows_the_convert_point_cursor() {
    use craft_behavior::{Cursor, PaintedCursor};
    use craft_ui::primitives::ToolIcon;
    let mut pen = smooth_last();
    let mut icon_at = |x: f64, y: f64, modifiers: Modifiers| {
        let at = pen.at(x, y);
        pen.move_to(at, modifiers);
        pen.fixture.fixture().frame(Vec::new());
        match craft_ui::runtime::cursor::current(pen.fixture.fixture().ctx()) {
            Some(Cursor::Painted(PaintedCursor::Tool { icon, .. })) => icon,
            other => panic!("the Pen shows a tool cursor: {other:?}"),
        }
    };
    let convert = ToolIcon::ConvertPoint.icon();
    assert_eq!(icon_at(140.0, 152.0, Modifiers::ALT), convert, "⌥ over the in handle's end");
    assert_eq!(icon_at(260.0, 150.0, Modifiers::ALT), convert, "⌥ over the out handle's end");
    assert_ne!(icon_at(260.0, 150.0, Modifiers::NONE), convert, "no ⌥: the pen");
    assert_ne!(icon_at(260.0, 150.0, Modifiers::ALT | Modifiers::COMMAND), convert, "⌥⌘: the Pen takes no ⌘ press");
    assert_ne!(icon_at(320.0, 250.0, Modifiers::ALT), convert, "⌥ over empty canvas: the pen");
}

/// ⌘ makes the pointer Direct Selection, whose press the Pen leaves alone, so with no draft open the cursor is its
/// hollow arrow (storytold/photocraft#27211). ⌘ on an open draft and ⌘⌥ keep the pen.
#[trial]
fn command_without_a_draft_shows_the_direct_selection_arrow() {
    use craft_behavior::{Cursor, PaintedCursor};
    let cursor_at = |pen: &mut Pen, modifiers: Modifiers| {
        let at = pen.at(320.0, 250.0);
        pen.move_to(at, modifiers);
        pen.fixture.fixture().frame(Vec::new());
        craft_ui::runtime::cursor::current(pen.fixture.fixture().ctx())
    };
    let arrow = Some(Cursor::Painted(PaintedCursor::arrow(true)));
    for mode in [PenMode::Pen, PenMode::Curvature] {
        let mut tool = PenTool::new();
        tool.mode(mode);
        let mut pen = pen_with(tool, view_of);
        let nib = cursor_at(&mut pen, Modifiers::NONE);
        assert_ne!(nib, arrow, "{mode:?}");
        assert_eq!(cursor_at(&mut pen, Modifiers::COMMAND), arrow, "{mode:?}: ⌘ held");
        assert_eq!(cursor_at(&mut pen, Modifiers::NONE), nib, "{mode:?}: ⌘ released");
        assert_eq!(cursor_at(&mut pen, Modifiers::COMMAND | Modifiers::ALT), nib, "{mode:?}: ⌘⌥");
        pen.click_doc(60.0, 60.0);
        assert_eq!(cursor_at(&mut pen, Modifiers::COMMAND), nib, "{mode:?}: ⌘ on an open draft");
    }
}

/// Whether a line or mesh the next frame paints passes within a point of `at`.
fn painted_through(pen: &mut Pen, at: Pos2) -> bool {
    let near = |a: Pos2, b: Pos2| {
        let ab = b - a;
        let t = if ab.length_sq() > 0.0 { ((at - a).dot(ab) / ab.length_sq()).clamp(0.0, 1.0) } else { 0.0 };
        (a + ab * t).distance(at) <= 1.0
    };
    pen.fixture.fixture().frame_shapes().iter().any(|shape| match shape {
        egui::Shape::Path(path) => path.points.windows(2).any(|pair| near(pair[0], pair[1])),
        egui::Shape::LineSegment { points, .. } => near(points[0], points[1]),
        egui::Shape::Mesh(mesh) => mesh.indices.chunks(3).any(|tri| {
            let corner = |i: u32| mesh.vertices[i as usize].pos;
            tri.len() == 3 && egui::Rect::from_points(&[corner(tri[0]), corner(tri[1]), corner(tri[2])]).expand(1.0).contains(at)
        }),
        _ => false,
    })
}

/// A draft that takes no press is left for the host's path overlay to draw: the host passes it to the overlay, which
/// edits it ([`PathMode`](craft_draw::ui::pen::PathMode)), and a drag there drew the edited path beside the Pen's
/// unchanged copy, so the path showed twice until the release. While sensing, the Pen draws its draft.
#[trial]
fn a_draft_that_takes_no_press_is_drawn_by_the_overlay_alone() {
    let mut pen = Pen::three();
    let middle = pen.at(110.0, 60.0);
    assert!(painted_through(&mut pen, middle), "the pen draws the draft it is drawing");
    pen.fixture.tool_mut().sensing(false);
    assert!(!painted_through(&mut pen, middle), "a draft that takes no press is not drawn by the pen");
    assert_eq!(pen.draft().knots.len(), 3, "and stays open");
}

// With Rubber Band on, hovering a segment of the draft previews the curve the click makes there: an anchor inserted in
// the segment, not one appended after the last anchor.
#[trial]
fn the_rubber_band_over_a_segment_of_the_draft_is_the_curve_the_click_inserts() {
    let mut pen = curvature_drawing();
    pen.fixture.tool_mut().path_options(options_with(true));
    let on = point_on(&pen.draft(), 1, 0.5);
    let at = pen.at(on.x, on.y);
    pen.move_to(at, Modifiers::NONE);
    let shown = dashes_of(&painted(&mut pen));
    assert!(!shown.is_empty(), "a preview shows over the segment");
    pen.click(at, Modifiers::NONE);
    let solved = pen.draft();
    assert_eq!(solved.knots.len(), 6, "the click inserted an anchor");
    for i in 0..5 {
        let curve = cubic(&pen, &solved.knots[i], &solved.knots[i + 1]);
        assert!(gap_along(&curve, &shown) < 6.0, "the preview runs along segment {i} of the curve the click made: {shown:?}");
    }
}

// Over MAX_ANCHORS the hit test finds segments only, also under the first anchor, where the click closes the path: the
// preview there inserts nothing and still runs from the last anchor to the pointer.
#[trial]
fn the_rubber_band_that_closes_a_very_long_draft_inserts_nothing() {
    let (first, last) = (doc(40.0, 220.0), doc(360.0, 220.0));
    let mut knots = vec![Knot::corner(last); MAX_ANCHORS + 1];
    knots[0] = Knot::corner(first);
    knots[1] = Knot::corner(doc(200.0, 80.0));
    let mut pen = pen();
    pen.fixture.tool_mut().mode(PenMode::Curvature).path_options(options_with(true));
    assert!(pen.fixture.tool_mut().replace(&EditSubpath::new(knots, false)));
    pen.sync();
    let at = pen.at(first.x, first.y);
    pen.move_to(at, Modifiers::NONE);
    let shown = dashes_of(&painted(&mut pen));
    assert!(gap_along(&[pen.at(200.0, 220.0)], &shown) < 6.0, "the preview runs from the last anchor back to the pointer");
    pen.click(at, Modifiers::NONE);
    assert!(pen.filed().is_some_and(|path| path.closed), "the click closed the path");
}
